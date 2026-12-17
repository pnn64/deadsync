//! Compiler observations for the existing multitap preparation branch.
use super::*;
use fields::Field;

#[derive(Clone, Copy)]
enum Job {
    Enter(TableId, Option<TableId>, DeltaSource),
    Advance(TableId, usize, bool),
    Recurring(TableId, usize),
    Callback(TableId, usize),
    Leaf(TableId, Option<TableId>, DeltaSource, usize),
    Texture(TableId),
    PlayerFeedback(TableId),
    Transition(TableId),
}
#[derive(Clone, Copy)]
enum DeltaSource {
    Children,
    Wrappers,
    Columns,
}
pub(super) struct Plan {
    pub(super) roots: TableId,
    jobs: Vec<Job>,
    orders: Arc<FxHashMap<TableId, usize>>,
    screen_actors: Arc<FxHashSet<TableId>>,
    counter: usize,
    slots: Vec<(usize, Option<usize>)>,
    actor_count: usize,
    scratch: Mutex<Vec<Deltas>>,
    live: bool,
    controls: FrameControls,
}

struct FrameControls {
    inactive: Value,
    delta: Value,
    hibernating: Value,
    hibernate_seconds: Value,
    update_rate: Value,
    update_pending: Value,
    update_previous: Value,
    update_function: Value,
}

impl FrameControls {
    fn new(call: &mut HostCall<'_>) -> Result<Self, Error> {
        let mut key = |field: Field| call.intern_static(field.name().as_bytes());
        Ok(Self {
            inactive: key(Field::LIVE_INACTIVE)?,
            delta: key(Field::LIVE_DELTA)?,
            hibernating: key(Field::THEME_HIBERNATING)?,
            hibernate_seconds: key(Field::HIBERNATE_SECONDS)?,
            update_rate: key(Field::UPDATE_RATE)?,
            update_pending: key(Field::UPDATE_PENDING)?,
            update_previous: key(Field::UPDATE_PREVIOUS)?,
            update_function: key(Field::UPDATE_FUNCTION)?,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Deltas {
    input: (Option<f64>, Option<f32>),
    wrappers: (Option<f64>, Option<f32>),
    children: (Option<f64>, Option<f32>),
}

impl Job {
    fn actor(self) -> TableId {
        match self {
            Self::Enter(id, ..)
            | Self::Advance(id, ..)
            | Self::Recurring(id, ..)
            | Self::Callback(id, ..)
            | Self::Leaf(id, ..)
            | Self::Texture(id)
            | Self::PlayerFeedback(id)
            | Self::Transition(id) => id,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ControlCache {
    absent_added: u32,
    absent_mask: u8,
}

impl Default for ControlCache {
    fn default() -> Self {
        Self {
            absent_added: u32::MAX,
            absent_mask: 0,
        }
    }
}

const BIT_INACTIVE: u8 = 1 << 0;
const BIT_DELTA: u8 = 1 << 1;
const BIT_HIBERNATING: u8 = 1 << 2;
const BIT_HIBERNATE_SECONDS: u8 = 1 << 3;
const BIT_ENTER_ALL: u8 = BIT_INACTIVE | BIT_DELTA | BIT_HIBERNATING | BIT_HIBERNATE_SECONDS;
const BIT_UPDATE_RATE: u8 = 1 << 4;
const BIT_UPDATE_PENDING: u8 = 1 << 5;
const BIT_UPDATE_FUNCTION: u8 = 1 << 6;
const BIT_CALLBACK_ABSENT: u8 = BIT_UPDATE_PENDING | BIT_UPDATE_FUNCTION;
const BIT_LEAF_ALL: u8 = BIT_ENTER_ALL | BIT_UPDATE_RATE | BIT_CALLBACK_ABSENT;

#[derive(Clone)]
struct Advance {
    delta: f64,
    statistics: Option<live_feedback::Statistics>,
}

pub(super) struct CachedAdvance {
    callback: Root,
    pending: Option<Advance>,
}

impl Actors {
    pub(crate) fn compiler_screen_actors(
        &self,
        vm: &mut Vm,
        root: Value,
    ) -> Result<Arc<FxHashSet<TableId>>, Error> {
        let callback = vm.new_host_function(
            |call| {
                let root = table(call, call.captures()[2])?;
                build(call, root, false)?;
                Ok(())
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                root,
            ],
        )?;
        vm.call(callback, &[])?;
        Ok(vm
            .store()
            .multitap_plan
            .as_ref()
            .unwrap()
            .screen_actors
            .clone())
    }

    fn cached_advance_callback(&self, vm: &mut Vm) -> Result<Root, Error> {
        if let Some(cached) = &vm.store_ref().multitap_advance {
            return Ok(cached.callback);
        }
        let function = vm.new_host_function(
            advance,
            &[Value::Table(self.registry), Value::Table(self.helpers)],
        )?;
        let callback = vm.pin(function)?;
        vm.store().multitap_advance = Some(CachedAdvance {
            callback,
            pending: None,
        });
        Ok(callback)
    }

    pub(crate) fn advance_compiler_replay(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        root: Value,
        frame: usize,
        delta: f64,
        catalog: Root,
    ) -> Result<bool, Error> {
        let Some(seconds) = self.set_song_replay_frame(vm, screen, frame) else {
            return Ok(false);
        };
        let first = {
            let store = vm.store();
            store.replay_frame = Some((screen.id, seconds));
            store.next
        };
        let previous = std::mem::replace(&mut vm.store().replay_advancing, true);
        let result = (|| {
            let callback = self.cached_advance_callback(vm)?;
            let function = vm.rooted(callback)?;
            let catalog = vm.rooted(catalog)?;
            vm.store().multitap_advance.as_mut().unwrap().pending = Some(Advance {
                delta,
                statistics: None,
            });
            let call_res = vm
                .call(function, &[root, Value::Nil, catalog])
                .map(|_| true);
            vm.store().multitap_advance.as_mut().unwrap().pending = None;
            call_res
        })();
        vm.store().replay_advancing = previous;
        song_activation::adopt_created(vm.store(), screen.id, first);
        result
    }

    pub(crate) fn advance_live(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        delta: f64,
        before_enter: Option<Value>,
        statistics: live_feedback::Statistics,
        catalog: Root,
    ) -> Result<bool, Error> {
        let (root, first) = {
            let store = vm.store();
            if !store.clock.live.load(std::sync::atomic::Ordering::Relaxed) {
                return vm.with_native_stack(|stack| {
                    Err(stack.error(b"live actor updates require a live song runtime"))
                });
            }
            let Some(session) = store
                .scenes
                .get(&screen.id)
                .and_then(|s| s.song_session.as_ref())
                .filter(|s| s.activated)
            else {
                return vm.with_native_stack(|stack| {
                    Err(stack.error(b"live actor updates require activated song layers"))
                });
            };
            (session.roots, store.next)
        };
        let entry = before_enter.unwrap_or(Value::Nil);
        if !matches!(entry, Value::Nil | Value::Function(_) | Value::Native(_)) {
            return vm.with_native_stack(|stack| {
                Err(stack.error(b"actor entry callback must be a function"))
            });
        }
        let result = (|| {
            let callback = self.cached_advance_callback(vm)?;
            let function = vm.rooted(callback)?;
            let catalog = vm.rooted(catalog)?;
            vm.store().multitap_advance.as_mut().unwrap().pending = Some(Advance {
                delta,
                statistics: Some(statistics),
            });
            let call_res = vm
                .call(function, &[Value::Table(root), entry, catalog])
                .map(|_| true);
            vm.store().multitap_advance.as_mut().unwrap().pending = None;
            call_res
        })();
        song_activation::adopt_created(vm.store(), screen.id, first);
        result
    }
}

#[inline]
fn read_control_field(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: Value,
    bit: u8,
    cur_added: u32,
    cache: &mut ControlCache,
) -> Result<Value, Error> {
    if cur_added < u32::MAX && cache.absent_added == cur_added && (cache.absent_mask & bit) != 0 {
        return Ok(Value::Nil);
    }
    let value = call.raw_table_get(actor, key)?;
    if value == Value::Nil && cur_added < u32::MAX {
        if cache.absent_added != cur_added {
            cache.absent_added = cur_added;
            cache.absent_mask = bit;
        } else {
            cache.absent_mask |= bit;
        }
    }
    Ok(value)
}

fn advance(call: &mut HostCall<'_>) -> Result<(), Error> {
    let Advance { delta, statistics } = call
        .store()
        .multitap_advance
        .as_mut()
        .unwrap()
        .pending
        .take()
        .unwrap();
    let root_arg = arg(call, 0);
    let entry_arg = arg(call, 1);
    let catalog_arg = arg(call, 2);
    let root = table(call, root_arg)?;
    let plan = build(call, root, statistics.is_some())?;
    let mut deltas = std::mem::take(&mut *plan.scratch.lock().unwrap());
    deltas.resize(plan.actor_count, Deltas::default());
    deltas.fill(Deltas::default());
    let mut clock_cache = effects::FrameClockCache::default();
    let prior = {
        let guard = call.store();
        guard.replay_clock.as_mut().and_then(|clock| {
            clock.orders = plan.orders.clone();
            clock.screen_actors = plan.screen_actors.clone();
            clock.phase.take()
        })
    };
    let result = call.with_roots(&[Value::Table(plan.roots)], |call| {
        for (&job, &(slot, parent)) in plan.jobs.iter().zip(&plan.slots) {
            let actor = job.actor();
            match job {
                Job::Enter(_, _, source) => {
                    // Only the live traversal captures an entry callback.
                    if statistics.is_some()
                        && entry_arg != Value::Nil
                        && live_layers::enters(call.store_ref(), entry_arg, actor)
                    {
                        call.call(entry_arg, &[Value::Table(actor)])?;
                    }
                    let (mut incoming, mut span) = parent.map_or_else(
                        || {
                            let (delta, span) = call
                                .store_ref()
                                .replay_clock
                                .as_ref()
                                .and_then(|clock| clock.root_delta(actor))
                                .unwrap_or((delta, delta as f32));
                            (Some(delta), Some(span))
                        },
                        |p| match source {
                            DeltaSource::Children => deltas[p].children,
                            DeltaSource::Wrappers => deltas[p].wrappers,
                            DeltaSource::Columns => deltas[p].input,
                        },
                    );
                    let cur_added = call.raw_string_keys_added(actor)?;
                    let cached = call
                        .store_ref()
                        .actors
                        .get(&actor)
                        .map(|a| (a.multitap_controls, a.hibernate));
                    if let Some((cache, native_hibernate)) = cached
                        && cur_added < u32::MAX
                        && cache.absent_added == cur_added
                        && (cache.absent_mask & BIT_ENTER_ALL) == BIT_ENTER_ALL
                    {
                        let input = (incoming, span);
                        let awake = if native_hibernate <= 0. || native_hibernate.is_nan() {
                            incoming.map(|d| f64::from(d as f32))
                        } else {
                            incoming
                                .map(|d| hibernate(call, actor, d, Value::Nil, Value::Nil))
                                .transpose()?
                                .flatten()
                        };
                        let span = match (incoming, awake, span) {
                            (Some(i), Some(a), Some(s)) if i > 0. => {
                                Some(s * (a as f32 / i as f32))
                            }
                            (_, Some(_), Some(_)) => Some(0.),
                            _ => None,
                        };
                        deltas[slot] = Deltas {
                            input,
                            wrappers: (awake, span),
                            children: (None, None),
                        };
                        continue;
                    }
                    let mut cache = cached.map_or_else(ControlCache::default, |(c, _)| c);
                    // The keys persist with the plan. The values can change
                    // at any authored callback, so read them on every visit.
                    let inactive = read_control_field(
                        call,
                        actor,
                        plan.controls.inactive,
                        BIT_INACTIVE,
                        cur_added,
                        &mut cache,
                    )?;
                    let own = read_control_field(
                        call,
                        actor,
                        plan.controls.delta,
                        BIT_DELTA,
                        cur_added,
                        &mut cache,
                    )?;
                    let hibernating = read_control_field(
                        call,
                        actor,
                        plan.controls.hibernating,
                        BIT_HIBERNATING,
                        cur_added,
                        &mut cache,
                    )?;
                    let left = read_control_field(
                        call,
                        actor,
                        plan.controls.hibernate_seconds,
                        BIT_HIBERNATE_SECONDS,
                        cur_added,
                        &mut cache,
                    )?;
                    if let Some(entry) = call.store().actors.get_mut(&actor) {
                        entry.multitap_controls = cache;
                    }
                    if truthy(inactive) {
                        incoming = None;
                        span = None;
                    } else if own != Value::Nil {
                        let own = sprites::number(call, own)?;
                        incoming = Some(own);
                        span = Some(own as f32);
                    }
                    let input = (incoming, span);
                    let awake = incoming
                        .map(|d| hibernate(call, actor, d, hibernating, left))
                        .transpose()?
                        .flatten();
                    let span = match (incoming, awake, span) {
                        (Some(i), Some(a), Some(s)) if i > 0. => Some(s * (a as f32 / i as f32)),
                        (_, Some(_), Some(_)) => Some(0.),
                        _ => None,
                    };
                    deltas[slot] = Deltas {
                        input,
                        wrappers: (awake, span),
                        children: (None, None),
                    };
                }
                Job::Texture(_) => {
                    if let Some(d) = deltas[slot].input.0 {
                        sprite_animation::advance(call, actor, d as f32)?;
                        models::advance_materials(call.store(), actor, d as f32);
                    }
                }
                Job::PlayerFeedback(_) => {
                    let catalog = table(call, catalog_arg)?;
                    if let Some(statistics) = statistics.as_ref() {
                        live_feedback::update(call, statistics, catalog, actor)?;
                    } else {
                        live_feedback::hud_position(call, catalog, actor)?;
                        live_feedback::note_field_zoom(call, catalog, actor)?;
                    }
                }
                Job::Transition(_) => {
                    if deltas[slot].children.0.is_some() {
                        let state = transitions::state(call, actor)?
                            .ok_or_else(|| call.error(b"transition state expected"))?;
                        if state != 1 {
                            deltas[slot].children.0 = None;
                        } else if let Some(child) = transitions::child(call, actor)?
                            && lifecycle::time_left(call, child)? == 0.
                        {
                            transitions::finish(call, actor)?;
                        }
                    }
                }
                Job::Advance(_, order, recurring) => {
                    let cur_added = call.raw_string_keys_added(actor)?;
                    let cached = call
                        .store_ref()
                        .actors
                        .get(&actor)
                        .map(|a| (a.multitap_controls, a.update_rate));
                    let rate = if let Some((cache, native_rate)) = cached
                        && cur_added < u32::MAX
                        && cache.absent_added == cur_added
                        && (cache.absent_mask & BIT_UPDATE_RATE) != 0
                    {
                        native_rate
                    } else {
                        let mut cache = cached.map_or_else(ControlCache::default, |(c, _)| c);
                        let rate = read_control_field(
                            call,
                            actor,
                            plan.controls.update_rate,
                            BIT_UPDATE_RATE,
                            cur_added,
                            &mut cache,
                        )?;
                        if let Some(entry) = call.store().actors.get_mut(&actor) {
                            entry.multitap_controls = cache;
                        }
                        if rate == Value::Nil {
                            cached.map_or(1., |(_, r)| r)
                        } else {
                            sprites::number(call, rate)? as f32
                        }
                    };
                    deltas[slot].children = (
                        deltas[slot].wrappers.0.map(|d| f64::from(d as f32 * rate)),
                        deltas[slot].wrappers.1,
                    );
                    if let Some(d) = deltas[slot].children.0 {
                        let d32 = d as f32;
                        phase(call.store(), actor, order, d32);
                        if call.store_ref().actors.contains_key(&actor) {
                            effects::advance_cached(call, actor, d32, &mut clock_cache)?;
                            let (need_queue, need_ready, need_recurring) = {
                                let guard = call.store_ref();
                                let entry = &guard.actors[&actor];
                                if !entry.registered {
                                    (false, false, false)
                                } else {
                                    let need_queue = match song_pose::fallback_status(guard, actor) {
                                        song_pose::FallbackStatus::None => {
                                            d32 > 0.0 && !entry.queue.is_empty()
                                        }
                                        song_pose::FallbackStatus::Idle => false,
                                        song_pose::FallbackStatus::Active => true,
                                    };
                                    // Queue dispatch can make a command ready, and either
                                    // phase can install a recurring command in this frame.
                                    let need_ready = need_queue
                                        || entry
                                            .capture
                                            .as_ref()
                                            .is_some_and(capture::Capture::has_pending);
                                    let need_recurring = !recurring
                                        && (need_ready
                                            || entry
                                                .capture
                                                .as_ref()
                                                .is_some_and(|c| c.recurring.command.is_some()));
                                    (need_queue, need_ready, need_recurring)
                                }
                            };
                            if need_queue {
                                lifecycle::advance_queue(
                                    call,
                                    actor,
                                    d32,
                                    deltas[slot].children.1.unwrap_or(d32),
                                )?;
                            }
                            if need_ready {
                                capture::advance_ready(call, actor)?;
                            }
                            if need_recurring {
                                recurring::advance_frame(call, actor, d32)?;
                            }
                        }
                    }
                }
                Job::Recurring(_, order) => {
                    if let Some(d) = deltas[slot].children.0 {
                        phase(call.store(), actor, order, d as f32);
                        recurring::advance_frame(call, actor, d as f32)?;
                    }
                }
                Job::Leaf(_, _, source, order) => {
                    let (mut incoming, mut span) = parent.map_or_else(
                        || {
                            let (delta, span) = call
                                .store_ref()
                                .replay_clock
                                .as_ref()
                                .and_then(|clock| clock.root_delta(actor))
                                .unwrap_or((delta, delta as f32));
                            (Some(delta), Some(span))
                        },
                        |p| match source {
                            DeltaSource::Children => deltas[p].children,
                            DeltaSource::Wrappers => deltas[p].wrappers,
                            DeltaSource::Columns => deltas[p].input,
                        },
                    );
                    let cur_added = call.raw_string_keys_added(actor)?;
                    let fast = {
                        let guard = call.store();
                        if let Some(entry) = guard.actors.get_mut(&actor)
                            && cur_added < u32::MAX
                            && entry.multitap_controls.absent_added == cur_added
                            && (entry.multitap_controls.absent_mask & BIT_LEAF_ALL) == BIT_LEAF_ALL
                            && (entry.hibernate <= 0. || entry.hibernate.is_nan())
                        {
                            let awake = incoming.map(|d| f64::from(d as f32));
                            let d_opt = awake.map(|d| f64::from(d as f32 * entry.update_rate));
                            let span = match (incoming, awake, span) {
                                (Some(i), Some(a), Some(s)) if i > 0. => {
                                    Some(s * (a as f32 / i as f32))
                                }
                                (_, Some(_), Some(_)) => Some(0.),
                                _ => None,
                            };
                            if let Some(d) = d_opt {
                                let d32 = d as f32;
                                let effects_done = effects::advance_timer_only(entry, d32);
                                let (registered, has_queue, need_ready, need_recurring) = (
                                    entry.registered,
                                    d32 > 0.0 && !entry.queue.is_empty(),
                                    entry
                                        .capture
                                        .as_ref()
                                        .is_some_and(capture::Capture::has_pending),
                                    entry
                                        .capture
                                        .as_ref()
                                        .is_some_and(|c| c.recurring.command.is_some()),
                                );
                                let (need_queue, need_ready, need_recurring) = if !registered {
                                    (false, false, false)
                                } else {
                                    let need_queue = match song_pose::fallback_status(guard, actor) {
                                        song_pose::FallbackStatus::None => has_queue,
                                        song_pose::FallbackStatus::Idle => false,
                                        song_pose::FallbackStatus::Active => true,
                                    };
                                    (need_queue, need_ready, need_recurring)
                                };
                                Some((Some((d32, span.unwrap_or(d32))), effects_done, need_queue, need_ready, need_recurring))
                            } else {
                                Some((None, true, false, false, false))
                            }
                        } else {
                            None
                        }
                    };
                    if let Some((step, effects_done, need_queue, need_ready, need_recurring)) = fast {
                        if let Some((d32, child_span)) = step {
                            if !effects_done || need_queue || need_ready || need_recurring {
                                phase(call.store(), actor, order, d32);
                            }
                            if !effects_done {
                                effects::advance_cached(call, actor, d32, &mut clock_cache)?;
                            }
                            if need_queue {
                                lifecycle::advance_queue(call, actor, d32, child_span)?;
                            }
                            if need_ready {
                                capture::advance_ready(call, actor)?;
                            }
                            if need_recurring {
                                recurring::advance_frame(call, actor, d32)?;
                            }
                            #[cfg(feature = "test-support")]
                            {
                                phase(call.store(), actor, order, d32);
                                live_observation::observe(call, actor)?;
                            }
                        }
                        continue;
                    }
                    // Slow/cold path for leaf actors: exact Enter + Advance + Callback.
                    let cached = call
                        .store_ref()
                        .actors
                        .get(&actor)
                        .map(|a| (a.multitap_controls, a.hibernate, a.update_rate));
                    let mut cache = cached.map_or_else(ControlCache::default, |(c, _, _)| c);
                    let inactive = read_control_field(
                        call,
                        actor,
                        plan.controls.inactive,
                        BIT_INACTIVE,
                        cur_added,
                        &mut cache,
                    )?;
                    let own = read_control_field(
                        call,
                        actor,
                        plan.controls.delta,
                        BIT_DELTA,
                        cur_added,
                        &mut cache,
                    )?;
                    let hibernating = read_control_field(
                        call,
                        actor,
                        plan.controls.hibernating,
                        BIT_HIBERNATING,
                        cur_added,
                        &mut cache,
                    )?;
                    let left = read_control_field(
                        call,
                        actor,
                        plan.controls.hibernate_seconds,
                        BIT_HIBERNATE_SECONDS,
                        cur_added,
                        &mut cache,
                    )?;
                    if let Some(entry) = call.store().actors.get_mut(&actor) {
                        entry.multitap_controls = cache;
                    }
                    if truthy(inactive) {
                        incoming = None;
                        span = None;
                    } else if own != Value::Nil {
                        let own = sprites::number(call, own)?;
                        incoming = Some(own);
                        span = Some(own as f32);
                    }
                    let awake = incoming
                        .map(|d| hibernate(call, actor, d, hibernating, left))
                        .transpose()?
                        .flatten();
                    let span = match (incoming, awake, span) {
                        (Some(i), Some(a), Some(s)) if i > 0. => Some(s * (a as f32 / i as f32)),
                        (_, Some(_), Some(_)) => Some(0.),
                        _ => None,
                    };
                    let cur_added2 = call.raw_string_keys_added(actor)?;
                    let rate = {
                        let cached2 = call
                            .store_ref()
                            .actors
                            .get(&actor)
                            .map(|a| (a.multitap_controls, a.update_rate));
                        let mut cache = cached2.map_or_else(ControlCache::default, |(c, _)| c);
                        let rate_val = read_control_field(
                            call,
                            actor,
                            plan.controls.update_rate,
                            BIT_UPDATE_RATE,
                            cur_added2,
                            &mut cache,
                        )?;
                        if let Some(entry) = call.store().actors.get_mut(&actor) {
                            entry.multitap_controls = cache;
                        }
                        if rate_val == Value::Nil {
                            cached2.map_or(1., |(_, r)| r)
                        } else {
                            sprites::number(call, rate_val)? as f32
                        }
                    };
                    if let Some(d) = awake.map(|d| f64::from(d as f32 * rate)) {
                        let d32 = d as f32;
                        phase(call.store(), actor, order, d32);
                        if call.store_ref().actors.contains_key(&actor) {
                            effects::advance_cached(call, actor, d32, &mut clock_cache)?;
                            let (need_queue, need_ready, need_recurring) = {
                                let guard = call.store_ref();
                                let entry = &guard.actors[&actor];
                                if !entry.registered {
                                    (false, false, false)
                                } else {
                                    let need_queue = match song_pose::fallback_status(guard, actor) {
                                        song_pose::FallbackStatus::None => {
                                            d32 > 0.0 && !entry.queue.is_empty()
                                        }
                                        song_pose::FallbackStatus::Idle => false,
                                        song_pose::FallbackStatus::Active => true,
                                    };
                                    let need_ready = entry
                                        .capture
                                        .as_ref()
                                        .is_some_and(capture::Capture::has_pending);
                                    let need_recurring = entry
                                        .capture
                                        .as_ref()
                                        .is_some_and(|c| c.recurring.command.is_some());
                                    (need_queue, need_ready, need_recurring)
                                }
                            };
                            if need_queue {
                                lifecycle::advance_queue(
                                    call,
                                    actor,
                                    d32,
                                    span.unwrap_or(d32),
                                )?;
                            }
                            if need_ready {
                                capture::advance_ready(call, actor)?;
                            }
                            if need_recurring {
                                recurring::advance_frame(call, actor, d32)?;
                            }
                        }
                        let cur_added3 = call.raw_string_keys_added(actor)?;
                        if let Some(cache) = call
                            .store_ref()
                            .actors
                            .get(&actor)
                            .map(|a| a.multitap_controls)
                            && cur_added3 < u32::MAX
                            && cache.absent_added == cur_added3
                            && (cache.absent_mask & BIT_CALLBACK_ABSENT) == BIT_CALLBACK_ABSENT
                        {
                            #[cfg(feature = "test-support")]
                            {
                                phase(call.store(), actor, order, d32);
                                live_observation::observe(call, actor)?;
                            }
                            continue;
                        }
                        phase(call.store(), actor, order, d32);
                        callback(call, actor, d, &plan.controls, cur_added3)?;
                        #[cfg(feature = "test-support")]
                        live_observation::observe(call, actor)?;
                    }
                }
                Job::Callback(_, order) => {
                    if let Some(d) = deltas[slot].children.0 {
                        let cur_added = call.raw_string_keys_added(actor)?;
                        if let Some(cache) = call
                            .store_ref()
                            .actors
                            .get(&actor)
                            .map(|a| a.multitap_controls)
                            && cur_added < u32::MAX
                            && cache.absent_added == cur_added
                            && (cache.absent_mask & BIT_CALLBACK_ABSENT) == BIT_CALLBACK_ABSENT
                        {
                            #[cfg(feature = "test-support")]
                            {
                                phase(call.store(), actor, order, d as f32);
                                live_observation::observe(call, actor)?;
                            }
                            continue;
                        }
                        phase(call.store(), actor, order, d as f32);
                        callback(call, actor, d, &plan.controls, cur_added)?;
                        #[cfg(feature = "test-support")]
                        live_observation::observe(call, actor)?;
                    }
                }
            }
        }
        Ok(())
    });
    if let Some(clock) = &mut call.store().replay_clock {
        clock.phase = prior;
    }
    *plan.scratch.lock().unwrap() = deltas;
    result
}
fn truthy(value: Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}
fn phase(store: &mut Store, actor: TableId, order: usize, delta: f32) {
    if let Some(clock) = &mut store.replay_clock {
        clock.enter(actor, order, delta);
    }
}
// `hibernating` and `left` are the actor's theme hibernation flag and its
// remaining hibernation seconds.
fn hibernate(
    call: &mut HostCall<'_>,
    actor: TableId,
    delta: f64,
    hibernating: Value,
    left: Value,
) -> Result<Option<f64>, Error> {
    if truthy(hibernating) {
        return Ok(None);
    }
    let left = if left == Value::Nil {
        call.store().actors.get(&actor).map_or(0., |a| a.hibernate)
    } else {
        sprites::number(call, left)? as f32
    };
    if left <= 0. || left.is_nan() {
        return Ok(Some(f64::from(delta as f32)));
    }
    let left = left - delta as f32;
    let key = call.intern_static(b"__songlua_hibernate_seconds")?;
    call.raw_table_set(actor, key, Value::Number(f64::from(left.max(0.))))?;
    if let Some(actor) = call.store().actors.get_mut(&actor) {
        actor.hibernate = left.max(0.);
    }
    if left <= 0. {
        song_immediate::record(
            call,
            actor,
            crate::SongLuaOverlayUpdateTarget::Hibernating,
            crate::SongLuaOverlayUpdateValue::Bool(false),
        );
    }
    Ok((left <= 0.).then(|| f64::from(-left)))
}
fn callback(
    call: &mut HostCall<'_>,
    actor: TableId,
    delta: f64,
    controls: &FrameControls,
    cur_added: u32,
) -> Result<(), Error> {
    let mut cache = call
        .store_ref()
        .actors
        .get(&actor)
        .map_or_else(ControlCache::default, |a| a.multitap_controls);
    let pending = read_control_field(
        call,
        actor,
        controls.update_pending,
        BIT_UPDATE_PENDING,
        cur_added,
        &mut cache,
    )?;
    let function = if truthy(pending) {
        call.raw_table_get(actor, controls.update_previous)?
    } else {
        read_control_field(
            call,
            actor,
            controls.update_function,
            BIT_UPDATE_FUNCTION,
            cur_added,
            &mut cache,
        )?
    };
    if let Some(entry) = call.store().actors.get_mut(&actor) {
        entry.multitap_controls = cache;
    }
    if function == Value::Nil {
        return Ok(());
    }
    if !matches!(function, Value::Function(_) | Value::Native(_)) {
        return Err(call.error(b"actor update function must be a function"));
    }
    let result = call.with_roots(&[function], |call| {
        run_callback(
            call,
            actor,
            function,
            Some(Value::Number(delta)),
            true,
            None,
        )
    });
    let drain = capture::drain_commands(call, actor);
    if let Err(error) = result {
        diagnostics::report(call, actor, diagnostics::Callback::Update, error)?;
    }
    if let Err(error) = drain {
        diagnostics::report(call, actor, diagnostics::Callback::Queue, error)?;
    }
    Ok(())
}

impl Actors {
    pub(crate) fn install_compiler_materials(
        &self,
        vm: &mut Vm,
        materials: Vec<(TableId, Vec<Option<crate::model_texture::Clock>>)>,
    ) -> Result<bool, String> {
        let active = !materials.is_empty();
        {
            let store = vm.store();
            if materials
                .iter()
                .any(|(id, _)| !store.actors.contains_key(id))
            {
                return Err(
                    "model material owner has been released or belongs to another runtime".into(),
                );
            }
            for actor in store.actors.values_mut() {
                actor.model_materials.clear();
            }
            for (id, clocks) in materials {
                store.actors.get_mut(&id).unwrap().model_materials = clocks;
            }
        }
        let function = vm
            .new_host_function(
                |call| lifecycle::invalidate_plans(call),
                &[Value::Table(self.registry), Value::Table(self.helpers)],
            )
            .map_err(|e| e.to_string())?;
        vm.call(function, &[]).map_err(|e| e.to_string())?;
        Ok(active)
    }

    pub(crate) fn multitap_update_only(&self, vm: &mut Vm, root: Value) -> Result<bool, Error> {
        let function = vm.new_host_function(
            update_only,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                root,
            ],
        )?;
        Ok(vm.call(function, &[])?[0] == Value::Boolean(true))
    }

    pub(crate) fn multitap_dummy(&self, vm: &mut Vm) -> Result<Root, Error> {
        let function = vm.new_host_function(
            |call| {
                let actor = offline::dummy(call, "Model")?;
                call.push(Value::Table(actor))
            },
            &[Value::Table(self.registry), Value::Table(self.helpers)],
        )?;
        let value = vm.call(function, &[])?[0];
        vm.pin(value)
    }
}

fn raw(call: &mut HostCall<'_>, actor: TableId, key: &'static str) -> Result<Value, Error> {
    get_static(call, actor, key.as_bytes())
}
fn function(call: &HostCall<'_>, value: Value) -> Result<bool, Error> {
    match value {
        Value::Nil => Ok(false),
        Value::Function(_) | Value::Native(_) => Ok(true),
        _ => Err(call.error(b"function expected")),
    }
}
fn retain(call: &mut HostCall<'_>, plan: &Plan, actor: TableId) -> Result<(), Error> {
    call.raw_table_set(plan.roots, Value::Table(actor), Value::Boolean(true))
}
fn sequence(
    call: &mut HostCall<'_>,
    value: Value,
    mut visit: impl FnMut(&mut HostCall<'_>, TableId) -> Result<(), Error>,
) -> Result<(), Error> {
    call.with_roots(&[value], |call| {
        let array = table(call, value)?;
        for i in 1usize.. {
            let value = call.raw_table_get(array, Value::Number(i as f64))?;
            if value == Value::Nil {
                break;
            }
            let actor = table(call, value)?;
            call.with_roots(&[value], |call| visit(call, actor))?;
        }
        Ok(())
    })
}
fn collect_self(
    call: &mut HostCall<'_>,
    plan: &mut Plan,
    actor: TableId,
    parent: Option<TableId>,
    source: DeltaSource,
) -> Result<(), Error> {
    retain(call, plan, actor)?;
    plan.jobs.push(Job::Enter(actor, parent, source));
    let wrappers = sprites::field(call, actor, "__songlua_wrappers")?;
    if wrappers != Value::Nil {
        sequence(call, wrappers, |call, wrapper| {
            collect(call, plan, wrapper, Some(actor), DeltaSource::Wrappers)
        })?;
    } else {
        // Owned wrappers need no exported Lua array unless the author replaces it.
        let wrappers = call
            .store()
            .actors
            .get(&actor)
            .map(|a| a.wrappers.clone())
            .unwrap_or_default();
        for wrapper in wrappers {
            collect(call, plan, wrapper, Some(actor), DeltaSource::Wrappers)?;
        }
    }
    let recurring = sprites::field(call, actor, "__songlua_recurring_update_command")?;
    let recurring = if recurring == Value::Nil {
        capture::has_recurring(call.store(), actor)
    } else {
        initial_state::value_text(call, recurring)?.is_some()
    };
    plan.counter += 1;
    Arc::make_mut(&mut plan.orders).insert(actor, plan.counter);
    plan.jobs.push(Job::Advance(actor, plan.counter, recurring));
    if recurring {
        plan.jobs.push(Job::Recurring(actor, plan.counter));
    }
    let transition = raw(call, actor, "__songlua_transition_state")?;
    if transition != Value::Nil {
        let read = call.new_host_function(
            |call| {
                let value = call.captures()[0];
                let mut stack = call.native_stack()?;
                stack.push(value)?;
                let integer = stack
                    .to_integer(-1)
                    .ok_or_else(|| stack.error(b"integer expected"))?;
                if u8::try_from(integer).is_err() {
                    return Err(stack.error(b"transition state out of range"));
                }
                stack.finish(0)
            },
            &[transition],
        )?;
        call.call(read, &[])?;
        plan.jobs.push(Job::Transition(actor));
    }
    Ok(())
}
fn collect(
    call: &mut HostCall<'_>,
    plan: &mut Plan,
    actor: TableId,
    parent: Option<TableId>,
    source: DeltaSource,
) -> Result<(), Error> {
    collect_self(call, plan, actor, parent, source)?;
    collect_children(call, plan, actor, 1, None)?;
    collect_after_children(call, plan, actor)
}
fn collect_children(
    call: &mut HostCall<'_>,
    plan: &mut Plan,
    actor: TableId,
    first: usize,
    end: Option<usize>,
) -> Result<(), Error> {
    for i in first.. {
        if end.is_some_and(|end| i >= end) {
            break;
        }
        let child = call.raw_table_get(actor, Value::Number(i as f64))?;
        if child == Value::Nil {
            break;
        }
        if let Value::Table(child) = child {
            call.with_roots(&[Value::Table(child)], |call| {
                native_children::adopt_declared(call, child, actor)?;
                collect(call, plan, child, Some(actor), DeltaSource::Children)
            })?;
        }
    }
    Ok(())
}
fn collect_after_children(
    call: &mut HostCall<'_>,
    plan: &mut Plan,
    actor: TableId,
) -> Result<(), Error> {
    if call.store().actors.contains_key(&actor)
        && let Some(stream) = song_meters::stream(call, actor)?
    {
        collect(call, plan, stream, Some(actor), DeltaSource::Children)?;
    }
    if call.store().actors.get(&actor).is_some_and(|a| {
        a.sprite_animation.is_some() || a.model_materials.iter().any(Option::is_some)
    }) {
        plan.jobs.push(Job::Texture(actor));
    }
    plan.jobs.push(Job::Callback(actor, plan.counter));
    let columns = raw(call, actor, "__songlua_note_columns")?;
    if columns != Value::Nil {
        sequence(call, columns, |call, child| {
            collect(call, plan, child, Some(actor), DeltaSource::Columns)
        })?;
    }
    Ok(())
}
fn build(call: &mut HostCall<'_>, root: TableId, live: bool) -> Result<Arc<Plan>, Error> {
    let cached = call.store().multitap_plan.clone();
    if let Some(plan) = cached.as_ref().filter(|p| p.live == live) {
        return Ok(plan.clone());
    }
    if cached.is_some() {
        lifecycle::invalidate_plans(call)?;
    }
    let roots = call.try_new_table()?;
    call.with_roots(&[Value::Table(roots)], |call| {
        let mut plan = Plan {
            roots,
            jobs: Vec::new(),
            orders: Arc::new(FxHashMap::default()),
            screen_actors: Arc::default(),
            counter: 0,
            slots: Vec::new(),
            actor_count: 0,
            scratch: Mutex::new(Vec::new()),
            live,
            controls: FrameControls::new(call)?,
        };
        let globals = table(call, helper(call, 5)?)?;
        let top = raw(call, globals, "__songlua_top_screen")?;
        let mut after = Vec::new();
        if top != Value::Nil {
            let screen = table(call, top)?;
            collect_self(call, &mut plan, screen, None, DeltaSource::Children)?;
            let children = native_children::named_children(call, screen)?;
            call.with_roots(&[children], |call| {
                let children = table(call, children)?;
                for name in ["Underlay", "Overlay", "Debug"] {
                    let actor = raw(call, children, name)?;
                    if actor != Value::Nil {
                        let actor = table(call, actor)?;
                        retain(call, &plan, actor)?;
                        collect(call, &mut plan, actor, None, DeltaSource::Children)?;
                    }
                }
                for name in ["In", "Out", "Cancel"] {
                    let actor = raw(call, children, name)?;
                    if actor != Value::Nil {
                        let actor = table(call, actor)?;
                        retain(call, &plan, actor)?;
                        after.push(actor);
                    }
                }
                Ok(())
            })?;
            sequence(call, top, |call, actor| {
                let role = raw(call, actor, "__songlua_screen_actor_role")?;
                if initial_state::value_text(call, role)?.is_some() {
                    collect(call, &mut plan, actor, None, DeltaSource::Children)?;
                }
                Ok(())
            })?;
        }
        let background_layers = if let Value::Table(top) = top {
            let store = call.store_ref();
            store
                .actors
                .get(&top)
                .and_then(|actor| store.scenes.get(&actor.scene))
                .and_then(|scene| scene.song_session.as_ref())
                .filter(|session| session.roots == root)
                .map(|session| session.background_layer_count)
        } else {
            None
        };
        let mut screen_actors: FxHashSet<_> = plan.jobs.iter().map(|job| job.actor()).collect();
        if let Some(count) = background_layers {
            // The aggregate is a private layer list. Enter it once so background
            // and foreground children keep their existing delta ancestry.
            collect_self(call, &mut plan, root, None, DeltaSource::Children)?;
            collect_children(call, &mut plan, root, 1, Some(count + 1))?;
        }
        let player_start = plan.jobs.len();
        for key in [
            "__songlua_top_screen_player_1",
            "__songlua_top_screen_player_2",
        ] {
            let player = raw(call, globals, key)?;
            if player != Value::Nil {
                let player = table(call, player)?;
                retain(call, &plan, player)?;
                collect(call, &mut plan, player, None, DeltaSource::Children)?;
                // ScreenGameplay only initializes and updates enabled Players
                // attached to its child list. Private compatibility handles for
                // disabled players must not receive Player::Update HUD writes.
                let attached = matches!(top, Value::Table(screen)
                    if call.store_ref().actors.get(&screen)
                        .is_some_and(|screen| screen.children.contains(&player)));
                if attached {
                    plan.jobs.push(Job::PlayerFeedback(player));
                }
            }
        }
        screen_actors.extend(plan.jobs[player_start..].iter().map(|job| job.actor()));
        if let Some(count) = background_layers {
            collect_children(call, &mut plan, root, count + 1, None)?;
            collect_after_children(call, &mut plan, root)?;
        } else {
            collect(call, &mut plan, root, None, DeltaSource::Children)?;
        }
        for actor in after {
            let start = plan.jobs.len();
            collect(call, &mut plan, actor, None, DeltaSource::Children)?;
            screen_actors.extend(plan.jobs[start..].iter().map(|job| job.actor()));
        }
        plan.screen_actors = Arc::new(screen_actors);
        if top != Value::Nil {
            plan.jobs
                .push(Job::Callback(table(call, top)?, plan.counter));
        }
        if !live {
            // Fuse consecutive leaf triples (Enter, Advance(_, _, false), Callback)
            // for the same actor into one job so leaf overlays pay a single lookup.
            let mut fused = Vec::with_capacity(plan.jobs.len());
            let mut i = 0;
            while i < plan.jobs.len() {
                if i + 2 < plan.jobs.len()
                    && let (
                        Job::Enter(a, parent, source),
                        Job::Advance(b, order, false),
                        Job::Callback(c, order2),
                    ) = (plan.jobs[i], plan.jobs[i + 1], plan.jobs[i + 2])
                    && a == b
                    && b == c
                    && order == order2
                {
                    fused.push(Job::Leaf(a, parent, source, order));
                    i += 3;
                } else {
                    fused.push(plan.jobs[i]);
                    i += 1;
                }
            }
            plan.jobs = fused;
        }
        let mut actors = HashMap::new();
        for &job in &plan.jobs {
            let next = actors.len();
            let slot = *actors.entry(job.actor()).or_insert(next);
            let parent = match job {
                Job::Enter(_, Some(parent), _) | Job::Leaf(_, Some(parent), _, _) => {
                    Some(actors[&parent])
                }
                _ => None,
            };
            plan.slots.push((slot, parent));
        }
        plan.actor_count = actors.len();
        let registry = table(call, call.captures()[0])?;
        call.raw_table_set(registry, Value::Table(roots), Value::Boolean(true))?;
        let plan = Arc::new(plan);
        call.store().multitap_plan = Some(plan.clone());
        Ok(plan)
    })
}
fn update_only(call: &mut HostCall<'_>) -> Result<(), Error> {
    let Value::Table(root) = call.captures()[2] else {
        return call.push(Value::Boolean(false));
    };
    let plan = build(call, root, false)?;
    let eligible = call.with_roots(&[Value::Table(plan.roots)], |call| {
        // Preserve the native two passes, including errors after extra callbacks.
        for job in &plan.jobs {
            if let Job::Advance(actor, _, _) | Job::Leaf(actor, ..) = *job {
                let sleep = raw(call, actor, "__songlua_hibernate_seconds")?;
                if sleep != Value::Nil && sprites::number(call, sleep)? as f32 > 0. {
                    return Ok(false);
                }
                let deferred = raw(call, actor, "__songlua_command_queue_deferred")?;
                if if deferred == Value::Nil {
                    capture::deferred(call.store(), actor)
                } else {
                    !matches!(deferred, Value::Boolean(false))
                } {
                    return Ok(false);
                }
            }
        }
        let mut active = Vec::new();
        for job in &plan.jobs {
            match *job {
                Job::Advance(..)
                | Job::Enter(..)
                | Job::Texture(_)
                | Job::Transition(_)
                | Job::PlayerFeedback(_) => (),
                Job::Recurring(..) => active.push(None),
                Job::Callback(actor, _) | Job::Leaf(actor, ..) => {
                    let current = sprites::field(call, actor, "__songlua_update_function")?;
                    if function(call, current)? {
                        active.push(Some(actor));
                    } else {
                        let previous = sprites::field(call, actor, "__songlua_update_previous")?;
                        if function(call, previous)? {
                            active.push(Some(actor));
                        }
                    }
                }
            }
        }
        match active.as_slice() {
            [] => Ok(true),
            [Some(actor)] => {
                let name = sprites::field(call, *actor, "Name")?;
                Ok(initial_state::value_text(call, name)?.as_deref() == Some("Update"))
            }
            _ => Ok(false),
        }
    })?;
    let eligible = eligible && live_feedback::analytic_multitap_fields(call)?;
    call.push(Value::Boolean(eligible))
}
