//! Actor observations and getter writes used before chronological frame replay.
use super::*;
use crate::{SongLuaOverlayState as State, SongLuaPerframePlayerState as Player};

pub(crate) struct Access {
    registry: TableId,
    helpers: TableId,
}
type Output<T> = Arc<Mutex<Option<T>>>;
type Reader<T> = fn(&mut HostCall<'_>, TableId) -> Result<T, Error>;

pub(super) struct StateRead {
    callback: Root,
    result: Option<State>,
}

pub(super) struct StateWrite {
    callback: Root,
    pending: Option<(Value, State, Option<State>)>,
    result: Option<State>,
}

pub(super) struct PlayerRead {
    callback: Root,
    result: Option<Player>,
}

pub(super) struct GettersWrite {
    callback: Root,
    writes: Vec<super::song_getters::GetterWrite>,
}

fn read_player_cb(call: &mut HostCall<'_>) -> Result<(), Error> {
    let actor = table(call, arg(call, 0))?;
    let number = |call: &mut HostCall<'_>, key: &'static str, index: usize| {
        let raw = number(call, actor, key)?;
        let native = call.store().actors.get(&actor).and_then(|a| {
            let mask = a.capture.as_ref().map_or(0, |c| c.transform_fields);
            let pose = a.destination();
            (mask & (1 << index) != 0).then_some(
                [
                    pose.x,
                    pose.y,
                    pose.z,
                    pose.rot_x_deg,
                    pose.rot_z_deg,
                    pose.rot_y_deg,
                    pose.zoom,
                    pose.zoom_x,
                    pose.zoom_y,
                    pose.zoom_z,
                    pose.skew_x,
                    pose.skew_y,
                ][index],
            )
        });
        Ok::<_, Error>(raw.or(native))
    };
    let zoom = number(call, "__songlua_state_zoom", 6)?;
    let player = Player {
        x: number(call, "__songlua_state_x", 0)?,
        y: number(call, "__songlua_state_y", 1)?,
        z: number(call, "__songlua_state_z", 2)?,
        rotation_x: number(call, "__songlua_state_rot_x_deg", 3)?,
        rotation_z: number(call, "__songlua_state_rot_z_deg", 4)?,
        rotation_y: number(call, "__songlua_state_rot_y_deg", 5)?,
        zoom_x: number(call, "__songlua_state_zoom_x", 7)?.or(zoom),
        zoom_y: number(call, "__songlua_state_zoom_y", 8)?.or(zoom),
        zoom_z: number(call, "__songlua_state_zoom_z", 9)?.or(zoom),
        skew_x: number(call, "__songlua_state_skew_x", 10)?,
        skew_y: number(call, "__songlua_state_skew_y", 11)?,
    };
    call.store().perframe_player_reader.as_mut().unwrap().result = Some(player);
    Ok(())
}

fn write_getters_batch_cb(call: &mut HostCall<'_>) -> Result<(), Error> {
    let mut writes = std::mem::take(
        &mut call
            .store()
            .perframe_getters_writer
            .as_mut()
            .unwrap()
            .writes,
    );
    let result = super::song_getters::write_batch_values(call, &mut writes);
    writes.clear();
    let slot = &mut call
        .store()
        .perframe_getters_writer
        .as_mut()
        .unwrap()
        .writes;
    if slot.capacity() < writes.capacity() {
        *slot = writes;
    }
    result
}

fn read_state(call: &mut HostCall<'_>) -> Result<(), Error> {
    let actor = table(call, arg(call, 0))?;
    let state = initial_state::read(call, actor)?;
    call.store().perframe_state_reader.as_mut().unwrap().result = Some(state);
    Ok(())
}

impl Actors {
    pub(crate) fn perframe_access(&self) -> Access {
        Access {
            registry: self.registry,
            helpers: self.helpers,
        }
    }
}
impl Access {
    fn read<T: Send + 'static>(
        &self,
        vm: &mut Vm,
        actor: Value,
        reader: Reader<T>,
    ) -> Result<T, Error> {
        let output = Arc::new(Mutex::new(None));
        let callback = vm.new_host_function_with_data(
            |call| {
                let (reader, output) = call
                    .function_data::<(Reader<T>, Output<T>)>()
                    .unwrap()
                    .clone();
                let actor = table(call, call.captures()[2])?;
                let value = reader(call, actor)?;
                *output.lock().unwrap() = Some(value);
                Ok(())
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
            (reader, output.clone()),
        )?;
        vm.call(callback, &[])?;
        Ok(output.lock().unwrap().take().unwrap())
    }
    pub fn state(&self, vm: &mut Vm, actor: Value) -> Result<State, Error> {
        let callback = match &vm.store_ref().perframe_state_reader {
            Some(reader) => reader.callback,
            None => {
                let function = vm.new_host_function(
                    read_state,
                    &[Value::Table(self.registry), Value::Table(self.helpers)],
                )?;
                let callback = vm.pin(function)?;
                vm.store().perframe_state_reader = Some(StateRead {
                    callback,
                    result: None,
                });
                callback
            }
        };
        // The actor is rooted by the call arguments. The cached callback only
        // retains the shared registry and helpers between observations.
        let function = vm.rooted(callback)?;
        let result = vm.call(function, &[actor]).map(|_| ());
        let state = vm
            .store()
            .perframe_state_reader
            .as_mut()
            .unwrap()
            .result
            .take();
        result?;
        Ok(state.expect("state callback completed"))
    }
    pub fn player(&self, vm: &mut Vm, actor: Value) -> Result<Player, Error> {
        let callback = match &vm.store_ref().perframe_player_reader {
            Some(reader) => reader.callback,
            None => {
                let function = vm.new_host_function(
                    read_player_cb,
                    &[Value::Table(self.registry), Value::Table(self.helpers)],
                )?;
                let callback = vm.pin(function)?;
                vm.store().perframe_player_reader = Some(PlayerRead {
                    callback,
                    result: None,
                });
                callback
            }
        };
        let function = vm.rooted(callback)?;
        let result = vm.call(function, &[actor]).map(|_| ());
        let player = vm
            .store()
            .perframe_player_reader
            .as_mut()
            .unwrap()
            .result
            .take();
        result?;
        Ok(player.expect("player callback completed"))
    }
    pub fn reset(&self, vm: &mut Vm, actor: Value) -> Result<(), Error> {
        self.read(vm, actor, function_capture::reset)
    }
    pub fn reset_frames(
        &self,
        vm: &mut Vm,
        actors: impl IntoIterator<Item = Value>,
    ) -> Result<(), Error> {
        // Baked replay only resets raw fields and replaces the blocks table.
        let baked = !vm
            .store_ref()
            .clock
            .live
            .load(std::sync::atomic::Ordering::Relaxed);
        let mut reset = vm
            .store()
            .baked_frame_reset
            .take()
            .unwrap_or_else(function_capture::BakedFrameReset::new);
        let result = (|| {
            for actor in actors {
                if baked && let Value::Table(actor) = actor {
                    reset.reset(vm, actor)?;
                } else {
                    self.read(vm, actor, function_capture::reset_frame)?;
                }
            }
            Ok(())
        })();
        vm.store().baked_frame_reset = Some(reset);
        result
    }
    pub fn is_player(
        &self,
        vm: &mut Vm,
        actor: Value,
        player_index_key: Value,
    ) -> Result<bool, Error> {
        if let Value::Table(id) = actor
            && vm.raw_table_get(id, player_index_key)? == Value::Nil
        {
            return Ok(false);
        }
        self.read(vm, actor, is_player)
    }
    pub fn update_getter(
        &self,
        vm: &mut Vm,
        actor: Value,
        target: crate::SongLuaOverlayUpdateTarget,
        value: &crate::SongLuaOverlayUpdateValue,
    ) -> Result<(), Error> {
        let callback = vm.new_host_function_with_data(
            super::song_getters::write,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
            (target, value.clone()),
        )?;
        vm.call(callback, &[])?;
        Ok(())
    }
    /// The caller keeps the actors rooted for the whole batch. The callback
    /// consumes its writes before running any authored assignment hook.
    pub fn update_rooted_getters(
        &self,
        vm: &mut Vm,
        writes: &mut Vec<super::song_getters::GetterWrite>,
    ) -> Result<(), Error> {
        if writes.is_empty() {
            return Ok(());
        }
        let callback = match &vm.store_ref().perframe_getters_writer {
            Some(writer) => writer.callback,
            None => {
                let function = vm.new_host_function(
                    write_getters_batch_cb,
                    &[Value::Table(self.registry), Value::Table(self.helpers)],
                )?;
                let callback = vm.pin(function)?;
                vm.store().perframe_getters_writer = Some(GettersWrite {
                    callback,
                    writes: Vec::new(),
                });
                callback
            }
        };
        let function = vm.rooted(callback)?;
        std::mem::swap(
            &mut vm.store().perframe_getters_writer.as_mut().unwrap().writes,
            writes,
        );
        let result = vm.call(function, &[]).map(|_| ());
        let slot = &mut vm.store().perframe_getters_writer.as_mut().unwrap().writes;
        slot.clear();
        std::mem::swap(slot, writes);
        result
    }
    pub fn write(&self, vm: &mut Vm, actor: Value, state: State) -> Result<(), Error> {
        let callback = vm.new_host_function_with_data(
            write,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
            state,
        )?;
        vm.call(callback, &[]).map(|_| ())
    }
    pub fn write_frame(&self, vm: &mut Vm, actor: Value, state: State) -> Result<(), Error> {
        self.write_frame_inner(vm, actor, state, None).map(|_| ())
    }
    pub fn write_frame_and_read(
        &self,
        vm: &mut Vm,
        actor: Value,
        state: State,
        current: State,
    ) -> Result<State, Error> {
        Ok(self
            .write_frame_inner(vm, actor, state, Some(current))?
            .expect("write_frame_and_read completed"))
    }
    fn write_frame_inner(
        &self,
        vm: &mut Vm,
        actor: Value,
        state: State,
        current: Option<State>,
    ) -> Result<Option<State>, Error> {
        let callback = match &vm.store_ref().perframe_state_writer {
            Some(writer) => writer.callback,
            None => {
                let function = vm.new_host_function(
                    write_frame,
                    &[Value::Table(self.registry), Value::Table(self.helpers)],
                )?;
                let callback = vm.pin(function)?;
                vm.store().perframe_state_writer = Some(StateWrite {
                    callback,
                    pending: None,
                    result: None,
                });
                callback
            }
        };
        let function = vm.rooted(callback)?;
        let writer = vm.store().perframe_state_writer.as_mut().unwrap();
        writer.pending = Some((actor, state, current));
        writer.result = None;
        let result = vm.call(function, &[actor]).map(|_| ());
        // A VM failure can occur before the callback consumes the state.
        let writer = vm.store().perframe_state_writer.as_mut().unwrap();
        writer.pending = None;
        let out = writer.result.take();
        result?;
        Ok(out)
    }
    pub fn motion(&self, vm: &mut Vm, actor: Value, epoch: f32, seconds: f32) {
        if let Value::Table(id) = actor
            && let Some(actor) = vm.store().actors.get_mut(&id)
        {
            effects::sync_preparation_motion(actor, epoch, seconds);
        }
    }
}
pub(super) fn is_player(call: &mut HostCall<'_>, actor: TableId) -> Result<bool, Error> {
    let key = call.intern_static(b"__songlua_player_index")?;
    let value = call.raw_table_get(actor, key)?;
    if value == Value::Nil {
        return Ok(false);
    }
    song_columns::numeric(call, value, song_columns::Numeric::Integer)?;
    let key = call.intern_static(b"__songlua_player_child_name")?;
    let value = call.raw_table_get(actor, key)?;
    Ok(initial_state::value_text(call, value)?.is_none())
}
fn number(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: &'static str,
) -> Result<Option<f32>, Error> {
    let value = sprites::field(call, actor, key)?;
    if value == Value::Nil {
        return Ok(None);
    }
    sprites::number(call, value).map(|n| Some(n as f32))
}
fn write(call: &mut HostCall<'_>) -> Result<(), Error> {
    let state = *call.function_data::<State>().unwrap();
    let actor = table(call, call.captures()[2])?;
    write_state(call, actor, state, false, None)?;
    Ok(())
}

fn write_frame(call: &mut HostCall<'_>) -> Result<(), Error> {
    let value = arg(call, 0);
    let actor = table(call, value)?;
    let (state, current) = call
        .store()
        .perframe_state_writer
        .as_mut()
        .and_then(|writer| {
            if writer
                .pending
                .as_ref()
                .is_some_and(|(actor, _, _)| *actor == value)
            {
                writer.pending.take().map(|(_, state, current)| (state, current))
            } else {
                None
            }
        })
        .ok_or_else(|| call.error(b"actor frame writer has no pending state"))?;
    // The actor remains rooted in the arguments while setters can reenter Lua.
    let updated = write_state(call, actor, state, true, current)?;
    if let Some(updated) = updated {
        call.store()
            .perframe_state_writer
            .as_mut()
            .unwrap()
            .result = Some(updated);
    }
    Ok(())
}

#[inline]
fn same_value_bits(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

pub(super) fn existing_vector_matches<const N: usize>(
    call: &HostCall<'_>,
    prior: Value,
    expected: &[f32; N],
) -> Result<bool, Error> {
    let Value::Table(tid) = prior else {
        return Ok(false);
    };
    if call.raw_table_len(tid)? != N {
        return Ok(false);
    }
    let raw = call.raw_table_read_array::<N>(tid)?;
    Ok(raw.iter().zip(expected).all(|(val, &exp)| {
        matches!(*val, Value::Number(n) if n.to_bits() == f64::from(exp).to_bits())
    }))
}

#[inline]
fn f32_bits_eq(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

#[inline]
fn slice_bits_eq<const N: usize>(a: [f32; N], b: [f32; N]) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.to_bits() == y.to_bits())
}

#[inline]
fn opt_slice_bits_eq<const N: usize>(a: Option<[f32; N]>, b: Option<[f32; N]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => slice_bits_eq(a, b),
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct NativeReadSlice {
    visible: bool,
    rotation: [f32; 3],
    dest: crate::tween_pose::TweenPose,
    render: State,
}

impl NativeReadSlice {
    #[inline]
    fn capture(actor: &Actor) -> Self {
        Self {
            visible: actor.state.visible,
            rotation: actor.state.rotation,
            dest: *actor.destination(),
            render: actor.state.render,
        }
    }

    #[inline]
    fn bits_eq(&self, other: &Self) -> bool {
        self.visible == other.visible
            && slice_bits_eq(self.rotation, other.rotation)
            && self.dest_bits_eq(&other.dest)
            && self.render_written_bits_eq(&other.render)
    }

    #[inline]
    fn dest_bits_eq(&self, o: &crate::tween_pose::TweenPose) -> bool {
        let a = &self.dest;
        f32_bits_eq(a.aux, o.aux)
            && f32_bits_eq(a.x, o.x)
            && f32_bits_eq(a.y, o.y)
            && f32_bits_eq(a.z, o.z)
            && f32_bits_eq(a.zoom, o.zoom)
            && f32_bits_eq(a.zoom_x, o.zoom_x)
            && f32_bits_eq(a.zoom_y, o.zoom_y)
            && f32_bits_eq(a.zoom_z, o.zoom_z)
            && f32_bits_eq(a.rot_x_deg, o.rot_x_deg)
            && f32_bits_eq(a.rot_y_deg, o.rot_y_deg)
            && f32_bits_eq(a.rot_z_deg, o.rot_z_deg)
            && slice_bits_eq(a.quaternion, o.quaternion)
            && slice_bits_eq(a.diffuse, o.diffuse)
            && slice_bits_eq(a.glow, o.glow)
    }

    #[inline]
    fn render_written_bits_eq(&self, o: &State) -> bool {
        let a = &self.render;
        f32_bits_eq(a.aux, o.aux)
            && a.sprite_texture == o.sprite_texture
            && a.aft_preserve == o.aft_preserve
            && a.aft_created == o.aft_created
            && f32_bits_eq(a.x, o.x)
            && f32_bits_eq(a.y, o.y)
            && f32_bits_eq(a.z, o.z)
            && f32_bits_eq(a.zoom, o.zoom)
            && f32_bits_eq(a.zoom_x, o.zoom_x)
            && f32_bits_eq(a.zoom_y, o.zoom_y)
            && f32_bits_eq(a.zoom_z, o.zoom_z)
            && f32_bits_eq(a.basezoom, o.basezoom)
            && f32_bits_eq(a.basezoom_x, o.basezoom_x)
            && f32_bits_eq(a.basezoom_y, o.basezoom_y)
            && f32_bits_eq(a.basezoom_z, o.basezoom_z)
            && f32_bits_eq(a.base_alpha, o.base_alpha)
            && slice_bits_eq(a.quaternion, o.quaternion)
            && f32_bits_eq(a.rot_x_deg, o.rot_x_deg)
            && f32_bits_eq(a.rot_y_deg, o.rot_y_deg)
            && f32_bits_eq(a.rot_z_deg, o.rot_z_deg)
            && slice_bits_eq(a.base_rotation, o.base_rotation)
            && f32_bits_eq(a.halign, o.halign)
            && f32_bits_eq(a.valign, o.valign)
            && a.effect_mode == o.effect_mode
            && a.effect_clock == o.effect_clock
            && a.effect_timer == o.effect_timer
            && a.effect_no_offset == o.effect_no_offset
            && f32_bits_eq(a.effect_period, o.effect_period)
            && slice_bits_eq(a.diffuse, o.diffuse)
            && slice_bits_eq(a.glow, o.glow)
            && slice_bits_eq(a.effect_magnitude, o.effect_magnitude)
            && opt_slice_bits_eq(a.size, o.size)
            && opt_slice_bits_eq(a.stretch_rect, o.stretch_rect)
    }
}

fn apply_native_state(actor: &mut Actor, s: &State, frame: bool) {
    actor.state.visible = s.visible;
    let current = actor.current;
    let getters = actor.preparation_getters.get_or_insert([
        current.x,
        current.y,
        current.z,
        current.aux,
    ]);
    getters[0] = s.x;
    getters[1] = s.y;
    getters[2] = s.z;
    getters[3] = s.aux;

    use crate::{SongLuaOverlayUpdateTarget as T, SongLuaOverlayUpdateValue as V};
    let update_dest = !(frame && actor.capture.is_none() && actor.replay.is_some());
    macro_rules! sync_target {
        ($target:expr, $val:expr) => {{
            let value = $val;
            host_compat::update_base(actor, $target, &value);
            crate::perframe::set_overlay_state_update_value(&mut actor.state.render, $target, &value);
            if update_dest {
                actor.destination_mut().set($target, &value);
            }
        }};
    }
    sync_target!(T::Aux, V::F32(s.aux));
    sync_target!(T::SpriteTexture, V::Bool(s.sprite_texture));
    sync_target!(T::AftPreserve, V::Bool(s.aft_preserve));
    sync_target!(T::AftCreated, V::Bool(s.aft_created));
    sync_target!(T::X, V::F32(s.x));
    sync_target!(T::Y, V::F32(s.y));
    sync_target!(T::Z, V::F32(s.z));
    sync_target!(T::Zoom, V::F32(s.zoom));
    sync_target!(T::ZoomX, V::F32(s.zoom_x));
    sync_target!(T::ZoomY, V::F32(s.zoom_y));
    sync_target!(T::ZoomZ, V::F32(s.zoom_z));
    sync_target!(T::BaseZoom, V::F32(s.basezoom));
    sync_target!(T::BaseZoomX, V::F32(s.basezoom_x));
    sync_target!(T::BaseZoomY, V::F32(s.basezoom_y));
    sync_target!(T::BaseZoomZ, V::F32(s.basezoom_z));
    sync_target!(T::BaseAlpha, V::F32(s.base_alpha));
    sync_target!(T::Quaternion, V::Quaternion(s.quaternion));
    sync_target!(T::RotationX, V::F32(s.rot_x_deg));
    sync_target!(T::RotationY, V::F32(s.rot_y_deg));
    sync_target!(T::RotationZ, V::F32(s.rot_z_deg));
    sync_target!(T::BaseRotation, V::Vec3(s.base_rotation));
    sync_target!(T::HAlign, V::F32(s.halign));
    sync_target!(T::VAlign, V::F32(s.valign));
    sync_target!(T::EffectMode, V::EffectMode(s.effect_mode));
    sync_target!(T::EffectClock, V::EffectClock(s.effect_clock));
    sync_target!(T::EffectTimer, V::Bool(s.effect_timer));
    sync_target!(T::EffectNoOffset, V::Bool(s.effect_no_offset));
    sync_target!(T::EffectPeriod, V::F32(s.effect_period));
    sync_target!(T::Diffuse, V::Vec4(s.diffuse));
    sync_target!(T::Glow, V::Vec4(s.glow));
    sync_target!(T::EffectMagnitude, V::Vec3(s.effect_magnitude));
    if let Some(size) = s.size {
        sync_target!(T::Size, V::Vec2(size));
    }
    if let Some(rect) = s.stretch_rect {
        sync_target!(T::StretchRect, V::Vec4(rect));
    }
    actor.state.rotation = [s.rot_x_deg, s.rot_y_deg, s.rot_z_deg];
}

#[allow(clippy::too_many_arguments)]
fn write_raw_field(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: &'static str,
    field: Option<fields::Field>,
    value: Value,
    known_cache: Option<&fields::Known>,
    known_patches: &mut deadlib_collection::SmallVec<[(fields::Field, Value); 8]>,
    metamethod_possible: &mut bool,
) -> Result<bool, Error> {
    if !*metamethod_possible
        && let (Some(known), Some(f)) = (known_cache, field)
        && let Some(prior) = known.find(f)
        && prior != Value::Nil
    {
        if same_value_bits(prior, value) {
            return Ok(false);
        }
        let k = call.intern_static(key.as_bytes())?;
        call.raw_table_set(actor, k, value)?;
        known_patches.push((f, value));
        return Ok(true);
    }
    let k = call.intern_static(key.as_bytes())?;
    let prior = call.raw_table_get(actor, k)?;
    if prior == Value::Nil {
        *metamethod_possible = true;
        call.table_set(Value::Table(actor), k, value)?;
        return Ok(true);
    }
    if same_value_bits(prior, value) {
        return Ok(false);
    }
    call.raw_table_set(actor, k, value)?;
    if let Some(field) = field {
        known_patches.push((field, value));
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn write_vec_field<const N: usize>(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: &'static str,
    field: fields::Field,
    expected: &[f32; N],
    known_cache: Option<&fields::Known>,
    known_patches: &mut deadlib_collection::SmallVec<[(fields::Field, Value); 8]>,
    metamethod_possible: &mut bool,
) -> Result<(), Error> {
    if !*metamethod_possible
        && let Some(known) = known_cache
        && let Some(prior) = known.find(field)
        && prior != Value::Nil
    {
        if existing_vector_matches(call, prior, expected)? {
            return Ok(());
        }
        let k = call.intern_static(key.as_bytes())?;
        let value = sprites::vector_value(call, expected)?;
        call.raw_table_set(actor, k, value)?;
        known_patches.push((field, value));
        return Ok(());
    }
    let k = call.intern_static(key.as_bytes())?;
    let prior = call.raw_table_get(actor, k)?;
    if !existing_vector_matches(call, prior, expected)? {
        let value = sprites::vector_value(call, expected)?;
        if prior == Value::Nil {
            *metamethod_possible = true;
            call.table_set(Value::Table(actor), k, value)?;
        } else {
            call.raw_table_set(actor, k, value)?;
            known_patches.push((field, value));
        }
    }
    Ok(())
}

fn write_state(
    call: &mut HostCall<'_>,
    actor: TableId,
    s: State,
    frame: bool,
    current_for_read: Option<State>,
) -> Result<Option<State>, Error> {
    use fields::Field;
    const NON_GETTER_REQUIRED: [u64; 2] = Field::mask_of(&[
        Field::VISIBLE,
        Field::STATE_SPRITE_TEXTURE,
        Field::STATE_AFT_PRESERVE,
        Field::STATE_AFT_CREATED,
        Field::STATE_BASEZOOM,
        Field::STATE_BASEZOOM_X,
        Field::STATE_BASEZOOM_Y,
        Field::STATE_BASEZOOM_Z,
        Field::STATE_BASE_ALPHA,
        Field::STATE_BASE_ROTATION,
        Field::STATE_HALIGN,
        Field::STATE_VALIGN,
        Field::STATE_EFFECT_MODE,
        Field::STATE_EFFECT_CLOCK,
        Field::STATE_EFFECT_TIMER,
        Field::STATE_EFFECT_NO_OFFSET,
        Field::STATE_EFFECT_PERIOD,
        Field::STATE_EFFECT_MAGNITUDE,
    ]);
    let ver_before = call.raw_fields_version(actor)?;
    let added_before = call.raw_string_keys_added(actor)?;
    let (mut known_cache, synced_before, native_before, will_sync_overwrite) = {
        let guard = call.store();
        if let Some(entry) = guard.actors.get_mut(&actor) {
            let known_cache = entry
                .known
                .matches(actor, ver_before)
                .then(|| std::mem::take(&mut entry.known));
            let synced_before = entry
                .synced_getters
                .as_deref()
                .copied()
                .filter(|sg| sg.fields_version == ver_before);
            let native_before = current_for_read.map(|_| NativeReadSlice::capture(entry));
            let will_sync_overwrite =
                frame && entry.capture.is_none() && entry.replay.is_some();
            (known_cache, synced_before, native_before, will_sync_overwrite)
        } else {
            (None, None, None, false)
        }
    };
    // When sync_frame_getters will immediately overwrite all 19 getter fields
    // back to the native replay destination/current pose AND every field
    // touched by write_state already exists (so no __newindex metamethod can
    // observe intermediate values), skip writing those 19 fields altogether.
    let skip_overwritten_getters = will_sync_overwrite
        && synced_before.is_some()
        && known_cache.as_ref().is_some_and(|known| {
            known.has_all_present(NON_GETTER_REQUIRED)
                && (s.size.is_none() || known.has_present(Field::STATE_SIZE))
                && (s.stretch_rect.is_none() || known.has_present(Field::STATE_STRETCH_RECT))
        });
    let mut known_patches: deadlib_collection::SmallVec<[(Field, Value); 8]> =
        deadlib_collection::SmallVec::new();
    let mut metamethod_possible = false;
    let mut motion_changed = false;

    macro_rules! set_f {
        ($key:literal, $field:expr, $value:expr) => {
            write_raw_field(
                call,
                actor,
                $key,
                $field,
                $value,
                known_cache.as_ref(),
                &mut known_patches,
                &mut metamethod_possible,
            )?
        };
    }
    macro_rules! scalar_f {
        ($key:literal, $field:expr, $value:expr) => {
            set_f!($key, $field, Value::Number(f64::from($value)))
        };
    }
    macro_rules! synced_scalar_f {
        ($key:literal, $value:expr, $synced_val:expr) => {
            if !(!metamethod_possible
                && synced_before.is_some_and(|sg| $synced_val(sg).to_bits() == $value.to_bits()))
            {
                scalar_f!($key, None, $value);
            }
        };
    }

    set_f!("__songlua_visible", Some(Field::VISIBLE), Value::Boolean(s.visible));
    if !skip_overwritten_getters {
        scalar_f!("__songlua_state_aux", Some(Field::STATE_AUX), s.aux);
        synced_scalar_f!("__songlua_aux", s.aux, |sg: song_replay::SyncedGetters| sg.current_aux());
    }
    set_f!(
        "__songlua_state_sprite_texture",
        Some(Field::STATE_SPRITE_TEXTURE),
        Value::Boolean(s.sprite_texture)
    );
    set_f!(
        "__songlua_state_aft_preserve",
        Some(Field::STATE_AFT_PRESERVE),
        Value::Boolean(s.aft_preserve)
    );
    set_f!(
        "__songlua_state_aft_created",
        Some(Field::STATE_AFT_CREATED),
        Value::Boolean(s.aft_created)
    );
    if !skip_overwritten_getters {
        scalar_f!("__songlua_state_x", Some(Field::STATE_X), s.x);
        scalar_f!("__songlua_state_y", Some(Field::STATE_Y), s.y);
        scalar_f!("__songlua_state_z", Some(Field::STATE_Z), s.z);
        synced_scalar_f!("__songlua_current_x", s.x, |sg: song_replay::SyncedGetters| sg.current_xyz()[0]);
        synced_scalar_f!("__songlua_current_y", s.y, |sg: song_replay::SyncedGetters| sg.current_xyz()[1]);
        synced_scalar_f!("__songlua_current_z", s.z, |sg: song_replay::SyncedGetters| sg.current_xyz()[2]);
        scalar_f!("__songlua_state_zoom", Some(Field::STATE_ZOOM), s.zoom);
        scalar_f!("__songlua_state_zoom_x", Some(Field::STATE_ZOOM_X), s.zoom_x);
        scalar_f!("__songlua_state_zoom_y", Some(Field::STATE_ZOOM_Y), s.zoom_y);
        scalar_f!("__songlua_state_zoom_z", Some(Field::STATE_ZOOM_Z), s.zoom_z);
    }
    scalar_f!("__songlua_state_basezoom", Some(Field::STATE_BASEZOOM), s.basezoom);
    scalar_f!("__songlua_state_basezoom_x", Some(Field::STATE_BASEZOOM_X), s.basezoom_x);
    scalar_f!("__songlua_state_basezoom_y", Some(Field::STATE_BASEZOOM_Y), s.basezoom_y);
    scalar_f!("__songlua_state_basezoom_z", Some(Field::STATE_BASEZOOM_Z), s.basezoom_z);
    scalar_f!("__songlua_state_base_alpha", Some(Field::STATE_BASE_ALPHA), s.base_alpha);
    if !skip_overwritten_getters {
        write_vec_field(
            call,
            actor,
            "__songlua_state_quaternion",
            Field::STATE_QUATERNION,
            &s.quaternion,
            known_cache.as_ref(),
            &mut known_patches,
            &mut metamethod_possible,
        )?;
        scalar_f!("__songlua_state_rot_x_deg", Some(Field::STATE_ROT_X_DEG), s.rot_x_deg);
        scalar_f!("__songlua_state_rot_y_deg", Some(Field::STATE_ROT_Y_DEG), s.rot_y_deg);
        scalar_f!("__songlua_state_rot_z_deg", Some(Field::STATE_ROT_Z_DEG), s.rot_z_deg);
    }
    write_vec_field(
        call,
        actor,
        "__songlua_state_base_rotation",
        Field::STATE_BASE_ROTATION,
        &s.base_rotation,
        known_cache.as_ref(),
        &mut known_patches,
        &mut metamethod_possible,
    )?;
    scalar_f!("__songlua_state_halign", Some(Field::STATE_HALIGN), s.halign);
    scalar_f!("__songlua_state_valign", Some(Field::STATE_VALIGN), s.valign);
    let mode_val = call.intern_static(crate::effect_mode_label(s.effect_mode).as_bytes())?;
    motion_changed |= set_f!("__songlua_state_effect_mode", Some(Field::STATE_EFFECT_MODE), mode_val);
    let clock_val = call.intern_static(crate::effect_clock_label(s.effect_clock).as_bytes())?;
    set_f!("__songlua_state_effect_clock", Some(Field::STATE_EFFECT_CLOCK), clock_val);
    set_f!(
        "__songlua_state_effect_timer",
        Some(Field::STATE_EFFECT_TIMER),
        Value::Boolean(s.effect_timer)
    );
    set_f!(
        "__songlua_state_effect_no_offset",
        Some(Field::STATE_EFFECT_NO_OFFSET),
        Value::Boolean(s.effect_no_offset)
    );
    scalar_f!("__songlua_state_effect_period", Some(Field::STATE_EFFECT_PERIOD), s.effect_period);
    if !skip_overwritten_getters {
        let prior_state = if !metamethod_possible
            && let Some(known) = known_cache.as_ref()
            && let Some(prior) = known.find(Field::STATE_DIFFUSE)
            && prior != Value::Nil
        {
            prior
        } else {
            let k_state = call.intern_static(b"__songlua_state_diffuse")?;
            call.raw_table_get(actor, k_state)?
        };
        let k_plain = call.intern_static(b"__songlua_diffuse")?;
        let prior_plain = call.raw_table_get(actor, k_plain)?;
        let state_ok = existing_vector_matches(call, prior_state, &s.diffuse)?;
        let plain_ok = existing_vector_matches(call, prior_plain, &s.diffuse)?;
        if !state_ok || !plain_ok {
            let value = if state_ok {
                prior_state
            } else if plain_ok {
                prior_plain
            } else {
                sprites::vector_value(call, &s.diffuse)?
            };
            call.with_roots(&[value], |call| {
                if !state_ok {
                    let k_state = call.intern_static(b"__songlua_state_diffuse")?;
                    if prior_state == Value::Nil {
                        metamethod_possible = true;
                        call.table_set(Value::Table(actor), k_state, value)?;
                    } else {
                        call.raw_table_set(actor, k_state, value)?;
                        known_patches.push((Field::STATE_DIFFUSE, value));
                    }
                }
                if !plain_ok {
                    if prior_plain == Value::Nil {
                        metamethod_possible = true;
                        call.table_set(Value::Table(actor), k_plain, value)?;
                    } else {
                        call.raw_table_set(actor, k_plain, value)?;
                    }
                }
                Ok(())
            })?;
        }
        write_vec_field(
            call,
            actor,
            "__songlua_state_glow",
            Field::STATE_GLOW,
            &s.glow,
            known_cache.as_ref(),
            &mut known_patches,
            &mut metamethod_possible,
        )?;
    }
    write_vec_field(
        call,
        actor,
        "__songlua_state_effect_magnitude",
        Field::STATE_EFFECT_MAGNITUDE,
        &s.effect_magnitude,
        known_cache.as_ref(),
        &mut known_patches,
        &mut metamethod_possible,
    )?;
    if let Some(size) = s.size {
        write_vec_field(
            call,
            actor,
            "__songlua_state_size",
            Field::STATE_SIZE,
            &size,
            known_cache.as_ref(),
            &mut known_patches,
            &mut metamethod_possible,
        )?;
    }
    if let Some(rect) = s.stretch_rect {
        write_vec_field(
            call,
            actor,
            "__songlua_state_stretch_rect",
            Field::STATE_STRETCH_RECT,
            &rect,
            known_cache.as_ref(),
            &mut known_patches,
            &mut metamethod_possible,
        )?;
    }
    let ver_after = call.raw_fields_version(actor)?;
    let same_keys_added =
        added_before < u32::MAX && call.raw_string_keys_added(actor)? == added_before;
    let known = if let Some(entry) = call.store().actors.get_mut(&actor) {
        if !metamethod_possible
            && let Some(mut restored_known) = known_cache.take()
        {
            for (field, value) in known_patches {
                restored_known.patch(actor, field, value);
            }
            restored_known.advance_version(actor, ver_before, ver_after);
            entry.known = restored_known;
        }
        apply_native_state(entry, &s, frame);
        if !metamethod_possible {
            if same_keys_added
                && let Some(reset) = &mut entry.baked_capture_reset
                && reset.fields == ver_before
            {
                reset.fields = ver_after;
            }
            if entry.capture_timing_zero_at == Some(ver_before) {
                entry.capture_timing_zero_at = Some(ver_after);
            }
            if !motion_changed
                && let Some(motion) = &mut entry.motion_default_at
                && motion.fields_ver == ver_before
            {
                motion.fields_ver = ver_after;
            }
            if let Some(synced) = &mut entry.synced_getters {
                if skip_overwritten_getters {
                    synced.advance_version(ver_before, ver_after);
                } else {
                    synced.patch_perframe_write(ver_before, ver_after, &s);
                }
            }
        }
        true
    } else {
        false
    };
    if frame && known {
        song_replay::sync_frame_getters(call, actor)?;
    } else if known {
        song_replay::sync_getters(call, actor)?;
    }
    let Some(current) = current_for_read else {
        return Ok(None);
    };
    if !metamethod_possible
        && call.raw_fields_version(actor)? == ver_before
        && let Some(before) = native_before
        && call
            .store_ref()
            .actors
            .get(&actor)
            .is_some_and(|entry| before.bits_eq(&NativeReadSlice::capture(entry)))
    {
        if cfg!(debug_assertions) {
            let verified = initial_state::read(call, actor)?;
            debug_assert_eq!(
                format!("{verified:?}"),
                format!("{current:?}"),
                "write_frame_and_read skipped state mismatch"
            );
        }
        return Ok(Some(current));
    }
    initial_state::read(call, actor).map(Some)
}

#[cfg(feature = "test-support")]
impl Access {
    pub fn fixture_children(&self, vm: &mut Vm, actor: Value) -> Result<Vec<Value>, Error> {
        self.read(vm, actor, |call, actor| {
            native_children::children(call, actor)
                .map(|children| children.into_iter().map(Value::Table).collect())
        })
    }
    pub fn fixture_sprite_states(
        &self,
        vm: &mut Vm,
        actor: Value,
    ) -> Result<Vec<crate::SongLuaSpriteState>, Error> {
        self.read(vm, actor, |call, actor| sprites::states(call, actor))
    }
    pub fn fixture_init_state(&self, vm: &mut Vm, actor: Value) -> Result<(), Error> {
        self.read(vm, actor, live_layers::reset_actor)
    }
}

#[cfg(feature = "test-support")]
impl Access {
    pub fn fixture_named_children(&self, vm: &mut Vm, actor: Value) -> Result<Root, Error> {
        let function = vm.new_host_function(
            |call| {
                let actor = table(call, call.captures()[2])?;
                let children = native_children::named_children(call, actor)?;
                call.push(children)
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
        )?;
        let children = vm
            .call(function, &[])?
            .first()
            .copied()
            .unwrap_or(Value::Nil);
        vm.pin(children)
    }

    /// One snapshot entry through the production lookup, and whether that
    /// lookup answered without building the snapshot.
    pub fn fixture_named_child(
        &self,
        vm: &mut Vm,
        actor: Value,
        name: &[u8],
    ) -> Result<(Root, bool), Error> {
        let name = vm.try_intern(name)?;
        let function = vm.new_host_function(
            |call| {
                let actor = table(call, call.captures()[2])?;
                let name = bytes(call, call.captures()[3])?;
                let direct = native_children::find_named(call, actor, &name)?.is_some();
                let child = native_children::named_child(call, actor, &name)?;
                call.push(child)?;
                call.push(Value::Boolean(direct))
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
                name,
            ],
        )?;
        let results = vm.call(function, &[])?;
        let (child, direct) = (results[0], results[1] == Value::Boolean(true));
        Ok((vm.pin(child)?, direct))
    }

    /// A table's manual-draw snapshot fields, copied by the Lua helper
    /// (`helper`) or by the production path, and whether the production path
    /// answered without the helper.
    pub fn fixture_state_copy(
        &self,
        vm: &mut Vm,
        actor: Value,
        mutable: bool,
        helper: bool,
    ) -> Result<(Root, bool), Error> {
        let function = vm.new_host_function_with_data(
            |call| {
                let (mutable, helper) = *call.function_data::<(bool, bool)>().unwrap();
                let actor = table(call, call.captures()[2])?;
                let (copy, native) = if helper {
                    let copy = state_snapshot::copy_with_helper(call, actor, mutable)?;
                    (copy, false)
                } else {
                    let native = state_snapshot::copy_native(call, actor, mutable)?.is_some();
                    (state_snapshot::copy(call, actor, mutable)?, native)
                };
                call.push(Value::Table(copy))?;
                call.push(Value::Boolean(native))
            },
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                actor,
            ],
            (mutable, helper),
        )?;
        let results = vm.call(function, &[])?;
        let (copy, native) = (results[0], results[1] == Value::Boolean(true));
        Ok((vm.pin(copy)?, native))
    }
}
