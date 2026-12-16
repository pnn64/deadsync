//! Ordered host operations used by the retained Rust live scene.
use super::*;

#[derive(Clone)]
pub(crate) enum Phase {
    States(Arc<Mutex<[Vec<crate::SongLuaOverlayState>; 2]>>),
    Off { failed: bool },
    ClearHistory,
    EndSounds,
    Health(Error),
}
#[derive(Clone)]
struct Run {
    scene: u64,
    phase: Phase,
}
impl Actors {
    pub(crate) fn live_wrapper_epoch(&self, vm: &Vm) -> u64 {
        vm.store_ref().wrapper_epoch
    }

    pub(crate) fn live_actor_exists(&self, vm: &Vm, value: Value) -> bool {
        matches!(value, Value::Table(id) if vm.store_ref().actors.contains_key(&id))
    }

    /// Discover wrappers through owned actor identities. The caller retains
    /// appended values before invoking Lua, and only calls this after wrapper
    /// attachment changes; ordinary frames do not scan the scene again. Scene
    /// allocation is independent: AddWrapperState uses its owner's scene.
    pub(crate) fn unbound_live_wrappers(
        &self,
        vm: &Vm,
        actors: &[Value],
    ) -> Vec<(usize, Value)> {
        let store = vm.store_ref();
        let mut values = actors.to_vec();
        let mut known = values.iter().filter_map(|value| match value {
            Value::Table(id) => Some(*id),
            _ => None,
        }).collect::<HashSet<_>>();
        let mut appended = Vec::new();
        let mut owner = 0;
        while owner < values.len() {
            if let Value::Table(id) = values[owner]
                && let Some(actor) = store.actors.get(&id)
                // Actor::Draw calls PreDraw/BeginDraw directly on its wrapper
                // list; it does not recurse through a wrapper's own Draw.
                && actor.state.class != "WrapperState"
            {
                for &wrapper in &actor.wrappers {
                    if known.insert(wrapper) {
                        let value = Value::Table(wrapper);
                        values.push(value);
                        appended.push((owner, value));
                    }
                }
            }
            owner += 1;
        }
        appended
    }

    pub(crate) fn suppress_load_sound_retirement(&self, vm: &mut Vm, scene: ActorScene) {
        if let Some(scene) = vm.store().scenes.get_mut(&scene.id) {
            scene.sounds_retired = true;
        }
    }
    pub(crate) fn reset_live_playback(&self, vm: &mut Vm) -> Result<(), Error> {
        let f = vm.new_host_function(
            |call| {
                lifecycle::invalidate_plans(call)?;
                let s = call.store();
                s.playback = false;
                s.replay_frame = None;
                s.replay_dispatch = None;
                s.replay_advancing = false;
                s.replay_clock = None;
                for actor in s.actors.values_mut() {
                    actor.raw_live_epoch = true;
                    actor.queue.clear();
                    actor.replay = None;
                    actor.preparation_getters = None;
                }
                Ok(())
            },
            &[Value::Table(self.registry), Value::Table(self.helpers)],
        )?;
        vm.call(f, &[]).map(|_| ())
    }
    pub(crate) fn begin_live_load(&self, vm: &mut Vm) {
        let s = vm.store();
        s.trace.scene = None;
        s.trace.generation += 1;
        s.live_sources = Some(Vec::new());
        if let Some(b) = &mut s.song_broadcasts {
            b.events.clear();
        }
    }
    pub(crate) fn has_live_load(&self, vm: &mut Vm) -> bool {
        vm.store().live_sources.is_some()
    }
    pub(crate) fn live_phase(
        &self,
        vm: &mut Vm,
        scene: ActorScene,
        batch: Value,
        phase: Phase,
    ) -> Result<(), Error> {
        let error = if let Phase::Health(e) = &phase {
            e.value().unwrap_or(Value::Nil)
        } else {
            Value::Nil
        };
        let f = vm.new_host_function_with_data(
            run,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                batch,
                error,
            ],
            Run {
                scene: scene.id,
                phase,
            },
        )?;
        let first = vm.store().next;
        let result = vm.call(f, &[]).map(|_| ());
        song_activation::adopt_created(vm.store(), scene.id, first);
        result
    }
    pub(crate) fn take_live_sources(&self, vm: &mut Vm) -> Vec<crate::SongLuaLiveBroadcast> {
        vm.store()
            .live_sources
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
    }
}
fn run(call: &mut HostCall<'_>) -> Result<(), Error> {
    let data = call.function_data::<Run>().unwrap().clone();
    let batch = table(call, call.captures()[2])?;
    match data.phase {
        Phase::States(buffers) => {
            // A state read can invoke authored Lua. Keep the scratch storage
            // unlocked during callbacks and return it even when a read fails.
            let mut outputs = std::mem::take(&mut *buffers.lock().unwrap());
            let result = (|| {
                for (slot, output) in [2., 3.].into_iter().zip(&mut outputs) {
                    output.clear();
                    let list = call.raw_table_get(batch, Value::Number(slot))?;
                    let list = table(call, list)?;
                    let len = call.raw_table_len(list)?;
                    output.reserve(len);
                    for i in 1..=len {
                        let actor =
                            table(call, call.raw_table_get(list, Value::Number(i as f64))?)?;
                        let state = if call.store_ref().actors.contains_key(&actor) {
                            initial_state::read_live(call, actor)?
                        } else {
                            // Published actor slots remain stable after native
                            // wrapper deletion, but no longer contribute a pose.
                            crate::SongLuaOverlayState { visible: false, ..Default::default() }
                        };
                        output.push(state);
                    }
                }
                Ok::<(), Error>(())
            })();
            *buffers.lock().unwrap() = outputs;
            result?;
        }
        Phase::ClearHistory => {
            let globals = table(call, helper(call, 5)?)?;
            let key = call.try_intern(crate::SONG_LUA_BROADCASTS_KEY.as_bytes())?;
            let history = call.raw_table_get(globals, key)?;
            if history != Value::Nil {
                let history = table(call, history)?;
                let clear = call.new_host_function(
                    |call| {
                        let history = call.captures()[0];
                        let mut s = call.native_stack()?;
                        let base = s.top();
                        s.push(history)?;
                        let index = s.top_offset();
                        s.push(Value::Nil)?;
                        let mut keys = Vec::new();
                        while s.next_table(index)? {
                            keys.push(s.value(-2).unwrap());
                            s.set_top(s.top() - 1)?;
                        }
                        for key in keys {
                            s.push(key)?;
                            s.push(Value::Nil)?;
                            s.set_table(index, true)?;
                        }
                        s.set_top(base)?;
                        s.finish(0)
                    },
                    &[Value::Table(history)],
                )?;
                call.call(clear, &[])?;
            }
        }
        Phase::Health(error) => {
            let screen = top(call)?;
            diagnostics::report(call, screen, diagnostics::Callback::Health, error)?;
        }
        Phase::Off { failed } => {
            let screen = top(call)?;
            fn visit(call: &mut HostCall<'_>, actor: TableId) -> Result<(), Error> {
                native_children::run_command_with_drain(call, actor, b"Off", None, true)?;
                native_children::with_children(call, actor, |call, c| visit(call, c))
            }
            native_children::with_children(call, screen, |call, c| visit(call, c))?;
            let mut transition = None;
            if failed {
                native_children::with_children(call, screen, |call, child| {
                    let role = get_static(call, child, b"__songlua_screen_actor_role")?;
                    if role != Value::Nil && assets::text(call, role)? == "Failed" {
                        transition = Some(child);
                    }
                    Ok(())
                })?;
            } else {
                let out = native_children::named_child(call, screen, b"Out")?;
                if out != Value::Nil { transition = Some(table(call, out)?); }
            }
            if let Some(transition) = transition {
                call.with_roots(&[Value::Table(transition)], |call|
                    transitions::start_with_message(call, transition, "SM_DoNextScreen"))?;
            }
        }
        Phase::EndSounds => {
            let list = table(call, call.raw_table_get(batch, Value::Number(2.))?)?;
            for i in 1..=call.raw_table_len(list)? {
                let actor = table(call, call.raw_table_get(list, Value::Number(i as f64))?)?;
                if assets::field(call, actor, b"__songlua_actor_type")?
                    .is_some_and(|s| s.eq_ignore_ascii_case("Sound"))
                {
                    let owner = call.object_pointer(Value::Table(actor)).unwrap() as u64;
                    call.store()
                        .sounds
                        .push(crate::SongLuaActorSound::Stop { owner });
                }
            }
            if let Some(scene) = call.store().scenes.get_mut(&data.scene) {
                scene.sounds_retired = true;
            }
        }
    }
    Ok(())
}
fn top(call: &mut HostCall<'_>) -> Result<TableId, Error> {
    let globals = table(call, helper(call, 5)?)?;
    let key = call.intern_static(b"__songlua_top_screen")?;
    table(call, call.raw_table_get(globals, key)?)
}

#[cfg(feature = "test-support")]
impl Actors {
    pub(crate) fn fixture_live_registry(&self, vm: &Vm) -> Vec<Value> {
        vm.store_ref()
            .actor_order
            .iter()
            .copied()
            .map(Value::Table)
            .collect()
    }
    pub(crate) fn fixture_draw_storage(&self, vm: &Vm) -> (usize, usize, usize) {
        vm.store_ref()
            .draw_capture
            .as_ref()
            .map_or((0, 0, 0), crate::draw_commands::Capture::fixture_storage)
    }
    pub(crate) fn fixture_scalar_zoom(&self, vm: &Vm, value: Value) -> Option<(f32, f32)> {
        let Value::Table(id) = value else {
            return None;
        };
        let actor = vm.store_ref().actors.get(&id)?;
        Some((actor.current.zoom, actor.state.render.basezoom))
    }
    pub(crate) fn fixture_command_depth(&self, vm: &Vm) -> usize {
        vm.store_ref().song_callback_depth
    }
    pub(crate) fn fixture_set_command_depth(&self, vm: &mut Vm, depth: usize) {
        vm.store().song_callback_depth = depth;
    }
    pub(crate) fn fixture_advance_actor(
        &self,
        vm: &mut Vm,
        actor: Value,
        delta: f32,
    ) -> Result<(), Error> {
        let callback = vm.new_host_function_with_data(
            |call| {
                let delta = call.function_data::<f32>().unwrap().clone();
                let actor = table(call, call.captures()[2])?;
                lifecycle::advance(call, actor, delta)
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
            delta,
        )?;
        vm.call(callback, &[]).map(|_| ())
    }
    pub(crate) fn fixture_command_depth_function(&self, vm: &mut Vm) -> Result<(), Error> {
        let callback = vm.new_host_function(
            |call| {
                let depth = call.store().song_callback_depth;
                call.push(Value::Number(depth as f64))
            },
            &[],
        )?;
        vm.set_global(b"CommandDepth", callback)
    }
}

#[cfg(feature = "test-support")]
impl Actors {
    pub(crate) fn fixture_has_motion(&self, vm: &Vm, value: Value) -> bool {
        let Value::Table(id) = value else {
            return false;
        };
        vm.store_ref()
            .actors
            .get(&id)
            .is_some_and(effects::has_motion)
    }
}
