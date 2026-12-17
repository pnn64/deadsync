//! Production chronological song compilation over the shared Rust engine.
use super::{
    song_compiler_roots::{RootedValues, Roots},
    *,
};
use crate::{
    SongLuaColumnOffsetBuildParams, SongLuaColumnOffsetWindow, SongLuaEaseWindow,
    SongLuaMessageEvent, SongLuaOverlayKind as Kind, SongLuaOverlayState as State,
    SongLuaOverlayUpdateTarget as Target, SongLuaOverlayUpdateValue as Update,
    SongLuaPerframePlayerState as Player, SongLuaSpanMode, SongLuaTimeUnit,
    SongLuaTrackedActorTarget as Tracked, frame_capture::*,
};
use actors::{
    chronological::{Answer, Query},
    perframes::Access,
};
use deadsync_rules::scroll::ScrollSpeedSetting;
use std::collections::{BTreeMap, HashMap};
type MotionSample = (Option<[f32; 2]>, Option<[f32; 3]>);

// Check at idle frame boundaries. The replay can churn through many native
// bindings and temporary tables before the VM finishes an incremental cycle.
const BAKE_HEAP_CHECK_FRAMES: usize = 32;
const BAKE_HEAP_GROWTH_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct SongUpdateOutput {
    pub eases: Vec<SongLuaEaseWindow>,
    pub overlay_eases: Vec<crate::SongLuaOverlayEase>,
    pub overlay_tracks: Vec<crate::SongLuaOverlayUpdateTrack>,
    #[cfg(feature = "test-support")]
    pub overlay_writes: Vec<crate::SongLuaOverlayUpdateTrack>,
    pub column_transforms: Vec<SongLuaColumnOffsetWindow>,
    pub stateful_messages: Vec<crate::SongLuaStatefulMessageCapture>,
    pub broadcasts: Vec<(f32, String, bool)>,
    pub column_splines: Vec<deadsync_gameplay::SongLuaColumnSplineTrack>,
}
struct Replay<'a> {
    messages: &'a [SongLuaMessageEvent],
    order: Vec<usize>,
    next: usize,
    active: Vec<Option<super::song_perframes::Active>>,
    access: Access,
    started: Vec<usize>,
    seen: Vec<bool>,
}
impl<'a> Replay<'a> {
    fn new(messages: &'a [SongLuaMessageEvent], count: usize, access: Access) -> Self {
        let mut order = (0..messages.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| messages[a].beat.total_cmp(&messages[b].beat));
        Self {
            messages,
            order,
            next: 0,
            active: vec![None; count],
            access,
            started: Vec::new(),
            seen: vec![false; count],
        }
    }
    fn stop(&mut self, indices: &[usize]) {
        for &i in indices {
            if let Some(a) = self.active.get_mut(i) {
                *a = None;
            }
        }
    }
    fn advance<K>(
        &mut self,
        runtime: &mut SongRuntime,
        context: &SongLuaCompileContext,
        rows: &mut SongOverlayActors<K>,
        values: &[Value],
        states: &mut [State],
        beat: f32,
    ) -> Result<&[usize], String> {
        for &i in &self.started {
            self.seen[i] = false;
        }
        self.started.clear();
        while let Some(&i) = self.order.get(self.next) {
            let event = &self.messages[i];
            if event.beat > beat + f32::EPSILON {
                break;
            }
            let event_seconds = song_elapsed_seconds_at(event.beat, context);
            for (i, row) in rows.actors.iter_mut().enumerate() {
                let target = SongMessageTarget {
                    actor: values[i],
                    commands: &mut row.actor.message_commands,
                };
                let was = self.active[i].is_some();
                let mut updated = None;
                super::song_perframes::apply_message_with_pose(
                    runtime,
                    &self.access,
                    &target,
                    &mut self.active[i],
                    event_seconds,
                    true,
                    was.then_some(&mut updated),
                )?;
                if let Some(state) = updated {
                    states[i] = state;
                } else if was {
                    states[i] = self
                        .access
                        .state(&mut runtime.vm, values[i])
                        .map_err(|e| e.to_string())?;
                }
                if let Some(command) = target
                    .commands
                    .iter()
                    .position(|c| c.message == event.message)
                {
                    self.active[i] = Some(super::song_perframes::Active::new(
                        command,
                        &target.commands[command],
                        event_seconds,
                        states[i],
                    ));
                    if !self.seen[i] {
                        self.seen[i] = true;
                        self.started.push(i);
                    }
                    let mut updated = None;
                    super::song_perframes::apply_message_with_pose(
                        runtime,
                        &self.access,
                        &target,
                        &mut self.active[i],
                        event_seconds,
                        true,
                        Some(&mut updated),
                    )?;
                    states[i] = match updated {
                        Some(state) => state,
                        None => self
                            .access
                            .state(&mut runtime.vm, values[i])
                            .map_err(|e| e.to_string())?,
                    };
                }
            }
            self.next += 1;
        }
        let seconds = song_elapsed_seconds_at(beat, context);
        for (i, row) in rows.actors.iter_mut().enumerate().take(self.active.len()) {
            let was = self.active[i].is_some();
            let target = SongMessageTarget {
                actor: values[i],
                commands: &mut row.actor.message_commands,
            };
            let mut updated = None;
            super::song_perframes::apply_message_with_pose(
                runtime,
                &self.access,
                &target,
                &mut self.active[i],
                seconds,
                true,
                was.then_some(&mut updated),
            )?;
            if let Some(state) = updated {
                states[i] = state;
            } else if was {
                states[i] = self
                    .access
                    .state(&mut runtime.vm, values[i])
                    .map_err(|e| e.to_string())?;
            }
        }
        self.started.sort_unstable();
        Ok(&self.started)
    }
}
fn push(
    capture: &mut SongOverlayFrameCapture,
    index: usize,
    target: Target,
    prior: f32,
    from: &State,
    next: f32,
    value: &Update,
) {
    push_captured_overlay_value(
        &mut capture.tracks,
        &mut capture.indices,
        index,
        target,
        prior,
        from,
        next,
        value,
    );
}
fn buffer<T>(value: T, count: usize) -> Vec<T> {
    let mut rows = Vec::with_capacity(count);
    rows.push(value);
    rows
}
impl SongRuntime {
    /// Compile the existing update-function path after static schedules and
    /// perframes. Actor batches retain their original rooted identities; output
    /// owns no Lua values. An enclosing compiler discards the VM on failure.
    #[allow(clippy::too_many_arguments)]
    pub fn compile_song_update_functions<S, V, A>(
        &mut self,
        screen: ActorScene,
        root: Value,
        context: &SongLuaCompileContext,
        overlays: &mut SongOverlayActors<Kind<S, V, A>>,
        tracked: &mut SongTrackedActors,
        messages: &[SongLuaMessageEvent],
        activation: &SongActivation,
        sound_events: &mut Vec<crate::SongLuaSoundEvent>,
        judgment_textures: &mut Vec<(usize, crate::SongLuaJudgmentTexture)>,
        sprite_textures: &mut Vec<(usize, crate::SongLuaSpriteTexture)>,
    ) -> Result<SongUpdateOutput, String> {
        self.actor_scene_root(screen)
            .ok_or("released or foreign song screen")?;
        let mut roots = Roots::default();
        let mut values = RootedValues::default();
        let result = (|| {
            roots.keep(&mut self.vm, root)?;
            let owner = overlays.owner.ok_or("released song overlay batch")?;
            self.vm.rooted(owner).map_err(|e| e.to_string())?;
            let owner = tracked.owner.ok_or("released song tracked batch")?;
            self.vm.rooted(owner).map_err(|e| e.to_string())?;
            for row in &overlays.actors {
                let value = self
                    .song_overlay_actor_value(row)
                    .map_err(|e| e.to_string())?;
                values.push(&mut self.vm, value)?;
            }
            let mut tracked_values = Vec::new();
            for row in &tracked.actors {
                let value = self
                    .song_tracked_actor_value(row)
                    .map_err(|e| e.to_string())?;
                roots.keep(&mut self.vm, value)?;
                tracked_values.push(value);
            }
            self.compile_song_updates_inner(
                screen,
                root,
                context,
                overlays,
                tracked,
                messages,
                activation,
                sound_events,
                judgment_textures,
                sprite_textures,
                &mut values,
                &tracked_values,
            )
        })();
        #[cfg(feature = "test-support")]
        self.observations.stop();
        values.release(&mut self.vm)?;
        roots.clear(&mut self.vm)?;
        result
    }
    #[allow(clippy::too_many_arguments)]
    fn compile_song_updates_inner<S, V, A>(
        &mut self,
        screen: ActorScene,
        root: Value,
        context: &SongLuaCompileContext,
        overlays: &mut SongOverlayActors<Kind<S, V, A>>,
        tracked: &mut SongTrackedActors,
        messages: &[SongLuaMessageEvent],
        activation: &SongActivation,
        sound_events: &mut Vec<crate::SongLuaSoundEvent>,
        judgment_textures: &mut Vec<(usize, crate::SongLuaJudgmentTexture)>,
        sprite_textures: &mut Vec<(usize, crate::SongLuaSpriteTexture)>,
        values: &mut RootedValues,
        tracked_values: &[Value],
    ) -> Result<SongUpdateOutput, String> {
        let mut splines = SongColumnSplineCapture::default();
        self.capture_song_column_splines(&mut splines, 0.)?;
        let start = crate::song_beat_at_elapsed_seconds(0., context);
        #[cfg(feature = "test-support")]
        let start = context
            .compile_clock_inputs
            .first()
            .map_or(start, |f| f[1] as f32);
        let end = crate::update_function_end_beat(context);
        let Answer::Active(active) = self
            .actors
            .chronological_read(&mut self.vm, root, Query::Active)
            .map_err(|e| e.to_string())?
        else {
            unreachable!()
        };
        // HUD transforms can be authored once with no recurring Lua callback.
        // Their tweens still advance, and the native Player writes the enclosed
        // Judgment/Combo pose every frame, so retain that complete draw chain.
        let mut hud_transforms = false;
        for (row, &value) in tracked.actors.iter().zip(tracked_values) {
            if matches!(
                row.target,
                Tracked::PlayerJudgment(_) | Tracked::PlayerCombo(_)
            ) {
                let Answer::Hud(states) = self
                    .actors
                    .chronological_read(&mut self.vm, value, Query::Hud([0.0, start]))
                    .map_err(|e| e.to_string())?
                else {
                    unreachable!()
                };
                hud_transforms |= !states.is_empty();
            }
        }
        if (!active && !hud_transforms && !self.actors.models_active(&mut self.vm)) || end <= start
        {
            let static_output = self.compile_song_static_update_output(context, splines)?;
            return Ok(SongUpdateOutput {
                eases: static_output.eases,
                column_transforms: static_output.column_transforms,
                column_splines: static_output.column_splines,
                ..Default::default()
            });
        }
        self.restore_song_startup_locals(screen)
            .map_err(|e| e.to_string())?;
        sound_events.retain(|e| !e.queued_startup);
        let access = self.actors.perframe_access();
        let mut options = self
            .actors
            .update_options(&mut self.vm, self.catalog)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            access
                .reset_frames(&mut self.vm, values.iter().chain(tracked_values).copied())
                .map_err(|e| e.to_string())?;
            let count = overlays.actors.len();
            let initials = values
                .iter()
                .zip(&overlays.actors)
                .map(|(&value, row)| {
                    let Value::Table(id) = value else {
                        unreachable!()
                    };
                    (id, row.actor.initial_state)
                })
                .collect::<Vec<_>>();
            self.begin_song_replay(screen, &initials, activation)
                .map_err(|e| e.to_string())?;
            let mut baseline = values
                .iter()
                .map(|&v| access.state(&mut self.vm, v).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            let mut players = [None; LUA_PLAYERS];
            let mut player_indices = [None; LUA_PLAYERS];
            for (row, &value) in tracked.actors.iter().zip(tracked_values) {
                if let Tracked::Player(player) = row.target {
                    players[player] = Some(value);
                }
            }
            for (player, value) in players.iter().enumerate() {
                if let Some(value) = value {
                    player_indices[player] = Some(values.len());
                    values.push(&mut self.vm, *value)?;
                    let mut state = access
                        .state(&mut self.vm, *value)
                        .map_err(|e| e.to_string())?;
                    self.update_pose(*value, &mut state);
                    baseline.push(state);
                }
            }
            let mut render_states = Vec::new();
            for (i, (row, &value)) in tracked.actors.iter().zip(tracked_values).enumerate() {
                match row.target {
                    Tracked::Player(player) => {
                        if let Some(index) = player_indices[player] {
                            render_states.push((i, index));
                        }
                    }
                    Tracked::SongForeground | Tracked::ScreenLayer(_) => {
                        render_states.push((i, values.len()));
                        values.push(&mut self.vm, value)?;
                        baseline.push(
                            access
                                .state(&mut self.vm, value)
                                .map_err(|e| e.to_string())?,
                        );
                    }
                    _ => {}
                }
            }
            self.actors
                .replace_song_capture_indices(&mut self.vm, screen, &values);
            self.actors
                .track_song_player_steps(&mut self.vm, screen, player_indices);
            self.begin_actor_capture(false);
            self.actors
                .begin_song_wrapper_capture(&mut self.vm, screen, values.len());
            #[cfg(feature = "test-support")]
            self.observations.start();
            let wrapper_start = values.len();
            let mut replay = Replay::new(messages, count, self.actors.perframe_access());
            let mut replay_states = baseline.clone();
            let started =
                replay.advance(self, context, overlays, &values, &mut replay_states, start)?;
            self.restore_update_messages(&access, &values, &replay_states, started)?;
            self.append_update_wrappers(screen, values, &mut [&mut baseline, &mut replay_states])?;
            for row in &mut tracked.actors {
                if let Tracked::Player(player) = row.target
                    && let Some(i) = player_indices[player]
                {
                    self.update_pose(values[i], &mut replay_states[i]);
                    let state = replay_states[i];
                    access
                        .write_frame(&mut self.vm, values[i], state)
                        .map_err(|e| e.to_string())?;
                    baseline[i] = state;
                    row.actor.initial_state = state;
                }
            }
            let mut update_states = replay_states.clone();
            let baseline_players = self.update_players(&access, &players)?;
            let baseline_options = options
                .sample_resolved(&mut self.vm)
                .map_err(|e| e.to_string())?;
            let baseline_mods = baseline_options.values;
            let baseline_columns = self.read_song_note_column_transform_samples()?;
            let frames = crate::perframe::update_function_replay_beats(context, start, end);
            let actor_frames = crate::perframe::reference_actor_frames(context);
            let screen_actor_frames = crate::perframe::reference_screen_actor_frames(context)?;
            let option_clock_deltas = crate::perframe::reference_option_clock_deltas(context)?;
            let sample_count = frames.len();
            let mut sample_beats = buffer(start, sample_count);
            let rate = f64::from(song_music_rate(context));
            let origin = context
                .song_timing
                .as_ref()
                .map(|t| t.get_time_for_beat_exact(0.));
            let frame_time =
                |beat, seconds: f64| origin.map_or(beat, |origin| (seconds * rate) as f32 + origin);
            let mut sample_seconds = buffer(
                (f64::from(song_elapsed_seconds_at(start, context)) * rate) as f32,
                sample_count,
            );
            let mut player_samples = buffer(baseline_players, sample_count);
            let mut player_step_samples = buffer([0_u128; LUA_PLAYERS], sample_count);
            let mut current_speed_samples = buffer(
                self.current_speedmods().map_err(|e| e.to_string())?,
                sample_count,
            );
            let mut mod_samples = buffer(baseline_mods.clone(), sample_count);
            let mut resolved_mod_samples = buffer(baseline_options.resolved, sample_count);
            let mut mod_speed_samples = buffer(
                options
                    .sample(&mut self.vm, true)
                    .map_err(|e| e.to_string())?,
                sample_count,
            );
            let mut column_samples = buffer(baseline_columns, sample_count);
            let mut texts = Vec::new();
            for (i, row) in overlays.actors.iter().enumerate() {
                if let Kind::BitmapText { text, .. } = &row.actor.kind {
                    let Value::Table(id) = values[i] else {
                        unreachable!()
                    };
                    let value = self
                        .vm
                        .try_intern(text.as_bytes())
                        .map_err(|e| e.to_string())?;
                    let key = self.vm.intern_static(b"Text").map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(id, key, value)
                        .map_err(|e| e.to_string())?;
                    texts.push((i, Vec::<(f32, Arc<str>)>::new()));
                }
            }
            let mut capture = SongOverlayFrameCapture::default();
            let mut current = replay_states.clone();
            if !self.set_song_replay_frames(screen, &frames, actor_frames.as_deref()) {
                return Err("song replay timeline was rejected".into());
            }
            if let Some(screen_actor_frames) = &screen_actor_frames
                && !self
                    .actors
                    .set_compiler_screen_actor_frames(
                        &mut self.vm,
                        screen,
                        root,
                        screen_actor_frames,
                    )
                    .map_err(|e| e.to_string())?
            {
                return Err("screen actor replay timeline was rejected".into());
            }
            let start_seconds = f64::from(song_elapsed_seconds_at(start, context));
            let start_time = frame_time(start, start_seconds);
            self.capture_rooted_song_overlay_frame(
                screen,
                &mut capture,
                &values,
                context,
                SongFrameCaptureStates {
                    baseline: &baseline,
                    from: &baseline,
                    update: &mut update_states,
                    to: &mut current,
                    restored_indices: started,
                },
                SongFrameCaptureClock {
                    prior_time: start_time,
                    next_time: start_time,
                    next_seconds: start_seconds,
                },
                true,
            )?;
            replay.stop(capture.stopped_indices());
            let music = self.update_music_seconds(start_seconds, context)?;
            let mut field_bytes = 0;
            self.capture_update_fields(
                tracked,
                tracked_values,
                music,
                [music, start],
                &mut field_bytes,
            )?;
            let mut prior_field = music;
            for (i, &value) in values.iter().enumerate() {
                let (time, _) = self.update_motion(value, [music, start], false)?;
                if let Some(clock) = time {
                    let v = Update::Vec2(clock);
                    set_overlay_state_update_value(&mut replay_states[i], Target::EffectTime, &v);
                    push(
                        &mut capture,
                        i,
                        Target::EffectTime,
                        start_time,
                        &current[i],
                        start_time,
                        &v,
                    );
                    set_overlay_state_update_value(&mut current[i], Target::EffectTime, &v);
                }
            }
            let mut beat = start;
            let mut seconds = start_seconds;
            let mut scheduled = baseline.clone();
            let mut masks = self.update_masks(&players)?;
            let mut broadcasts = Vec::new();
            let mut motions = Vec::with_capacity(values.len());
            let mut pending_updates = Vec::new();
            let mut getter_writes = Vec::new();
            let mut bake_heap = Some(self.vm.heap_stats());
            #[cfg(feature = "test-support")]
            if context.initial_lua_gc_stopped {
                bake_heap = None;
            }

            for (frame, (exact_beat, delta)) in frames.into_iter().enumerate().skip(1) {
                if frame & 63 == 0 {
                    context.report_bake_progress(
                        0.45 + 0.50 * frame as f32 / sample_count.max(1) as f32,
                    );
                }
                if frame % BAKE_HEAP_CHECK_FRAMES == 0
                    && let Some(baseline) = &mut bake_heap
                {
                    let heap = self.vm.heap_stats();
                    if heap.collections != baseline.collections
                        || heap.live_bytes < baseline.live_bytes
                    {
                        *baseline = heap;
                    } else if heap.live_bytes - baseline.live_bytes >= BAKE_HEAP_GROWTH_BYTES {
                        *baseline = self.vm.collect_garbage().map_err(|e| {
                            format!(
                                "failed to reclaim the song Lua bake heap at frame {frame}: {e}"
                            )
                        })?;
                    }
                }
                let next_beat = exact_beat as f32;
                let prior_time = frame_time(beat, seconds);
                seconds += delta;
                let next_time = frame_time(next_beat, seconds);
                access
                    .reset_frames(&mut self.vm, tracked_values.iter().copied())
                    .map_err(|e| e.to_string())?;
                replay_states.copy_from_slice(&current);
                let started = replay.advance(
                    self,
                    context,
                    overlays,
                    &values,
                    &mut replay_states,
                    next_beat,
                )?;
                self.sample_rooted_song_overlay_schedule(
                    screen,
                    &capture,
                    &values,
                    &mut scheduled,
                    seconds,
                    &mut getter_writes,
                )?;
                capture.fill_pending_updates(seconds, &mut pending_updates);
                if !self.set_song_pending_overlay_updates(screen, &pending_updates) {
                    return Err("pending song tween destinations were rejected".into());
                }
                self.set_song_replay_prior_positions(screen, &current);
                let delta = actor_frames
                    .as_ref()
                    .map_or(f64::from(seconds as f32 - (seconds - delta) as f32), |f| {
                        f64::from(f[frame][0])
                    });
                self.call_song_update_frame(
                    (screen, root),
                    frame,
                    exact_beat,
                    seconds,
                    next_beat - beat,
                    delta,
                    option_clock_deltas.map(|deltas| deltas[frame]),
                )?;
                self.actors
                    .sample_model_materials(&mut self.vm, seconds as f32);
                self.append_update_wrappers(
                    screen,
                    values,
                    &mut [
                        &mut baseline,
                        &mut current,
                        &mut replay_states,
                        &mut update_states,
                        &mut scheduled,
                    ],
                )?;
                for (i, samples) in &mut texts {
                    let Kind::BitmapText { text: initial, .. } = &overlays.actors[*i].actor.kind
                    else {
                        unreachable!()
                    };
                    let current_text = samples.last().map_or(initial.as_ref(), |s| s.1.as_ref());
                    if let Some(changed) = self.update_text_if_changed(values[*i], current_text)? {
                        samples.push((next_time, changed.into()));
                    }
                }
                self.publish_rooted_song_tween_frame(
                    screen,
                    values,
                    Some(&mut replay_states[..count]),
                )?;
                self.restore_update_messages(&access, &values, &replay_states, started)?;
                let next_masks = self.update_masks(&players)?;
                let mut player_steps = self.actors.song_player_step_targets(&self.vm, screen);
                self.capture_rooted_song_overlay_frame(
                    screen,
                    &mut capture,
                    &values,
                    context,
                    SongFrameCaptureStates {
                        baseline: &baseline,
                        from: &current,
                        update: &mut update_states,
                        to: &mut replay_states,
                        restored_indices: started,
                    },
                    SongFrameCaptureClock {
                        prior_time,
                        next_time,
                        next_seconds: seconds,
                    },
                    true,
                )?;
                replay.stop(capture.stopped_indices());
                self.sample_rooted_song_overlay_schedule(
                    screen,
                    &capture,
                    &values,
                    &mut replay_states,
                    seconds,
                    &mut getter_writes,
                )?;
                for (i, t, v) in capture.scratch.retargeted_states.drain(..) {
                    for player in 0..LUA_PLAYERS {
                        if player_indices[player] == Some(i) {
                            // A fallback setter that changed a pending tween's
                            // destination did not jump its current pose.
                            player_steps[player] &= !(1_u128 << t as usize);
                        }
                    }
                    set_overlay_state_update_value(&mut replay_states[i], t, &v);
                    push_captured_overlay_value(
                        &mut capture.tracks,
                        &mut capture.indices,
                        i,
                        t,
                        prior_time,
                        &current[i],
                        next_time,
                        &v,
                    );
                }
                for sample in &capture.scheduled {
                    let (i, t) = (sample.overlay_index, sample.target);
                    if (i >= count && i < wrapper_start)
                        || scheduled_overlay_clock(sample, seconds) > sample.end_seconds
                    {
                        continue;
                    }
                    let value = overlay_state_update_value(&replay_states[i], t);
                    push_captured_overlay_value(
                        &mut capture.tracks,
                        &mut capture.indices,
                        i,
                        t,
                        prior_time,
                        &current[i],
                        next_time,
                        &value,
                    );
                }
                const REPLAY_TRANSFORM_TRACK_MASK: u128 = {
                    use Target as T;
                    (1_u128 << T::Zoom as usize)
                        | (1_u128 << T::X as usize)
                        | (1_u128 << T::Y as usize)
                        | (1_u128 << T::Z as usize)
                        | (1_u128 << T::RotationX as usize)
                        | (1_u128 << T::RotationZ as usize)
                        | (1_u128 << T::RotationY as usize)
                        | (1_u128 << T::ZoomX as usize)
                        | (1_u128 << T::ZoomY as usize)
                        | (1_u128 << T::ZoomZ as usize)
                        | (1_u128 << T::SkewX as usize)
                        | (1_u128 << T::SkewY as usize)
                };
                for track in &mut capture.tracks {
                    let i = track.overlay_index;
                    let t = track.target;
                    if (i >= count && i < wrapper_start)
                        || (REPLAY_TRANSFORM_TRACK_MASK & (1_u128 << t as usize)) == 0
                    {
                        continue;
                    }
                    let value = overlay_state_update_value(&replay_states[i], t);
                    crate::frame_capture::push_existing_track_value(
                        track,
                        prior_time,
                        &current[i],
                        next_time,
                        &value,
                    );
                }
                let music = self.update_music_seconds(seconds, context)?;
                self.actors
                    .chronological_read_many(
                        &mut self.vm,
                        &values,
                        Query::Motion([music, next_beat], true),
                        &mut motions,
                    )
                    .map_err(|e| e.to_string())?;
                for (i, motion) in motions.iter().enumerate() {
                    let &Answer::Motion(time, spin) = motion else {
                        unreachable!()
                    };
                    if let Some(clock) = time {
                        let clock = current[i]
                            .effect_time
                            .filter(|[at, units]| {
                                (units + (clock[0] - at)).to_bits() == clock[1].to_bits()
                            })
                            .unwrap_or(clock);
                        let v = Update::Vec2(clock);
                        set_overlay_state_update_value(
                            &mut replay_states[i],
                            Target::EffectTime,
                            &v,
                        );
                        push(
                            &mut capture,
                            i,
                            Target::EffectTime,
                            prior_time,
                            &current[i],
                            next_time,
                            &v,
                        );
                    }
                    if let Some(rotation) = spin {
                        for player in 0..LUA_PLAYERS {
                            if player_indices[player] == Some(i) {
                                masks[player] |= (1 << 3) | (1 << 4) | (1 << 5);
                            }
                        }
                        for (t, angle) in [Target::RotationX, Target::RotationY, Target::RotationZ]
                            .into_iter()
                            .zip(rotation)
                        {
                            let v = Update::F32(angle);
                            set_overlay_state_update_value(&mut replay_states[i], t, &v);
                            if !overlay_state_matches_update_value(&current[i], t, &v) {
                                push(&mut capture, i, t, prior_time, &current[i], next_time, &v);
                            }
                        }
                    }
                }
                let mut next_players = self.update_players(&access, &players)?;
                for player in 0..LUA_PLAYERS {
                    masks[player] |= next_masks[player];
                    if let Some(i) = player_indices[player] {
                        crate::perframe::sample_player_pose(
                            &mut next_players[player],
                            &replay_states[i],
                            Some(masks[player]),
                        );
                    }
                }
                sample_beats.push(next_beat);
                sample_seconds.push((seconds * rate) as f32);
                player_samples.push(next_players);
                player_step_samples.push(player_steps);
                current_speed_samples.push(self.current_speedmods().map_err(|e| e.to_string())?);
                let frame_options = options
                    .sample_resolved(&mut self.vm)
                    .map_err(|e| e.to_string())?;
                mod_samples.push(frame_options.values);
                resolved_mod_samples.push(frame_options.resolved);
                mod_speed_samples.push(
                    options
                        .sample(&mut self.vm, true)
                        .map_err(|e| e.to_string())?,
                );
                column_samples.push(self.read_song_note_column_transform_samples()?);
                self.capture_song_column_splines(&mut splines, (seconds * rate) as f32)?;
                self.capture_update_fields(
                    tracked,
                    tracked_values,
                    prior_field,
                    [music, next_beat],
                    &mut field_bytes,
                )?;
                prior_field = music;
                let mut render_message = None;
                for &(tracked_index, i) in &render_states {
                    let next = replay_states[i];
                    let prior =
                        if matches!(tracked.actors[tracked_index].target, Tracked::Player(_)) {
                            // Player motion is already sampled into modifier eases.
                            // Capture the remaining actor state without applying that
                            // motion a second time during baked playback.
                            State {
                                x: next.x,
                                y: next.y,
                                z: next.z,
                                rot_x_deg: next.rot_x_deg,
                                rot_y_deg: next.rot_y_deg,
                                rot_z_deg: next.rot_z_deg,
                                zoom: next.zoom,
                                zoom_x: next.zoom_x,
                                zoom_y: next.zoom_y,
                                zoom_z: next.zoom_z,
                                skew_x: next.skew_x,
                                skew_y: next.skew_y,
                                ..current[i]
                            }
                        } else {
                            current[i]
                        };
                    if let Some((_, delta)) =
                        crate::overlay_delta_pair_from_states(prior, prior, next)
                    {
                        let message = render_message
                            .get_or_insert_with(|| format!("__songlua_layer_frame_{frame}"));
                        tracked.actors[tracked_index].actor.message_commands.push(
                            crate::SongLuaOverlayMessageCommand {
                                frame_advance: 0.,
                                message: message.clone(),
                                blocks: vec![crate::SongLuaOverlayCommandBlock {
                                    progress: None,
                                    queued: false,
                                    start: 0.,
                                    duration: 0.,
                                    easing: None,
                                    opt1: None,
                                    opt2: None,
                                    delta,
                                }],
                            },
                        );
                    }
                }
                if let Some(message) = render_message {
                    broadcasts.push((next_beat, message, true));
                }
                std::mem::swap(&mut current, &mut replay_states);
                beat = next_beat;
            }
            let fallback_bpms = [(0., song_display_bps(context) * 60.)];
            let bpms = if context.song_timing_bpms.is_empty() {
                fallback_bpms.as_slice()
            } else {
                &context.song_timing_bpms
            };
            let use_mod_clock = context
                .player_timing
                .iter()
                .flatten()
                .all(|t| t.matches_bpm_clock(bpms));
            let (eases, column_transforms) = finish_samples(
                context,
                end,
                origin,
                use_mod_clock,
                &sample_beats,
                &sample_seconds,
                &player_samples,
                &player_step_samples,
                &current_speed_samples,
                &mod_samples,
                &mod_speed_samples,
                &resolved_mod_samples,
                &column_samples,
                &baseline_players,
                &baseline_mods,
            );
            let wrappers = self
                .actors
                .finish_song_wrapper_capture(&mut self.vm, screen);
            self.append_update_wrapper_rows(overlays, &values, &wrappers)?;
            let mut tracks = capture.finish();
            tracks.retain_mut(|t| {
                if t.overlay_index < count {
                    true
                } else if t.overlay_index >= wrapper_start {
                    t.overlay_index = count + t.overlay_index - wrapper_start;
                    true
                } else {
                    false
                }
            });
            for (i, samples) in texts {
                if let Kind::BitmapText {
                    text_changes,
                    text_changes_in_seconds,
                    ..
                } = &mut overlays.actors[i].actor.kind
                {
                    *text_changes = samples.into();
                    *text_changes_in_seconds = context.song_timing.is_some();
                }
            }
            let mut stateful = self
                .song_replay_messages(screen)
                .ok_or("missing song replay messages")?;
            let remap = |i: usize| {
                if i < count {
                    Some(i)
                } else if i >= wrapper_start && i < wrapper_start + wrappers.len() {
                    Some(count + i - wrapper_start)
                } else {
                    None
                }
            };
            for capture in &mut stateful {
                capture.overlay_targets.retain_mut(|(i, _)| {
                    if let Some(n) = remap(*i) {
                        *i = n;
                        true
                    } else {
                        false
                    }
                });
                capture.writes.retain_mut(|w| {
                    if let Some(n) = remap(w.overlay_index) {
                        w.overlay_index = n;
                        true
                    } else {
                        false
                    }
                });
            }
            stateful.retain(|c| !c.overlay_targets.is_empty() || !c.writes.is_empty());
            let mut runtime_broadcasts = self.actors.take_song_broadcasts(&mut self.vm);
            runtime_broadcasts.extend(broadcasts);
            let replay = self
                .capture_song_tween_replay(screen)
                .ok_or("missing song tween progress")?;
            let advances = self.actors.song_message_advances(&mut self.vm, screen);
            for (i, row) in overlays.actors.iter_mut().enumerate() {
                for command in &mut row.actor.message_commands {
                    for ((index, name), advance) in &advances {
                        if remap(*index) == Some(i) && *name == command.message {
                            command.frame_advance = *advance;
                        }
                    }
                }
                let value = self
                    .song_overlay_actor_value(row)
                    .map_err(|e| e.to_string())?;
                if let Value::Table(id) = value
                    && let (Some(progress), Some(startup)) =
                        (replay.get(&id), activation.tweens.get(&id))
                    && let Some(command) = row
                        .actor
                        .message_commands
                        .iter_mut()
                        .find(|c| c.message == "__songlua_actor_startup")
                {
                    progress.apply_startup_progress(&mut command.blocks, startup);
                }
            }
            sound_events.extend(self.take_prepared_sounds());
            judgment_textures.extend(self.take_judgment_textures());
            sprite_textures.extend(
                self.take_sprite_textures()
                    .into_iter()
                    .map(|(id, v)| (id as usize, v)),
            );
            self.end_actor_capture();
            #[cfg(feature = "test-support")]
            let overlay_writes = self.actors.take_song_observed_writes(&mut self.vm, screen);
            self.actors.end_song_update_capture(&mut self.vm, screen);
            Ok(SongUpdateOutput {
                eases,
                overlay_tracks: tracks,
                #[cfg(feature = "test-support")]
                overlay_writes,
                column_transforms,
                stateful_messages: stateful,
                broadcasts: runtime_broadcasts,
                column_splines: splines.finish()?,
                ..Default::default()
            })
        })();
        options.release(&mut self.vm).map_err(|e| e.to_string())?;
        result
    }
    fn update_pose(&self, value: Value, state: &mut State) {
        self.actors.apply_song_replay_pose(&self.vm, value, state);
    }
    fn update_motion(
        &mut self,
        value: Value,
        clock: [f32; 2],
        include_spin: bool,
    ) -> Result<MotionSample, String> {
        let Answer::Motion(time, spin) = self
            .actors
            .chronological_read(&mut self.vm, value, Query::Motion(clock, include_spin))
            .map_err(|e| e.to_string())?
        else {
            unreachable!()
        };
        Ok((time, spin))
    }
    fn update_masks(
        &mut self,
        players: &[Option<Value>; LUA_PLAYERS],
    ) -> Result<[u16; LUA_PLAYERS], String> {
        let mut out = [0; LUA_PLAYERS];
        for (i, v) in players.iter().enumerate() {
            if let Some(v) = v {
                let Answer::Mask(mask) = self
                    .actors
                    .chronological_read(&mut self.vm, *v, Query::Mask)
                    .map_err(|e| e.to_string())?
                else {
                    unreachable!()
                };
                out[i] = mask;
            }
        }
        Ok(out)
    }
    fn update_players(
        &mut self,
        access: &Access,
        players: &[Option<Value>; LUA_PLAYERS],
    ) -> Result<[Player; LUA_PLAYERS], String> {
        let mut out = [Player::default(); LUA_PLAYERS];
        for (i, v) in players.iter().enumerate() {
            if let Some(v) = v {
                out[i] = access.player(&mut self.vm, *v).map_err(|e| e.to_string())?;
                let mut state = State::default();
                if self.actors.apply_song_replay_pose(&self.vm, *v, &mut state) {
                    crate::perframe::sample_player_pose(&mut out[i], &state, None);
                }
            }
        }
        Ok(out)
    }
    fn restore_update_messages(
        &mut self,
        access: &Access,
        values: &[Value],
        states: &[State],
        started: &[usize],
    ) -> Result<(), String> {
        for &i in started {
            if let (Some(&v), Some(&s)) = (values.get(i), states.get(i)) {
                access
                    .write_frame(&mut self.vm, v, s)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    fn append_update_wrappers(
        &mut self,
        screen: ActorScene,
        values: &mut RootedValues,
        states: &mut [&mut Vec<State>],
    ) -> Result<(), String> {
        for (_, id, state) in self.actors.new_song_wrappers(&mut self.vm, screen) {
            values.push(&mut self.vm, Value::Table(id))?;
            for rows in states.iter_mut() {
                rows.push(state);
            }
        }
        Ok(())
    }
    fn capture_update_fields(
        &mut self,
        tracked: &mut SongTrackedActors,
        values: &[Value],
        prior: f32,
        clock: [f32; 2],
        bytes: &mut usize,
    ) -> Result<(), String> {
        for (row, &value) in tracked.actors.iter_mut().zip(values) {
            if matches!(
                row.target,
                Tracked::PlayerJudgment(_) | Tracked::PlayerCombo(_)
            ) {
                let Answer::Hud(states) = self
                    .actors
                    .chronological_read(&mut self.vm, value, Query::Hud(clock))
                    .map_err(|e| e.to_string())?
                else {
                    unreachable!()
                };
                append_wrapper_frame(
                    &mut row.actor.player_wrapper_frames,
                    states,
                    prior,
                    clock,
                    bytes,
                )?;
                continue;
            }
            if !matches!(row.target, Tracked::Player(_)) {
                continue;
            }
            let Answer::Field(field_states, player_states) = self
                .actors
                .chronological_read(&mut self.vm, value, Query::Field(clock))
                .map_err(|e| e.to_string())?
            else {
                unreachable!()
            };
            if let Some(states) = field_states {
                append_wrapper_frame(
                    &mut row.actor.note_field_frames,
                    states,
                    prior,
                    clock,
                    bytes,
                )?;
            }
            append_wrapper_frame(
                &mut row.actor.player_wrapper_frames,
                player_states,
                prior,
                clock,
                bytes,
            )?;
        }
        Ok(())
    }
    fn append_update_wrapper_rows<S, V, A>(
        &mut self,
        overlays: &mut SongOverlayActors<Kind<S, V, A>>,
        values: &[Value],
        wrappers: &[(TableId, TableId, State)],
    ) -> Result<(), String> {
        let mut indices = HashMap::new();
        for (i, row) in overlays.actors.iter().enumerate() {
            let value = self
                .song_overlay_actor_value(row)
                .map_err(|e| e.to_string())?;
            let Value::Table(id) = value else {
                unreachable!()
            };
            indices.insert(id, i);
        }
        let owner = overlays.owner.ok_or("released song overlay batch")?;
        let Value::Table(array) = self.vm.rooted(owner).map_err(|e| e.to_string())? else {
            unreachable!()
        };
        for &(owner_id, id, initial_state) in wrappers {
            let Some(&mut_index) = indices.get(&owner_id) else {
                return Err("Runtime wrapper owner has no compiled overlay".into());
            };
            let mut inner = mut_index;
            while let Some(parent) = overlays.actors[inner].actor.parent_index {
                if !matches!(overlays.actors[parent].actor.kind, Kind::WrapperState) {
                    break;
                }
                let value = self
                    .song_overlay_actor_value(&overlays.actors[parent])
                    .map_err(|e| e.to_string())?;
                let Value::Table(value) = value else {
                    unreachable!()
                };
                let key = self
                    .vm
                    .intern_static(b"__songlua_parent")
                    .map_err(|e| e.to_string())?;
                let mut raw = self
                    .vm
                    .raw_table_get(value, key)
                    .map_err(|e| e.to_string())?;
                if raw == Value::Nil {
                    raw = self
                        .actors
                        .wrapper_parent(&mut self.vm, value)
                        .map_or(Value::Nil, Value::Table);
                }
                if raw != Value::Nil && !matches!(raw, Value::Table(_)) {
                    return Err("wrapper parent: table expected".into());
                }
                if raw != Value::Table(owner_id) {
                    break;
                }
                inner = parent;
            }
            let parent_index = overlays.actors[inner].actor.parent_index;
            let i = overlays.actors.len();
            overlays.actors[inner].actor.parent_index = Some(i);
            self.vm
                .raw_table_set(array, Value::Number((i + 1) as f64), Value::Table(id))
                .map_err(|e| e.to_string())?;
            indices.insert(id, i);
            overlays.actors.push(SongOverlayActor {
                actor: crate::SongLuaOverlayActor {
                    kind: Kind::WrapperState,
                    name: None,
                    parent_index,
                    initial_state,
                    message_commands: Vec::new(),
                },
                message_sounds: Vec::new(),
                owner,
                slot: i + 1,
            });
        }
        let _ = values;
        Ok(())
    }
    fn update_text_if_changed(
        &mut self,
        actor: Value,
        current: &str,
    ) -> Result<Option<String>, String> {
        if let Value::Table(tid) = actor {
            let key = self.vm.intern_static(b"Text").map_err(|e| e.to_string())?;
            if let Value::String(id) = self.vm.raw_table_get(tid, key).map_err(|e| e.to_string())? {
                let bytes = self.vm.string_bytes(id).unwrap();
                if bytes == current.as_bytes() {
                    return Ok(None);
                }
                return String::from_utf8(bytes.to_vec())
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
        }
        let globals = self.compiler_globals()?;
        let read = self
            .vm
            .new_host_function(
                |call| {
                    let value = super::field(call, call.captures()[0], "Text")?;
                    let id = call
                        .coerce_string(value)?
                        .ok_or_else(|| call.error(b"text: string expected"))?;
                    call.push(Value::String(id))
                },
                &[actor, globals],
            )
            .map_err(|e| e.to_string())?;
        let Value::String(id) = self.vm.call(read, &[]).map_err(|e| e.to_string())?[0] else {
            unreachable!()
        };
        let bytes = self.vm.string_bytes(id).unwrap();
        if bytes == current.as_bytes() {
            return Ok(None);
        }
        String::from_utf8(bytes.to_vec())
            .map(Some)
            .map_err(|e| e.to_string())
    }
    fn update_music_seconds(
        &mut self,
        seconds: f64,
        context: &SongLuaCompileContext,
    ) -> Result<f32, String> {
        Ok((seconds * f64::from(song_music_rate(context))) as f32
            + self
                .clock
                .timing
                .as_ref()
                .map_or(0., |t| t.get_time_for_beat_exact(0.)))
    }
    #[allow(clippy::too_many_arguments)]
    fn call_song_update_frame(
        &mut self,
        scene: (ActorScene, Value),
        frame: usize,
        beat: f64,
        seconds: f64,
        delta_beats: f32,
        delta: f64,
        option_deltas: Option<[f32; LUA_PLAYERS + 1]>,
    ) -> Result<(), String> {
        let (screen, root) = scene;
        let globals = self.compiler_globals()?;
        let runtime = self.compiler_table_field(globals, SONG_LUA_RUNTIME_KEY)?;
        if !matches!(runtime, Value::Table(_)) {
            return Err("song runtime: table expected".into());
        }
        if let Value::Table(rt) = runtime
            && self.clock.timing.is_some()
        {
            let k_beat = self
                .vm
                .intern_static(BEAT.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_sec = self
                .vm
                .intern_static(SECONDS.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_dbeat = self
                .vm
                .intern_static(DELTA_BEAT.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_dsec = self
                .vm
                .intern_static(DELTA_SECONDS.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_rate = self
                .vm
                .intern_static(RATE.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_bps = self
                .vm
                .intern_static(BPS.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_freeze = self
                .vm
                .intern_static(FREEZE.as_bytes())
                .map_err(|e| e.to_string())?;
            let k_delay = self
                .vm
                .intern_static(DELAY.as_bytes())
                .map_err(|e| e.to_string())?;
            // Existing non-nil fields bypass both __index and __newindex in Lua 5.1.
            if let (
                Value::Number(p_beat),
                Value::Number(p_sec),
                Value::Number(p_dbeat),
                Value::Number(p_dsec),
                Value::Number(rate),
                Value::Number(_),
                Value::Boolean(_),
                Value::Boolean(_),
            ) = (
                self.vm
                    .raw_table_get(rt, k_beat)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_sec)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_dbeat)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_dsec)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_rate)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_bps)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_freeze)
                    .map_err(|e| e.to_string())?,
                self.vm
                    .raw_table_get(rt, k_delay)
                    .map_err(|e| e.to_string())?,
            ) {
                let prior = (p_beat as f32, p_sec as f32);
                let prior_delta = (p_dbeat as f32, p_dsec as f32);
                let timing = self.clock.timing.as_ref().unwrap();
                let position = timing.get_song_position(
                    (seconds * f64::from(rate as f32)) as f32 + timing.get_time_for_beat_exact(0.),
                );
                let pin = self.vm.pin(runtime).map_err(|e| e.to_string())?;
                let result = (|| {
                    self.vm
                        .raw_table_set(rt, k_beat, Value::Number(beat))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_sec, Value::Number(seconds))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_dbeat, Value::Number(f64::from(delta_beats)))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_dsec, Value::Number(f64::from(delta as f32)))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_bps, Value::Number(f64::from(position.bpm / 60.)))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_freeze, Value::Boolean(position.is_in_freeze))
                        .map_err(|e| e.to_string())?;
                    self.vm
                        .raw_table_set(rt, k_delay, Value::Boolean(position.is_in_delay))
                        .map_err(|e| e.to_string())?;
                    self.advance_options(seconds, option_deltas)
                        .map_err(|e| e.to_string())?;
                    let result = self
                        .actors
                        .advance_compiler_replay(
                            &mut self.vm,
                            screen,
                            root,
                            frame,
                            delta,
                            self.catalog,
                        )
                        .and_then(|_| {
                            self.actors.compiler_read(
                                &mut self.vm,
                                root,
                                actors::compiler::Query::Draw,
                            )
                        })
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                    let cur_rt = self
                        .vm
                        .get_global(SONG_LUA_RUNTIME_KEY.as_bytes())
                        .map_err(|e| e.to_string())?;
                    if cur_rt == Value::Table(rt)
                        && self
                            .vm
                            .raw_table_get(rt, k_beat)
                            .map_err(|e| e.to_string())?
                            != Value::Nil
                        && self
                            .vm
                            .raw_table_get(rt, k_sec)
                            .map_err(|e| e.to_string())?
                            != Value::Nil
                        && self
                            .vm
                            .raw_table_get(rt, k_dbeat)
                            .map_err(|e| e.to_string())?
                            != Value::Nil
                        && self
                            .vm
                            .raw_table_get(rt, k_dsec)
                            .map_err(|e| e.to_string())?
                            != Value::Nil
                    {
                        self.vm
                            .raw_table_set(rt, k_beat, Value::Number(f64::from(prior.0)))
                            .map_err(|e| e.to_string())?;
                        self.vm
                            .raw_table_set(rt, k_sec, Value::Number(f64::from(prior.1)))
                            .map_err(|e| e.to_string())?;
                        self.vm
                            .raw_table_set(rt, k_dbeat, Value::Number(f64::from(prior_delta.0)))
                            .map_err(|e| e.to_string())?;
                        self.vm
                            .raw_table_set(rt, k_dsec, Value::Number(f64::from(prior_delta.1)))
                            .map_err(|e| e.to_string())?;
                    } else {
                        self.set_values(prior.0, prior.1)
                            .map_err(|e| e.to_string())?;
                        self.set_delta_values(prior_delta.0, prior_delta.1)
                            .map_err(|e| e.to_string())?;
                    }
                    result
                })();
                self.vm.unpin(pin).map_err(|e| e.to_string())?;
                return result;
            }
        }
        let prior = self.values().map_err(|e| e.to_string())?;
        let prior_delta = self.delta_values().map_err(|e| e.to_string())?;
        self.set_beat(beat as f32).map_err(|e| e.to_string())?;
        self.set_delta_values(delta_beats, delta as f32)
            .map_err(|e| e.to_string())?;
        let pin = self.vm.pin(runtime).map_err(|e| e.to_string())?;
        let result = (|| {
            let function =
                self.vm
                    .new_host_function_with_data(
                        |call| {
                            let (beat, seconds, clock) = call
                                .function_data::<(f64, f64, Arc<Clock>)>()
                                .unwrap()
                                .clone();
                            let runtime = call.captures()[0];
                            for (key, value) in [
                                (BEAT, Value::Number(beat)),
                                (SECONDS, Value::Number(seconds)),
                            ] {
                                let key = call.try_intern(key.as_bytes())?;
                                call.table_set(runtime, key, value)?;
                            }
                            if let Some(clock) = &clock.timing {
                                let value = field(call, runtime, RATE)?;
                                let rate = {
                                    let mut stack = call.native_stack()?;
                                    stack.push(value)?;
                                    stack.to_number(-1).ok_or_else(|| {
                                        stack.error(b"music rate: number expected")
                                    })? as f32
                                };
                                let position = clock.get_song_position(
                                    (seconds * f64::from(rate)) as f32
                                        + clock.get_time_for_beat_exact(0.),
                                );
                                for (key, value) in [
                                    (BPS, Value::Number(f64::from(position.bpm / 60.))),
                                    (FREEZE, Value::Boolean(position.is_in_freeze)),
                                    (DELAY, Value::Boolean(position.is_in_delay)),
                                ] {
                                    let key = call.try_intern(key.as_bytes())?;
                                    call.table_set(runtime, key, value)?;
                                }
                            }
                            Ok(())
                        },
                        &[runtime],
                        (beat, seconds, self.clock.clone()),
                    )
                    .map_err(|e| e.to_string())?;
            self.vm.call(function, &[]).map_err(|e| e.to_string())?;
            self.advance_options(seconds, option_deltas)
                .map_err(|e| e.to_string())?;
            let result = self
                .actors
                .advance_compiler_replay(&mut self.vm, screen, root, frame, delta, self.catalog)
                .and_then(|_| {
                    self.actors
                        .compiler_read(&mut self.vm, root, actors::compiler::Query::Draw)
                })
                .map(|_| ())
                .map_err(|e| e.to_string());
            self.set_values(prior.0, prior.1)
                .map_err(|e| e.to_string())?;
            self.set_delta_values(prior_delta.0, prior_delta.1)
                .map_err(|e| e.to_string())?;
            result
        })();
        self.vm.unpin(pin).map_err(|e| e.to_string())?;
        result
    }
}

fn speedmod_parts(speed: ScrollSpeedSetting) -> (&'static str, f32) {
    match speed {
        ScrollSpeedSetting::XMod(value) => ("xmod", value),
        ScrollSpeedSetting::CMod(value) => ("cmod", value),
        ScrollSpeedSetting::MMod(value) => ("mmod", value),
    }
}

/// Native ScrollSpeed, ScrollBPM, TimeSpacing and MaxScrollBPM approach
/// independently. Capture their already-resolved Current mode instead of
/// asking gameplay's single speed setting to approach a Song target mode.
fn push_current_speed_window(
    out: &mut Vec<SongLuaEaseWindow>,
    last: &mut Option<usize>,
    player: usize,
    [start, end]: [f32; 2],
    unit: SongLuaTimeUnit,
    from: ScrollSpeedSetting,
    to: ScrollSpeedSetting,
) {
    let (key, from) = speedmod_parts(from);
    let (next_key, next) = speedmod_parts(to);
    // A mode switch takes effect at the next sample, never partway through
    // the preceding frame (and never by blending BPM with a multiplier).
    let to = if key == next_key { next } else { from };
    if let Some(previous) = last.and_then(|index| out.get_mut(index))
        && previous.start + previous.limit == start
        && matches!(&previous.target, SongLuaEaseTarget::Mod(name) if name == key)
        && previous.from == from
        && previous.to == from
        && from == to
    {
        previous.limit = end - previous.start;
        return;
    }
    *last = Some(out.len());
    out.push(SongLuaEaseWindow {
        approach_speed: None,
        unit,
        start,
        limit: end - start,
        span_mode: SongLuaSpanMode::Len,
        from,
        to,
        target: SongLuaEaseTarget::Mod(key.to_owned()),
        easing: Some("linear".to_owned()),
        player: Some(player as u8 + 1),
        sustain: None,
        opt1: None,
        opt2: None,
    });
}

#[allow(clippy::too_many_arguments)]
fn finish_samples<M: crate::perframe::ModState>(
    context: &SongLuaCompileContext,
    end: f32,
    origin: Option<f32>,
    use_mod_clock: bool,
    sample_beats: &[f32],
    sample_seconds: &[f32],
    player_samples: &[[Player; LUA_PLAYERS]],
    player_step_samples: &[[u128; LUA_PLAYERS]],
    current_speed_samples: &[[ScrollSpeedSetting; LUA_PLAYERS]],
    mod_samples: &[[M; LUA_PLAYERS]],
    mod_speed_samples: &[[M; LUA_PLAYERS]],
    resolved_mod_samples: &[[bool; LUA_PLAYERS]],
    column_samples: &[Vec<crate::SongLuaColumnTransformSample>],
    baseline_players: &[Player; LUA_PLAYERS],
    baseline_mods: &[M; LUA_PLAYERS],
) -> (Vec<SongLuaEaseWindow>, Vec<SongLuaColumnOffsetWindow>) {
    use crate::append_column_transform_windows_from_samples;
    use crate::perframe::{
        push_perframe_player_targets_with_previous, push_update_mod_targets_with_key,
    };
    let mut eases = Vec::new();
    let mut column_transforms = Vec::new();
    let mut last_mod_windows = BTreeMap::new();
    let mut last_mod_lookup_key = (0, String::new());
    let mut last_speed_windows = [None; LUA_PLAYERS];
    // Visual-only callbacks and movies must not pin an otherwise untouched
    // profile speed. Replace target windows only where Current actually moves
    // or differs from a requested target, including a frozen approach of zero.
    let sampled_speed_players = std::array::from_fn(|player| {
        current_speed_samples
            .iter()
            .zip(mod_samples)
            .any(|(speeds, mods)| {
                let current = speeds[player];
                let (key, value) = speedmod_parts(current);
                current != current_speed_samples[0][player]
                    || ["xmod", "cmod", "mmod"].into_iter().any(|target| {
                        mods[player]
                            .get(target)
                            .is_some_and(|amount| key != target || *amount != value)
                    })
            })
    });
    for index in 0..sample_beats.len() {
        let seg_start = sample_beats[index];
        let seg_end = sample_beats.get(index + 1).copied().unwrap_or(end);
        // Preserve the last sampled target even when the song ends between
        // reference frames; the gameplay window builder retains its tail.
        let from_mods = &mod_samples[index];
        let to_mods = mod_samples.get(index + 1).unwrap_or(from_mods);
        let (mod_start, mod_end, mod_unit) = if let Some(timing) = &context.song_timing {
            let origin = timing.get_time_for_beat_exact(0.0);
            // Captured clocks already include global calibration. Second
            // windows apply it at the gameplay boundary, so encode these
            // sampled Player, option and column windows in authored seconds
            // first. Absolute wrapper and overlay tracks keep their raw clock.
            let calibration = context.global_offset_seconds * timing.global_offset_rate();
            let authored_second = |second| (second + origin) + calibration;
            let start = authored_second(sample_seconds[index]);
            (
                start,
                sample_seconds
                    .get(index + 1)
                    .copied()
                    .map_or_else(|| start.next_up(), authored_second),
                SongLuaTimeUnit::Second,
            )
        } else if use_mod_clock {
            (
                sample_seconds[index],
                sample_seconds
                    .get(index + 1)
                    .copied()
                    .unwrap_or_else(|| sample_seconds[index].next_up()),
                SongLuaTimeUnit::BeatClock,
            )
        } else {
            (
                seg_start,
                seg_end.max(seg_start.next_up()),
                SongLuaTimeUnit::Beat,
            )
        };
        // Players that retain Song target windows also retain their original
        // mode removal/reentry boundaries in the coalescing cache.
        for (player, mods) in from_mods.iter().enumerate() {
            if sampled_speed_players[player] {
                continue;
            }
            for key in ["xmod", "cmod", "mmod"] {
                if mods.get(key).is_none() {
                    last_mod_lookup_key.0 = player;
                    last_mod_lookup_key.1.clear();
                    last_mod_lookup_key.1.push_str(key);
                    last_mod_windows.remove(&last_mod_lookup_key);
                }
            }
        }
        push_update_mod_targets_with_key(
            &mut eases,
            mod_start,
            mod_end,
            from_mods,
            to_mods,
            baseline_mods,
            &mod_speed_samples[index],
            mod_speed_samples.get(index + 1),
            &mut last_mod_windows,
            &mut last_mod_lookup_key,
            // Keep the update clock: narrowing to a beat and converting back
            // can move a step target past its own frame's timestamp.
            mod_unit,
            sampled_speed_players,
            resolved_mod_samples[index],
        );
        let speeds = current_speed_samples[index];
        let next_speeds = current_speed_samples
            .get(index + 1)
            .copied()
            .unwrap_or(speeds);
        for player in 0..LUA_PLAYERS {
            if !sampled_speed_players[player] {
                continue;
            }
            let following = if resolved_mod_samples[index][player]
                || resolved_mod_samples
                    .get(index + 1)
                    .is_some_and(|resolved| resolved[player])
            {
                speeds[player]
            } else {
                next_speeds[player]
            };
            push_current_speed_window(
                &mut eases,
                &mut last_speed_windows[player],
                player,
                [mod_start, mod_end],
                mod_unit,
                speeds[player],
                following,
            );
        }
        let (frame_start, frame_end, frame_unit) = if origin.is_some() {
            (mod_start, mod_end, SongLuaTimeUnit::Second)
        } else {
            // Actor::UpdateTweening uses seconds regardless of split chart
            // timing. A rounded beat/time round trip can move a captured pose
            // past its own frame and interpolate towards the following pose.
            (
                sample_seconds[index],
                sample_seconds
                    .get(index + 1)
                    .copied()
                    .unwrap_or_else(|| sample_seconds[index].next_up()),
                SongLuaTimeUnit::BeatClock,
            )
        };
        if frame_end <= frame_start {
            continue;
        }
        let from_players = player_samples[index];
        let to_players = player_samples
            .get(index + 1)
            .copied()
            .unwrap_or(from_players);
        let first_player_window = eases.len();
        push_perframe_player_targets_with_previous(
            &mut eases,
            frame_start,
            frame_end,
            &from_players,
            &to_players,
            baseline_players,
            index
                .checked_sub(1)
                .map(|previous| &player_samples[previous]),
        );
        for window in &mut eases[first_player_window..] {
            window.unit = frame_unit;
            let Some(steps) = player_step_samples.get(index + 1) else {
                continue;
            };
            let target = match window.target {
                SongLuaEaseTarget::PlayerX => Target::X,
                SongLuaEaseTarget::PlayerY => Target::Y,
                SongLuaEaseTarget::PlayerZ => Target::Z,
                SongLuaEaseTarget::PlayerRotationX => Target::RotationX,
                SongLuaEaseTarget::PlayerRotationY => Target::RotationY,
                SongLuaEaseTarget::PlayerRotationZ => Target::RotationZ,
                SongLuaEaseTarget::PlayerZoomX => Target::ZoomX,
                SongLuaEaseTarget::PlayerZoomY => Target::ZoomY,
                SongLuaEaseTarget::PlayerZoomZ => Target::ZoomZ,
                SongLuaEaseTarget::PlayerSkewX => Target::SkewX,
                SongLuaEaseTarget::PlayerSkewY => Target::SkewY,
                _ => continue,
            };
            let mut mask = 1_u128 << target as usize;
            if matches!(target, Target::ZoomX | Target::ZoomY | Target::ZoomZ) {
                mask |= 1_u128 << Target::Zoom as usize;
            }
            let player = usize::from(window.player.expect("player transform window") - 1);
            if steps[player] & mask != 0 {
                // Do not interpolate towards a setter that has not run yet.
                // The following window starts at its actual captured value.
                window.to = window.from;
            }
        }
        let from_columns = &column_samples[index];
        let to_columns = column_samples.get(index + 1).unwrap_or(from_columns);
        append_column_transform_windows_from_samples(
            &mut column_transforms,
            from_columns,
            to_columns,
            SongLuaColumnOffsetBuildParams {
                unit: frame_unit,
                start: frame_start,
                limit: frame_end - frame_start,
                span_mode: SongLuaSpanMode::Len,
                easing: None,
                sustain: None,
                opt1: None,
                opt2: None,
            },
        );
    }
    (eases, column_transforms)
}

/// Record a wrapper pose only when it changes. A hold sample at `prior` keeps
/// the previous pose until the change, so playback interpolation stays exact.
fn append_wrapper_frame(
    frames: &mut Vec<crate::SongLuaNoteFieldFrame>,
    states: Vec<State>,
    prior: f32,
    clock: [f32; 2],
    bytes: &mut usize,
) -> Result<(), String> {
    if (states.is_empty() && frames.is_empty())
        || frames.last().is_some_and(|f| f.wrappers.as_ref() == states)
    {
        return Ok(());
    }
    let additional = states.len() * std::mem::size_of::<State>()
        + 2 * std::mem::size_of::<crate::SongLuaNoteFieldFrame>();
    *bytes = bytes.saturating_add(additional);
    if *bytes > 256 * 1024 * 1024 {
        return Err("Wrapper capture exceeds 256 MiB".into());
    }
    if let Some(previous) = frames.last().filter(|f| f.second < prior) {
        frames.push(crate::SongLuaNoteFieldFrame {
            second: prior,
            wrappers: previous.wrappers.clone(),
        });
    }
    frames.push(crate::SongLuaNoteFieldFrame {
        second: clock[0],
        wrappers: states.into(),
    });
    Ok(())
}
