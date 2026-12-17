//! Fallback pose publications and the compiler's sampled getter handoff.
use super::*;
use crate::{SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Update};

const fn targets_mask(targets: &[Target]) -> u128 {
    let mut mask = 0u128;
    let mut i = 0;
    while i < targets.len() {
        mask |= 1u128 << (targets[i] as usize);
        i += 1;
    }
    mask
}

const SUPPORTED_MASK: u128 = targets_mask(&crate::tween_pose::TARGETS)
    | targets_mask(song_immediate::TARGETS)
    | targets_mask(song_properties::TARGETS)
    | targets_mask(song_media::TARGETS);

#[inline]
pub(super) fn supported(target: Target) -> bool {
    (SUPPORTED_MASK & (1u128 << (target as usize))) != 0
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FallbackStatus {
    None,
    Idle,
    Active,
}

pub(super) fn fallback_status(store: &Store, id: TableId) -> FallbackStatus {
    let Some((owner, index)) = fallback_context(store, id) else {
        return FallbackStatus::None;
    };
    if store.scenes[&owner]
        .song_session
        .as_ref()
        .and_then(|s| s.messages.as_ref())
        .and_then(|m| m.immediate.frame(index))
        .is_some()
    {
        FallbackStatus::Active
    } else {
        FallbackStatus::Idle
    }
}

pub(super) fn mode(store: &Store, id: TableId) -> bool {
    fallback_context(store, id).is_some()
}
fn fallback_context(store: &Store, id: TableId) -> Option<(u64, usize)> {
    if store.ease_probe_active || !store.replay_clock.as_ref()?.fallback(id) {
        return None;
    }
    song_immediate::context(store, id)
}
pub(super) fn prior_position(store: &Store, id: TableId) -> Option<[f32; 3]> {
    if !store.replay_clock.as_ref()?.later(id) {
        return None;
    }
    let (owner, index) = song_immediate::context(store, id)?;
    store
        .scenes
        .get(&owner)?
        .song_session
        .as_ref()?
        .messages
        .as_ref()?
        .immediate
        .prior_positions
        .get(index)
        .copied()
}
#[inline]
pub(super) fn record_single(call: &mut HostCall<'_>, id: TableId, target: Target, value: Update) {
    let number = match value {
        Update::F32(number) => Some(number),
        _ => None,
    };
    let scheduled = song_properties::record_inner(call, id, target, value);
    if let (Some((false, owner, index)), Some(value)) = (scheduled, number) {
        let axis = match target {
            Target::X => Some(0),
            Target::Y => Some(1),
            Target::Z => Some(2),
            Target::Aux => Some(3),
            _ => None,
        };
        if let Some(axis) = axis {
            let guard = call.store();
            let actor = guard.actors.get_mut(&id).unwrap();
            actor.current.set(target, &Update::F32(value));
            let current = actor.current;
            actor.preparation_getters.get_or_insert([
                current.x,
                current.y,
                current.z,
                current.aux,
            ])[axis] = value;
            if axis < 3
                && let Some(position) = guard
                    .scenes
                    .get_mut(&owner)
                    .and_then(|scene| scene.song_session.as_mut())
                    .and_then(|session| session.messages.as_mut())
                    .and_then(|capture| capture.immediate.prior_positions.get_mut(index))
            {
                position[axis] = value;
            }
        }
    }
}

pub(super) fn record(
    call: &mut HostCall<'_>,
    id: TableId,
    delta: &crate::SongLuaOverlayStateDelta,
) {
    crate::tween_pose::visit_updates(delta, |target, value| {
        record_single(call, id, target, value);
    });
}

/// Advance the fallback pose, returning whether it owns this actor's queue.
pub(super) fn advance_position(call: &mut HostCall<'_>, id: TableId) -> Result<bool, Error> {
    let position = {
        let guard = call.store();
        let Some((owner, index)) = fallback_context(guard, id) else {
            return Ok(false);
        };
        let actor = &guard.actors[&id];
        let current = actor.current;
        let mut position =
            actor
                .preparation_getters
                .unwrap_or([current.x, current.y, current.z, current.aux]);
        let Some(frame) = guard.scenes[&owner]
            .song_session
            .as_ref()
            .unwrap()
            .messages
            .as_ref()
            .unwrap()
            .immediate
            .frame(index)
        else {
            return Ok(true);
        };
        let mut destinations = [None; 3];
        for update in &frame.scheduled {
            let axis = match update.target {
                Target::X => 0,
                Target::Y => 1,
                Target::Z => 2,
                _ => continue,
            };
            let Update::F32(to) = update.value else {
                continue;
            };
            let from = destinations[axis]
                .or(match update.initial_value {
                    Some(Update::F32(value)) => Some(value),
                    _ => None,
                })
                .unwrap_or(position[axis]);
            destinations[axis] = Some(to);
            if update.frame_advance + 1.0e-7 < update.delay_seconds {
                continue;
            }
            let factor = if update.duration_seconds <= f32::EPSILON {
                1.
            } else {
                ((update.frame_advance - update.delay_seconds) / update.duration_seconds)
                    .clamp(0., 1.)
            };
            let factor =
                crate::overlay_command_ease_factor(update.easing.as_deref(), factor, update.opt1);
            position[axis] = (to - from).mul_add(factor, from);
        }
        let actor = guard.actors.get_mut(&id).unwrap();
        actor.preparation_getters = Some(position);
        [actor.current.x, actor.current.y, actor.current.z] =
            [position[0], position[1], position[2]];
        position
    };
    let ver_before = call.raw_fields_version(id)?;
    let added_before = call.raw_string_keys_added(id)?;
    let synced_before = call
        .store_ref()
        .actors
        .get(&id)
        .and_then(|a| a.synced_getters.as_deref().copied())
        .filter(|s| s.fields_version == ver_before);
    for (idx, (key, value)) in [
        ("__songlua_current_x", position[0]),
        ("__songlua_current_y", position[1]),
        ("__songlua_current_z", position[2]),
    ]
    .into_iter()
    .enumerate()
    {
        let unchanged = synced_before
            .is_some_and(|s| s.current_xyz()[idx].to_bits() == value.to_bits());
        if !unchanged {
            song_replay::raw_set(call, id, key, Value::Number(f64::from(value)))?;
        }
    }
    let ver_after = call.raw_fields_version(id)?;
    if ver_after != ver_before {
        let same_keys_added =
            added_before < u32::MAX && call.raw_string_keys_added(id)? == added_before;
        if let Some(actor) = call.store().actors.get_mut(&id) {
            actor.known.advance_version(id, ver_before, ver_after);
            if let Some(synced) = &mut actor.synced_getters {
                synced.patch_current_xyz(ver_before, ver_after, [position[0], position[1], position[2]]);
            }
            if actor.capture_timing_zero_at == Some(ver_before) {
                actor.capture_timing_zero_at = Some(ver_after);
            }
            if let Some(motion) = &mut actor.motion_default_at
                && motion.fields_ver == ver_before
            {
                motion.fields_ver = ver_after;
            }
            if same_keys_added
                && let Some(reset) = &mut actor.baked_capture_reset
                && reset.fields == ver_before
            {
                reset.fields = ver_after;
            }
        }
    }
    Ok(true)
}

fn scalar_key(target: Target) -> Option<&'static str> {
    match target {
        Target::Aux
        | Target::X
        | Target::Y
        | Target::Z
        | Target::Zoom
        | Target::ZoomX
        | Target::ZoomY
        | Target::ZoomZ
        | Target::RotationX
        | Target::RotationY
        | Target::RotationZ
        | Target::SkewX
        | Target::SkewY
        | Target::CropLeft
        | Target::CropRight
        | Target::CropTop
        | Target::CropBottom
        | Target::FadeLeft
        | Target::FadeRight
        | Target::FadeTop
        | Target::FadeBottom => Some(crate::frame_capture::overlay_getter_scalar_keys(target).1),
        _ => None,
    }
}

pub(super) fn set_getter(
    call: &mut HostCall<'_>,
    id: TableId,
    target: Target,
    value: &Update,
) -> Result<(), Error> {
    if matches!(
        target,
        Target::Zoom
            | Target::ZoomX
            | Target::ZoomY
            | Target::ZoomZ
            | Target::RotationX
            | Target::RotationY
            | Target::RotationZ
            | Target::SkewX
            | Target::SkewY
    ) {
        let key = call.intern_static(b"__songlua_player_index")?;
        let player = call.raw_table_get(id, key)?;
        let key = call.intern_static(b"__songlua_player_child_name")?;
        let child = call.raw_table_get(id, key)?;
        if player != Value::Nil && child == Value::Nil {
            return Ok(());
        }
    }
    let scalar = scalar_key(target);
    if !matches!(value,Update::F32(_) if scalar.is_some())
        && !matches!(
            (target, value),
            (Target::Diffuse, Update::Vec4(_)) | (_, Update::Quaternion(_))
        )
    {
        return Ok(());
    }
    update_getter_state(call.store(), id, target, value);
    match value {
        Update::F32(value) => {
            song_replay::raw_set(call, id, scalar.unwrap(), Value::Number(f64::from(*value)))?;
        }
        Update::Vec4(value) => {
            let value = sprites::vector_value(call, value)?;
            song_replay::raw_set(call, id, "__songlua_state_diffuse", value)?;
            song_replay::raw_set(call, id, "__songlua_diffuse", value)?;
        }
        Update::Quaternion(value) => {
            let value = sprites::vector_value(call, value)?;
            song_replay::raw_set(call, id, "__songlua_state_quaternion", value)?;
        }
        _ => {}
    }
    Ok(())
}

/// Metadata half of the getter handoff. Lua assignments stay in their
/// caller's order, and no store borrow survives those assignments.
pub(super) fn update_getter_state(store: &mut Store, id: TableId, target: Target, value: &Update) {
    let guard = &mut *store;
    let fallback = mode(&guard, id);
    let Some(actor) = guard.actors.get_mut(&id) else {
        return;
    };
    let dest = *actor.getter_destination();
    let replay = actor.replay.get_or_insert_with(song_replay::State::default);
    let getters = replay.getters.get_or_insert(dest);
    if !matches!(target, Target::X | Target::Y | Target::Z | Target::Aux) {
        getters.set(target, value);
    }
    if fallback {
        actor.current.set(target, value);
        // Non-position samples replace the native raw destination. Relative
        // setters must read that sample even while a captured queue exists.
        if !matches!(target, Target::X | Target::Y | Target::Z | Target::Aux) {
            actor.destination_mut().set(target, value);
        }
    }
    if let Update::F32(v) = value {
        let axis = match target {
            Target::X => Some(0),
            Target::Y => Some(1),
            Target::Z => Some(2),
            Target::Aux => Some(3),
            _ => None,
        };
        if let Some(axis) = axis {
            let cur = actor.current;
            actor
                .preparation_getters
                .get_or_insert([cur.x, cur.y, cur.z, cur.aux])[axis] = *v;
        }
        match target {
            Target::RotationX => actor.state.rotation[0] = *v,
            Target::RotationY => actor.state.rotation[1] = *v,
            Target::RotationZ => actor.state.rotation[2] = *v,
            _ => {}
        }
    }
}

fn apply_getters(call: &mut HostCall<'_>) -> Result<(), Error> {
    let values = call
        .function_data::<Vec<(TableId, Target, Update)>>()
        .unwrap()
        .clone();
    for (id, target, value) in values {
        set_getter(call, id, target, &value)?;
    }
    Ok(())
}

impl Actors {
    pub(crate) fn set_song_replay_prior_positions(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        states: &[crate::SongLuaOverlayState],
    ) -> bool {
        let guard = vm.store();
        if guard.replay_frame.map(|f| f.0) != Some(screen.id) {
            return false;
        }
        let Some(capture) = guard
            .scenes
            .get_mut(&screen.id)
            .and_then(|s| s.song_session.as_mut())
            .and_then(|s| s.messages.as_mut())
        else {
            return false;
        };
        let count = capture.index_extent.min(states.len());
        let positions = &mut capture.immediate.prior_positions;
        if count > positions.len() {
            positions.resize(count, [0.; 3]);
        }
        for (position, state) in positions[..count].iter_mut().zip(states) {
            *position = [state.x, state.y, state.z];
        }
        true
    }
    pub(crate) fn set_song_replay_pose_getters(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        values: &[(usize, Target, Update)],
    ) -> Result<bool, Error> {
        let Some(values) = (|| {
            let guard = vm.store();
            if guard.replay_frame?.0 != screen.id {
                return None;
            }
            let capture = guard
                .scenes
                .get(&screen.id)?
                .song_session
                .as_ref()?
                .messages
                .as_ref()?;
            values
                .iter()
                .map(|(index, target, value)| {
                    if !crate::tween_pose::TARGETS.contains(target) {
                        return None;
                    }
                    let id = capture
                        .indices
                        .iter()
                        .find_map(|(id, i)| (*i == *index).then_some(*id))?;
                    Some((id, *target, value.clone()))
                })
                .collect::<Option<Vec<_>>>()
        })() else {
            return Ok(false);
        };
        let (roots, pin) = retained::values(vm, values.iter().map(|(id, _, _)| Value::Table(*id)))?;
        let function = vm.new_host_function_with_data(
            apply_getters,
            &[
                Value::Table(self.registry),
                Value::Table(self.helpers),
                Value::Table(roots),
            ],
            values,
        );
        vm.unpin(pin)?;
        let function = function?;
        vm.call(function, &[])?;
        Ok(true)
    }
}
