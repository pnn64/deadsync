//! Scheduled renderer properties outside the native interpolated tween pose.
use super::*;
use crate::{SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Update};

pub(crate) const TARGETS: &[Target] = &[
    Target::ZBias,
    Target::DrawOrder,
    Target::DrawByZPosition,
    Target::Fov,
    Target::Vanishpoint,
    Target::Blend,
    Target::DepthTest,
    Target::DepthTestOnFail,
    Target::DepthWrite,
    Target::TextureFiltering,
];

pub(super) fn record(call: &mut HostCall<'_>, id: TableId, target: Target, value: Update) {
    capture::retain_render_update(call.store(), id, target, &value, false);
    let _ = record_inner(call, id, target, value);
}

pub(super) fn record_inner(
    call: &mut HostCall<'_>,
    id: TableId,
    target: Target,
    value: Update,
) -> Option<(bool, u64, usize)> {
    let (mut owner, mut index, need_beat, mut timing_zero) = {
        let guard = call.store_ref();
        let (owner, index) = song_immediate::context(guard, id)?;
        #[cfg(feature = "test-support")]
        let observed_eligible = song_messages::observed_eligible(guard);
        #[cfg(not(feature = "test-support"))]
        let observed_eligible = false;
        let need_beat = guard.active_message.is_some() || observed_eligible;
        let timing_zero = guard.actors[&id].capture_timing_zero_at;
        (owner, index, need_beat, timing_zero)
    };
    let beat = if need_beat {
        match effects::beat_fast(call) {
            Ok(Some(beat)) => beat,
            _ => {
                let beat = effects::values(call, false).map_or(0., |values| values[0]);
                let guard = call.store_ref();
                (owner, index) = song_immediate::context(guard, id)?;
                timing_zero = guard.actors[&id].capture_timing_zero_at;
                beat
            }
        }
    } else {
        0.
    };
    let timing_is_zero = timing_zero.is_some() && call.raw_fields_version(id).ok() == timing_zero;
    let duration = if timing_is_zero {
        0.0
    } else {
        get_static(call, id, b"__songlua_capture_duration")
            .ok()
            .and_then(|v| float_scalar(call, v, true))
            .unwrap_or(0.)
            .max(0.)
    };
    let (delay, progress, frame_advance, has_message) = {
        let guard = call.store();
        let actor = &guard.actors[&id];
        let mut delay = actor.capture.as_ref().map_or_else(
            || lifecycle::message_delay(actor, duration),
            |capture| capture.cursor().max(0.),
        );
        let (progress, frame_advance) = if let Some(publication) = guard
            .replay_clock
            .as_mut()
            .map(|clock| clock.publication(id, delay > f32::EPSILON || duration > f32::EPSILON))
        {
            delay = publication.cursor.unwrap_or(delay);
            (publication.progress, publication.advance)
        } else {
            (None, 0.)
        };
        (
            delay,
            progress,
            frame_advance,
            guard.active_message.is_some(),
        )
    };
    let is_scheduled = delay > f32::EPSILON || duration > f32::EPSILON || progress.is_some();
    let (easing, opt1) = if timing_is_zero || (!has_message && !is_scheduled) {
        (None, None)
    } else {
        let easing = get_static(call, id, b"__songlua_capture_easing")
            .ok()
            .and_then(|v| render::text(call, v).map(str::to_owned));
        let opt1 = get_static(call, id, b"__songlua_capture_opt1")
            .ok()
            .and_then(|v| float_scalar(call, v, true));
        (easing, opt1)
    };
    let guard = call.store();
    let dispatch_seconds = guard.replay_dispatch.and_then(|scope| scope.seconds);
    let message = guard.active_message.clone();
    #[cfg(feature = "test-support")]
    let observed_eligible = song_messages::observed_eligible(guard);
    let message_advance = guard
        .replay_clock
        .as_ref()
        .map_or(0., |clock| clock.actor_frame_advance(id));
    let capture = guard
        .scenes
        .get_mut(&owner)
        .unwrap()
        .song_session
        .as_mut()
        .unwrap()
        .messages
        .as_mut()
        .unwrap();
    if let Some(message) = message {
        capture.write(
            message,
            crate::SongLuaStatefulMessageWrite {
                overlay_index: index,
                beat,
                target,
                value: value.clone(),
                delay_seconds: delay,
                duration_seconds: duration,
                easing: easing.clone(),
                opt1,
            },
            message_advance,
        );
    }
    let scheduled = is_scheduled.then(|| super::super::SongReplayScheduledUpdate {
        progress,
        dispatch_seconds,
        frame_advance,
        initial_value: None,
        delay_seconds: delay,
        duration_seconds: duration,
        easing,
        opt1,
        target,
        value: value.clone(),
    });
    #[cfg(feature = "test-support")]
    capture.observe(index, beat, target, &value, is_scheduled, observed_eligible);
    capture.immediate.record(index, target, value, scheduled);
    Some((is_scheduled, owner, index))
}
