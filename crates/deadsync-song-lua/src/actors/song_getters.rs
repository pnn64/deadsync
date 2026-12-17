//! Preparation's sampled getter handoff, including ordinary assignment hooks.
use super::*;
use crate::{SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Update};

pub(crate) type GetterWrite = (Value, Target, Update);

pub(super) fn write(call: &mut HostCall<'_>) -> Result<(), Error> {
    let (target, value) = call.function_data::<(Target, Update)>().unwrap().clone();
    let actor = table(call, call.captures()[2])?;
    write_value(call, actor, target, value)
}

pub(super) fn write_batch_values(
    call: &mut HostCall<'_>,
    writes: &mut Vec<GetterWrite>,
) -> Result<(), Error> {
    for (actor, target, value) in writes.drain(..) {
        let actor = table(call, actor)?;
        write_value(call, actor, target, value)?;
    }
    Ok(())
}

fn write_value(
    call: &mut HostCall<'_>,
    actor: TableId,
    target: Target,
    value: Update,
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
    ) && perframes::is_player(call, actor)?
    {
        return Ok(());
    }
    let (_, key) = crate::frame_capture::overlay_getter_scalar_keys(target);
    match value {
        Update::F32(value) if !key.is_empty() => assign(
            call,
            actor,
            key,
            Value::Number(f64::from(value)),
            target,
            &Update::F32(value),
        ),
        Update::Bool(value) if target == Target::Hibernating => assign(
            call,
            actor,
            "__songlua_state_hibernating",
            Value::Boolean(value),
            target,
            &Update::Bool(value),
        ),
        Update::Bool(value) if target == Target::Visible => {
            assign(
                call,
                actor,
                "__songlua_visible",
                Value::Boolean(value),
                target,
                &Update::Bool(value),
            )?;
            assign(
                call,
                actor,
                "__songlua_state_visible",
                Value::Boolean(value),
                target,
                &Update::Bool(value),
            )
        }
        Update::Quaternion(value) => {
            let ver_before = call.raw_fields_version(actor)?;
            let added_before = call.raw_string_keys_added(actor)?;
            let vector = sprites::vector_value(call, &value)?;
            song_replay::raw_set(call, actor, "__songlua_state_quaternion", vector)?;
            let ver_after = call.raw_fields_version(actor)?;
            let same_keys_added =
                added_before < u32::MAX && call.raw_string_keys_added(actor)? == added_before;
            let update = Update::Quaternion(value);
            let store = call.store();
            if let Some(entry) = store.actors.get_mut(&actor) {
                song_replay::propagate_raw_existing_write(
                    entry,
                    actor,
                    ver_before,
                    ver_after,
                    same_keys_added,
                    "__songlua_state_quaternion",
                    vector,
                    &update,
                );
            }
            sync(store, actor, Target::Quaternion, &update);
            Ok(())
        }
        Update::Vec4(value) if target == Target::Diffuse => {
            let vector = sprites::vector_value(call, &value)?;
            call.with_roots(&[vector], |call| {
                assign(
                    call,
                    actor,
                    "__songlua_state_diffuse",
                    vector,
                    target,
                    &Update::Vec4(value),
                )?;
                assign(
                    call,
                    actor,
                    "__songlua_diffuse",
                    vector,
                    target,
                    &Update::Vec4(value),
                )
            })
        }
        Update::Vec3(value) if target == Target::EffectMagnitude => {
            let vector = sprites::vector_value(call, &value)?;
            call.with_roots(&[vector], |call| {
                assign(
                    call,
                    actor,
                    "__songlua_state_effect_magnitude",
                    vector,
                    target,
                    &Update::Vec3(value),
                )
            })
        }
        _ => Ok(()),
    }
}
fn assign(
    call: &mut HostCall<'_>,
    actor: TableId,
    key: &'static str,
    value: Value,
    target: Target,
    update: &Update,
) -> Result<(), Error> {
    let native_base = crate::base_transform::BaseField::from_key(
        crate::frame_capture::overlay_getter_scalar_key(target),
    )
    .is_some()
        && {
            let guard = call.store();
            guard.playback
                && guard.clock.live.load(std::sync::atomic::Ordering::Relaxed)
                && guard.actors.get(&actor).is_some_and(|a| !a.raw_live_epoch)
        };
    if !native_base {
        let ver_before = call.raw_fields_version(actor)?;
        let added_before = call.raw_string_keys_added(actor)?;
        let set = |call: &mut HostCall<'_>| sprites::set_static(call, actor, key, value);
        let raw_existing = if matches!(value, Value::Boolean(_) | Value::Number(_)) {
            set(call)?
        } else {
            call.with_roots(&[value], set)?
        };
        if raw_existing {
            let ver_after = call.raw_fields_version(actor)?;
            let same_keys_added =
                added_before < u32::MAX && call.raw_string_keys_added(actor)? == added_before;
            if let Some(entry) = call.store().actors.get_mut(&actor) {
                song_replay::propagate_raw_existing_write(
                    entry,
                    actor,
                    ver_before,
                    ver_after,
                    same_keys_added,
                    key,
                    value,
                    update,
                );
            }
        }
    }
    sync(call.store(), actor, target, update);
    Ok(())
}
fn sync(store: &mut Store, id: TableId, target: Target, update: &Update) {
    if crate::tween_pose::TARGETS.contains(&target) {
        song_pose::update_getter_state(store, id, target, update);
    }
    let store = &mut *store;
    let Some(actor) = store.actors.get_mut(&id) else {
        return;
    };
    crate::frame_capture::set_overlay_state_update_value(&mut actor.state.render, target, update);
    host_compat::update_base(actor, target, update);
    if let (Target::Visible, Update::Bool(visible)) = (target, update) {
        actor.state.visible = *visible;
    }
}
