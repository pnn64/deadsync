//! Compiler buffers shared by immediate and scheduled render setters.
use super::super::{SongReplayImmediateUpdates, SongReplayScheduledUpdate};
use super::*;
use crate::{SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as UpdateValue};

// The order within compound setters matters (notably basezoom and Load's size
// and texture writes). Effects emit their own ordered sequence of writes.
pub(crate) const TARGETS: &[Target] = &[
    Target::Visible,
    Target::Hibernating,
    Target::HAlign,
    Target::VAlign,
    Target::TextAlign,
    Target::BaseZoom,
    Target::BaseZoomX,
    Target::BaseZoomY,
    Target::BaseZoomZ,
    Target::BaseAlpha,
    Target::BaseRotation,
    Target::ShadowLen,
    Target::ShadowColor,
    Target::Size,
    Target::SpriteTexture,
    Target::SpriteStateIndex,
    Target::Vibrate,
    Target::Rainbow,
    Target::EffectMode,
    Target::EffectPeriod,
    Target::EffectTiming,
    Target::EffectMagnitude,
    Target::EffectColor1,
    Target::EffectColor2,
    Target::EffectOffset,
    Target::EffectClock,
    Target::EffectNoOffset,
    Target::EffectTimer,
    Target::CullMode,
    Target::AftPreserve,
    Target::AftCreated,
];

#[derive(Clone, Copy)]
pub(super) struct Dispatch {
    pub(super) seconds: Option<f64>,
    pub(super) delay: f32,
}

#[derive(Default)]
pub(super) struct Capture {
    // Overlay indices are dense. Rows themselves stay in first-touch order.
    row_by_index: Vec<usize>,
    frames: Vec<SongReplayImmediateUpdates>,
    // The compiler returns rows after a successful drain. Keep their buffers
    // for subsequent frames while publishing in the usual touched order.
    recycled: Vec<SongReplayImmediateUpdates>,
    // Actual setters are discontinuities; published tween/effect poses are
    // samples of continuous motion. Retain that distinction until frame drain.
    step_player_indices: [Option<usize>; crate::LUA_PLAYERS],
    player_step_targets: [u128; crate::LUA_PLAYERS],
    pending: Vec<Vec<(Target, UpdateValue)>>,
    pending_dirty: Vec<usize>,
    pub(super) prior_positions: Vec<[f32; 3]>,
}

const UNTOUCHED: usize = usize::MAX;

fn replace(values: &mut Vec<(Target, UpdateValue)>, target: Target, value: UpdateValue) {
    if let Some((_, old)) = values.iter_mut().find(|(key, _)| *key == target) {
        *old = value;
    } else {
        values.push((target, value));
    }
}

impl Capture {
    pub(super) fn publish_pose(
        &mut self,
        index: usize,
        targets: u128,
        pose: crate::tween_pose::TweenPose,
    ) {
        let frame = self.touch(index);
        if targets == 0 {
            return;
        }
        for target in crate::tween_pose::TARGETS {
            if targets & (1_u128 << target as usize) != 0 {
                let value = pose.get(target);
                replace(&mut frame.values, target, value.clone());
                replace(&mut frame.final_values, target, value);
            }
        }
    }
    #[inline]
    fn touch_slot(&mut self, index: usize) -> usize {
        if index >= self.row_by_index.len() {
            self.row_by_index.resize(index + 1, UNTOUCHED);
        }
        let slot = &mut self.row_by_index[index];
        if *slot == UNTOUCHED {
            let mut row = self.recycled.pop().unwrap_or_default();
            row.overlay_index = index;
            *slot = self.frames.len();
            self.frames.push(row);
        }
        *slot
    }

    pub(super) fn touch(&mut self, index: usize) -> &mut SongReplayImmediateUpdates {
        let slot = self.touch_slot(index);
        &mut self.frames[slot]
    }

    pub(super) fn frame(&self, index: usize) -> Option<&SongReplayImmediateUpdates> {
        self.frames.get(*self.row_by_index.get(index)?)
    }

    pub(super) fn record(
        &mut self,
        index: usize,
        target: Target,
        value: UpdateValue,
        scheduled: Option<SongReplayScheduledUpdate>,
    ) {
        let slot = self.touch_slot(index);
        let frame = &mut self.frames[slot];
        replace(&mut frame.final_values, target, value.clone());
        if let Some(mut update) = scheduled {
            if let Some(previous) = frame.scheduled.iter_mut().find(|prior| {
                prior.target == target
                    && prior.dispatch_seconds == update.dispatch_seconds
                    && prior.frame_advance == update.frame_advance
                    && prior.delay_seconds == update.delay_seconds
                    && prior.duration_seconds == update.duration_seconds
                    && prior.easing == update.easing
                    && prior.opt1 == update.opt1
            }) {
                previous.value = value;
            } else {
                let pending = &self.pending;
                update.initial_value = frame
                    .values
                    .iter()
                    .find(|(key, _)| *key == target)
                    .map(|(_, value)| value.clone())
                    .or_else(|| {
                        pending
                            .get(index)
                            .and_then(|values| values.iter().find(|(key, _)| *key == target))
                            .map(|(_, value)| value.clone())
                    });
                frame.scheduled.push(update);
            }
        } else {
            replace(&mut frame.values, target, value);
        }
    }

    fn drain(&mut self, include_empty: bool) -> Vec<SongReplayImmediateUpdates> {
        self.player_step_targets.fill(0);
        for frame in &self.frames {
            self.row_by_index[frame.overlay_index] = UNTOUCHED;
        }
        let mut frames = std::mem::take(&mut self.frames);
        if !include_empty {
            frames.retain(|frame| {
                frame.tween_reset
                    || !frame.values.is_empty()
                    || !frame.scheduled.is_empty()
                    || !frame.final_values.is_empty()
            });
        }
        frames
    }

    fn recycle(&mut self, mut frames: Vec<SongReplayImmediateUpdates>) {
        self.recycled.extend(frames.drain(..).map(|mut frame| {
            frame.values.clear();
            frame.scheduled.clear();
            frame.final_values.clear();
            frame.tween_reset = false;
            frame
        }));
        if self.frames.is_empty() && frames.capacity() > self.frames.capacity() {
            self.frames = frames;
        }
    }
}

impl Actors {
    pub(crate) fn track_song_player_steps(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        indices: [Option<usize>; crate::LUA_PLAYERS],
    ) {
        let store = vm.store();
        if let Some(capture) = store
            .scenes
            .get_mut(&screen.id)
            .and_then(|scene| scene.song_session.as_mut())
            .and_then(|session| session.messages.as_mut())
        {
            capture.immediate.step_player_indices = indices;
        }
    }

    pub(crate) fn song_player_step_targets(
        &self,
        vm: &Vm,
        screen: ActorScene,
    ) -> [u128; crate::LUA_PLAYERS] {
        vm.store_ref()
            .scenes
            .get(&screen.id)
            .and_then(|scene| scene.song_session.as_ref())
            .and_then(|session| session.messages.as_ref())
            .map_or([0; crate::LUA_PLAYERS], |capture| {
                capture.immediate.player_step_targets
            })
    }

    pub(crate) fn set_song_pending_overlay_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        values: &[(usize, Target, UpdateValue)],
    ) -> bool {
        self.set_pending_updates(vm, screen, values, false)
    }

    pub(crate) fn set_song_pending_render_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        values: &[(usize, Target, UpdateValue)],
    ) -> bool {
        self.set_pending_updates(vm, screen, values, true)
    }

    fn set_pending_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        values: &[(usize, Target, UpdateValue)],
        render_only: bool,
    ) -> bool {
        let store = vm.store();
        if store.replay_frame.map(|f| f.0) != Some(screen.id) {
            return false;
        }
        let Some(capture) = store
            .scenes
            .get_mut(&screen.id)
            .and_then(|s| s.song_session.as_mut())
            .and_then(|s| s.messages.as_mut())
        else {
            return false;
        };
        if values.iter().any(|(index, target, _)| {
            !capture.has_valid_index(*index)
                || if render_only {
                    !song_properties::TARGETS.contains(target)
                } else {
                    !song_pose::supported(*target)
                }
        }) {
            return false;
        }
        for index in capture.immediate.pending_dirty.drain(..) {
            capture.immediate.pending[index].clear();
        }
        for (index, target, value) in values {
            if *index >= capture.immediate.pending.len() {
                capture.immediate.pending.resize_with(*index + 1, Vec::new);
            }
            let slot = &mut capture.immediate.pending[*index];
            if slot.is_empty() {
                capture.immediate.pending_dirty.push(*index);
            }
            replace(slot, *target, value.clone());
        }
        true
    }

    pub(crate) fn drain_song_immediate_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
    ) -> Option<Vec<SongReplayImmediateUpdates>> {
        let mut frames = self.drain_song_property_updates(vm, screen)?;
        for frame in &mut frames {
            frame.values.retain(|(target, _)| TARGETS.contains(target));
            frame
                .final_values
                .retain(|(target, _)| TARGETS.contains(target));
            frame
                .scheduled
                .retain(|update| TARGETS.contains(&update.target));
        }
        frames.retain(|f| {
            f.tween_reset
                || !f.values.is_empty()
                || !f.final_values.is_empty()
                || !f.scheduled.is_empty()
        });
        Some(frames)
    }

    pub(crate) fn drain_song_property_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
    ) -> Option<Vec<SongReplayImmediateUpdates>> {
        let mut frames = self.drain_song_overlay_updates(vm, screen)?;
        for frame in &mut frames {
            frame.values.retain(|(target, _)| {
                TARGETS.contains(target) || song_properties::TARGETS.contains(target)
            });
            frame.final_values.retain(|(target, _)| {
                TARGETS.contains(target) || song_properties::TARGETS.contains(target)
            });
            frame.scheduled.retain(|u| {
                TARGETS.contains(&u.target) || song_properties::TARGETS.contains(&u.target)
            });
        }
        frames.retain(|f| {
            f.tween_reset
                || !f.values.is_empty()
                || !f.final_values.is_empty()
                || !f.scheduled.is_empty()
        });
        Some(frames)
    }

    pub(crate) fn drain_song_overlay_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
    ) -> Option<Vec<SongReplayImmediateUpdates>> {
        self.take_song_overlay_frame_updates(vm, screen, false)
    }

    pub(crate) fn take_song_overlay_frame_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        include_empty: bool,
    ) -> Option<Vec<SongReplayImmediateUpdates>> {
        let store = vm.store();
        if store.replay_frame?.0 != screen.id {
            return None;
        }
        let capture = store
            .scenes
            .get_mut(&screen.id)?
            .song_session
            .as_mut()?
            .messages
            .as_mut()?;
        // Sample after all Sprite::Update calls. Each sprite can advance the
        // same movie, and later siblings can apply rate, loop or rewind.
        for actor in &store.movie_sprites {
            if let Some(&index) = capture.indices.get(actor)
                && let Some((position, looping)) = store
                    .actors
                    .get(actor)
                    .and_then(sprite_animation::movie_sample)
            {
                capture.immediate.record(
                    index,
                    Target::MoviePositionSeconds,
                    UpdateValue::F32(position),
                    None,
                );
                capture.immediate.record(
                    index,
                    Target::SpriteLoop,
                    UpdateValue::Bool(looping),
                    None,
                );
            }
        }
        Some(capture.immediate.drain(include_empty))
    }

    pub(crate) fn chronological_song_capture(&self, vm: &Vm) -> bool {
        vm.store_ref().replay_clock.is_some()
    }

    pub(crate) fn recycle_song_overlay_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        frames: Vec<SongReplayImmediateUpdates>,
    ) {
        let store = vm.store();
        if let Some(capture) = store
            .scenes
            .get_mut(&screen.id)
            .and_then(|scene| scene.song_session.as_mut())
            .and_then(|session| session.messages.as_mut())
        {
            capture.immediate.recycle(frames);
        }
    }

    /// Metadata classification performs no authored calls. If it fails, retain
    /// the complete publication batch as the native visit-before-clear reader did.
    pub(crate) fn restore_song_overlay_updates(
        &self,
        vm: &mut Vm,
        screen: ActorScene,
        frames: Vec<SongReplayImmediateUpdates>,
    ) {
        let store = vm.store();
        let capture = &mut store
            .scenes
            .get_mut(&screen.id)
            .unwrap()
            .song_session
            .as_mut()
            .unwrap()
            .messages
            .as_mut()
            .unwrap()
            .immediate;
        debug_assert!(capture.frames.is_empty());
        for frame in frames {
            let index = frame.overlay_index;
            *capture.touch(index) = frame;
        }
    }
}

// A capture's actor IDs are traced by its enclosing scene. Lookup after each Lua
// access also tolerates authored reentry without borrowing the store across it.
pub(super) fn context(store: &Store, id: TableId) -> Option<(u64, usize)> {
    if store.clock.live.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let (owner, _) = store.replay_frame?;
    if store.retired_scenes.contains_key(&owner) {
        return None;
    }
    let capture = store
        .scenes
        .get(&owner)?
        .song_session
        .as_ref()?
        .messages
        .as_ref()?;
    Some((owner, *capture.indices.get(&id)?))
}

pub(super) fn record_pose_step(store: &mut Store, id: TableId, targets: u128, fallback: bool) {
    if targets == 0 {
        return;
    }
    let Some((owner, index)) = context(store, id) else {
        return;
    };
    let actor = &store.actors[&id];
    // Ordinary queues identify a live back tween. Sampled actors retain their
    // physical entries after completion; their scheduled/retargeted updates
    // decide whether a setter changes a pending tween instead. Otherwise the
    // setter changes the current pose on this frame, never before.
    if (!fallback && !actor.queue.is_empty())
        || actor
            .capture
            .as_ref()
            .is_some_and(|capture| capture.scheduled())
    {
        return;
    }
    let capture = store
        .scenes
        .get_mut(&owner)
        .unwrap()
        .song_session
        .as_mut()
        .unwrap()
        .messages
        .as_mut()
        .unwrap();
    for (player_index, player_targets) in capture
        .immediate
        .step_player_indices
        .into_iter()
        .zip(&mut capture.immediate.player_step_targets)
    {
        if player_index == Some(index) {
            *player_targets |= targets;
        }
    }
}

pub(super) fn record(call: &mut HostCall<'_>, id: TableId, target: Target, value: UpdateValue) {
    capture::retain_render_update(call.store(), id, target, &value, true);
    record_frame(call, id, target, value);
}
pub(super) fn record_frame(
    call: &mut HostCall<'_>,
    id: TableId,
    target: Target,
    value: UpdateValue,
) {
    let (mut owner, mut index, need_beat) = {
        let guard = call.store_ref();
        let Some((owner, index)) = context(guard, id) else {
            return;
        };
        #[cfg(feature = "test-support")]
        let observed_eligible = song_messages::observed_eligible(guard);
        #[cfg(not(feature = "test-support"))]
        let observed_eligible = false;
        (
            owner,
            index,
            guard.active_message.is_some() || observed_eligible,
        )
    };
    let beat = if need_beat {
        match effects::beat_fast(call) {
            Ok(Some(beat)) => beat,
            _ => {
                let beat = effects::values(call, false).map_or(0., |values| values[0]);
                let Some(ctx) = context(call.store_ref(), id) else {
                    return;
                };
                (owner, index) = ctx;
                beat
            }
        }
    } else {
        0.
    };
    let guard = call.store();
    let dispatch = guard.replay_dispatch;
    let frame_advance = guard
        .replay_clock
        .as_ref()
        .map_or(0., |clock| clock.immediate_advance(id));
    let message = guard.active_message.clone();
    let message_advance = guard
        .replay_clock
        .as_ref()
        .map_or(0., |clock| clock.actor_frame_advance(id));
    #[cfg(feature = "test-support")]
    let observed_eligible = song_messages::observed_eligible(&guard);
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
                delay_seconds: dispatch.map_or(0., |scope| scope.delay),
                duration_seconds: 0.,
                easing: None,
                opt1: None,
            },
            message_advance,
        );
    }
    let scheduled = dispatch.map(|dispatch| SongReplayScheduledUpdate {
        progress: None,
        dispatch_seconds: dispatch.seconds,
        frame_advance,
        initial_value: None,
        delay_seconds: dispatch.delay,
        duration_seconds: 0.,
        easing: None,
        opt1: None,
        target,
        value: value.clone(),
    });
    #[cfg(feature = "test-support")]
    capture.observe(index, beat, target, &value, false, observed_eligible);
    capture.immediate.record(index, target, value, scheduled);
}

pub(super) fn delta(
    call: &mut HostCall<'_>,
    id: TableId,
    delta: &crate::SongLuaOverlayStateDelta,
    immediate: bool,
) {
    if !immediate || context(&call.store(), id).is_none() {
        return;
    }
    let mut state = crate::SongLuaOverlayState::default();
    crate::apply_overlay_delta(&mut state, delta);
    for &target in TARGETS {
        if delta.has_update_target(target) {
            record_frame(
                call,
                id,
                target,
                crate::perframe::overlay_state_update_value(&state, target),
            );
        }
    }
}

pub(super) fn cancel(call: &mut HostCall<'_>, id: TableId, finish: bool) -> Result<(), Error> {
    if context(&call.store(), id).is_none() {
        return Ok(());
    }
    let beat = effects::values(call, false).map_or(0., |values| values[0]);
    let (owner, index, message, values) = {
        let guard = call.store();
        let Some((owner, index)) = context(&guard, id) else {
            return Ok(());
        };
        let actor = &guard.actors[&id];
        let cur = actor.current;
        let position = actor
            .preparation_getters
            .unwrap_or([cur.x, cur.y, cur.z, cur.aux]);
        let message = guard.active_message.clone();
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
        let pending = capture
            .immediate
            .pending
            .get_mut(index)
            .map(std::mem::take)
            .unwrap_or_default();
        let frame = capture.immediate.touch(index);
        frame.tween_reset = true;
        if !finish {
            let targets = frame
                .scheduled
                .iter()
                .filter(|u| crate::tween_pose::TARGETS.contains(&u.target))
                .fold(0u128, |mask, u| mask | (1u128 << u.target as usize));
            frame
                .final_values
                .retain(|(target, _)| targets & (1u128 << *target as usize) == 0);
            frame
                .scheduled
                .retain(|u| !crate::tween_pose::TARGETS.contains(&u.target));
            for (target, value) in [Target::X, Target::Y, Target::Z].into_iter().zip(position) {
                replace(&mut frame.values, target, UpdateValue::F32(value));
                replace(&mut frame.final_values, target, UpdateValue::F32(value));
            }
            return Ok(());
        }
        let mut values = pending;
        for update in std::mem::take(&mut frame.scheduled) {
            replace(&mut values, update.target, update.value);
        }
        (owner, index, message, values)
    };
    for (target, value) in values {
        if crate::tween_pose::TARGETS.contains(&target) {
            song_pose::set_getter(call, id, target, &value)?;
        }
        let guard = call.store();
        if song_properties::TARGETS.contains(&target) {
            let actor = guard.actors.get_mut(&id).unwrap();
            crate::perframe::set_overlay_state_update_value(
                &mut actor.state.render,
                target,
                &value,
            );
            if let (Target::DrawOrder, UpdateValue::I32(order)) = (target, &value) {
                actor.state.draw_order = *order;
            }
            if target == Target::Fov {
                actor.state.render.fov = actor.state.render.fov.filter(|fov| *fov != -1.);
            }
        }
        let advance = guard
            .replay_clock
            .as_ref()
            .map_or(0., |clock| clock.immediate_advance(id));
        let Some(capture) = guard
            .scenes
            .get_mut(&owner)
            .and_then(|s| s.song_session.as_mut())
            .and_then(|s| s.messages.as_mut())
        else {
            return Ok(());
        };
        capture.immediate.record(index, target, value.clone(), None);
        if let Some(message) = &message {
            capture.write(
                message.clone(),
                crate::SongLuaStatefulMessageWrite {
                    overlay_index: index,
                    beat,
                    target,
                    value,
                    delay_seconds: 0.,
                    duration_seconds: 0.,
                    easing: None,
                    opt1: None,
                },
                advance,
            );
        }
    }
    Ok(())
}
