use crate::explosions::{ExplosionComposeRequest, ExplosionRotation, compose_explosion_layers};
use crate::field_frame::PreparedLaneEffects;
use crate::lanes::Lanes;
use crate::{
    ColumnFeedbackRequest, ModelMeshCache, NotefieldComposeRequest, PreparedNotefield,
    ReceptorDrawRequest, ReceptorPress, compose_column_feedback, compose_receptor_draws,
    receptor_row_center,
};
#[cfg(test)]
use crate::{gameplay_visual_effect_params, visual_confusion_rotation_deg};
#[cfg(test)]
use deadlib_present::actors::FlatSprite;
use deadlib_present::actors::{FlatDraw, SpriteSource};
use deadsync_core::input::MAX_COLS;
use deadsync_core::note::NoteType;
use deadsync_gameplay::{
    ActiveColumnFlash, ActiveHold, ActiveMineExplosion, ActiveTapExplosion, ColumnCue,
    GameplayProfileData, GameplayRuntimeState, hold_explosion_active,
};
use deadsync_noteskin::{HoldEmitter, NoteskinSlot, actor::MAX_HOLD_FLASHES};
#[cfg(test)]
use deadsync_noteskin::{ReceptorIdleGlow, ReceptorReverseBehavior};
#[cfg(test)]
use std::sync::Arc;

// ITGmania draws each Pump pad center-first so overlapping inner and outer
// panels layer above it symmetrically.
const PUMP_SINGLE_DRAW_ORDER: [usize; 5] = [2, 1, 3, 0, 4];
const PUMP_DOUBLE_DRAW_ORDER: [usize; 10] = [2, 1, 3, 0, 4, 7, 6, 8, 5, 9];

#[inline(always)]
const fn column_draw_col(num_cols: usize, draw_index: usize) -> usize {
    match num_cols {
        5 => PUMP_SINGLE_DRAW_ORDER[draw_index],
        10 => PUMP_DOUBLE_DRAW_ORDER[draw_index],
        _ => draw_index,
    }
}

/// Dynamic receptor state for one local notefield lane.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldLaneFeedback<'a> {
    pub active_hold: Option<&'a ActiveHold>,
    pub receptor_bop_zoom: f32,
    pub receptor_press_visual: Option<(f32, f32)>,
    pub hold_emitter: &'a HoldEmitterState,
}

impl Default for NotefieldLaneFeedback<'_> {
    fn default() -> Self {
        Self {
            active_hold: None,
            receptor_bop_zoom: 0.0,
            receptor_press_visual: None,
            hold_emitter: &HoldEmitterState::IDLE,
        }
    }
}

/// Song-lifetime hold feedback state. Fixed storage, no allocations or asset
/// work; even after a long frame, update visits at most MAX_HOLD_FLASHES slots.
#[derive(Clone, Copy, Debug)]
pub struct HoldEmitterState {
    pub is_roll: bool,
    showing: bool,
    next_emit_s: Option<f64>,
    next_child: usize,
    last_time_s: f32,
    flashes: [Option<f32>; MAX_HOLD_FLASHES],
}

impl Default for HoldEmitterState {
    fn default() -> Self {
        Self::IDLE
    }
}

impl HoldEmitterState {
    const IDLE: Self = Self {
        is_roll: false,
        showing: false,
        next_emit_s: None,
        next_child: 0,
        last_time_s: 0.0,
        flashes: [None; MAX_HOLD_FLASHES],
    };

    pub fn update<T>(&mut self, now: f32, showing: Option<bool>, emitter: Option<&HoldEmitter<T>>) {
        let Some(emitter) = emitter.filter(|e| {
            e.count > 0
                && e.count <= MAX_HOLD_FLASHES
                && e.interval_s.is_finite()
                && e.interval_s > 0.0
        }) else {
            *self = Self::default();
            return;
        };
        if !now.is_finite() {
            return;
        }
        if now < self.last_time_s {
            *self = Self::default();
        }
        let interval = f64::from(emitter.interval_s);
        if let Some(next) = self.next_emit_s.filter(|next| *next < f64::from(now)) {
            let due = if self.showing {
                ((f64::from(now) - next) / interval).ceil() as usize
            } else {
                1
            };
            // Skip overwritten emissions analytically instead of catching up
            // every queued command after a pause or stalled frame.
            for offset in due.saturating_sub(emitter.count)..due {
                let child = (self.next_child + offset % emitter.count) % emitter.count;
                // ActorFrame updates its commands before its children. A
                // newly flashed child receives the entire frame delta, even
                // when Emit became due partway through that frame.
                self.flashes[child] = Some(self.last_time_s);
            }
            self.next_child = (self.next_child + due % emitter.count) % emitter.count;
            self.next_emit_s = self.showing.then_some(next + due as f64 * interval);
        }
        if let Some(is_roll) = showing {
            if !self.showing || is_roll != self.is_roll {
                // finishtweening on the parent also finishes every child.
                self.flashes.fill(None);
                self.flashes[self.next_child % emitter.count] = Some(now);
                self.next_child = (self.next_child + 1) % emitter.count;
                self.next_emit_s = Some(f64::from(now) + interval);
            }
            self.is_roll = is_roll;
        }
        self.showing = showing.is_some();
        self.last_time_s = now;
        let duration = emitter.flash.animation.duration();
        for flash in &mut self.flashes {
            if flash.is_some_and(|start| now - start > duration) {
                *flash = None;
            }
        }
    }
}

/// Borrowed per-frame feedback emitted around the receptor row.
///
/// The field compositor prepares this view from the current gameplay state.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldFeedbackFrameView<'a> {
    /// Cue columns use chart-global column indices.
    pub column_cues: Option<&'a [ColumnCue]>,
    /// First regular column cue after the current music time.
    pub column_cue_cursor: Option<usize>,
    /// Crossover cue columns use chart-global column indices.
    pub crossover_cues: Option<&'a [ColumnCue]>,
    /// Per-cue fade-in anchors; only the prefix before the cursor is valid.
    pub crossover_cue_entries: Option<&'a [f32]>,
    /// First crossover cue after the current music time.
    pub crossover_cue_cursor: Option<usize>,
    /// Column flashes are ordered by local lane within the prepared player span.
    pub column_flashes: Option<&'a [Option<ActiveColumnFlash>]>,
    /// Tap explosions are ordered by local lane, or absent when no asset can render them.
    pub tap_explosions: Option<&'a [Option<ActiveTapExplosion>]>,
    /// Mine explosions are ordered by local lane, or absent when no asset can render them.
    pub mine_explosions: Option<&'a [Option<ActiveMineExplosion>]>,
    /// Lane feedback is ordered by local lane within the prepared player span.
    pub(crate) lanes: Lanes<NotefieldLaneFeedback<'a>>,
    pub countdown_font: &'static str,
    pub countdown_text_slot: u8,
}

impl<'a> NotefieldFeedbackFrameView<'a> {
    pub(crate) fn from_gameplay<P: GameplayProfileData, O, C, D, S>(
        game: &'a GameplayRuntimeState<P, O, C, D>,
        request: &NotefieldComposeRequest<'_, S>,
        prepared: &PreparedNotefield<'_, S>,
        hold_emitters: &'a mut [HoldEmitterState; MAX_COLS],
        countdown_font: &'static str,
        countdown_text_slot: u8,
    ) -> Self {
        let player = request.geometry.player_idx;
        let settings = &request.settings;
        let skins = &request.noteskin;
        let col_start = prepared.frame_plan.col_start;
        let num_cols = prepared.frame_plan.num_cols;
        let mut frame = Self {
            column_cues: settings.column_cues.then(|| game.column_cues(player)),
            column_cue_cursor: settings.column_cues.then(|| game.column_cue_cursor(player)),
            crossover_cues: settings.crossover_cues.then(|| game.crossover_cues(player)),
            crossover_cue_entries: settings
                .crossover_cues
                .then(|| game.crossover_cue_entries(player)),
            crossover_cue_cursor: settings
                .crossover_cues
                .then(|| game.crossover_cue_cursor(player)),
            column_flashes: settings
                .column_flash
                .then(|| game.column_flashes_for_columns(col_start, num_cols)),
            tap_explosions: skins
                .tap_explosion
                .is_some()
                .then(|| game.tap_explosions_for_columns(col_start, num_cols)),
            mine_explosions: skins
                .mine
                .or(skins.base)
                .is_some_and(|skin| skin.mine_hit_explosion.is_some())
                .then(|| game.mine_explosions_for_columns(col_start, num_cols)),
            lanes: Lanes::empty(),
            countdown_font,
            countdown_text_slot,
        };
        let mut hold_emitters = hold_emitters.iter_mut();
        frame.lanes.fill(num_cols, |local_col| {
            let col = col_start + local_col;
            let active_hold = game.active_hold_for_render(col);
            let showing = active_hold
                .filter(|active| {
                    request
                        .chart
                        .notes
                        .get(active.note_index)
                        .is_some_and(|note| {
                            hold_explosion_active(Some(active), prepared.current_beat, note.beat)
                        })
                })
                .map(|active| matches!(active.note_type, NoteType::Roll));
            let hold_emitter = hold_emitters.next().expect("one emitter per lane");
            let emitter = skins.tap_explosion.and_then(|skin| {
                skin.hold_visuals_for_col(local_col, showing.unwrap_or(hold_emitter.is_roll))
                    .emitter
                    .as_ref()
            });
            hold_emitter.update(request.visual.elapsed_screen_s, showing, emitter);
            let (receptor_bop_zoom, receptor_press_visual) = if settings.hide_targets {
                (0.0, None)
            } else {
                (
                    game.receptor_bop_zoom(col),
                    game.receptor_glow_visual_for_col(col),
                )
            };
            NotefieldLaneFeedback {
                active_hold,
                hold_emitter,
                receptor_bop_zoom,
                receptor_press_visual,
            }
        });
        frame
    }
}

/// Compose cues/flashes, receptor targets and feedback, then tap and mine
/// explosions in the canonical field ordering.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_notefield_feedback<S, F>(
    draws: &mut Vec<FlatDraw>,
    hud_draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &NotefieldFeedbackFrameView<'_>,
    lane_effects: &[PreparedLaneEffects],
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let Some(notes) = prepared.notes.as_ref() else {
        return;
    };
    let options = &request.options;
    let settings = &request.settings;
    let frame_plan = &prepared.frame_plan;
    let col_start = frame_plan.col_start;
    let num_cols = frame_plan.num_cols;
    let field = &prepared.field;
    let visual = &request.visual.visual;
    let elapsed_screen = request.visual.elapsed_screen_s;
    let current_beat = prepared.current_beat;
    let field_zoom = prepared.field_zoom;
    let spacing_multiplier = request.visual.spacing_multiplier;
    let columns = notes.columns();
    let measure_column_xs = &columns.measure_column_xs;

    compose_column_feedback(
        hud_draws,
        ColumnFeedbackRequest {
            hud_style: request.hud_style,
            column_cues: frame.column_cues,
            column_cue_cursor: frame.column_cue_cursor,
            crossover_cues: frame.crossover_cues,
            crossover_cue_entries: frame.crossover_cue_entries,
            crossover_cue_cursor: frame.crossover_cue_cursor,
            column_flashes: frame.column_flashes,
            // The regular cue countdown is independent of the crossover-only
            // profile toggle.
            regular_countdown: true,
            crossover_countdown: settings.crossover_countdown,
            current_music_time: prepared.current_time_s,
            current_screen_time: elapsed_screen,
            music_rate: request.chart.music_rate,
            col_start,
            num_cols,
            column_xs: measure_column_xs,
            column_dirs: &field.column_dirs,
            spacing_multiplier,
            field_zoom,
            playfield_center_x: field.playfield_center_x,
            field_center_y: field.notefield_offset_y,
            screen_height: request.geometry.screen_height,
            compact_flashes: options.column_flash_compact,
            dim_flashes: options.column_flash_dimmed,
            countdown_font: frame.countdown_font,
            countdown_text_slot: frame.countdown_text_slot,
        },
    );

    let receptor = notes.receptor;
    let tap_explosion = notes.tap_explosion;
    let col_offsets = &columns.unzoomed_col_offsets;
    let invert_distances = &columns.invert_distances;
    let tornado_bounds = &columns.tornado_bounds;
    let beat_factor = notes.beat_factor;
    let mut lane_base_zooms = [0.0; MAX_COLS];
    let mut lane_spline_zooms = [[1.0; 3]; MAX_COLS];
    let mut lane_rotations = [0.0; MAX_COLS];
    let mut lane_rotations_x = [0.0; MAX_COLS];
    let mut lane_rotations_y = [0.0; MAX_COLS];
    let mut lane_centers = [[0.0; 2]; MAX_COLS];
    let mut lane_zooms = [0.0; MAX_COLS];
    let mut lane_depths = [0.0; MAX_COLS];
    let targets_enabled = !settings.hide_targets
        && prepared.receptor_alphas[..num_cols]
            .iter()
            .any(|alpha| *alpha > f32::EPSILON);
    let lane_work_mask = feedback_lane_work_mask(
        num_cols,
        targets_enabled,
        settings.hold_explosion_enabled,
        tap_explosion.is_some(),
        notes.mine.mine_hit_explosion.is_some(),
        &frame.lanes,
        frame.tap_explosions.unwrap_or_default(),
        frame.mine_explosions.unwrap_or_default(),
    );
    if lane_work_mask == 0 {
        return;
    }
    let (pulse_color, idle_glow_alpha) = if targets_enabled {
        (
            receptor.receptor_pulse.color_for_beat(current_beat),
            receptor
                .receptor_idle_glow
                .alpha(current_beat, prepared.is_in_delay),
        )
    } else {
        ([1.0; 4], 0.0)
    };

    for draw_index in 0..num_cols {
        let lane_draw_start = draws.len();
        let local_col = column_draw_col(num_cols, draw_index);
        let receptor_y = field.column_receptor_ys[local_col];
        if lane_work_mask & (1 << local_col) == 0 {
            continue;
        }
        let lane = &frame.lanes[local_col];
        let effects = &lane_effects[local_col];
        let transform_cache = &effects.transform;
        lane_rotations_x[local_col] = transform_cache.confusion_rotation_x_deg;
        lane_rotations_y[local_col] = transform_cache.confusion_rotation_y_deg;
        lane_depths[local_col] = crate::transforms::note_world_z_with_field_zoom(
            0.0,
            field_zoom,
            effects.move_z,
            notes.note_depth_frame_cache,
            transform_cache,
        );
        let splines = prepared.column_splines(local_col);
        let absolute_position =
            splines.is_some_and(|lane| lane.position.enabled && lane.position.absolute);
        let spline_z = splines.map_or(0.0, |lane| lane.receptor[2]) * field_zoom;
        lane_depths[local_col] = if absolute_position {
            spline_z
        } else {
            lane_depths[local_col] + spline_z
        };
        let base_zoom = crate::visual_arrow_effect_zoom_cached(0.0, transform_cache, 1.0);
        let (base_zoom_with_spline, spline_zoom) = crate::compose::split_spline_zoom(
            prepared.spline_receptor_zoom_xyz(local_col, base_zoom),
        );
        lane_spline_zooms[local_col] = spline_zoom;
        lane_base_zooms[local_col] = base_zoom_with_spline;
        let effect_zoom = if splines.is_some_and(|lane| lane.zoom.enabled) {
            lane_base_zooms[local_col]
        } else {
            (base_zoom
                + request
                    .song_lua
                    .note_hides
                    .map_or(0.0, |hides| hides.zoom_offset(local_col, current_beat)))
                * prepared.column_zooms[local_col]
        };
        lane_zooms[local_col] = effect_zoom;
        let hidden = effect_zoom.abs() <= f32::EPSILON;
        let [rx, ry, confusion_rotation_deg] = prepared.spline_rotation(local_col, None, [
            lane_rotations_x[local_col],
            lane_rotations_y[local_col],
            transform_cache.receptor_rotation_z_deg + prepared.column_rotations_deg[local_col],
        ]);
        lane_rotations_x[local_col] = rx;
        lane_rotations_y[local_col] = ry;
        lane_rotations[local_col] = confusion_rotation_deg;
        let mut center = if let Some(offsets) = &columns.static_note_x_offsets {
            [
                0.0 + offsets[local_col],
                receptor_y + effects.move_y + effects.tipsy_y,
            ]
        } else {
            receptor_row_center(
                0.0,
                local_col,
                receptor_y,
                beat_factor,
                prepared.arrow_effect_time_s,
                &col_offsets[..num_cols],
                &invert_distances[..num_cols],
                &tornado_bounds[..num_cols],
                &columns.tornado_lane_caches[..num_cols],
                &columns.move_x_offsets[..num_cols],
                effects.move_y,
                &notes.note_x_params,
                columns.tiny_spacing_scale,
                effects.tipsy_y,
            )
        };
        center[0] = field.playfield_center_x
            + center[0] * field_zoom
            + prepared.column_x_offsets[local_col];
        center[1] += crate::transforms::beat_wave_offset(
            0.0,
            notes.beat_y_factor,
            visual.beat_y,
            visual.beat_y_period,
        );
        if let Some(lane) = splines.filter(|_| absolute_position) {
            center = [
                field.playfield_center_x + lane.receptor[0] * field_zoom,
                receptor_y,
            ];
        }
        lane_centers[local_col] = center;
        let hold_slot = if hidden || !settings.hold_explosion_enabled {
            None
        } else {
            lane.active_hold.and_then(|active| {
                let note = request.chart.notes.get(active.note_index)?;
                if !hold_explosion_active(Some(active), current_beat, note.beat) {
                    return None;
                }
                tap_explosion.and_then(|noteskin| {
                    noteskin
                        .hold_explosion_for_col(local_col, matches!(note.note_type, NoteType::Roll))
                })
            })
        };
        let receptor_alpha = prepared.receptor_alphas[local_col];
        let targets_visible = !hidden && targets_enabled && receptor_alpha > f32::EPSILON;
        let target_slot = targets_visible.then(|| &receptor.receptor_off[local_col]);
        let target_reverse = targets_visible
            .then(|| receptor.receptor_off_reverse.get(local_col).copied())
            .flatten();
        let distinct_idle_glow = receptor
            .receptor_idle_glow_layers
            .get(local_col)
            .and_then(Option::as_ref);
        let idle_glow_slot = (targets_visible && receptor.receptor_idle_glow.is_visible())
            .then(|| {
                distinct_idle_glow.or_else(|| {
                    receptor
                        .receptor_glow
                        .get(local_col)
                        .and_then(Option::as_ref)
                })
            })
            .flatten();
        let idle_glow_reverse = idle_glow_slot.and_then(|_| {
            if distinct_idle_glow.is_some() {
                receptor.receptor_idle_glow_reverse.get(local_col).copied()
            } else {
                receptor.receptor_glow_reverse.get(local_col).copied()
            }
        });
        let idle_glow_shares_press = idle_glow_slot.is_some() && distinct_idle_glow.is_none();
        let resolve_press = || {
            let visual = lane.receptor_press_visual?;
            let slot = receptor
                .receptor_glow
                .get(local_col)
                .and_then(|slot| slot.as_ref())?;
            Some(ReceptorPress {
                slot,
                reverse: receptor.receptor_glow_reverse.get(local_col).copied(),
                visual,
            })
        };
        if target_slot.is_some() || hold_slot.is_some() {
            compose_receptor_draws(
                draws,
                model_cache,
                ReceptorDrawRequest {
                    target_slot,
                    target_reverse,
                    idle_glow_slot,
                    overlays: receptor
                        .receptor_overlays
                        .get(local_col)
                        .map(AsRef::as_ref)
                        .unwrap_or_default(),
                    idle_glow_reverse,
                    idle_glow_shares_press,
                    hold_slot,
                    center,
                    hidden,
                    hide_targets: settings.hide_targets,
                    reverse: field.column_reverse_percent[local_col] > 0.5,
                    bop_zoom: lane.receptor_bop_zoom,
                    effect_zoom,
                    spline_zoom,
                    confusion_rotation_deg,
                    elapsed: elapsed_screen,
                    beat: current_beat,
                    idle_glow_alpha,
                    press_visual: lane.receptor_press_visual,
                    receptor_alpha,
                    field_zoom,
                    rotation_x_deg: lane_rotations_x[local_col],
                    rotation_y_deg: lane_rotations_y[local_col],
                    pulse_color,
                    idle_glow: receptor.receptor_idle_glow,
                    press_behavior: receptor.receptor_glow_behavior,
                },
                resolve_press,
                sprite_source,
            );
        }
        if !hidden
            && settings.hold_explosion_enabled
            && let Some(emitter) = tap_explosion.and_then(|skin| {
                skin.hold_visuals_for_col(local_col, lane.hold_emitter.is_roll)
                    .emitter
                    .as_ref()
            })
        {
            for started in lane.hold_emitter.flashes[..emitter.count].iter().flatten() {
                let age = (elapsed_screen - started).max(0.0);
                compose_explosion_layers(
                    draws,
                    ExplosionComposeRequest {
                        layers: std::slice::from_ref(&emitter.flash),
                        hit_seed: (u64::from(started.to_bits()) << 32) | local_col as u64,
                        elapsed_s: age,
                        effect_elapsed_s: age,
                        current_frame_beat: current_beat,
                        relative_frame_beat: None,
                        uv_elapsed_s: elapsed_screen,
                        center,
                        field_zoom,
                        effect_zoom,
                        spline_zoom,
                        rotation_x_deg: lane_rotations_x[local_col],
                        rotation_y_deg: lane_rotations_y[local_col],
                        rotation: ExplosionRotation::Tap {
                            rotation_y_deg: 0.0,
                            extra_z_deg: confusion_rotation_deg,
                        },
                        z: crate::style::HOLD_EXPLOSION_Z,
                    },
                    sprite_source,
                );
            }
        }
        // Native receptor/ghost transforms sample depth at zero travel.
        shift_feedback_depth(&mut draws[lane_draw_start..], lane_depths[local_col]);
    }

    // Tap explosions are independent of the concrete "Hide Combo
    // Explosions" option, which applies only to combo milestone art.
    if let (Some(tap_explosion), Some(tap_explosions)) = (tap_explosion, frame.tap_explosions) {
        for draw_index in 0..num_cols {
            let lane_draw_start = draws.len();
            let local_col = column_draw_col(num_cols, draw_index);
            let Some(active) = tap_explosions.get(local_col) else {
                continue;
            };
            let Some(active) = active.as_ref() else {
                continue;
            };
            if lane_zooms[local_col].abs() <= f32::EPSILON {
                continue;
            }
            let Some(explosion) = tap_explosion.tap_explosion_for_col_with_bright(
                local_col,
                active.window,
                active.bright,
            ) else {
                continue;
            };
            let center = lane_centers[local_col];
            compose_explosion_layers(
                draws,
                ExplosionComposeRequest {
                    layers: explosion.layers.as_ref(),
                    elapsed_s: active.elapsed,
                    hit_seed: (u64::from(active.start_beat.to_bits()) << 32) | local_col as u64,
                    effect_elapsed_s: (elapsed_screen - active.effect_started_at_screen_s).max(0.0),
                    current_frame_beat: request.visual.current_display_beat,
                    relative_frame_beat: Some(
                        (request.visual.current_display_beat - active.start_beat).max(0.0),
                    ),
                    uv_elapsed_s: elapsed_screen,
                    center,
                    field_zoom,
                    effect_zoom: lane_zooms[local_col],
                    spline_zoom: lane_spline_zooms[local_col],
                    rotation_x_deg: lane_rotations_x[local_col],
                    rotation_y_deg: lane_rotations_y[local_col],
                    rotation: ExplosionRotation::Tap {
                        rotation_y_deg: 0.0,
                        extra_z_deg: lane_rotations[local_col],
                    },
                    z: crate::style::TAP_EXPLOSION_Z,
                },
                sprite_source,
            );
            // Native receptor/ghost transforms sample depth at zero travel.
            shift_feedback_depth(&mut draws[lane_draw_start..], lane_depths[local_col]);
        }
    }

    if let (Some(explosion), Some(mine_explosions)) = (
        notes.mine.mine_hit_explosion.as_ref(),
        frame.mine_explosions,
    ) {
        for draw_index in 0..num_cols {
            let lane_draw_start = draws.len();
            let local_col = column_draw_col(num_cols, draw_index);
            let Some(active) = mine_explosions.get(local_col) else {
                continue;
            };
            let Some(active) = active.as_ref() else {
                continue;
            };
            compose_explosion_layers(
                draws,
                ExplosionComposeRequest {
                    layers: explosion.layers.as_ref(),
                    elapsed_s: active.elapsed,
                    effect_elapsed_s: active.elapsed,
                    hit_seed: (u64::from(active.started_at_screen_s.to_bits()) << 32)
                        | local_col as u64,
                    current_frame_beat: current_beat,
                    relative_frame_beat: None,
                    uv_elapsed_s: elapsed_screen,
                    center: lane_centers[local_col],
                    field_zoom,
                    effect_zoom: lane_base_zooms[local_col],
                    spline_zoom: lane_spline_zooms[local_col],
                    rotation_x_deg: lane_rotations_x[local_col],
                    rotation_y_deg: lane_rotations_y[local_col],
                    rotation: ExplosionRotation::Mine,
                    z: crate::style::MINE_EXPLOSION_Z,
                },
                sprite_source,
            );
            // Native receptor/ghost transforms sample depth at zero travel.
            shift_feedback_depth(&mut draws[lane_draw_start..], lane_depths[local_col]);
        }
    }
}

fn shift_feedback_depth(draws: &mut [FlatDraw], z: f32) {
    if z == 0.0 {
        return;
    }
    for draw in draws {
        match draw {
            FlatDraw::Sprite(sprite) => sprite.world_z += z,
            FlatDraw::TexturedMesh(mesh) => mesh.world_z += z,
            FlatDraw::PreparedU32(_) | FlatDraw::PreparedInline(_) => {}
        }
    }
}

#[inline(always)]
fn feedback_lane_work_mask(
    num_cols: usize,
    targets_enabled: bool,
    hold_explosions_enabled: bool,
    tap_explosions_available: bool,
    mine_explosions_available: bool,
    lanes: &[NotefieldLaneFeedback<'_>],
    tap_explosions: &[Option<ActiveTapExplosion>],
    mine_explosions: &[Option<ActiveMineExplosion>],
) -> u16 {
    let num_cols = num_cols.min(MAX_COLS);
    if targets_enabled {
        return (1_u16 << num_cols) - 1;
    }
    let mut mask = 0;
    for local_col in 0..num_cols {
        let hold_active = hold_explosions_enabled
            && (lanes[local_col].active_hold.is_some()
                || lanes[local_col]
                    .hold_emitter
                    .flashes
                    .iter()
                    .any(Option::is_some));
        let tap_active =
            tap_explosions_available && tap_explosions.get(local_col).is_some_and(Option::is_some);
        let mine_active = mine_explosions_available
            && mine_explosions.get(local_col).is_some_and(Option::is_some);
        if hold_active || tap_active || mine_active {
            mask |= 1 << local_col;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_arrow_effect_zoom;
    use crate::{
        ErrorBarModes, FieldPlacement, LayoutMiniIndicatorPosition,
        NotefieldChartView, NotefieldGeometry, NotefieldNoteskinView, NotefieldOptions,
        NotefieldSettings, NotefieldSongLuaView, NotefieldVisualState, ProxyCaptureRequests,
        ViewOverride, ZmodLayoutParams, prepare_notefield,
    };
    use deadlib_present::actors::SpriteSource;
    use deadsync_gameplay::{
        AccelEffects, AppearanceEffects, PerspectiveEffects, ScrollEffects,
        SongLuaNoteHideWindowRuntime, SongLuaNoteHideWindows, VisibilityEffects, VisualEffects,
    };
    use deadsync_noteskin::{
        ExplosionAnimation, HoldVisuals, ModelDrawState, ModelMesh, NoteDisplayMetrics,
        NoteskinRuntime, ReceptorGlowBehavior, ReceptorPulse, SpriteDefinition, TapExplosion,
        TapExplosionMap,
    };
    use deadsync_rules::judgment::JudgeGrade;
    use deadsync_rules::note::Note;
    use deadsync_rules::scroll::ScrollSpeedSetting;
    use deadsync_rules::timing::TimingData;
    use deadsync_core::hud_style::{
        ColumnCueStyle, ColumnFlashLayoutStyle, ColumnFlashStyle, ComboFeedbackStyle,
        CounterHudStyle, ErrorBarLayers, ErrorBarPalette, ErrorBarStyle, JudgmentFeedbackStyle,
        MiniIndicatorStyle, NotefieldHudStyle,
    };

    // Standalone feedback tests prepare the same components as the field composer.
    fn compose_notefield_feedback(
        draws: &mut Vec<FlatDraw>,
        hud_draws: &mut Vec<FlatDraw>,
        model_cache: &mut ModelMeshCache,
        request: &NotefieldComposeRequest<'_, TestSlot>,
        prepared: &PreparedNotefield<'_, TestSlot>,
        frame: &NotefieldFeedbackFrameView<'_>,
        sprite_source: &impl Fn(&TestSlot) -> SpriteSource,
    ) {
        let Some(notes) = prepared.notes.as_ref() else {
            return;
        };
        let mut lanes = Lanes::empty();
        crate::field_frame::prepare_lane_effects(&mut lanes, request, prepared, notes);
        super::compose_notefield_feedback(
            draws,
            hud_draws,
            model_cache,
            request,
            prepared,
            frame,
            &lanes,
            sprite_source,
        );
    }

    #[derive(Clone, Debug)]
    struct TestSlot {
        def: SpriteDefinition,
        key: Arc<str>,
        actor: Option<Arc<()>>,
        model: Option<ModelMesh>,
    }

    impl TestSlot {
        fn new(key: impl Into<Arc<str>>) -> Self {
            Self {
                def: SpriteDefinition {
                    size: [64, 64],
                    ..SpriteDefinition::default()
                },
                key: key.into(),
                actor: None,
                model: None,
            }
        }
    }

    impl NoteskinSlot for TestSlot {
        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }

        fn source_size(&self) -> [i32; 2] {
            [64, 64]
        }

        fn texture_key_shared(&self) -> Arc<str> {
            Arc::clone(&self.key)
        }

        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }

        fn fixed_model_draw(&self) -> Option<ModelDrawState> {
            self.model.as_ref().map(|_| ModelDrawState::default())
        }

        fn model_actor_id(&self) -> Option<usize> {
            self.actor.as_ref().map(|actor| Arc::as_ptr(actor) as usize)
        }

        fn base_rot_sin_cos(&self) -> [f32; 2] {
            [0.0, 1.0]
        }

        fn frame_index(&self, _time: f32, _beat: f32) -> usize {
            0
        }

        fn frame_index_from_phase(&self, _phase: f32) -> usize {
            0
        }

        fn uv_for_frame_at(&self, _frame_index: usize, _elapsed: f32) -> [f32; 4] {
            [0.0, 0.0, 1.0, 1.0]
        }

        fn model_draw_at(&self, _time: f32, _beat: f32) -> ModelDrawState {
            ModelDrawState::default()
        }

        fn model_glow_with_draw(
            &self,
            _draw: ModelDrawState,
            _time: f32,
            _beat: f32,
            _diffuse_alpha: f32,
        ) -> Option<[f32; 4]> {
            None
        }

        fn model_uv_params(&self, uv: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
            ([uv[2] - uv[0], uv[3] - uv[1]], [uv[0], uv[1]], [0.0; 2])
        }
    }

    #[test]
    fn column_draw_order_matches_itgmania_pump_styles() {
        let draw_order = |num_cols| {
            (0..num_cols)
                .map(|draw_index| column_draw_col(num_cols, draw_index))
                .collect::<Vec<_>>()
        };

        assert_eq!(draw_order(4), [0, 1, 2, 3]);
        assert_eq!(draw_order(5), [2, 1, 3, 0, 4]);
        assert_eq!(draw_order(8), [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(draw_order(10), [2, 1, 3, 0, 4, 7, 6, 8, 5, 9]);
    }

    fn explosion(key: &str) -> TapExplosion<TestSlot> {
        TapExplosion::from_single(TestSlot::new(key), ExplosionAnimation::default())
    }

    fn noteskin() -> NoteskinRuntime<TestSlot> {
        let tap_explosions_by_col = (0..2)
            .map(|lane| TapExplosionMap::from([("W1", explosion(&format!("tap{lane}")))]))
            .collect();
        NoteskinRuntime {
            notes: Vec::new(),
            note_layers: Vec::new(),
            lift_note_layers: Vec::new(),
            receptor_off: vec![TestSlot::new("target0"), TestSlot::new("target1")],
            receptor_glow: vec![Some(TestSlot::new("press0")), Some(TestSlot::new("press1"))],
            receptor_idle_glow_layers: vec![None; 2],
            receptor_overlays: Vec::new(),
            receptor_off_reverse: vec![ReceptorReverseBehavior::default(); 2],
            receptor_glow_reverse: vec![ReceptorReverseBehavior::default(); 2],
            receptor_idle_glow_reverse: vec![ReceptorReverseBehavior::default(); 2],
            receptor_step_behaviors: Vec::new(),
            mines: Vec::new(),
            mine_fill_slots: Vec::new(),
            mine_layers: Vec::new(),
            column_xs: vec![-32, 32],
            tap_explosions: TapExplosionMap::new(),
            tap_explosions_by_col,
            mine_hit_explosion: Some(explosion("mine")),
            receptor_glow_behavior: ReceptorGlowBehavior::default(),
            receptor_idle_glow: ReceptorIdleGlow::default(),
            receptor_pulse: ReceptorPulse::default(),
            hold_let_go_gray_percent: 0.25,
            hold_columns: vec![
                HoldVisuals {
                    explosion: Some(TestSlot::new("hold0")),
                    ..HoldVisuals::default()
                },
                HoldVisuals {
                    explosion: Some(TestSlot::new("hold1")),
                    ..HoldVisuals::default()
                },
            ],
            roll_columns: Vec::new(),
            hold: HoldVisuals::default(),
            roll: HoldVisuals::default(),
            custom_parts: Default::default(),
            note_display_metrics: NoteDisplayMetrics::default(),
        }
    }

    #[test]
    fn prepared_note_layers_match_direct_choices_and_keep_model_boundaries() {
        use crate::note_layers::{PreparedTapColumn, TapLayers, select_tap_layers};
        use crate::ModelMeshCache;
        use deadsync_noteskin::{NUM_QUANTIZATIONS, NoteAnimPart};

        let mut skin = noteskin();
        skin.notes = (0..2 * NUM_QUANTIZATIONS)
            .map(|i| TestSlot::new(format!("slot{i}")))
            .collect();
        let actor = Arc::new(());
        let materials = ["mesh1", "mesh2"].map(|key| TestSlot {
            actor: Some(Arc::clone(&actor)),
            ..TestSlot::new(key)
        });
        skin.note_layers = vec![Arc::from(materials.clone())];
        skin.lift_note_layers = vec![Arc::from([TestSlot::new("lift")])];
        skin.hold_columns[0].head_active_layers = Some(Arc::from(materials.clone()));
        skin.hold_columns[1].head_inactive = Some(TestSlot::new("single-head"));
        skin.roll.head_inactive = Some(TestSlot::new("roll"));
        skin.mine_layers = vec![Arc::from([
            TestSlot::new("gradient-placeholder"),
            materials[0].clone(),
            materials[1].clone(),
            TestSlot::new("mine-frame"),
        ])];
        skin.note_display_metrics.draw_hold_head_for_taps_on_same_row = true;
        skin.note_display_metrics.draw_roll_head_for_taps_on_same_row = true;

        for hold_priority in [true, false] {
            skin.note_display_metrics.tap_hold_roll_on_row_means_hold = hold_priority;
            let cache = ModelMeshCache::for_noteskins([Some(&skin), None, None, None]);
            let plan = cache.note_layer_plan(&skin).unwrap();
            let mines = &skin.mine_layers[0];
            let bindings = plan.bindings_for(mines).unwrap();
            let tail = plan.bindings_for(&mines[1..]).unwrap();
            assert_eq!(bindings.groups, &[1, 3, 4]);
            assert_eq!(tail.groups, &[2, 3]);
            for (i, slot) in mines.iter().enumerate() {
                assert_eq!(bindings.slot(i), cache.slot_cache_index(slot));
                if i > 0 {
                    assert_eq!(tail.slot(i - 1), bindings.slot(i));
                }
            }
            for column in 0..2 {
                let lane = plan.column(column);
                assert!(lane.unwrap().uses_row_flags());
                for kind in [NoteType::Tap, NoteType::Lift, NoteType::Fake] {
                    for quant in 0..=NUM_QUANTIZATIONS as u8 {
                        for flags in 0..4 {
                            let warmed = select_tap_layers(
                                &skin, Some(&plan), lane, column, kind, quant, flags,
                            );
                            let direct = select_tap_layers(
                                &skin, None, None, column, kind, quant, flags,
                            );
                            match (warmed, direct) {
                                (Some(warmed), Some(direct)) => {
                                    assert_eq!(warmed.part, direct.part);
                                    match (warmed.layers, direct.layers) {
                                        (TapLayers::Layers(a), TapLayers::Layers(b)) => {
                                            assert!(std::ptr::eq(a, b));
                                            if quant < NUM_QUANTIZATIONS as u8 {
                                                let bindings = warmed.bindings.unwrap();
                                                for (i, slot) in a.iter().enumerate() {
                                                    assert_eq!(bindings.slot(i), cache.slot_cache_index(slot));
                                                }
                                            }
                                        }
                                        (TapLayers::Slot(a), TapLayers::Slot(b))
                                        | (TapLayers::HeadSlot(a), TapLayers::HeadSlot(b)) => {
                                            assert!(std::ptr::eq(a, b));
                                            if quant < NUM_QUANTIZATIONS as u8 {
                                                assert_eq!(warmed.slot_index, cache.slot_cache_index(a));
                                            }
                                        }
                                        _ => panic!("different draw paths"),
                                    }
                                }
                                (None, None) => {}
                                _ => panic!("different note eligibility"),
                            }
                        }
                    }
                }
            }
            let head = select_tap_layers(&skin, Some(&plan), plan.column(0), 0, NoteType::Lift, 0, 1)
                .unwrap();
            assert_eq!(head.part, NoteAnimPart::HoldHead);
            assert_eq!(head.bindings.unwrap().groups, &[2]);
        }

        skin.note_display_metrics.draw_hold_head_for_taps_on_same_row = false;
        skin.note_display_metrics.draw_roll_head_for_taps_on_same_row = false;
        skin.lift_note_layers.clear();
        skin.note_layers = (0..2 * NUM_QUANTIZATIONS)
            .map(|i| Arc::from([TestSlot::new(format!("layer{i}"))]))
            .collect();
        let cache = ModelMeshCache::for_noteskins([Some(&skin), None, None, None]);
        let plan = cache.note_layer_plan(&skin).unwrap();
        let lane = plan.column(1).unwrap();
        assert!(matches!(lane, PreparedTapColumn::SingleLayers { .. }));
        assert!(!lane.uses_row_flags());
        for (kind, part) in [
            (NoteType::Tap, NoteAnimPart::Tap),
            (NoteType::Lift, NoteAnimPart::Lift),
            (NoteType::Fake, NoteAnimPart::Fake),
        ] {
            for quant in 0..NUM_QUANTIZATIONS {
                let selected =
                    select_tap_layers(&skin, Some(&plan), Some(lane), 1, kind, quant as u8, 0)
                        .unwrap();
                let TapLayers::Layers(slots) = selected.layers else {
                    panic!("expected a layered note");
                };
                assert!(std::ptr::eq(slots, skin.note_layers[NUM_QUANTIZATIONS + quant].as_ref()));
                assert_eq!(selected.part, part);
                let bindings = selected.bindings.unwrap();
                assert!(bindings.groups.is_empty());
                assert_eq!(bindings.slot(0), cache.slot_cache_index(&slots[0]));
            }
        }
    }

    const fn style() -> NotefieldHudStyle {
        NotefieldHudStyle {
            field_feedback: None,
            judgment_normal_y: -30.0,
            judgment_reverse_y: 30.0,
            combo_normal_y: 30.0,
            combo_reverse_y: -30.0,
            combo_centered_y: 155.0,
            judgment_height: 40.0,
            error_bar_offset_y: 25.0,
            measure_cue_scroll_color: [0.8, 0.7, 0.5],
            measure_cue_bpm_color: [1.0, 1.0, 0.0],
            measure_cue_delay_color: [1.0, 0.4, 0.7],
            measure_cue_stop_color: [1.0, 0.0, 0.0],
            measure_cue_alpha: 0.7,
            edit_measure_number_font: "test",
            column_cue: ColumnCueStyle {
                top_y: 80.0,
                reverse_anchor_y: 304.0,
                crossover_height_trim: 270.0,
                body_fade: 0.333,
                base_alpha: 0.12,
                normal_color: [0.3, 1.0, 1.0],
                mine_color: [1.0, 0.0, 0.0],
                countdown_normal_y: 160.0,
                countdown_reverse_y: 340.0,
                countdown_color: [1.0; 3],
                countdown_zoom: 0.5,
                body_z: 90,
                countdown_z: 200,
            },
            column_flash: ColumnFlashStyle {
                default_layout: ColumnFlashLayoutStyle {
                    top_y: 80.0,
                    height_trim: 0.0,
                    reverse_trim: 0.0,
                    fade: 0.333,
                },
                compact_layout: ColumnFlashLayoutStyle {
                    top_y: 70.0,
                    height_trim: 270.0,
                    reverse_trim: 30.0,
                    fade: 0.2,
                },
                reverse_anchor_y: 304.0,
                normal_alpha: 0.66,
                dimmed_alpha: 0.3,
                miss_color: [1.0, 0.0, 0.0],
                decent_color: [0.7, 0.36, 1.0],
                way_off_color: [0.79, 0.52, 0.37],
                great_color: [0.4, 0.79, 0.33],
                excellent_color: [0.89, 0.61, 0.09],
                fantastic_color: [1.0; 3],
                fantastic_blue_color: [0.13, 0.8, 0.91],
                z: 91,
            },
            counter_hud: CounterHudStyle {
                text_z: 85,
                shadow_len: 1.0,
                base_zoom: 0.35,
                lookahead_zoom_step: 0.05,
                vertical_step_y: 20.0,
                left_column_scale: 4.0 / 3.0,
                horizontal_span: 2.0,
                break_lookahead_color: [0.4, 0.4, 0.4, 1.0],
                break_current_color: [0.5; 4],
                stream_lookahead_color: [0.45, 0.45, 0.45, 1.0],
                ratio_color: [1.0; 4],
                total_color: [0.5; 4],
                broken_y_offset: 15.0,
                broken_vertical_y_offset: -15.0,
                broken_vertical_x_scale: 4.0 / 3.0,
                broken_color: [1.0, 1.0, 1.0, 0.7],
                run_active_color: [1.0; 4],
                run_inactive_color: [0.5; 4],
            },
            mini_indicator: MiniIndicatorStyle {
                column_offset: 1.0,
                under_up_x_offset: -45.0,
                unanchored_x_offset: -12.0,
                failed_color: [0.5; 3],
                shadow_len: 1.0,
                text_z: 85,
            },
            judgment_feedback: JudgmentFeedbackStyle {
                tap_front_z: 200,
                tap_back_z: 95,
                split_overlay_alpha: 0.5,
                held_miss_normal_y: -50.0,
                held_miss_reverse_y: 110.0,
                held_miss_z: 196,
                hold_normal_y: -90.0,
                hold_reverse_y: 90.0,
                hold_z: 195,
                hold_initial_zoom: 25.6 / 140.0,
                hold_final_zoom: 32.0 / 140.0,
            },
            combo_feedback: ComboFeedbackStyle {
                threshold: 4,
                milestone_z: 89,
                number_z: 90,
                number_zoom: 0.75,
                shadow_len: 1.0,
                miss_color: [1.0, 0.0, 0.0, 1.0],
                burst_duration: 0.5,
                burst_start_zoom: 2.0,
                burst_end_zoom: 1.0,
                burst_start_alpha: 0.5,
                burst_rotation_deg: 90.0,
                hundred_start_zoom: 0.25,
                hundred_end_zoom: 2.0,
                hundred_start_alpha: 0.6,
                hundred_start_rotation_deg: 10.0,
                mini_duration: 0.4,
                mini_start_zoom: 0.25,
                mini_end_zoom: 1.8,
                mini_start_alpha: 1.0,
                mini_start_rotation_deg: 10.0,
                thousand_start_zoom: 0.25,
                thousand_end_zoom: 3.0,
                thousand_start_alpha: 0.7,
                thousand_x_travel: 100.0,
            },
            error_bar: ErrorBarStyle {
                colorful_width: 160.0,
                colorful_height: 10.0,
                colorful_border_size: 4.0,
                average_width: 325.0,
                average_height: 7.0,
                average_tick_padding: 4.0,
                monochrome_width: 240.0,
                monochrome_border_size: 2.0,
                monochrome_center_width: 2.0,
                monochrome_line_width: 1.0,
                tick_width: 2.0,
                colorful_tick_duration: 0.5,
                monochrome_tick_duration: 0.75,
                average_tick_extra_height: 75.0,
                monochrome_background_alpha: 0.5,
                line_alpha: 0.3,
                lines_fade_start: 2.5,
                lines_fade_duration: 0.5,
                label_fade_duration: 0.5,
                label_hold: 2.0,
                label_x_ratio: 0.25,
                label_zoom: 0.7,
                center_tick_width: 1.0,
                highlight_inactive_alpha: 0.3,
                offset_indicator_duration: 0.5,
                offset_indicator_gap: 6.0,
                offset_indicator_zoom: 0.25,
                offset_indicator_shadow_len: 1.0,
                long_average_tick_duration: 0.5,
                long_average_tick_extra_height: 65.0,
                long_average_tick_width: 1.0,
                text_duration: 0.5,
                text_x_offset: 40.0,
                text_zoom: 0.25,
                text_shadow_len: 1.0,
                background_color: [0.0, 0.0, 0.0, 1.0],
                monochrome_center_color: [0.5; 4],
                monochrome_line_color: [1.0; 4],
                label_color: [1.0; 4],
                colorful_tick_color: [0.7, 0.0, 0.0, 1.0],
                average_center_tick_color: [1.0, 1.0, 1.0, 0.3],
                long_average_tick_color: [0.0, 0.0, 1.0, 1.0],
                text_early_color: [0.0, 0.4, 1.0, 1.0],
                text_late_color: [1.0, 0.35, 0.3, 1.0],
                text_scaled_early_color: [0.0, 0.3, 0.86, 1.0],
                text_scaled_late_color: [1.0, 0.09, 0.02, 1.0],
                palette: ErrorBarPalette {
                    fantastic_blue: [0.13, 0.8, 0.91, 1.0],
                    fa_plus_white: [1.0; 4],
                    excellent: [0.89, 0.61, 0.09, 1.0],
                    great: [0.4, 0.79, 0.33, 1.0],
                    decent: [0.71, 0.36, 1.0, 1.0],
                    way_off: [0.79, 0.52, 0.37, 1.0],
                },
                label_font: "test",
                offset_indicator_font: "test",
                text_font: "test",
                early_label: "Early",
                late_label: "Late",
                front_layers: ErrorBarLayers {
                    background: 180,
                    band: 181,
                    line: 182,
                    tick: 183,
                    text: 184,
                },
                back_layers: ErrorBarLayers {
                    background: 86,
                    band: 87,
                    line: 88,
                    tick: 89,
                    text: 90,
                },
                average_z: 88,
            },
        }
    }

    fn options() -> NotefieldOptions {
        NotefieldOptions {
            error_bar: false,
            error_bar_text: false,
            combo_visible: false,
            judgment_offset: [0.0; 2],
            combo_offset: [0.0; 2],
            error_bar_offset: [0.0; 2],
            zmod_layout: ZmodLayoutParams {
                judgment_height: 40.0,
                has_error_bar: false,
                has_judgment_texture: false,
                error_bar_up: false,
                has_measure_counter: false,
                measure_counter_up: false,
                broken_run: false,
                mini_indicator_position: LayoutMiniIndicatorPosition::Default,
            },
            has_judgment_texture: false,
            error_bar_up: false,
            column_flash_compact: false,
            column_flash_dimmed: false,
            hide_combo_explosions: false,
            judgment_back: false,
            show_fa_plus_window: false,
            fa_plus_10ms_blue_window: false,
            split_15_10ms: false,
            custom_fantastic_window: false,
            judgment_tilt_enabled: false,
            judgment_animation: crate::TapJudgmentAnimation::Default,
            judgment_tilt_min_ms: 0.0,
            judgment_tilt_max_ms: 0.0,
            judgment_tilt_multiplier: 0.0,
            blue_fantastic_window_s: 0.015,
            error_bar_modes: ErrorBarModes::default(),
            error_bar_max_window_ix: 0,
            monochrome_background: false,
            error_bar_multi_tick: false,
            text_error_bar_centered: false,
            short_average_error_bar: false,
            center_tick: false,
            error_ms_display: false,
            long_error_bar_enabled: false,
            long_error_bar_intensity: 0.0,
            measure_counter: None,
            mini_indicator_position: LayoutMiniIndicatorPosition::Default,
            mini_indicator_zoom: 1.0,
            counter_left: false,
        }
    }

    #[test]
    fn retained_lane_layout_matches_fresh_layout_across_input_changes() {
        use crate::NotefieldFieldScratch;
        use deadsync_gameplay::{
            SongLuaColumnOffsetWindowRuntime, SongLuaColumnTransformTarget, SongLuaEase,
        };

        let base = noteskin();
        let mut replacement = noteskin();
        // The supplied zero column differs from a missing column's fallback.
        replacement.column_xs = vec![0];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let offsets = [SongLuaColumnOffsetWindowRuntime {
            target: SongLuaColumnTransformTarget::OffsetY,
            column: 0,
            start_second: 0.0,
            end_second: 1.0,
            sustain_end_second: 2.0,
            from_y: 10.0,
            to_y: 58.0,
            easing: SongLuaEase::Linear,
            opt1: None,
            opt2: None,
        }];
        let mut request = request(&base, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        let mut scratch = NotefieldFieldScratch::new::<TestSlot>(2, [0, 0], [None; 4]);
        let mut compare = |request: &NotefieldComposeRequest<'_, TestSlot>, zoom: f32| {
            let expected = prepare_notefield(request).unwrap();
            let arrow_px = ScrollSpeedSetting::ARROW_SPACING * zoom;
            let expected_notes = expected.notes.as_ref().unwrap();
            assert_eq!(expected_notes.target_arrow_px, arrow_px);
            for _ in 0..2 {
                let mut actual = None;
                let actual = scratch.prepare(&mut actual, request).unwrap();
                assert_eq!(actual.field, expected.field);
                let actual_notes = actual.notes.as_ref().unwrap();
                assert_eq!(actual_notes.target_arrow_px, arrow_px);
                assert_eq!(
                    actual_notes.columns().col_offsets,
                    expected_notes.columns().col_offsets
                );
                assert_eq!(
                    actual_notes.columns().measure_column_xs,
                    expected_notes.columns().measure_column_xs
                );
                assert_eq!(
                    actual_notes
                        .columns()
                        .static_note_x_offsets
                        .map(|offsets| offsets.map(f32::to_bits)),
                    expected_notes
                        .columns()
                        .static_note_x_offsets
                        .map(|offsets| offsets.map(f32::to_bits)),
                );
            }
            expected.field
        };

        let normal = compare(&request, 1.0);
        request.visual.scroll.reverse = 1.0;
        request.geometry.column_dirs.fill(-1.0);
        assert_ne!(
            compare(&request, 1.0).column_receptor_ys,
            normal.column_receptor_ys
        );
        request.view.field_zoom = Some(0.0075);
        request.geometry.screen_width = 854.0;
        request.geometry.screen_center_x = 427.0;
        request.geometry.screen_center_y = 300.0;
        request.options.combo_offset = [3.0, 11.0];
        compare(&request, 0.0075);

        request.view.field_zoom = Some(0.75);
        request.noteskin.base = Some(&replacement);
        request.visual.spacing_multiplier = 1.25;
        request.visual.visual.flip = 0.5;
        request.visual.visual.invert = 1.0;
        request.visual.visual.tiny = 0.25;
        request.visual.visual.move_x_cols[0] = 0.3;
        let static_layout = compare(&request, 0.75);
        request.visual.visual.drunk = 0.5;
        compare(&request, 0.75);
        request.visual.visual.drunk = 0.0;
        request.song_lua.column_offsets = &offsets;
        let moving = compare(&request, 0.75);
        request.chart.visible_music_time_ns = 750_000_000;
        assert_ne!(
            compare(&request, 0.75).column_receptor_ys,
            moving.column_receptor_ys
        );
        request.song_lua.column_offsets = &[];
        assert_eq!(compare(&request, 0.75), static_layout);
        request.geometry.field_zoom = 0.5;
        request.view.field_zoom = None;
        compare(&request, 0.5);
    }

    #[test]
    fn field_uses_the_mine_provider_animation_clock() {
        use deadsync_noteskin::{NoteAnimPart, NotePartAnimation};

        let base = noteskin();
        let mut mines = noteskin();
        mines.note_display_metrics.set_part_animation(
            NoteAnimPart::Mine,
            NotePartAnimation {
                length: 2.0,
                vivid: true,
                beat_based: true,
            },
        );
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut request = request(&base, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.visual.elapsed_screen_s = 5.5;
        request.chart.visible_beat = 3.25;
        for (mine_skin, expected_phase) in [(None, 0.5), (Some(&mines), 0.125), (Some(&base), 0.5)] {
            request.noteskin.mine = mine_skin;
            let frame = prepare_notefield(&request).unwrap().notes.unwrap();
            assert_eq!(
                frame.part_phases[NoteAnimPart::Mine as usize].phase_for_note(0.75),
                expected_phase,
            );
            assert_eq!(
                frame.part_phases[NoteAnimPart::Tap as usize].phase_for_note(0.75),
                0.5,
            );
        }
    }

    const TEST_STYLE: NotefieldHudStyle = style();

    fn request<'a>(
        noteskin: &'a NoteskinRuntime<TestSlot>,
        timing: &'a TimingData,
        notes: &'a [Note],
        note_hides: &'a SongLuaNoteHideWindows,
        placement: FieldPlacement,
        player_idx: usize,
        num_players: usize,
        cols_per_player: usize,
        total_cols: usize,
    ) -> NotefieldComposeRequest<'a, TestSlot> {
        NotefieldComposeRequest {
            hud_style: &TEST_STYLE,
            timing_labels: &[],
            placement,
            view: ViewOverride::default(),
            geometry: NotefieldGeometry {
                player_idx,
                stage_seed: 0,
                num_players,
                cols_per_player,
                total_cols,
                single_style: true,
                double_style: false,
                shared_sides: false,
                center_one_player: false,
                screen_width: 640.0,
                screen_height: 480.0,
                screen_center_x: 320.0,
                screen_center_y: 240.0,
                field_zoom: 1.0,
                scroll_speed: ScrollSpeedSetting::XMod(1.0),
                draw_distance_before_targets: 480.0,
                draw_distance_after_targets: 480.0,
                column_dirs: [1.0; MAX_COLS],
                reverse_scroll: false,
            },
            visual: NotefieldVisualState {
                elapsed_screen_s: 0.1,
                expand_seconds: 0.1,
                current_display_beat: 1.0,
                accel: AccelEffects::default(),
                scroll: ScrollEffects::default(),
                perspective: PerspectiveEffects::default(),
                visual: VisualEffects::default(),
                appearance: AppearanceEffects::default(),
                dynamic_sudden: false,
                visibility: VisibilityEffects::default(),
                mini_percent: 0.0,
                spacing_multiplier: 1.0,
            },
            chart: NotefieldChartView {
                timing: Some(timing),
                notes,
                note_range: (0, notes.len()),
                lane_note_row_indices: &[],
                lane_hold_indices: &[],
                note_itg_rows: &[],
                note_time_cache_ns: &[],
                hold_end_time_cache_ns: &[],
                note_displayed_beat_cache: &[],
                decaying_hold_indices: &[],
                note_row_metadata: &[],
                visible_music_time_ns: 100_000_000,
                visible_beat: 1.0,
                is_in_delay: false,
                search_beat: 1.0,
                scroll_reference_bpm: 120.0,
                music_rate: 1.0,
                note_count_stats: &[],
                time_signatures: &[],
                bpms: &[],
                stops: &[],
                delays: &[],
                scrolls: &[],
                displayed_beat_monotonic: true,
            },
            noteskin: NotefieldNoteskinView {
                base: Some(noteskin),
                mine: Some(noteskin),
                receptor: Some(noteskin),
                tap_explosion: Some(noteskin),
            },
            song_lua: NotefieldSongLuaView {
                wrapper: deadlib_math::Mat4::IDENTITY,
                wrapper_visible: true,
                player_position: None,
                note_hides: Some(note_hides),
                column_offsets: &[],
                column_splines: &[],
            },
            options: options(),
            settings: NotefieldSettings {
                column_cues: true,
                column_flash: true,
                hold_explosion_enabled: true,
                ..NotefieldSettings::default()
            },
            capture_requests: ProxyCaptureRequests::default(),
            fast_note_rendering: false,
            edit_measure_text_slot_base: 0,
            arrow_effect_time_s: 0.1,
            arrow_tipsy_time_s: None,
            music_time_s: 0.1,
        }
    }

    #[test]
    fn hud_keeps_timing_counter_and_mini_before_combo_milestones_and_number() {
        use crate::{
            BrokenRunLookup, CapturedActorScratch, ComboHudFrame, ComboMilestoneAssets,
            ComboMilestoneSprite, CounterHudFrame, ErrorBarHudFrame, MeasureCounterOptions,
            MiniHudFrame, NotefieldHudFrameView, compose_notefield_hud,
        };
        use deadlib_present::actors::{
            Actor, FlatPreparedU32, InlineText, InlineU32Text, TextAlign, TextContent,
        };
        use deadlib_render_core::BlendMode;
        use deadsync_gameplay::{ActiveComboMilestone, ComboMilestoneKind, OffsetIndicatorText};
        use deadsync_rules::{judgment::TimingWindow, stream::StreamSegment};

        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut req = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        req.options.error_ms_display = true;
        req.options.zmod_layout.has_measure_counter = true;
        req.options.measure_counter = Some(MeasureCounterOptions {
            lookahead: 0,
            multiplier: 1.0,
            vertical: false,
            left: false,
            broken_run: false,
            run_timer: false,
        });
        req.options.combo_visible = true;
        let segments = [StreamSegment::new(0, 8, false)];
        let sprite = |name: &'static str| ComboMilestoneSprite {
            source: SpriteSource::Texture(name.into()),
            native_size: [32.0; 2],
            zoom_scale: 1.0,
        };
        let frame = NotefieldHudFrameView {
            error_bar: Some(ErrorBarHudFrame {
                mono_ticks: &[],
                color_ticks: &[],
                average_ticks: &[],
                color_bar_started_at: None,
                average_bar_started_at: None,
                flash_early: &[],
                flash_late: &[],
                timing_windows_s: [0.0; 5],
                offset_indicator: Some(OffsetIndicatorText {
                    started_at: 0.0,
                    offset_ms: -12.0,
                    window: TimingWindow::W3,
                }),
                long_average_tick: None,
                long_average_active: false,
                text: None,
                frame_text_slot: 10,
                offset_text: |_| InlineText::copy_from("-12").unwrap(),
                text_label: |_, _| unreachable!(),
            }),
            counter: Some(CounterHudFrame {
                segments: &segments,
                broken_run_lookup: &BrokenRunLookup::new(&segments),
                current_bpm: 120.0,
                font: "counter",
                frame_text_slot: 20,
                counter_text: |_| TextContent::Inline(InlineText::copy_from("1/8").unwrap()),
                timer_text: |_, _, _| unreachable!(),
            }),
            mini: Some(MiniHudFrame {
                text: TextContent::FrameInline {
                    text: InlineText::copy_from("mini").unwrap(),
                    slot: 30,
                },
                color: [1.0; 4],
                failed: false,
                font: "mini",
            }),
            combo: Some(ComboHudFrame {
                milestones: &[ActiveComboMilestone {
                    kind: ComboMilestoneKind::Hundred,
                    elapsed: 0.0,
                }],
                milestone_assets: Some(&ComboMilestoneAssets {
                    burst: sprite("burst"),
                    hundred: sprite("hundred"),
                    hundred_mini: sprite("hundred-mini"),
                    thousand: sprite("thousand"),
                }),
                combo: 100,
                miss_combo: 0,
                player_color: [1.0; 4],
                combo_color: [1.0; 4],
                font: Some("combo"),
                number_text_slot: 40,
                label_text_slot: 41,
                recent_tap_age: None,
                transform: None,
            }),
            judgment: None,
        };
        let mut scratch = CapturedActorScratch::with_capacities(0, 16);
        for player in [false, true] {
            req.capture_requests.player = player;
            req.capture_requests.direct_combo = !player;
            let prepared = prepare_notefield(&req).unwrap();
            let mut actors = Vec::new();
            // The field pass can already have emitted a column countdown.
            let mut draws = vec![FlatDraw::PreparedU32(FlatPreparedU32 {
                align: [0.5; 2],
                offset: [0.0; 2],
                color: [1.0; 4],
                font: "countdown",
                text: InlineU32Text::new(3),
                slot: 1,
                align_text: TextAlign::Center,
                z: 0,
                scale: [1.0; 2],
                blend: BlendMode::Alpha,
                shadow_len: [0.0; 2],
                shadow_color: [0.0; 4],
            })];
            let result = compose_notefield_hud(
                &mut actors,
                &mut draws,
                &req,
                &prepared,
                &frame,
                &mut scratch,
            );
            if player {
                assert!(draws.is_empty());
                assert_eq!(result.parts.underlay_actors, 4);
                assert_eq!(result.parts.combo_actors, 5);
                assert_eq!(result.parts.underlay_draws, 0);
                assert_eq!(result.parts.combo_draws, 0);
                assert_eq!(result.combo_draw_range, None);
            } else {
                assert!(actors.is_empty());
                assert_eq!(result.parts.underlay_actors, 0);
                assert_eq!(result.parts.combo_actors, 0);
                assert_eq!(result.parts.underlay_draws, 4);
                assert_eq!(result.parts.combo_draws, 5);
                assert_eq!(result.combo_draw_range, Some(4..9));
                actors.extend(draws.into_iter().map(crate::actor_from_flat_draw));
            }
            assert_eq!(actors.len(), 9);
            assert!(matches!(
                &actors[0],
                Actor::Text {
                    font: "countdown",
                    content: TextContent::PreparedU32 { slot: 1, .. },
                    ..
                }
            ));
            for (actor, (expected, index)) in
                actors[1..4]
                    .iter()
                    .zip([("-12", 10), ("1/8", 20), ("mini", 30)])
            {
                assert!(
                    matches!(actor, Actor::Text { content: TextContent::FrameInline { text, slot }, .. }
                    if text.as_str() == expected && *slot == index)
                );
            }
            for (actor, expected) in
                actors[4..8]
                    .iter()
                    .zip(["burst", "burst", "hundred", "hundred-mini"])
            {
                assert!(
                    matches!(actor, Actor::Sprite { source: SpriteSource::Texture(key), .. }
                    if key.as_ref() == expected)
                );
            }
            assert!(matches!(
                &actors[8],
                Actor::Text {
                    font: "combo",
                    content: TextContent::PreparedU32 { slot: 40, .. },
                    ..
                }
            ));
        }
    }

    #[test]
    fn hud_ownership_survives_flat_player_and_child_captures() {
        use crate::{
            CapturedActorScratch, ComboHudFrame, JudgmentHudFrame, MiniHudFrame,
            NotefieldHudFrameView, TapJudgmentHudFrame, TapJudgmentSprite, compose_notefield_hud,
        };
        use deadlib_present::actors::{Actor, TextContent};
        use deadsync_core::hud_style::FieldFeedbackStyle;
        use deadsync_gameplay::JudgmentRenderInfo;
        use deadsync_rules::judgment::{Judgment, TimingWindow};

        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let render = JudgmentRenderInfo {
            judgment: Judgment {
                time_error_ms: -12.0,
                time_error_music_ns: -12_000_000,
                grade: JudgeGrade::Great,
                window: Some(TimingWindow::W3),
                miss_because_held: false,
            },
            started_at_screen_s: 0.0,
        };
        static LABEL_STYLE: FieldFeedbackStyle = FieldFeedbackStyle {
            judgment_y: [-30.0, 30.0],
            judgment_centered_add: [-20.0, 20.0],
            combo_y: [50.0, 0.0],
            combo_centered_add: [40.0, -30.0],
            combo_label: "Combo",
            combo_label_font: "label",
            combo_artwork: None,
            combo_label_y: 2.0,
            combo_number_zoom: 0.9,
            combo_number_zoom_step: 0.001,
            combo_number_zoom_limit: 400,
            combo_label_zoom: 0.65,
            combo_pulse_duration: 0.05,
            combo_pulse_scale: 1.2,
        };
        let captures = [
            ProxyCaptureRequests {
                direct_combo: true,
                direct_judgment: true,
                ..Default::default()
            },
            ProxyCaptureRequests {
                player: true,
                ..Default::default()
            },
            ProxyCaptureRequests {
                combo: true,
                judgment: true,
                ..Default::default()
            },
        ];
        for (capture, styled) in captures
            .into_iter()
            .flat_map(|mode| [(mode, false), (mode, true)])
        {
            let mut styled_hud = style();
            styled_hud.field_feedback = styled.then_some(&LABEL_STYLE);
            let mut req = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            req.hud_style = &styled_hud;
            req.options.combo_visible = true;
            req.capture_requests = capture;
            let prepared = prepare_notefield(&req).expect("two-column HUD geometry");
            let frame = NotefieldHudFrameView {
                combo: Some(ComboHudFrame {
                    milestones: &[],
                    milestone_assets: None,
                    combo: 100,
                    miss_combo: 0,
                    player_color: [1.0; 4],
                    combo_color: [1.0; 4],
                    font: Some("combo"),
                    number_text_slot: 0,
                    label_text_slot: 0,
                    recent_tap_age: Some(0.0),
                    transform: None,
                }),
                error_bar: None,
                counter: None,
                mini: Some(MiniHudFrame {
                    text: TextContent::Owned("underlay".into()),
                    color: [1.0; 4],
                    failed: false,
                    font: "widget",
                }),
                judgment: Some(JudgmentHudFrame {
                    tap: Some(TapJudgmentHudFrame {
                        render: &render,
                        animation: req.options.judgment_animation,
                        transform: None,
                        sprite: TapJudgmentSprite {
                            source: SpriteSource::Texture("judgment".into()),
                            frame_size: [100.0, 40.0],
                            frame_cols: 1,
                            frame_rows: 7,
                        },
                    }),
                    held_misses: &[],
                    held_miss_sprite: None,
                    hold_judgments: &[],
                    hold_sprite: None,
                    hold_style: None,
                }),
            };
            let mut actors = Vec::new();
            let mut draws = Vec::new();
            let mut scratch = CapturedActorScratch::with_capacities(32, 16);
            let result = compose_notefield_hud(
                &mut actors,
                &mut draws,
                &req,
                &prepared,
                &frame,
                &mut scratch,
            );
            let combo_count = 1 + usize::from(styled);
            assert_eq!(result.parts.underlay_actors, 1);
            assert_eq!(result.parts.underlay_draws, 0);
            assert!(matches!(&actors[0], Actor::Text { font, .. } if *font == "widget"));
            if capture.combo {
                assert!(draws.is_empty());
                assert_eq!(result.parts.combo_actors, 1);
                assert_eq!(result.parts.combo_draws, 0);
                assert_eq!(result.combo_draw_range, None);
                assert_eq!(result.judgment_draw_range, None);
                let [
                    _,
                    Actor::SharedFrame {
                        children: combo, ..
                    },
                    Actor::SharedFrame {
                        children: judgment, ..
                    },
                ] = actors.as_slice()
                else {
                    panic!("expected separate combo and judgment frames after the underlay");
                };
                assert!(Arc::ptr_eq(combo, &result.combo_actors.unwrap()[0]));
                assert!(Arc::ptr_eq(judgment, &result.judgment_actors.unwrap()[0]));
                assert!(std::ptr::eq(combo.as_ref(), scratch.combo.actors()));
                assert!(std::ptr::eq(judgment.as_ref(), scratch.judgment.actors()));
                let [
                    Actor::Frame {
                        children: combo, ..
                    },
                ] = combo.as_ref()
                else {
                    panic!("expected combo capture frame");
                };
                let [
                    Actor::Frame {
                        children: judgment, ..
                    },
                ] = judgment.as_ref()
                else {
                    panic!("expected judgment capture frame");
                };
                assert_eq!(combo.len(), combo_count);
                if styled {
                    assert!(
                        matches!(&combo[0], Actor::Text { content, .. } if content.as_str() == "Combo")
                    );
                }
                assert!(matches!(
                    &combo[combo_count - 1],
                    Actor::Text { font: "combo", .. }
                ));
                assert!(matches!(judgment.as_slice(),
                    [Actor::Sprite { source: SpriteSource::Texture(key), .. }] if key.as_ref() == "judgment"));
            } else if capture.player {
                assert!(draws.is_empty());
                assert_eq!(actors.len(), combo_count + 2);
                assert_eq!(result.parts.combo_actors, combo_count);
                assert_eq!(result.parts.combo_draws, 0);
                if styled {
                    assert!(
                        matches!(&actors[1], Actor::Text { content, .. } if content.as_str() == "Combo")
                    );
                }
                assert!(
                    matches!(&actors[combo_count], Actor::Text { font, .. } if *font == "combo")
                );
                assert!(
                    matches!(&actors[combo_count + 1], Actor::Sprite { source: SpriteSource::Texture(key), .. } if key.as_ref() == "judgment")
                );
            } else {
                assert_eq!(actors.len(), 1);
                assert_eq!(draws.len(), combo_count + 1);
                assert_eq!(result.parts.combo_actors, 0);
                assert_eq!(result.parts.combo_draws, combo_count);
                if styled {
                    assert!(
                        matches!(&draws[0], FlatDraw::PreparedInline(draw) if draw.text.as_str() == "Combo")
                    );
                    assert!(matches!(&draws[1], FlatDraw::PreparedU32(draw)
                        if draw.offset[1] == req.geometry.screen_center_y + 50.0
                            && (draw.scale[0] - 1.2).abs() < 0.0001));
                }
                assert!(
                    matches!(&draws[combo_count - 1], FlatDraw::PreparedU32(draw) if draw.font == "combo")
                );
                assert!(
                    matches!(&draws[combo_count], FlatDraw::Sprite(draw) if matches!(&draw.source, SpriteSource::Texture(key) if key.as_ref() == "judgment"))
                );
                assert_eq!(result.combo_draw_range, Some(0..combo_count));
                assert_eq!(
                    result.judgment_draw_range,
                    Some(combo_count..combo_count + 1)
                );
            }
        }
    }

    #[test]
    fn hud_child_transform_positions_tap_without_moving_hold_results() {
        use crate::{
            CapturedActorScratch, HudActorTransform, IndicatorSprite, JudgmentHudFrame,
            NotefieldHudFrameView, TapJudgmentHudFrame, TapJudgmentSprite, compose_notefield_hud,
        };
        use deadlib_present::compose::{ActorSegment, ComposeScratch, TextLayoutCache};
        use deadsync_gameplay::{HoldJudgmentRenderInfo, JudgmentRenderInfo};
        use deadsync_rules::{
            judgment::{Judgment, TimingWindow},
            note::HoldResult,
        };
        use deadlib_math::{Mat4, Vec3, Vec4};

        struct Textures;
        impl deadlib_present::texture::TextureContext for Textures {
            fn texture_registry_generation(&self) -> u64 {
                1
            }
            fn texture_dims(&self, _: &str) -> Option<deadlib_present::texture::TextureMeta> {
                Some(deadlib_present::texture::TextureMeta { w: 80, h: 40 })
            }
            fn sprite_sheet_dims(&self, _: &str) -> (u32, u32) {
                (1, 1)
            }
            fn texture_handle(&self, name: &str) -> u64 {
                if name == "tap" { 1 } else { 2 }
            }
        }
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let render = JudgmentRenderInfo {
            judgment: Judgment {
                time_error_ms: -12.0,
                time_error_music_ns: -12_000_000,
                grade: JudgeGrade::Great,
                window: Some(TimingWindow::W3),
                miss_because_held: false,
            },
            started_at_screen_s: 0.0,
        };
        let holds = [Some(HoldJudgmentRenderInfo {
            result: HoldResult::Held,
            started_at_screen_s: 0.0,
            alternate: false,
        })];
        // Native Actor::Draw order: wrapper translation/rotation/scale, then
        // Player's Judgment position and zoom. The theme sprite is a child.
        let native = HudActorTransform {
            matrix: Mat4::from_translation(Vec3::new(80.0, 40.0, 0.0))
                * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)
                * Mat4::from_scale(Vec3::new(2.0, 3.0, 1.0))
                * Mat4::from_translation(Vec3::new(0.0, -30.0, 0.0))
                * Mat4::from_scale(Vec3::new(0.5, 0.25, 1.0)),
            tint: [0.2, 0.4, 0.6, 0.8],
        };
        let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
        let mut hold_reference = None;
        for (transformed, captured, direct) in [
            (false, false, false),
            (false, false, true),
            (false, true, false),
            (true, false, false),
            (true, true, false),
        ] {
            let mut req = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            req.visual.mini_percent = 100.0;
            req.options.judgment_animation = crate::TapJudgmentAnimation::Still;
            req.capture_requests.judgment = captured;
            req.capture_requests.direct_judgment = direct;
            let prepared = prepare_notefield(&req).unwrap();
            let hud = NotefieldHudFrameView {
                combo: None,
                error_bar: None,
                counter: None,
                mini: None,
                judgment: Some(JudgmentHudFrame {
                    tap: Some(TapJudgmentHudFrame {
                        render: &render,
                        animation: req.options.judgment_animation,
                        sprite: TapJudgmentSprite {
                            source: SpriteSource::Texture("tap".into()),
                            frame_size: [80.0, 40.0],
                            frame_cols: 1,
                            frame_rows: 7,
                        },
                        transform: transformed.then_some(native),
                    }),
                    held_misses: &[],
                    held_miss_sprite: None,
                    hold_judgments: &holds,
                    hold_style: None,
                    hold_sprite: Some(IndicatorSprite {
                        source: SpriteSource::Texture("hold".into()),
                        frame_size: [80.0, 40.0],
                        frame_cols: 1,
                        frame_rows: 2,
                        scale: 1.0,
                    }),
                }),
            };
            let mut actors = Vec::new();
            let mut draws = Vec::new();
            let result = compose_notefield_hud(
                &mut actors,
                &mut draws,
                &req,
                &prepared,
                &hud,
                &mut CapturedActorScratch::with_capacities(16, 8),
            );
            assert_eq!(result.judgment_actors.is_some(), captured);
            let build = |segment| {
                deadlib_present::compose::build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                    &[segment], [0.0; 4], &metrics,
                    &deadlib_present::font::FontMap::default(), 0.1,
                    &mut TextLayoutCache::default(), &mut ComposeScratch::default(),
                    &Textures, &deadlib_present::actors::ActorResourceArena::new(0),
                )
            };
            if let Some([source]) = &result.judgment_actors {
                let capture = build(ActorSegment::new(source));
                assert!(matches!(&capture.ops[..], [deadlib_render_core::DrawOp::Sprite(run)]
                    if run.texture_handle == 1 && run.instance_count == 1));
            }
            assert_eq!(result.judgment_draw_range.is_some(), direct);
            if let Some(range) = result.judgment_draw_range {
                assert!(matches!(&draws[range], [FlatDraw::Sprite(sprite)]
                    if sprite.source.texture_key() == Some("tap")));
            }
            let frame = build(ActorSegment::new(&actors).with_flat_draws(&draws, None));
            assert_eq!(frame.sprite_instances.len(), 2, "tap and independent hold");
            for op in &frame.ops {
                let deadlib_render_core::DrawOp::Sprite(run) = op else {
                    continue;
                };
                let sprite = &frame.sprite_instances[run.instance_start as usize];
                let camera = frame.cameras[run.camera as usize];
                if run.texture_handle == 2 {
                    let geometry = (sprite.center, sprite.size, sprite.tint, camera);
                    if let Some(expected) = hold_reference {
                        assert_eq!(
                            geometry, expected,
                            "tap transform must not change hold geometry or Mini"
                        );
                    } else {
                        hold_reference = Some(geometry);
                    }
                } else if transformed {
                    assert_eq!(sprite.tint, native.tint);
                    for (local, expected_local) in [
                        ([0.0, 0.0], [170.0, 40.0]),
                        ([-30.0, 15.0], [181.25, 10.0]),
                        ([30.0, -15.0], [158.75, 70.0]),
                    ] {
                        let clip = camera
                            * Vec4::new(
                                sprite.center[0] + local[0],
                                sprite.center[1] + local[1],
                                sprite.center[2],
                                1.0,
                            );
                        let expected = [
                            (prepared.field.playfield_center_x + expected_local[0] - 320.0) / 320.0,
                            -expected_local[1] / 240.0,
                        ];
                        for axis in 0..2 {
                            assert!(
                            (clip.to_array()[axis] / clip.w - expected[axis]).abs() < 0.000002,
                                "captured={captured}, corner={local:?}: {clip:?} != {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn centered_stream_progress_keeps_style_spacing_when_mini_changes() {
        use crate::{
            CapturedActorScratch, MiniHudFrame, NotefieldHudFrameView, compose_notefield_hud,
        };
        use deadlib_present::actors::{InlineText, TextContent};

        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let frame = NotefieldHudFrameView {
            combo: None,
            error_bar: None,
            counter: None,
            mini: Some(MiniHudFrame {
                text: TextContent::frame_inline_slot(InlineText::copy_from("38.66%").unwrap(), 11),
                color: [1.0; 4],
                failed: false,
                font: "widget",
            }),
            judgment: None,
        };
        for placement in [FieldPlacement::P1, FieldPlacement::P2] {
            for (num_cols, column_width) in [(4, 64.0), (5, 50.0), (8, 64.0), (10, 50.0)] {
                for mini in [0.0, 60.0, 100.0, -50.0] {
                    let mut req = request(
                        &ns,
                        &timing,
                        &[],
                        &hides,
                        placement,
                        0,
                        1,
                        num_cols,
                        num_cols,
                    );
                    req.geometry.center_one_player = true;
                    req.geometry.field_zoom = 1.0 - mini * 0.005;
                    req.visual.mini_percent = mini;
                    req.options.counter_left = true;
                    let prepared = prepare_notefield(&req).expect("centered HUD geometry");
                    assert_eq!(prepared.field.playfield_center_x, 320.0);
                    let mut actors = Vec::new();
                    let mut draws = Vec::new();
                    compose_notefield_hud(
                        &mut actors,
                        &mut draws,
                        &req,
                        &prepared,
                        &frame,
                        &mut CapturedActorScratch::with_capacities(1, 1),
                    );
                    assert!(actors.is_empty());
                    assert_eq!(draws.len(), 1);
                    let FlatDraw::PreparedInline(text) = &draws[0] else {
                        panic!("expected direct mini indicator text");
                    };
                    assert_eq!(text.offset[0], 320.0 + column_width, "Mini {mini}");
                    assert_eq!(text.align, [0.5, 0.5]);
                }
            }
        }
    }

    #[test]
    fn typed_offset_splines_own_lane_pose_and_use_separate_receptor_samples() {
        use deadsync_gameplay::{
            SongLuaColumnOffsetWindowRuntime, SongLuaColumnSplineFrame, SongLuaColumnSplineTrack,
            SongLuaColumnTransformTarget, SongLuaEase, SongLuaSplineData,
        };
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let data = |points: &[[f32; 3]]| SongLuaSplineData {
            absolute: false,
            coefficients: deadsync_gameplay::solve_song_lua_spline(points).into(),
            constant: false,
            looping: false,
            beats_per_t: 0.5,
            receptor_t: 0.5,
            subtract_song_beat: true,
        };
        let position = data(&[[4., 6., 1.], [12., 24., 2.], [32., 64., 3.]]);
        let rotation = data(&[[0., 0., 0.], [0., 0.1, 0.2], [0.1, 0.3, 0.4]]);
        let zoom = data(&[[0.; 3], [0.1, -0.1, 0.2], [0.2, -0.3, 0.4]]);
        let tracks = [SongLuaColumnSplineTrack {
            player: 0,
            column: 0,
            time_offset: 0.0,
            frames: vec![SongLuaColumnSplineFrame {
                second: 0.0,
                position: Some(position.clone()),
                rotation: Some(rotation.clone()),
                zoom: Some(zoom.clone()),
            }]
            .into(),
        }];
        let scalar = [
            SongLuaColumnTransformTarget::OffsetX,
            SongLuaColumnTransformTarget::OffsetY,
            SongLuaColumnTransformTarget::RotationZ,
            SongLuaColumnTransformTarget::Zoom,
        ]
        .map(|target| SongLuaColumnOffsetWindowRuntime {
            target,
            column: 0,
            start_second: 0.0,
            end_second: 1.0,
            sustain_end_second: 3.0,
            from_y: 50.0,
            to_y: 50.0,
            easing: SongLuaEase::Linear,
            opt1: None,
            opt2: None,
        });
        let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.chart.visible_beat = 4.0;
        request.chart.visible_music_time_ns = 1_000_000_000;
        request.geometry.field_zoom = 0.75;
        request.song_lua.column_offsets = &scalar;
        request.song_lua.column_splines = &tracks;
        let prepared = prepare_notefield(&request).unwrap();
        let receptor = position.view().receptor(4.0);
        assert_eq!(prepared.column_splines(0).unwrap().receptor, receptor);
        assert_eq!(prepared.column_x_offsets[0], receptor[0] * 0.75);
        assert_eq!(prepared.column_rotations_deg[0], 0.0);
        assert_eq!(prepared.column_zooms[0], 1.0);

        let (offset, tangent) = prepared.spline_offsets(0, 5.25);
        assert_eq!(
            offset,
            [
                (32.0 - receptor[0]) * 0.75,
                (64.0 - receptor[1]) * 0.75,
                2.25
            ]
        );
        assert_eq!(tangent, position.view().sample(4.0, 5.25).1);
        assert_ne!(tangent, [0.0; 3]);
        assert_eq!(
            prepared.spline_rotation(0, Some(5.25), [5.0; 3]),
            [0.1_f32, 0.3, 0.4].map(|rad| rad.to_degrees() + 5.0)
        );
        assert_eq!(
            prepared.spline_zoom_xyz(0, 5.25, 0.9),
            [0.2, -0.3, 0.4].map(|v| v + 0.9)
        );
        assert_eq!(
            prepared.spline_receptor_zoom_xyz(0, 0.9),
            zoom.view().receptor(4.0).map(|v| v + 0.9)
        );
    }

    #[test]
    fn prepared_spline_receptors_follow_clock_track_changes_and_rewinds() {
        use deadsync_gameplay::{
            SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData,
        };
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let data = |points: &[[f32; 3]]| SongLuaSplineData {
            absolute: true,
            coefficients: deadsync_gameplay::solve_song_lua_spline(points).into(),
            constant: false,
            looping: false,
            beats_per_t: 0.5,
            receptor_t: 0.25,
            subtract_song_beat: false,
        };
        let tracks = [SongLuaColumnSplineTrack {
            player: 0,
            column: 0,
            time_offset: 0.0,
            frames: vec![
                SongLuaColumnSplineFrame {
                    second: 0.0,
                    position: Some(data(&[[0.0; 3], [32.0, 64.0, 16.0], [0.0, 128.0, 0.0]])),
                    rotation: None,
                    zoom: None,
                },
                SongLuaColumnSplineFrame {
                    second: 2.0,
                    position: None,
                    rotation: None,
                    zoom: None,
                },
                SongLuaColumnSplineFrame {
                    second: 4.0,
                    position: Some(data(&[[12.0, 24.0, 6.0], [-12.0, -24.0, -6.0]])),
                    rotation: None,
                    zoom: None,
                },
            ]
            .into(),
        }];
        let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.song_lua.column_splines = &tracks;
        request.geometry.field_zoom = 0.75;
        for (seconds, beat) in [(0, 0.125), (1, 0.25), (3, 1.75), (5, 0.375), (0, 0.125)] {
            request.chart.visible_music_time_ns = seconds * 1_000_000_000;
            request.chart.visible_beat = beat;
            let prepared = prepare_notefield(&request).unwrap();
            let column = prepared.column_splines(0).unwrap();
            let spline = column.position;
            let expected = spline.receptor(beat);
            assert_eq!(
                column.receptor.map(f32::to_bits),
                expected.map(f32::to_bits)
            );
            assert_eq!(prepared.column_splines(1).unwrap().receptor, [0.0; 3]);
            if spline.enabled && spline.absolute {
                assert_eq!(
                    prepared.field.column_receptor_ys[0].to_bits(),
                    (prepared.spline_origin_y + expected[1] * prepared.field_zoom).to_bits()
                );
            }
        }
    }

    fn note(column: usize) -> Note {
        Note {
            participant: None,
            beat: 0.0,
            quantization_idx: 0,
            column,
            note_type: NoteType::Hold,
            row_index: 0,
            result: None,
            early_result: None,
            hold: None,
            mine_result: None,
            is_fake: false,
            can_be_judged: true,
        }
    }

    #[test]
    fn note_travel_uses_the_selected_clock_and_falls_back_for_missing_endpoints() {
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let notes = [1.5, 2.5, 3.5].map(|beat| Note {
            beat,
            note_type: NoteType::Tap,
            ..note(0)
        });
        let lanes = [vec![0, 1, 2]
            .into_iter()
            .map(|index| deadsync_gameplay::ChartNoteIndex::try_from_usize(index).unwrap())
            .collect()];
        let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.chart.lane_note_row_indices = &lanes;
        request.chart.visible_music_time_ns = 1_000_000_000;
        request.chart.note_time_cache_ns = &[3_000_000_000];
        request.chart.hold_end_time_cache_ns = &[4_000_000_000, i64::MIN];
        request.chart.note_displayed_beat_cache = &[[5.0, 6.0], [f32::NAN; 2]];

        for (speed, rate, edit, raw_head, raw_tail) in [
            (ScrollSpeedSetting::CMod(600.0), 1.0, false, 1280.0, 1920.0),
            (ScrollSpeedSetting::CMod(600.0), 2.0, false, 640.0, 960.0),
            (ScrollSpeedSetting::XMod(1.0), 1.0, false, 256.0, 320.0),
            (ScrollSpeedSetting::MMod(480.0), 1.0, false, 256.0, 320.0),
            (ScrollSpeedSetting::XMod(1.0), 1.0, true, 32.0, 192.0),
        ] {
            request.geometry.scroll_speed = speed;
            request.chart.music_rate = rate;
            request.view.edit_beat_bars = edit;
            let prepared = prepare_notefield(&request).unwrap();
            let travel = &prepared.notes.as_ref().unwrap().travel;
            let mut emitted = Vec::new();
            travel.visit_note_heads(
                &request.chart,
                0,
                0,
                (0, notes.len()),
                |index, _| index != 2,
                |index, _, y| emitted.push((index, y.to_bits())),
            );
            assert_eq!(
                emitted,
                [
                    (0, travel.adjusted(raw_head).to_bits()),
                    (1, travel.adjusted(travel.raw_beat(notes[1].beat)).to_bits()),
                ]
            );
            assert_eq!(
                travel
                    .raw_note_endpoint(&request.chart, 0, 4.0, true)
                    .to_bits(),
                f32::to_bits(raw_tail)
            );
            assert_eq!(
                travel
                    .raw_note_endpoint(&request.chart, 1, 4.5, true)
                    .to_bits(),
                travel.raw_beat(4.5).to_bits()
            );
        }
    }

    #[test]
    fn shared_lane_effects_follow_beat_layout_and_column_mod_changes() {
        use crate::compose::{NotefieldLayoutCache, prepare_notefield_cached};
        use crate::transforms::{move_col_extra, note_world_z_with_field_zoom};
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.visual.visual.tiny = 0.125;
        request.visual.visual.tornado_z = 0.6;
        request.visual.visual.confusion = 0.3;
        request.visual.visual.tipsy = 0.33;
        request.visual.visual.move_z_cols[0] = 0.25;
        request.visual.visual.confusion_y_offset_cols[0] = 0.17;
        let mut layout = NotefieldLayoutCache::default();
        for (beat, spacing, tiny) in [
            (1.25, 1.0, -0.25),
            (4.5, 1.0, -0.25),
            (5.0, 1.0, 0.83),
            (5.5, 1.2, 0.83),
        ] {
            request.chart.visible_beat = beat;
            request.arrow_effect_time_s = f64::from(beat);
            request.visual.spacing_multiplier = spacing;
            request.visual.visual.tiny_cols[0] = tiny;
            let mut prepared = None;
            let prepared =
                prepare_notefield_cached(&mut prepared, &request, Some(&mut layout)).unwrap();
            let notes = prepared.notes.as_ref().unwrap();
            let mut lanes = Lanes::empty();
            crate::field_frame::prepare_lane_effects(&mut lanes, &request, prepared, notes);
            assert_eq!(lanes.len(), prepared.frame_plan.num_cols);
            for (col, lane) in lanes.iter().enumerate() {
                let visual = &request.visual.visual;
                let mut params = gameplay_visual_effect_params(visual, col);
                params.col_x = notes.columns().unzoomed_col_offsets[col];
                params.tornado_z_bounds = notes.columns().tornado_z_bounds[col];
                let direct = crate::lane_note_transform_cache(beat, params);
                assert_eq!(
                    lane.offset_y.to_bits(),
                    notes.travel.lane_offset(col).to_bits()
                );
                assert_eq!(
                    lane.transform.receptor_rotation_z_deg.to_bits(),
                    visual_confusion_rotation_deg(beat, &params).to_bits()
                );
                let move_z = move_col_extra(&visual.move_z_cols, col);
                for travel in [-20.75, 0.0, 128.125] {
                    let zoom = |transform| {
                        crate::visual_arrow_effect_zoom_cached(travel, transform, 1.0).to_bits()
                    };
                    assert_eq!(zoom(&lane.transform), zoom(&direct));
                    let depth = |move_z, transform| {
                        note_world_z_with_field_zoom(
                            travel,
                            prepared.field_zoom,
                            move_z,
                            notes.note_depth_frame_cache,
                            transform,
                        )
                        .to_bits()
                    };
                    assert_eq!(depth(lane.move_z, &lane.transform), depth(move_z, &direct));
                }
            }
        }
    }

    fn active_hold(note_index: usize) -> ActiveHold {
        ActiveHold {
            note_index,
            start_time_ns: 0,
            end_time_ns: 2_000_000_000,
            note_type: NoteType::Hold,
            let_go: false,
            is_pressed: true,
            life: 1.0,
            last_update_time_ns: 100_000_000,
        }
    }

    fn tap() -> Option<ActiveTapExplosion> {
        Some(ActiveTapExplosion {
            window: "W1",
            bright: false,
            elapsed: 0.1,
            duration: 1.0,
            start_beat: 0.0,
            effect_started_at_screen_s: 0.0,
        })
    }

    fn mine() -> Option<ActiveMineExplosion> {
        Some(ActiveMineExplosion {
            elapsed: 0.1,
            duration: 1.0,
            started_at_screen_s: 0.0,
        })
    }

    fn source(slot: &TestSlot) -> SpriteSource {
        SpriteSource::TextureHandle {
            key: Arc::clone(&slot.key),
            handle: 1,
            generation: 1,
        }
    }

    fn hold_emitter() -> HoldEmitter<TestSlot> {
        HoldEmitter {
            flash: deadsync_noteskin::TapExplosionLayer {
                slot: TestSlot::new("held-flash"),
                animation: deadsync_noteskin::parse_explosion_animation(
                    "blend,BlendMode_Add;diffuse,1,0.9411765,0.39215687,0.9;zoom,1;linear,0.15;diffuse,0,0,0,1;zoom,1.25",
                ),
            },
            interval_s: 4.0 / 60.0,
            count: 3,
        }
    }

    #[test]
    fn hold_emitter_cycles_children_and_finishes_queued_flash_after_off() {
        let emitter = hold_emitter();
        let mut state = HoldEmitterState::default();
        state.update(0.0, Some(false), Some(&emitter));
        assert_eq!(&state.flashes[..3], &[Some(0.0), None, None]);
        state.update(0.05, Some(false), Some(&emitter));
        state.update(0.10, Some(false), Some(&emitter));
        state.update(0.14, Some(false), Some(&emitter));
        assert_eq!(&state.flashes[..3], &[Some(0.0), Some(0.05), Some(0.10)]);
        state.update(0.14, None, Some(&emitter));
        state.update(0.19, None, Some(&emitter));
        state.update(0.21, None, Some(&emitter));
        assert_eq!(&state.flashes[..3], &[Some(0.19), None, Some(0.10)]);
        assert!(state.next_emit_s.is_none());
        state.update(0.40, None, Some(&emitter));
        assert!(state.flashes.iter().all(Option::is_none));
        state.update(0.41, Some(true), Some(&emitter));
        assert!(state.is_roll);
        assert_eq!(&state.flashes[..3], &[None, Some(0.41), None]);
        state.update(0.41, Some(true), Some(&emitter));
        assert_eq!(
            state.next_child, 2,
            "drawing another view must not emit twice"
        );
        state.update(0.45, None, Some(&emitter));
        state.update(0.46, Some(true), Some(&emitter));
        assert_eq!(
            &state.flashes[..3],
            &[None, None, Some(0.46)],
            "On finishes old child tweens"
        );
        state.update(1000.0, Some(true), Some(&emitter));
        assert!(
            state.flashes.iter().all(Option::is_none),
            "children consume the entire long frame delta"
        );
        state.update(0.0, Some(false), Some(&emitter));
        assert_eq!(
            &state.flashes[..3],
            &[Some(0.0), None, None],
            "rewinding resets the emitter"
        );
        let mut emitter = emitter;
        emitter.interval_s = 0.125;
        let mut state = HoldEmitterState::default();
        state.update(0.0, Some(false), Some(&emitter));
        state.update(0.125, Some(false), Some(&emitter));
        assert_eq!(
            state.next_child, 1,
            "a zero-duration command waits for positive remaining delta"
        );
        state.update(0.25, Some(false), Some(&emitter));
        assert_eq!(
            state.next_child, 2,
            "an exact second boundary must not emit twice"
        );
    }

    #[test]
    fn held_flash_layers_draw_additively_without_tap_or_receptor() {
        let mut skin = noteskin();
        skin.hold_columns[0].emitter = Some(hold_emitter());
        skin.hold_columns[0].explosion = None;
        skin.hold.explosion = None;
        let emitter = skin.hold_columns[0].emitter.as_ref().unwrap();
        let mut state = HoldEmitterState::default();
        for now in [0.0, 0.05, 0.10, 0.14] {
            state.update(now, Some(false), Some(emitter));
        }
        // Off must retain the fading children even with no active hold or tap.
        state.update(0.14, None, Some(emitter));
        let timing = TimingData::default();
        let notes = [note(0)];
        let hides = SongLuaNoteHideWindows::default();
        let mut request = request(
            &skin,
            &timing,
            &notes,
            &hides,
            FieldPlacement::P1,
            0,
            1,
            2,
            2,
        );
        request.settings.hide_targets = true;
        request.visual.elapsed_screen_s = 0.14;
        let prepared = prepare_notefield(&request).unwrap();
        let frame = NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: None,
            mine_explosions: None,
            lanes: std::array::from_fn(|col| NotefieldLaneFeedback {
                hold_emitter: if col == 0 {
                    &state
                } else {
                    &HoldEmitterState::IDLE
                },
                ..Default::default()
            })
            .into(),
            countdown_font: "test",
            countdown_text_slot: 0,
        };
        let mut draws = Vec::new();
        compose_notefield_feedback(
            &mut draws,
            &mut Vec::new(),
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );
        assert_eq!(sprite_keys(&draws), ["held-flash"; 3]);
        for (draw, age) in draws.iter().zip([0.14, 0.09, 0.04]) {
            let FlatDraw::Sprite(sprite) = draw else {
                panic!("expected flash sprite");
            };
            assert_eq!(sprite.blend, deadlib_render_core::BlendMode::Add);
            assert!((sprite.tint[0] - (1.0 - age / 0.15)).abs() < 1e-5);
            assert!((sprite.size[0] / 64.0 - (1.0 + age / 0.15 * 0.25)).abs() < 1e-5);
            assert_eq!(sprite.z, crate::style::HOLD_EXPLOSION_Z);
        }
    }

    fn sprite_keys(draws: &[FlatDraw]) -> Vec<&str> {
        draws
            .iter()
            .filter_map(|draw| match draw {
                FlatDraw::Sprite(FlatSprite {
                    source: SpriteSource::TextureHandle { key, .. },
                    ..
                }) => Some(key.as_ref()),
                _ => None,
            })
            .collect()
    }

    fn sprite_positions(draws: &[FlatDraw]) -> Vec<(&str, [f32; 2])> {
        draws
            .iter()
            .filter_map(|draw| match draw {
                FlatDraw::Sprite(FlatSprite {
                    source: SpriteSource::TextureHandle { key, .. },
                    center,
                    ..
                }) => Some((key.as_ref(), *center)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn split_scroll_keeps_receptor_feedback_aligned_on_both_sides() {
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let hold = active_hold(0);
        let taps = [tap(), None];
        let mines = [None, mine()];
        let mut frame = spline_feedback(&taps);
        frame.lanes[0].active_hold = Some(&hold);
        frame.lanes[1].receptor_press_visual = Some((1.0, 1.0));
        frame.mine_explosions = Some(&mines);

        for (player, side) in [FieldPlacement::P1, FieldPlacement::P2]
            .into_iter()
            .enumerate()
        {
            let notes = [note(2 * player)];
            let mut req = request(&ns, &timing, &notes, &hides, side, player, 2, 2, 4);
            req.geometry.screen_width = 854.0;
            req.geometry.screen_center_x = 427.0;
            req.geometry.column_dirs[1] = -1.0;
            req.settings.notefield_offset = [20.0, 10.0];
            req.visual.scroll.split = 1.0;
            let prepared = prepare_notefield(&req).unwrap();
            let mut draws = Vec::new();
            compose_notefield_feedback(
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &req,
                &prepared,
                &frame,
                &source,
            );

            let center = deadsync_gameplay::gameplay_side_field_center_x(854.0, 427.0, player == 1)
                + if player == 0 { -20.0 } else { 20.0 };
            let normal = [center - 32.0, 125.0];
            let reverse = [center + 32.0, 395.0];
            let sprites: Vec<_> = draws
                .iter()
                .map(|draw| {
                    let FlatDraw::Sprite(sprite) = draw else {
                        panic!("expected sprite feedback");
                    };
                    (
                        sprite.source.texture_key().unwrap(),
                        sprite.center,
                        sprite.z,
                    )
                })
                .collect();
            assert_eq!(
                sprites,
                [
                    ("target0", normal, 100),
                    ("hold0", normal, 145),
                    ("target1", reverse, 100),
                    ("press1", reverse, 105),
                    ("tap0", normal, 150),
                    ("mine", reverse, 101),
                ],
                "player {player}"
            );
        }
    }

    #[test]
    fn feedback_frame_preserves_phase_and_lane_order() {
        let noteskin = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let note_hides = SongLuaNoteHideWindows::default();
        let mut request = request(
            &noteskin,
            &timing,
            &notes,
            &note_hides,
            FieldPlacement::P1,
            0,
            1,
            2,
            2,
        );
        request.visual.visual.tipsy = 0.7;
        request.visual.visual.drunk = 0.4;
        request.visual.visual.move_x_cols[0] = 0.25;
        request.visual.visual.move_y_cols[0] = -0.2;
        request.visual.visual.confusion_offset_cols[0] = 0.3;
        request.visual.visual.confusion = 0.7;
        request.visual.visual.tiny = 0.5;
        request.visual.visual.tiny_cols[1] = -0.25;
        request.visual.visual.pulse_outer = 0.75;
        request.visual.visual.pulse_period = 0.4;
        request.visual.visual.pulse_offset = 0.3;
        let mut prepared = prepare_notefield(&request).expect("test notefield should prepare");
        prepared.column_zooms[..2].copy_from_slice(&[1.75, 0.65]);
        prepared.column_rotations_deg[..2].copy_from_slice(&[13.5, -7.25]);
        let hold = active_hold(0);
        let flashes = [
            Some(ActiveColumnFlash {
                grade: JudgeGrade::Miss,
                blue_fantastic: false,
                started_at_screen_s: 0.0,
            }),
            None,
        ];
        let taps = [tap(), tap()];
        let mines = [mine(), mine()];
        let frame = NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: Some(&flashes),
            tap_explosions: Some(&taps),
            mine_explosions: Some(&mines),
            lanes: std::array::from_fn(|lane| match lane {
                0 => NotefieldLaneFeedback {
                    active_hold: Some(&hold),
                    receptor_bop_zoom: 1.0,
                    receptor_press_visual: Some((1.0, 1.0)),
                    ..NotefieldLaneFeedback::default()
                },
                1 => NotefieldLaneFeedback {
                    receptor_bop_zoom: 1.0,
                    receptor_press_visual: Some((1.0, 1.0)),
                    ..NotefieldLaneFeedback::default()
                },
                _ => NotefieldLaneFeedback::default(),
            })
            .into(),
            countdown_font: "test",
            countdown_text_slot: 17,
        };
        let mut actors = Vec::new();
        let mut hud = Vec::new();

        compose_notefield_feedback(
            &mut actors,
            &mut hud,
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );

        assert!(matches!(
            hud.first(),
            Some(FlatDraw::Sprite(FlatSprite {
                source: SpriteSource::Solid,
                ..
            }))
        ));
        assert_eq!(
            sprite_keys(&actors),
            [
                "target0", "hold0", "press0", "target1", "press1", "tap0", "tap1", "mine", "mine",
            ]
        );
        let positions = sprite_positions(&actors);
        let target = positions
            .iter()
            .find(|(key, _)| *key == "target0")
            .map(|(_, position)| *position)
            .expect("target0 position");
        let tap = positions
            .iter()
            .find(|(key, _)| *key == "tap0")
            .map(|(_, position)| *position)
            .expect("tap0 position");
        let mine = positions
            .iter()
            .find(|(key, _)| *key == "mine")
            .map(|(_, position)| *position)
            .expect("lane-zero mine position");
        assert_eq!(tap.map(f32::to_bits), target.map(f32::to_bits));
        assert_eq!(mine.map(f32::to_bits), target.map(f32::to_bits));
        let explosions: Vec<_> = actors
            .iter()
            .filter_map(|draw| match draw {
                FlatDraw::Sprite(sprite)
                    if matches!(sprite.source.texture_key(), Some("tap0" | "tap1" | "mine")) =>
                {
                    Some(sprite)
                }
                _ => None,
            })
            .collect();
        for local_col in 0..2 {
            let effect = gameplay_visual_effect_params(&request.visual.visual, local_col);
            let base_zoom = visual_arrow_effect_zoom(0.0, effect);
            let tap_zoom = base_zoom * prepared.column_zooms[local_col];
            let tap_size = crate::scale_effect_size([64.0; 2], prepared.field_zoom, tap_zoom.abs());
            let mine_size =
                crate::scale_effect_size([64.0; 2], prepared.field_zoom, base_zoom.abs());
            assert_eq!(
                explosions[local_col].size.map(f32::to_bits),
                tap_size.map(f32::to_bits)
            );
            assert_eq!(
                explosions[local_col + 2].size.map(f32::to_bits),
                mine_size.map(f32::to_bits)
            );
            let rotation = visual_confusion_rotation_deg(prepared.current_beat, &effect)
                + prepared.column_rotations_deg[local_col];
            assert_eq!(
                explosions[local_col].rot_z_deg.to_bits(),
                rotation.to_bits()
            );
        }
        assert_eq!(hud.len(), 1, "miss flash belongs to Underlay");
    }

    #[test]
    fn dark_columns_combine_with_global_dark_before_clamping() {
        let mut ns = noteskin();
        ns.receptor_idle_glow = ReceptorIdleGlow::ActorEffect;
        ns.receptor_idle_glow_layers =
            vec![Some(TestSlot::new("idle0")), Some(TestSlot::new("idle1"))];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let notes = [note(0), note(1)];
        let hold = active_hold(0);
        let taps = [tap(), tap()];
        let mut frame = spline_feedback(&taps);
        frame.lanes[0].active_hold = Some(&hold);
        for lane in &mut frame.lanes[..2] {
            lane.receptor_press_visual = Some((1.0, 1.0));
        }
        // Include negative levels and global values above 1: clamping either
        // component first would lose ITGmania's cancellation behavior.
        for (dark, columns, alphas) in [
            (0.25, [0.25, -0.5], [0.5, 1.0]),
            (1.5, [-1.0, -0.75], [0.5, 0.25]),
            (0.0, [1.0, 0.0], [0.0, 1.0]),
            (1.0, [0.0, 1.0], [0.0, 0.0]),
        ] {
            // P2 uses player-local column indices, even with a global offset.
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P2, 1, 2, 2, 4);
            request.visual.visibility.dark = dark;
            request.visual.visibility.dark_cols[..2].copy_from_slice(&columns);
            let prepared = prepare_notefield(&request).unwrap();
            let mut draws = Vec::new();
            compose_notefield_feedback(
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &request,
                &prepared,
                &frame,
                &source,
            );
            let alpha_for = |key| {
                draws.iter().find_map(|draw| match draw {
                    FlatDraw::Sprite(sprite) if sprite.source.texture_key() == Some(key) => {
                        Some(sprite.tint[3])
                    }
                    _ => None,
                })
            };
            for (keys, alpha) in [
                ["target0", "idle0", "press0"],
                ["target1", "idle1", "press1"],
            ]
            .into_iter()
            .zip(alphas)
            {
                for key in keys {
                    assert_eq!(
                        alpha_for(key),
                        (alpha > 0.0).then_some(alpha),
                        "{key}, global={dark}, columns={columns:?}"
                    );
                }
            }
            assert_eq!(
                alpha_for("hold0"),
                Some(1.0),
                "dark must preserve hold feedback"
            );
            assert_eq!(
                alpha_for("tap0"),
                Some(2.0 / 3.0),
                "dark must preserve tap feedback"
            );
            assert_eq!(
                alpha_for("tap1"),
                Some(2.0 / 3.0),
                "dark must preserve tap feedback"
            );
        }
    }

    #[test]
    fn receptor_beat_effects_preserve_lane_tints_and_delay_boundaries() {
        let mut ns = noteskin();
        ns.receptor_pulse = ReceptorPulse {
            effect_color1: [0.25, 0.5, 0.75, 0.6],
            effect_color2: [0.9, 0.7, 0.3, 0.2],
            ramp_to_half: 0.25,
            hold_at_half: 0.125,
            ramp_to_full: 0.5,
            hold_at_full: 0.125,
            ..ReceptorPulse::default()
        };
        ns.receptor_idle_glow_layers =
            vec![Some(TestSlot::new("idle0")), Some(TestSlot::new("idle1"))];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let frame = spline_feedback(&[]);
        for idle in [
            ReceptorIdleGlow::None,
            ReceptorIdleGlow::BeatFade,
            ReceptorIdleGlow::ActorEffect,
        ] {
            ns.receptor_idle_glow = idle;
            for (beat, in_delay, hide_targets) in [
                (-0.25, false, false),
                (0.0, false, false),
                (0.25, false, false),
                (0.5, false, false),
                (0.75, false, false),
                (4.0, true, false),
                (0.25, false, true),
                (f32::NAN, false, false),
            ] {
                let mut request =
                    request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.visible_beat = beat;
                request.chart.is_in_delay = in_delay;
                request.visual.visibility.dark = 0.25;
                request.settings.hide_targets = hide_targets;
                let prepared = prepare_notefield(&request).unwrap();
                let mut draws = Vec::new();
                compose_notefield_feedback(
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let mut expected = Vec::new();
                if !hide_targets {
                    for (local_col, (target_key, idle_key)) in
                        [("target0", "idle0"), ("target1", "idle1")]
                            .into_iter()
                            .enumerate()
                    {
                        let color = ns.receptor_pulse.color_for_beat(beat);
                        let alpha = color[3] * 1.0 * prepared.receptor_alphas[local_col];
                        if alpha > f32::EPSILON {
                            expected.push((
                                target_key,
                                [color[0], color[1], color[2], alpha].map(f32::to_bits),
                            ));
                        }
                        let alpha =
                            idle.alpha(beat, in_delay) * 1.0 * prepared.receptor_alphas[local_col];
                        if idle.is_visible() && alpha > f32::EPSILON {
                            expected.push((idle_key, [1.0, 1.0, 1.0, alpha].map(f32::to_bits)));
                        }
                    }
                }
                let actual: Vec<_> = draws
                    .iter()
                    .map(|draw| {
                        let FlatDraw::Sprite(sprite) = draw else {
                            panic!("receptor sprite")
                        };
                        (
                            sprite.source.texture_key().unwrap(),
                            sprite.tint.map(f32::to_bits),
                        )
                    })
                    .collect();
                assert_eq!(
                    actual, expected,
                    "beat={beat}, delay={in_delay}, idle={idle:?}"
                );
            }
        }
    }

    #[test]
    fn square_z_moves_receptors_and_live_explosions_at_zero_travel() {
        let ns = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let hides = SongLuaNoteHideWindows::default();
        let hold = active_hold(0);
        let taps = [tap(), None];
        let mines = [mine(), None];
        let mut feedback = spline_feedback(&taps);
        feedback.lanes[0].active_hold = Some(&hold);
        feedback.mine_explosions = Some(&mines);
        // Native RageSquare vectors at the receptor, with independent X/Z phases.
        for (offset, period, expected_z) in
            [(0.0, 0.0, -32.0), (32.0, 0.0, 32.0), (64.0, 1.0, 32.0)]
        {
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.visual.visual.square = 0.5;
            request.visual.visual.square_z = 1.0;
            request.visual.visual.square_z_offset = offset;
            request.visual.visual.square_z_period = period;
            let prepared = prepare_notefield(&request).expect("prepared field");
            let mut draws = Vec::new();
            compose_notefield_feedback(
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &request,
                &prepared,
                &feedback,
                &source,
            );
            for key in ["target0", "hold0", "tap0", "mine"] {
                let sprite = draws
                    .iter()
                    .find_map(|draw| match draw {
                        FlatDraw::Sprite(sprite)
                            if matches!(&sprite.source,
                        SpriteSource::TextureHandle { key: name, .. } if name.as_ref() == key) =>
                        {
                            Some(sprite)
                        }
                        _ => None,
                    })
                    .expect("rendered receptor or explosion");
                assert_eq!(sprite.world_z, expected_z, "{key}");
                assert_eq!(
                    sprite.center[0],
                    prepared.field.playfield_center_x - 32.0 - 16.0
                );
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn riddle_note_and_feedback_rotation_match_native_vertices() {
        use deadlib_present::compose::{ActorSegment, ComposeScratch};
        struct Textures;
        impl deadlib_present::texture::TextureContext for Textures {
            fn texture_registry_generation(&self) -> u64 {
                1
            }
            fn texture_dims(&self, _: &str) -> Option<deadlib_present::texture::TextureMeta> {
                Some(deadlib_present::texture::TextureMeta { w: 64, h: 64 })
            }
            fn sprite_sheet_dims(&self, _: &str) -> (u32, u32) {
                (1, 1)
            }
            fn texture_handle(&self, _: &str) -> u64 {
                1
            }
        }
        let native: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/itgmania-actors/riddle-rotation.json"
        )))
        .expect("native Riddle rotation fixture");
        let cases = [
            (103.125, 0.8, 0.0, 0.0),
            (103.25, -0.4, 0.0, 0.0),
            (200.0, std::f32::consts::FRAC_PI_2, 0.0, 0.0),
            (3.5, 0.4, 1.5, 0.0),
            (3.5, -0.4, -1.5, 0.0),
            (68.0, 0.0, 0.0, -0.5),
        ];
        let ns = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let hides = SongLuaNoteHideWindows::default();
        let hold = active_hold(0);
        let taps = [tap(), None];
        let mut feedback = spline_feedback(&taps);
        feedback.lanes[0].active_hold = Some(&hold);
        let metrics = deadlib_present::space::Metrics::centered(640.0, 480.0);
        let mut checked = 0;
        for (index, (beat, offset, confusion, dizzy)) in cases.into_iter().enumerate() {
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.visual.current_display_beat = beat;
            request.chart.visible_beat = beat;
            request.visual.visual.confusion_offset = offset;
            request.visual.visual.confusion = confusion;
            request.visual.visual.dizzy = dizzy;
            let prepared = prepare_notefield(&request).expect("prepared field");
            let mut draws = Vec::new();
            compose_notefield_feedback(
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &request,
                &prepared,
                &feedback,
                &source,
            );
            let find = |key| {
                draws
                    .iter()
                    .find_map(|draw| match draw {
                        FlatDraw::Sprite(sprite)
                            if matches!(&sprite.source,
                    SpriteSource::TextureHandle { key: name, .. } if name.as_ref() == key) =>
                        {
                            Some(sprite.clone())
                        }
                        _ => None,
                    })
                    .expect("rendered feedback source")
            };
            let receptor = find("target0");
            let mut note = receptor.clone();
            note.rot_z_deg = crate::visual_note_rotation_z_cached(
                beat + 2.0,
                &crate::lane_note_transform_cache(
                    beat,
                    gameplay_visual_effect_params(&request.visual.visual, 0),
                ),
            );
            for (role, mut sprite) in [
                ("receptor", receptor),
                ("hold", find("hold0")),
                ("flash", find("tap0")),
                ("note", note),
            ] {
                // Isolate the shared rotation contract from noteskin pulses and layout.
                sprite.center = [320.0, 240.0];
                sprite.size = [64.0; 2];
                let draws = [FlatDraw::Sprite(sprite)];
                let frame = deadlib_present::compose::build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                    &[ActorSegment::new(&[]).with_flat_draws(&draws, None)], [0.0; 4], &metrics,
                    &deadlib_present::font::FontMap::default(), 0.0,
                    &mut deadlib_present::compose::TextLayoutCache::default(), &mut ComposeScratch::default(),
                    &Textures, &deadlib_present::actors::ActorResourceArena::new(0),
                );
                assert_eq!(frame.sprite_instances.len(), 1, "{role} must draw");
                assert_eq!(frame.ops.len(), 1, "{role} must submit geometry");
                let deadlib_render_core::DrawOp::Sprite(run) = &frame.ops[0] else {
                    panic!("sprite draw")
                };
                let sprite = &frame.sprite_instances[0];
                let camera = frame.cameras[run.camera as usize];
                let name = format!("case_{index}_{role}");
                let actor = native["samples"][0]["actors"]
                    .as_array()
                    .expect("native actors")
                    .iter()
                    .find(|a| a["name"] == name)
                    .expect("native role");
                let vertices = actor["draws"][0]["vertices"]
                    .as_array()
                    .expect("native vertices");
                for vertex in vertices {
                    let u = vertex["uv"][0].as_f64().expect("u") as f32;
                    let v = vertex["uv"][1].as_f64().expect("v") as f32;
                    let x = (u - 0.5) * sprite.size[0];
                    let y = (0.5 - v) * sprite.size[1];
                    let [sin, cos] = sprite.rot_sin_cos;
                    let clip = camera
                        * deadlib_math::Vec4::new(
                            sprite.center[0] + x * cos - y * sin,
                            sprite.center[1] + x * sin + y * cos,
                            sprite.center[2],
                            1.0,
                        );
                    for axis in 0..4 {
                        let expected = vertex["clip"][axis].as_f64().expect("native clip") as f32;
                        assert!(
                            (clip.to_array()[axis] - expected).abs() < 0.000002,
                            "{name}: {clip:?} != {}",
                            vertex["clip"]
                        );
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(
            checked, 96,
            "four textured corners for each role and rotation"
        );
    }

    #[test]
    fn hidden_idle_receptors_emit_no_feedback_actors() {
        let noteskin = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let note_hides = SongLuaNoteHideWindows::default();
        let mut request = request(
            &noteskin,
            &timing,
            &notes,
            &note_hides,
            FieldPlacement::P1,
            0,
            1,
            2,
            2,
        );
        request.settings.hide_targets = true;
        request.settings.hold_explosion_enabled = false;
        let prepared = prepare_notefield(&request).expect("test notefield should prepare");
        let inactive_taps = [None; 2];
        let inactive_mines = [const { None }; 2];
        let frame = NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: Some(&inactive_taps),
            mine_explosions: Some(&inactive_mines),
            lanes: [NotefieldLaneFeedback::default(); MAX_COLS].into(),
            countdown_font: "test",
            countdown_text_slot: 17,
        };
        let mut actors = Vec::new();
        let mut hud = Vec::new();

        compose_notefield_feedback(
            &mut actors,
            &mut hud,
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );

        assert!(actors.is_empty());
        assert!(hud.is_empty());
    }

    #[test]
    fn unavailable_explosion_assets_skip_retained_feedback_state() {
        let noteskin = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let note_hides = SongLuaNoteHideWindows::default();
        let request = request(
            &noteskin,
            &timing,
            &notes,
            &note_hides,
            FieldPlacement::P1,
            0,
            1,
            2,
            2,
        );
        let prepared = prepare_notefield(&request).expect("test notefield should prepare");
        let frame = NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: None,
            mine_explosions: None,
            lanes: std::array::from_fn(|lane| {
                (lane < 2)
                    .then_some(NotefieldLaneFeedback {
                        receptor_bop_zoom: 1.0,
                        ..NotefieldLaneFeedback::default()
                    })
                    .unwrap_or_default()
            })
            .into(),
            countdown_font: "test",
            countdown_text_slot: 17,
        };
        let mut actors = Vec::new();

        compose_notefield_feedback(
            &mut actors,
            &mut Vec::new(),
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );

        assert_eq!(sprite_keys(&actors), ["target0", "target1"]);
    }

    #[test]
    fn pump_receptors_emit_center_to_outer_draw_order() {
        let mut noteskin = noteskin();
        noteskin.receptor_off = (0..5)
            .map(|lane| TestSlot::new(format!("target{lane}")))
            .collect();
        noteskin.receptor_glow = vec![None; 5];
        noteskin.receptor_off_reverse = vec![ReceptorReverseBehavior::default(); 5];
        noteskin.receptor_glow_reverse = vec![ReceptorReverseBehavior::default(); 5];
        noteskin.column_xs = vec![-96, -48, 0, 48, 96];
        let timing = TimingData::default();
        let note_hides = SongLuaNoteHideWindows::default();
        let request = request(
            &noteskin,
            &timing,
            &[],
            &note_hides,
            FieldPlacement::P1,
            0,
            1,
            5,
            5,
        );
        let prepared = prepare_notefield(&request).expect("Pump notefield should prepare");
        let frame = NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: None,
            mine_explosions: None,
            lanes: std::array::from_fn(|lane| NotefieldLaneFeedback {
                receptor_bop_zoom: if lane < 5 { 1.0 } else { 0.0 },
                ..NotefieldLaneFeedback::default()
            })
            .into(),
            countdown_font: "test",
            countdown_text_slot: 17,
        };
        let mut actors = Vec::new();

        compose_notefield_feedback(
            &mut actors,
            &mut Vec::new(),
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );

        assert_eq!(
            sprite_keys(&actors),
            ["target2", "target1", "target3", "target0", "target4"]
        );
    }

    #[test]
    fn p2_local_lanes_honor_song_lua_hiding_except_mines() {
        let noteskin = noteskin();
        let timing = TimingData::default();
        let notes = [note(2), note(3)];
        let hides = SongLuaNoteHideWindows::new(vec![SongLuaNoteHideWindowRuntime {
            column: 0,
            start_beat: 0.0,
            end_beat: 2.0,
        }]);
        let request = request(
            &noteskin,
            &timing,
            &notes,
            &hides,
            FieldPlacement::P2,
            1,
            2,
            2,
            4,
        );
        let prepared = prepare_notefield(&request).expect("P2 notefield should prepare");
        assert_eq!(prepared.frame_plan.col_start, 2);
        let holds = [active_hold(0), active_hold(1)];
        let taps = [tap(), tap()];
        let mines = [mine(), mine()];
        let cues = [ColumnCue {
            start_time: 0.0,
            duration: 1.0,
            columns: [deadsync_gameplay::ColumnCueColumn {
                column: 3,
                is_mine: false,
            }]
            .into(),
        }];
        let frame = NotefieldFeedbackFrameView {
            column_cues: Some(&cues),
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: Some(&taps),
            mine_explosions: Some(&mines),
            lanes: std::array::from_fn(|lane| {
                if lane < 2 {
                    NotefieldLaneFeedback {
                        active_hold: Some(&holds[lane]),
                        receptor_bop_zoom: 1.0,
                        receptor_press_visual: Some((1.0, 1.0)),
                        ..NotefieldLaneFeedback::default()
                    }
                } else {
                    NotefieldLaneFeedback::default()
                }
            })
            .into(),
            countdown_font: "test",
            countdown_text_slot: 17,
        };
        let mut actors = Vec::new();
        let mut hud = Vec::new();

        compose_notefield_feedback(
            &mut actors,
            &mut hud,
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &frame,
            &source,
        );

        let FlatDraw::Sprite(FlatSprite {
            source: SpriteSource::Solid,
            center,
            ..
        }) = &hud[0]
        else {
            panic!("P2 global cue should emit in Underlay");
        };
        let expected_x = prepared.field.playfield_center_x + 32.0;
        assert!((center[0] - expected_x).abs() <= 0.001);
        assert_eq!(
            sprite_keys(&actors),
            ["target1", "hold1", "press1", "tap1", "mine", "mine"]
        );
    }

    fn spline_feedback(taps: &[Option<ActiveTapExplosion>]) -> NotefieldFeedbackFrameView<'_> {
        NotefieldFeedbackFrameView {
            column_cues: None,
            column_cue_cursor: None,
            crossover_cues: None,
            crossover_cue_entries: None,
            crossover_cue_cursor: None,
            column_flashes: None,
            tap_explosions: Some(taps),
            mine_explosions: None,
            lanes: [NotefieldLaneFeedback {
                receptor_bop_zoom: 1.0,
                ..NotefieldLaneFeedback::default()
            }; MAX_COLS]
                .into(),
            countdown_font: "test",
            countdown_text_slot: 0,
        }
    }

    #[test]
    fn field_layers_keep_their_order_and_camera_scope_in_proxy_captures() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, MeasureLineMode, NotefieldCameraCache,
            NotefieldFieldFrameView, actor_from_flat_draw, compose_notefield_field,
        };
        use deadlib_present::actors::{Actor, FlatPreparedU32, SizeSpec};
        use deadsync_gameplay::{ChartNoteIndex, ColumnCueColumn};
        use deadsync_rules::note::HoldData;

        fn inside_camera(actors: &[Actor], projection: deadlib_math::Mat4) -> &[Actor] {
            let [
                Actor::CameraPush { view_proj },
                inner @ ..,
                Actor::CameraPop,
            ] = actors
            else {
                panic!("expected a camera around the field");
            };
            assert_eq!(*view_proj, projection);
            inner
        }

        fn layers(actors: &[Actor], mine_size: f32) -> Vec<(&str, i16)> {
            actors
                .iter()
                .map(|actor| match actor {
                    Actor::Sprite {
                        source: SpriteSource::Solid,
                        z,
                        ..
                    } => ("bar", *z),
                    Actor::Sprite {
                        source, z, size, ..
                    } => {
                        let key = source.texture_key().unwrap();
                        if matches!(key, "mine-core" | "mine-base") {
                            let [SizeSpec::Px(width), SizeSpec::Px(height)] = *size else {
                                panic!("expected a pixel-sized mine layer");
                            };
                            let side = if key == "mine-core" {
                                mine_size * 0.45
                            } else {
                                mine_size
                            };
                            assert_eq!([width, height], [side; 2]);
                        }
                        (key, *z)
                    }
                    Actor::TexturedMesh { texture, z, .. }
                    | Actor::ReusableTexturedMesh { texture, z, .. } => {
                        (texture.texture_key().unwrap(), *z)
                    }
                    _ => panic!("unexpected actor in the field layers"),
                })
                .collect()
        }

        let mut ns = noteskin();
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].topcap_inactive = Some(TestSlot::new("top"));
        ns.hold_columns[0].bottomcap_inactive = Some(TestSlot::new("bottom"));
        ns.note_layers = vec![
            Arc::from([TestSlot::new("tap-base"), TestSlot::new("tap-rim")]);
            2 * deadsync_noteskin::NUM_QUANTIZATIONS
        ];
        ns.mine_layers = vec![
            Arc::from([
                TestSlot::new("fill-placeholder"),
                TestSlot::new("mine-base"),
                TestSlot::new("mine-rim"),
            ]);
            2
        ];
        ns.mine_fill_slots = vec![None, Some(TestSlot::new("mine-core"))];
        let mut notes = [note(0), note(1), note(1)];
        let note_rows = [96, 120, 144];
        let kinds = [NoteType::Hold, NoteType::Tap, NoteType::Mine];
        for ((n, kind), row) in notes.iter_mut().zip(kinds).zip(note_rows) {
            n.note_type = kind;
            n.row_index = row as usize;
            n.beat = deadsync_core::timing::note_row_to_beat(row);
        }
        notes[0].hold = Some(HoldData {
            end_row_index: 144,
            end_beat: 3.0,
            result: None,
            life: 1.0,
            let_go_started_at: None,
            let_go_starting_life: 1.0,
            last_held_row_index: 96,
            last_held_beat: 2.0,
        });
        let index = |i| ChartNoteIndex::try_from_usize(i).unwrap();
        let rows = [vec![], vec![index(1), index(2)]];
        let holds = [vec![index(0)], vec![]];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut req = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        req.chart.note_itg_rows = &note_rows;
        req.chart.lane_note_row_indices = &rows;
        req.chart.lane_hold_indices = &holds;
        req.settings.measure_line_mode = MeasureLineMode::Measure;
        req.settings.mine_size_scale = 0.75;
        // Partial Stealth adds a glow pass to the hold without hiding it.
        req.visual.appearance.stealth_cols[0] = 0.25;
        req.visual.perspective.tilt = 0.4;
        let taps = [tap(), None];
        let mines = [None, mine()];
        let column_cues = [ColumnCue {
            start_time: 0.0,
            duration: 6.0,
            columns: [ColumnCueColumn {
                column: 0,
                is_mine: false,
            }]
            .into(),
        }];
        let mut feedback = spline_feedback(&taps);
        feedback.mine_explosions = Some(&mines);
        feedback.column_cues = Some(&column_cues);
        feedback.countdown_text_slot = 17;
        let frame = NotefieldFieldFrameView {
            feedback,
            completed_rows: Default::default(),
        };
        let mut capture = CapturedActorScratch::with_capacities(32, 0);
        let mut camera = NotefieldCameraCache::default();
        let mut models = ModelMeshCache::default();
        let mut meshes = HoldMeshScratch::with_columns(2);
        let mut bar_count = None;
        for (direct, field, player) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, true, true),
        ] {
            req.capture_requests = ProxyCaptureRequests {
                direct_note_field: direct,
                note_field: field,
                player,
                ..Default::default()
            };
            let prepared = prepare_notefield(&req).unwrap();
            let mut actors = Vec::new();
            let mut draws = Vec::new();
            let mut cues = Vec::new();
            let result = compose_notefield_field(
                &mut actors,
                &mut draws,
                &mut cues,
                &mut models,
                &mut meshes,
                &mut capture,
                &mut camera,
                &req,
                &prepared,
                &frame,
                &source,
            );
            assert!(
                matches!(
                    cues.as_slice(),
                    [
                        FlatDraw::Sprite(FlatSprite {
                            source: SpriteSource::Solid,
                            ..
                        }),
                        FlatDraw::PreparedU32(FlatPreparedU32 { slot: 17, .. }),
                    ]
                ),
                "the cue and countdown must stay on the HUD"
            );
            let projection = result.camera.expect("tilted field camera");
            let content = if field {
                assert!(draws.is_empty());
                assert_eq!(result.draw_range, None);
                let [shared] = result.captured_actors.as_ref().unwrap();
                let [Actor::Frame { children, .. }] = shared.as_ref() else {
                    panic!("expected a captured field");
                };
                // A NoteField proxy bypasses the Player transform. A Player
                // proxy owns the camera, so the wrapper moves inside it.
                let (proxy, content) = if player {
                    (actors.as_slice(), inside_camera(children, projection))
                } else {
                    (inside_camera(&actors, projection), children.as_slice())
                };
                assert!(
                    matches!(proxy, [Actor::SharedFrame { children, .. }] if Arc::ptr_eq(children, shared))
                );
                content
            } else {
                assert!(actors.is_empty());
                assert!(result.captured_actors.is_none());
                assert_eq!(result.draw_range, direct.then_some(0..draws.len()));
                actors.extend(draws.into_iter().map(actor_from_flat_draw));
                actors.as_slice()
            };
            let keys = layers(content, 64.0 * req.settings.mine_size_scale);
            let bars = keys.iter().take_while(|key| **key == ("bar", 80)).count();
            assert!(bars > 0, "missing measure lines: {keys:?}");
            assert_eq!(bars, *bar_count.get_or_insert(bars));
            assert_eq!(
                &keys[bars..],
                [
                    ("target0", 100),
                    ("target1", 100),
                    ("tap0", 150),
                    ("mine", 101),
                    ("body", 110),
                    ("body", 111),
                    ("top", 110),
                    ("top", 111),
                    ("bottom", 110),
                    ("bottom", 111),
                    ("head", 140),
                    ("head", 140),
                    ("tap-base", 140),
                    ("tap-rim", 140),
                    ("mine-core", 138),
                    ("mine-base", 140),
                    ("mine-rim", 140),
                ],
                "capture mode: {:?}",
                req.capture_requests
            );
        }
    }

    #[test]
    fn practice_timing_labels_follow_edit_and_playback_fields() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            TimingLabelStyle, TimingSegmentLabel, compose_notefield_field,
        };
        use deadlib_present::actors::Actor;
        use deadsync_rules::timing::{DelaySegment, StopSegment, TimingSegments};

        let ns = noteskin();
        let segments = TimingSegments {
            bpms: vec![(0.0, 120.0), (4.0, 240.0)],
            stops: vec![StopSegment {
                beat: 4.0,
                duration: 0.5,
            }],
            delays: vec![DelaySegment {
                beat: 4.0,
                duration: 0.25,
            }],
            ..TimingSegments::default()
        };
        let timing = TimingData::from_segments(0.0, 0.0, &segments, &[]);
        let bpm = TimingLabelStyle {
            color: [1.0, 0.0, 0.0, 1.0],
            left_side: true,
            offset_x: 60.0,
        };
        let stop = TimingLabelStyle {
            color: [0.8, 0.8, 0.0, 1.0],
            offset_x: 50.0,
            ..bpm
        };
        let labels = [
            TimingSegmentLabel {
                text: "240.000000".into(),
                beat: 4.0,
                style: bpm,
            },
            TimingSegmentLabel {
                text: "0.500000".into(),
                beat: 4.0,
                style: stop,
            },
            TimingSegmentLabel {
                text: "300.000000".into(),
                beat: 5.0,
                style: bpm,
            },
            TimingSegmentLabel {
                text: "999.000000".into(),
                beat: 200.0,
                style: bpm,
            },
        ];
        let hides = SongLuaNoteHideWindows::default();
        let frame = NotefieldFieldFrameView {
            feedback: spline_feedback(&[]),
            completed_rows: Default::default(),
        };
        for edit in [false, true] {
            for reverse in [false, true] {
                for rate in [0.75, 1.5] {
                    for speed in [
                        ScrollSpeedSetting::XMod(1.5),
                        ScrollSpeedSetting::CMod(240.0),
                    ] {
                        for (player, placement) in
                            [(0, FieldPlacement::P1), (1, FieldPlacement::P2)]
                        {
                            let mut request =
                                request(&ns, &timing, &[], &hides, placement, player, 2, 2, 4);
                            request.timing_labels = &labels;
                            request.chart.visible_beat = 3.0;
                            request.chart.search_beat = 3.0;
                            request.chart.visible_music_time_ns = 1_500_000_000;
                            request.chart.music_rate = rate;
                            request.visual.current_display_beat = 3.0;
                            request.visual.spacing_multiplier = 1.5;
                            request.visual.scroll.reverse = f32::from(reverse);
                            request.geometry.column_dirs =
                                [if reverse { -1.0 } else { 1.0 }; MAX_COLS];
                            request.geometry.field_zoom = 0.5;
                            request.geometry.scroll_speed = speed;
                            request.geometry.draw_distance_before_targets = 600.0;
                            request.geometry.draw_distance_after_targets = 600.0;
                            request.view.center_receptors_y = true;
                            if edit {
                                request.view.edit_beat_bars = true;
                                request.view.scroll_speed = Some(ScrollSpeedSetting::XMod(1.5));
                            }
                            let render = |request: &NotefieldComposeRequest<'_, TestSlot>| {
                                let prepared = prepare_notefield(request).unwrap();
                                let mut actors = Vec::new();
                                compose_notefield_field(
                                    &mut actors,
                                    &mut Vec::new(),
                                    &mut Vec::new(),
                                    &mut ModelMeshCache::default(),
                                    &mut HoldMeshScratch::default(),
                                    &mut CapturedActorScratch::with_capacities(32, 0),
                                    &mut NotefieldCameraCache::default(),
                                    request,
                                    &prepared,
                                    &frame,
                                    &source,
                                );
                                actors
                                    .into_iter()
                                    .filter_map(|actor| match actor {
                                        Actor::Text {
                                            content,
                                            offset,
                                            color,
                                            scale,
                                            align,
                                            ..
                                        } if labels.iter().any(|label| {
                                            label.text.as_ref() == content.as_ref()
                                        }) =>
                                        {
                                            Some((content, offset, color, scale, align))
                                        }
                                        _ => None,
                                    })
                                    .collect::<Vec<_>>()
                            };
                            let actual = render(&request);
                            assert_eq!(
                                actual.len(),
                                3,
                                "offscreen labels must be culled: edit={edit} reverse={reverse} rate={rate} speed={speed:?}"
                            );
                            let center_x = if player == 0 { 160.0 } else { 480.0 };
                            for (i, (content, offset, color, scale, align)) in
                                actual.iter().enumerate()
                            {
                                assert_eq!(content.as_ref(), labels[i].text.as_ref());
                                assert_eq!(*color, labels[i].style.color);
                                assert_eq!(*scale, [0.5; 2]);
                                assert_eq!(*align, [1.0, 0.5]);
                                let x = center_x - if i == 1 { 65.0 } else { 70.0 };
                                // At 120 BPM, beat 3 is at 1.5s; the delay puts
                                // beat 4 at 2.25s, then the stop and 240 BPM put
                                // beat 5 at 3s. X-mod/editor travel stays in beats.
                                let travel =
                                    if !edit && matches!(speed, ScrollSpeedSetting::CMod(_)) {
                                        (if i == 2 { 1.5 } else { 0.75 }) * 128.0 / rate
                                    } else {
                                        (if i == 2 { 2.0 } else { 1.0 }) * 48.0
                                    };
                                let y = 240.0 + if reverse { -travel } else { travel };
                                assert!((offset[0] - x).abs() < 0.001);
                                assert!(
                                    (offset[1] - y).abs() < 0.001,
                                    "edit={edit} reverse={reverse} rate={rate} speed={speed:?} actual={offset:?} expected_y={y}"
                                );
                            }
                            request.timing_labels = &[];
                            assert!(
                                render(&request).is_empty(),
                                "ordinary fields must not show timing annotations"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn returning_receptor_and_live_flash_share_spline_zoom() {
        let ns = noteskin();
        let timing = TimingData::default();
        let notes = [note(0)];
        let mut hides = SongLuaNoteHideWindows::new(vec![SongLuaNoteHideWindowRuntime {
            column: 0,
            start_beat: 1.0,
            end_beat: 2.0,
        }]);
        hides.set_zoom_spline(0, 1.0 / 48.0, 98);
        let taps = [tap(), None];
        let frame = spline_feedback(&taps);
        let mut prior_width = 0.0;
        for (beat, returning) in [
            (1.0 + 0.5 / 48.0, false),
            (2.0, true),
            (2.0 + 0.25 / 48.0, true),
            (2.0 + 0.5 / 48.0, true),
            (2.0 + 1.0 / 48.0, true),
        ] {
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_beat = beat;
            request.visual.current_display_beat = beat;
            let prepared = prepare_notefield(&request).expect("prepared feedback");
            let mut draws = Vec::new();
            compose_notefield_feedback(
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &request,
                &prepared,
                &frame,
                &source,
            );
            let target = draws.iter().find_map(|draw| match draw {
                FlatDraw::Sprite(sprite) if matches!(&sprite.source, SpriteSource::TextureHandle { key, .. } if key.as_ref() == "target0") => Some(sprite),
                _ => None,
            });
            if beat == 2.0 {
                assert!(target.is_none());
                assert!(!sprite_keys(&draws).contains(&"tap0"));
            } else {
                let target = target.expect("receptor grows back");
                if returning {
                    assert!(target.size[0] > prior_width && target.size[0] <= 64.001);
                    prior_width = target.size[0];
                } else {
                    assert!(
                        target.flip_x && target.flip_y,
                        "native negative spline overshoot mirrors the receptor"
                    );
                }
                let positions = sprite_positions(&draws);
                let flash = positions
                    .iter()
                    .find(|(key, _)| *key == "tap0")
                    .expect("live final-hit flash returns");
                assert_eq!(target.center, flash.1);
            }
        }
    }

    #[test]
    fn holds_without_hide_windows_match_zero_offset_sampling() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;

        let mut ns = noteskin();
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].head_active = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_active = Some(TestSlot::new("body"));
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let mut hold = note(0);
        hold.beat = 8.0;
        hold.row_index = 384;
        hold.hold = Some(HoldData {
            end_row_index: 576,
            end_beat: 12.0,
            result: None,
            life: 1.0,
            let_go_started_at: None,
            let_go_starting_life: 1.0,
            last_held_row_index: 384,
            last_held_beat: 8.0,
        });
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).unwrap()],
            vec![],
        ];
        // This column still takes the hide-window sampling path, but the window
        // cannot affect the hold. It is the reference for the empty-column path.
        let distant = SongLuaNoteHideWindows::new(vec![SongLuaNoteHideWindowRuntime {
            column: 0,
            start_beat: 1000.0,
            end_beat: 1001.0,
        }]);
        for configured_empty_spline in [false, true] {
            let mut empty = SongLuaNoteHideWindows::default();
            if configured_empty_spline {
                empty.set_zoom_spline(0, 1.0 / 48.0, 482);
            }
            assert!(!empty.has_column_hides(0));
            for beat in [
                -f32::MAX,
                -1.0,
                -0.0,
                0.0,
                8.5,
                f32::MAX,
                f32::NAN,
                f32::INFINITY,
            ] {
                assert_eq!(empty.zoom_offset(0, beat).to_bits(), 0.0_f32.to_bits());
            }
            for (note_type, beat) in [
                (NoteType::Hold, 6.0),
                (NoteType::Hold, 9.0),
                (NoteType::Roll, 6.0),
                (NoteType::Roll, 9.0),
            ] {
                hold.note_type = note_type;
                let notes = [hold.clone()];
                let render = |hides: &SongLuaNoteHideWindows| {
                    let mut request =
                        request(&ns, &timing, &notes, hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.visible_beat = beat;
                    request.chart.search_beat = beat;
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.lane_hold_indices = &lanes;
                    request.chart.note_itg_rows = &[384];
                    request.visual.current_display_beat = beat;
                    // Both cases use sliced geometry, independently of hide windows.
                    request.visual.visual.bumpy = 0.3;
                    request.visual.visual.tiny = -0.2;
                    request.visual.visual.pulse_outer = 0.25;
                    let prepared = prepare_notefield(&request).unwrap();
                    let mut active = active_hold(0);
                    active.note_type = note_type;
                    let mut feedback = spline_feedback(&[]);
                    if beat > 8.0 {
                        feedback.lanes[0].active_hold = Some(&active);
                    }
                    let frame = NotefieldFieldFrameView {
                        feedback,
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    assert!(draws.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh) if mesh.texture.texture_key().expect("asset mesh") == "body")));
                    format!("{draws:?}")
                };
                assert_eq!(render(&empty), render(&distant));
            }
        }
    }

    #[test]
    fn mixed_hold_heads_sample_the_selected_arrow_layout() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_noteskin::{NUM_QUANTIZATIONS, NoteAnimPart, runtime::SkinPart};
        use deadsync_rules::note::HoldData;

        let mut base = noteskin();
        base.notes = vec![TestSlot::new("tap-head"); 2 * NUM_QUANTIZATIONS];
        // HURG Dev TD Dark selects colors vertically; bundled Cel/Metal heads
        // select them horizontally. The latter splits a HURG sprite cell in half.
        for (part, spacing) in [
            (NoteAnimPart::Tap, [0.0, 0.125]),
            (NoteAnimPart::HoldHead, [0.03125, 0.0]),
            (NoteAnimPart::RollHead, [0.03125, 0.0]),
        ] {
            let mut metrics = base.note_display_metrics.part_texture_translate(part);
            metrics.note_color_spacing = spacing;
            base.note_display_metrics.set_part_texture_translate(part, metrics);
        }
        base.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        base.hold_columns[0].body_active = Some(TestSlot::new("body"));
        base.roll_columns = base.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).unwrap()],
            vec![],
        ];

        for layered in [false, true] {
            for (mixed, explicit) in [(false, false), (true, false), (true, true)] {
                let mut ns = base.clone();
                if layered {
                    ns.note_layers =
                        vec![
                            Arc::from([TestSlot::new("tap-head"), TestSlot::new("outline")]);
                            2 * NUM_QUANTIZATIONS
                        ];
                }
                if mixed {
                    let arrows = ns.clone();
                    ns.apply_part(&arrows, SkinPart::Arrows);
                    // Hold selections are applied after arrows during song load.
                    for part in [
                        SkinPart::HoldActive,
                        SkinPart::HoldInactive,
                        SkinPart::RollActive,
                        SkinPart::RollInactive,
                    ] {
                        ns.apply_part(&base, part);
                    }
                }
                if explicit {
                    for visuals in [&mut ns.hold_columns[0], &mut ns.roll_columns[0]] {
                        visuals.head_active = Some(TestSlot::new("head"));
                        visuals.head_inactive = Some(TestSlot::new("head"));
                        if layered {
                            let layers =
                                Arc::from([TestSlot::new("head"), TestSlot::new("outline")]);
                            visuals.head_active_layers = Some(Arc::clone(&layers));
                            visuals.head_inactive_layers = Some(layers);
                        }
                    }
                }
                for (note_type, beat) in [
                    (NoteType::Hold, 6.0),
                    (NoteType::Hold, 9.0),
                    (NoteType::Roll, 6.0),
                    (NoteType::Roll, 9.0),
                ] {
                    let mut hold = note(0);
                    hold.note_type = note_type;
                    hold.beat = 8.5;
                    hold.row_index = 408;
                    hold.quantization_idx = 1;
                    hold.hold = Some(HoldData {
                        end_row_index: 576,
                        end_beat: 12.0,
                        result: None,
                        life: 1.0,
                        let_go_started_at: None,
                        let_go_starting_life: 1.0,
                        last_held_row_index: 408,
                        last_held_beat: 8.5,
                    });
                    let notes = [hold];
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.visible_beat = beat;
                    request.chart.search_beat = beat;
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.lane_hold_indices = &lanes;
                    request.chart.note_itg_rows = &[408];
                    request.visual.current_display_beat = beat;
                    request.visual.visual.roll = 15.0;
                    request.visual.visual.confusion_x_offset = if layered {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        0.0
                    };
                    let prepared = prepare_notefield(&request).unwrap();
                    let mut active = active_hold(0);
                    active.note_type = note_type;
                    let mut feedback = spline_feedback(&[]);
                    if beat > 8.5 {
                        feedback.lanes[0].active_hold = Some(&active);
                    }
                    let frame = NotefieldFieldFrameView {
                        feedback,
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let heads: Vec<_> = draws.iter().filter_map(|draw| match draw {
                        FlatDraw::Sprite(sprite) if matches!(&sprite.source, SpriteSource::TextureHandle { key, .. } if matches!(key.as_ref(), "head" | "tap-head" | "outline")) => Some(sprite),
                        _ => None,
                    }).collect();
                    assert_eq!(heads.len(), if layered { 2 } else { 1 });
                    for head in heads {
                        assert_eq!(
                            head.rot_x_deg,
                            if layered { 90.0 } else { 0.0 },
                            "Roll excludes hold heads; ConfusionXOffset still rotates them"
                        );
                        assert_eq!(
                            head.uv_rect,
                            if mixed && !explicit {
                                [0.0, 0.125, 1.0, 1.125]
                            } else {
                                [0.03125, 0.0, 1.03125, 1.0]
                            },
                            "{note_type:?}, beat={beat}, layered={layered}, mixed={mixed}, explicit={explicit}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hidden_hold_head_keeps_visible_body_sections() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("tap-head"))
            .collect();
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].head_active = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_active = Some(TestSlot::new("body"));
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let mut hold_note = note(0);
        hold_note.beat = 8.0;
        hold_note.row_index = 384;
        hold_note.hold = Some(HoldData {
            end_row_index: 576,
            end_beat: 12.0,
            result: None,
            life: 1.0,
            let_go_started_at: None,
            let_go_starting_life: 1.0,
            last_held_row_index: 384,
            last_held_beat: 8.0,
        });
        for (note_type, beat) in [
            (NoteType::Hold, 6.0),
            (NoteType::Hold, 9.0),
            (NoteType::Roll, 6.0),
            (NoteType::Roll, 9.0),
        ] {
            let mut drawn_note = hold_note.clone();
            drawn_note.note_type = note_type;
            let notes = [drawn_note];
            let lanes = [
                vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
                vec![],
            ];
            let mut hides = SongLuaNoteHideWindows::new(vec![SongLuaNoteHideWindowRuntime {
                column: 0,
                start_beat: 8.0,
                end_beat: 10.0,
            }]);
            hides.set_zoom_spline(0, 1.0 / 48.0, 482);
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_beat = beat;
            request.chart.search_beat = beat;
            request.chart.lane_note_row_indices = &lanes;
            request.chart.lane_hold_indices = &lanes;
            request.chart.note_itg_rows = &[384];
            request.visual.current_display_beat = beat;
            let prepared = prepare_notefield(&request).expect("prepared hold field");
            let mut active = active_hold(0);
            active.note_type = note_type;
            let mut feedback = spline_feedback(&[]);
            if beat > 8.0 {
                feedback.lanes[0].active_hold = Some(&active);
            }
            let frame = NotefieldFieldFrameView {
                feedback,
                completed_rows: Default::default(),
            };
            let mut draws = Vec::new();
            compose_notefield_field(
                &mut Vec::new(),
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &mut HoldMeshScratch::default(),
                &mut CapturedActorScratch::with_capacities(32, 0),
                &mut NotefieldCameraCache::default(),
                &request,
                &prepared,
                &frame,
                &source,
            );
            assert!(!sprite_keys(&draws).contains(&"head"));
            let vertices: Vec<_> = draws
                .iter()
                .filter_map(|draw| match draw {
                    FlatDraw::TexturedMesh(mesh)
                        if mesh.texture.texture_key().expect("asset mesh") == "body" =>
                    {
                        Some(match &mesh.vertices {
                            FlatMeshVertices::Shared(v) => v.as_ref(),
                            FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                        })
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            assert!(
                !vertices.is_empty(),
                "body must render despite its hidden head"
            );
            let center_x = prepared.field.playfield_center_x - 32.0;
            assert!(
                vertices.iter().any(|v| (v.pos[0] - center_x).abs() < 0.001),
                "hidden body section collapses"
            );
            assert!(
                vertices.iter().any(|v| (v.pos[0] - center_x).abs() > 30.0),
                "tail section keeps full width"
            );
        }
    }

    #[test]
    fn draw_size_matches_native_pixel_ranges() {
        use crate::compose::NoteDrawRange;
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.geometry.draw_distance_before_targets = 720.0;
        request.geometry.draw_distance_after_targets = 130.0;
        // These constants come from the verbatim checked-out C++
        // NoteField::CalcPixelsBeforeAndAfterTargets, compiled with MSVC.
        for (size, back, tilt, mini, centered, boomerang, expected) in [
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, [-130.0, 720.0]),
            (1.0, -1.0, 0.0, 0.0, 0.0, 0.0, [0.0, 1440.0]),
            (-0.75, 0.5, 0.0, 0.0, 0.0, 0.0, [-195.0, 180.0]),
            (-1.0, -1.0, 0.0, 0.0, 0.0, 0.0, [0.0, 0.0]),
            (-1.2, -1.5, 0.0, 0.0, 0.0, 0.0, [65.0, -144.0]),
            (0.0, -1.0, 0.0, 0.0, 1.0, 1.0, [-240.0, 720.0]),
            (0.333, -0.37, -1.5, 0.8, 0.5, 0.75, [-541.0, 3023.0]),
            (-0.4, -1.0, 2.0, -0.5, -1.0, 1.5, [1080.0, 1296.0]),
            (0.25, -1.0, 0.0, 0.0, 0.003, 1.0, [0.0, 900.0]),
            (0.25, -1.0, 0.0, 0.0, -0.003, 1.0, [0.0, 900.0]),
            (-2.0, -3.0, 1.0, -2.0, 1.0, 1.0, [90.0, -3240.0]),
            (
                0.12345,
                -0.6789,
                0.4321,
                0.3456,
                0.2345,
                0.789,
                [-140.0, 1323.0],
            ),
        ] {
            request.visual.visual.draw_size = size;
            request.visual.visual.draw_size_back = back;
            request.visual.perspective.tilt = tilt;
            request.visual.mini_percent = mini * 100.0;
            request.visual.scroll.centered = centered;
            request.visual.accel.boomerang = boomerang;
            for zoom in [-0.5, 0.5, 1.0, 1.5] {
                let prepared = prepare_notefield(&request).expect("prepare native range");
                let range = NoteDrawRange::new(&request.geometry, &request.visual, mini, zoom);
                let valid = expected[0] <= expected[1];
                assert_eq!(
                    range.bounds(),
                    valid.then(|| {
                        let a = expected[0] * zoom;
                        let b = expected[1] * zoom;
                        [a.min(b), a.max(b)]
                    })
                );
                for travel in [
                    expected[0] - 0.01,
                    expected[0],
                    expected[1],
                    expected[1] + 0.01,
                ] {
                    let visible = expected[0] <= travel && travel <= expected[1];
                    assert_eq!(range.contains(travel * zoom), visible);
                    assert_eq!(prepared.draw_range.contains(travel), visible);
                }
            }
        }
    }

    #[test]
    fn draw_range_keeps_native_hold_direction_and_boomerang_peak() {
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.geometry.draw_distance_before_targets = 256.0;
        request.geometry.draw_distance_after_targets = 128.0;
        for zoom in [-0.5, 0.5, 1.0, 1.5] {
            request.geometry.field_zoom = zoom;
            let prepared = prepare_notefield(&request).expect("prepare hold range");
            // NoteDisplay::DrawHoldsInRange uses the directed original span,
            // and independently keeps a hold straddling the Boomerang peak.
            for (head, tail, head_peak, tail_peak, visible) in [
                (512.0, 768.0, true, true, false),
                (-192.0, -160.0, true, true, false),
                (-192.0, 320.0, true, true, true),
                (320.0, -192.0, false, false, false),
                (-192.0, -160.0, true, false, true),
                (256.0, 400.0, false, false, true),
                (-160.0, -128.0, true, true, true),
            ] {
                assert_eq!(
                    prepared.draw_range.hold_visible(
                        head * zoom,
                        tail * zoom,
                        head_peak,
                        tail_peak
                    ),
                    visible
                );
            }
        }
    }

    #[test]
    fn plain_note_lanes_match_the_effect_path() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_gameplay::ChartNoteIndex;

        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("note"))
            .collect();
        ns.mine_layers = (0..2).map(|_| vec![TestSlot::new("mine")].into()).collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let notes = [
            Note {
                beat: 0.5,
                note_type: NoteType::Tap,
                ..note(0)
            },
            Note {
                beat: 1.0,
                note_type: NoteType::Mine,
                ..note(1)
            },
            Note {
                beat: 1.5,
                note_type: NoteType::Fake,
                is_fake: true,
                ..note(0)
            },
        ];
        let index = |i| ChartNoteIndex::try_from_usize(i).unwrap();
        let lanes = [vec![index(0), index(2)], vec![index(1)]];
        let rows = notes
            .each_ref()
            .map(|n| deadsync_core::timing::beat_to_note_row(n.beat));
        let frame = NotefieldFieldFrameView {
            feedback: spline_feedback(&[]),
            completed_rows: Default::default(),
        };
        let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.chart.lane_note_row_indices = &lanes;
        request.chart.note_itg_rows = &rows;
        for (reverse, mini) in [(false, 0.0), (true, 0.35)] {
            request.visual.scroll.reverse = f32::from(reverse);
            request.visual.mini_percent = mini;
            request.geometry.reverse_scroll = reverse;
            request.geometry.column_dirs = [if reverse { -1.0 } else { 1.0 }; MAX_COLS];
            // Lane offsets stay live even when the rest of the pose is fixed.
            request.visual.visual.tiny_cols[0] = mini;
            request.visual.visual.move_y_cols[1] = mini;
            let mut prepared = prepare_notefield(&request).unwrap();
            let compose = |prepared: &PreparedNotefield<'_, TestSlot>| {
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &mut HoldMeshScratch::default(),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    prepared,
                    &frame,
                    &source,
                );
                draws
            };
            let plain = compose(&prepared);
            assert_eq!(
                sprite_keys(&plain)
                    .into_iter()
                    .filter(|key| *key == "note" || *key == "mine")
                    .collect::<Vec<_>>(),
                ["note", "note", "mine"],
            );
            // Empty spline lanes produce the same inputs and select the general sampler.
            prepared.splines = Some(crate::compose::PreparedSplines::owned_default());
            assert_eq!(format!("{plain:?}"), format!("{:?}", compose(&prepared)));
        }
    }

    #[test]
    fn draw_size_culls_composed_taps_and_mines_before_lane_transforms() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("note"))
            .collect();
        ns.mine_layers = (0..2).map(|_| vec![TestSlot::new("note")].into()).collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let index = deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index");
        let lanes = [vec![index], vec![]];
        // Expected masks correspond to native travels -192,-128,-64,0,64,128,256,320.
        for (size, back, visible) in [
            (0.0, 0.0, [false, true, true, true, true, true, true, false]),
            (
                -0.5,
                0.0,
                [false, true, true, true, true, true, false, false],
            ),
            (1.0, 0.0, [false, true, true, true, true, true, true, true]),
            (
                0.0,
                -1.0,
                [false, false, false, true, true, true, true, false],
            ),
            (
                -1.0,
                -1.0,
                [false, false, false, true, false, false, false, false],
            ),
            (-1.5, -1.5, [false; 8]),
        ] {
            for note_type in [NoteType::Tap, NoteType::Mine] {
                for dir in [-1.0, 1.0] {
                    for zoom in [0.5, 1.0, 1.5] {
                        for (beat, visible) in [5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 12.0, 13.0]
                            .into_iter()
                            .zip(visible)
                        {
                            let mut n = note(0);
                            n.beat = beat;
                            n.note_type = note_type;
                            let notes = [n];
                            let rows = [deadsync_core::timing::beat_to_note_row(beat)];
                            let mut request = request(
                                &ns,
                                &timing,
                                &notes,
                                &hides,
                                FieldPlacement::P1,
                                0,
                                1,
                                2,
                                2,
                            );
                            request.geometry.field_zoom = zoom;
                            request.geometry.column_dirs = [dir; MAX_COLS];
                            request.geometry.draw_distance_before_targets = 256.0;
                            request.geometry.draw_distance_after_targets = 128.0;
                            request.chart.visible_beat = 8.0;
                            request.chart.search_beat = 8.0;
                            request.chart.lane_note_row_indices = &lanes;
                            request.chart.note_itg_rows = &rows;
                            request.visual.visual.draw_size = size;
                            request.visual.visual.draw_size_back = back;
                            request.visual.visual.move_y_cols[0] = 2.0;
                            request.visual.visual.tiny = 0.5;
                            request.visual.visual.tipsy = 0.75;
                            let prepared =
                                prepare_notefield(&request).expect("prepare DrawSize field");
                            let frame = NotefieldFieldFrameView {
                                feedback: spline_feedback(&[]),
                                completed_rows: Default::default(),
                            };
                            let mut draws = Vec::new();
                            compose_notefield_field(
                                &mut Vec::new(),
                                &mut draws,
                                &mut Vec::new(),
                                &mut ModelMeshCache::default(),
                                &mut HoldMeshScratch::default(),
                                &mut CapturedActorScratch::with_capacities(32, 0),
                                &mut NotefieldCameraCache::default(),
                                &request,
                                &prepared,
                                &frame,
                                &source,
                            );
                            let keys = sprite_keys(&draws);
                            assert_eq!(
                                keys.contains(&"note"),
                                visible,
                                "{note_type:?}, beat {beat}, size {size}, back {back}, zoom {zoom}, dir {dir}"
                            );
                            assert!(
                                keys.contains(&"target0"),
                                "draw range leaves receptors visible"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn seventh_native_swap_frames_evaluate_on_their_captured_clock() {
        use deadsync_gameplay::{
            SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData,
        };
        let captures: [serde_json::Value; 2] = [
            include_str!("../../../tests/fixtures/itgmania-song-lua-micro/seventh-swap-native.json"),
            include_str!(
                "../../../tests/fixtures/itgmania-song-lua-micro/seventh-swap-approach-native.json"
            ),
        ]
        .map(|json| serde_json::from_str(json).unwrap());
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        for frame in captures
            .iter()
            .flat_map(|native| native["frames"].as_array().unwrap())
        {
            let spline = |key: &str| {
                let points: Vec<[f32; 3]> = serde_json::from_value(frame[key].clone()).unwrap();
                SongLuaSplineData {
                    absolute: true,
                    coefficients: deadsync_gameplay::solve_song_lua_spline(&points).into(),
                    constant: false,
                    looping: false,
                    beats_per_t: 0.125,
                    receptor_t: 0.0,
                    subtract_song_beat: true,
                }
            };
            let beat = frame["beat"].as_f64().unwrap() as f32;
            let second = frame["seconds"].as_f64().unwrap() as f32;
            let note = frame["note_beat"].as_f64().unwrap() as f32;
            let tracks = [SongLuaColumnSplineTrack {
                player: 0,
                column: 0,
                time_offset: 0.0,
                frames: vec![SongLuaColumnSplineFrame {
                    second,
                    position: Some(spline("position_points")),
                    rotation: None,
                    zoom: Some(spline("zoom_points")),
                }]
                .into(),
            }];
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_music_time_ns =
                deadsync_core::song_time::song_time_ns_from_seconds(second);
            request.chart.visible_beat = beat;
            request.song_lua.column_splines = &tracks;
            let prepared = prepare_notefield(&request).unwrap();
            let position = prepared.spline_sample(0, note).0;
            for axis in 0..3 {
                let expected = frame["position"][axis].as_f64().unwrap() as f32;
                assert!(
                    (position[axis] - expected).abs() < 0.001,
                    "native first arrow at beat {beat}, axis {axis}: {position:?}"
                );
            }
            let zoom = prepared.spline_zoom(0, note, 1.0);
            assert!(
                (zoom - frame["zoom"][0].as_f64().unwrap() as f32).abs() < 0.00001,
                "native first arrow size at beat {beat}: {zoom}"
            );
            if let Some(neighbor) = frame.get("neighbor_position") {
                // All lanes share this Y path. Check the following up arrow
                // against its independent native observation too: the first
                // arrow's spline bend changes their spacing before the swap.
                let following_y = prepared.spline_sample(0, 131.0).0[1];
                let expected_y = neighbor[1].as_f64().unwrap() as f32;
                assert!(
                    (following_y - expected_y).abs() < 0.001,
                    "native following arrow at beat {beat}: {following_y} vs {expected_y}"
                );
            }
        }
    }

    #[test]
    fn compiled_splines_share_reference_clocks_between_frames() {
        use deadsync_gameplay::{
            SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData,
        };
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        for rate in [0.75, 1.0, 1.5] {
            let track = [SongLuaColumnSplineTrack {
                player: 0,
                column: 0,
                time_offset: 0.0,
                frames: (0..4)
                    .map(|frame| {
                        let second = frame as f32 * rate / 60.0;
                        let beat = timing.get_beat_for_time(second);
                        SongLuaColumnSplineFrame {
                            second,
                            position: Some(SongLuaSplineData {
                                absolute: true,
                                coefficients: deadsync_gameplay::solve_song_lua_spline(&[
                                    [16.0 * beat, -32.0 * beat, 8.0 * beat],
                                    [
                                        16.0 * (1.0 + beat),
                                        -32.0 * (1.0 + beat),
                                        8.0 * (1.0 + beat),
                                    ],
                                ])
                                .into(),
                                constant: false,
                                looping: false,
                                beats_per_t: 1.0,
                                receptor_t: 0.0,
                                subtract_song_beat: true,
                            }),
                            rotation: None,
                            zoom: Some(SongLuaSplineData {
                                absolute: true,
                                coefficients: deadsync_gameplay::solve_song_lua_spline(&[
                                    [1.0 + beat; 3],
                                    [2.0 + beat; 3],
                                ])
                                .into(),
                                constant: false,
                                looping: false,
                                beats_per_t: 1.0,
                                receptor_t: 0.0,
                                subtract_song_beat: true,
                            }),
                        }
                    })
                    .collect::<Vec<_>>()
                    .into(),
            }];
            // Native: z(t,b)=1+t+(b-t)=1+b. Mixing a 60 Hz captured
            // control point with a fresh 240 Hz song beat makes this constant
            // note size fall then jump back every reference frame.
            for tick in 0..12 {
                let second = tick as f32 * rate / 240.0;
                let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.music_rate = rate;
                request.chart.visible_music_time_ns =
                    deadsync_core::song_time::song_time_ns_from_seconds(second);
                request.chart.visible_beat = timing.get_beat_for_time(second);
                request.song_lua.column_splines = &track;
                let prepared = prepare_notefield(&request).unwrap();
                let (position, tangent) = prepared.spline_sample(0, 0.5);
                for axis in 0..3 {
                    let slope = [16.0, -32.0, 8.0][axis];
                    assert!(
                        (position[axis] - slope * 0.5).abs() < 0.00001,
                        "position at tick {tick}, axis {axis}: {position:?}"
                    );
                    assert!((tangent[axis] - slope).abs() < 0.00001);
                    let receptor = prepared.column_splines(0).unwrap().receptor[axis];
                    let captured_beat = timing.get_beat_for_time((tick / 4) as f32 * rate / 60.0);
                    assert!(
                        (receptor - slope * captured_beat).abs() < 0.00001,
                        "position receptor at tick {tick}, axis {axis}"
                    );
                    let pinned = prepared.spline_sample(0, request.chart.visible_beat).0[axis];
                    assert!(
                        (pinned - receptor).abs() < 0.00001,
                        "position held head at tick {tick}, axis {axis}"
                    );
                }
                let zoom = prepared.spline_zoom(0, 1.0, 0.7);
                assert!(
                    (zoom - 2.0).abs() < 0.00001,
                    "tick {tick}: scale oscillated to {zoom}"
                );
                let pinned = prepared.spline_zoom(0, request.chart.visible_beat, 0.7);
                let receptor = prepared.spline_receptor_zoom_xyz(0, 0.7)[0];
                let expected = 1.0 + request.chart.visible_beat;
                assert!(
                    (pinned - expected).abs() < 0.00001,
                    "held head at tick {tick}"
                );
                assert!(
                    (receptor - expected).abs() < 0.00001,
                    "receptor at tick {tick}"
                );
            }
            let mut sparse = track.clone();
            let mut frames = sparse[0].frames.to_vec();
            frames[1].second = 1.0;
            frames[1].zoom = None;
            frames.truncate(2);
            sparse[0].frames = frames.into();
            for second in [0.25, 0.999, 1.0, 1.1] {
                let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.visible_music_time_ns =
                    deadsync_core::song_time::song_time_ns_from_seconds(second);
                request.chart.visible_beat = timing.get_beat_for_time(second);
                request.song_lua.column_splines = &sparse;
                let prepared = prepare_notefield(&request).unwrap();
                let expected = if second >= 1.0 {
                    0.7
                } else {
                    sparse[0].frames[0]
                        .zoom
                        .as_ref()
                        .unwrap()
                        .view()
                        .sample(request.chart.visible_beat, 1.0)
                        .0[0]
                };
                assert_eq!(
                    prepared.spline_zoom(0, 1.0, 0.7),
                    expected,
                    "sparse/disabled at {second}"
                );
            }
        }
    }

    #[test]
    fn compiled_spline_curvature_uses_the_render_beat() {
        use deadsync_gameplay::{SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData};
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        // Native CubicSpline evaluates a+b*t+c*t^2+d*t^3 at the draw beat.
        // The position controls stay quadratic while an independent zoom
        // write keeps the track sampled at 60 Hz. A lerp of already-evaluated
        // poses replaces that quadratic with a different chord every frame.
        let curve = |beat: f32, zoom: bool| SongLuaSplineData {
            absolute: true,
            coefficients: vec![
                [[if zoom { 1.0 + beat } else { 0.0 }, 0.0, 1.0, 0.0]; 3],
                [[if zoom { 2.0 + beat } else { 1.0 }, 2.0, 0.0, 0.0]; 3],
            ].into(),
            constant: false, looping: false, beats_per_t: 1.0,
            receptor_t: 0.0, subtract_song_beat: true,
        };
        let tracks = [SongLuaColumnSplineTrack {
            player: 0, column: 0, time_offset: 0.0,
            frames: (0..4).map(|frame| {
                let second = frame as f32 / 60.0;
                let beat = timing.get_beat_for_time(second);
                SongLuaColumnSplineFrame {
                    second, position: Some(curve(beat, false)), rotation: None, zoom: Some(curve(beat, true)),
                }
            }).collect::<Vec<_>>().into(),
        }];
        for tick in 0..12 {
            let second = tick as f32 / 240.0;
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_music_time_ns = deadsync_core::song_time::song_time_ns_from_seconds(second);
            let beat = timing.get_beat_for_time(second);
            request.chart.visible_beat = beat;
            request.song_lua.column_splines = &tracks;
            let prepared = prepare_notefield(&request).unwrap();
            let relative = 0.5 - beat;
            let (position, derivative) = prepared.spline_sample(0, 0.5);
            assert!((position[0] - relative * relative).abs() < 0.000001,
                "quadratic position at tick {tick}: {} vs {}", position[0], relative * relative);
            assert!((derivative[0] - 2.0 * relative).abs() < 0.000001);
            assert!((prepared.spline_zoom(0, 0.5, 0.7) - (1.0 + beat + relative * relative)).abs() < 0.000001);
        }
    }

    #[test]
    fn compiled_spline_steps_do_not_anticipate_native_point_writes() {
        use deadsync_gameplay::{SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData};
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let tracks = [SongLuaColumnSplineTrack {
            player: 0, column: 0, time_offset: 0.0,
            frames: (0..4).map(|frame| {
                let second = frame as f32 / 60.0;
                let beat = timing.get_beat_for_time(second);
                let sign = if frame < 2 { -1.0 } else { 1.0 };
                let spline = |points: &[[f32; 3]]| SongLuaSplineData {
                    absolute: true,
                    coefficients: deadsync_gameplay::solve_song_lua_spline(points).into(),
                    constant: false, looping: false, beats_per_t: 1.0,
                    receptor_t: 0.0, subtract_song_beat: true,
                };
                SongLuaColumnSplineFrame { second,
                    position: Some(spline(&[[beat, sign * 200.0, 0.0], [16.0 + beat, sign * 100.0, 0.0]])),
                    rotation: None,
                    zoom: Some(spline(&[[1.0 + beat; 3], [2.0 + beat; 3]])),
                }
            }).collect::<Vec<_>>().into(),
        }];
        for tick in 4..12 {
            let second = tick as f32 / 240.0;
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_music_time_ns = deadsync_core::song_time::song_time_ns_from_seconds(second);
            request.chart.visible_beat = timing.get_beat_for_time(second);
            request.song_lua.column_splines = &tracks;
            let prepared = prepare_notefield(&request).unwrap();
            let sign = if tick < 8 { -1.0 } else { 1.0 };
            let expected = sign * (200.0 - 100.0 * (0.5 - request.chart.visible_beat));
            assert!((prepared.spline_sample(0, 0.5).0[1] - expected).abs() < 0.0001,
                "native immediate point write anticipated at tick {tick}");
            assert!((prepared.spline_zoom(0, 0.5, 0.7) - 1.5).abs() < 0.000001,
                "continuous zoom clock was frozen at tick {tick}");
        }

        // A ramp starting from rest has no second plateau. It must retain
        // continuous interpolation instead of being classified as a jump.
        let mut ramp = tracks.clone();
        let mut frames = ramp[0].frames.to_vec();
        for (index, frame) in frames.iter_mut().enumerate().skip(2) {
            let shift = 100.0 * (index - 1) as f32;
            let position = frame.position.as_mut().unwrap();
            position.coefficients = deadsync_gameplay::solve_song_lua_spline(&[
                [0.0, -200.0 + shift, 0.0],
                [16.0, -100.0 + shift, 0.0],
            ]).into();
        }
        ramp[0].frames = frames.into();
        for tick in 4..8 {
            let second = tick as f32 / 240.0;
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_music_time_ns = deadsync_core::song_time::song_time_ns_from_seconds(second);
            request.chart.visible_beat = timing.get_beat_for_time(second);
            request.song_lua.column_splines = &ramp;
            let prepared = prepare_notefield(&request).unwrap();
            let expected = -200.0 + 100.0 * (second * 60.0 - 1.0)
                + 100.0 * (0.5 - request.chart.visible_beat);
            assert!((prepared.spline_sample(0, 0.5).0[1] - expected).abs() < 0.0001,
                "continuous ramp was mistaken for a point jump at tick {tick}");
        }
    }

    #[test]
    fn compiled_spline_receptor_teleports_keep_their_anchors() {
        use deadsync_gameplay::{
            SongLuaColumnSplineFrame, SongLuaColumnSplineTrack, SongLuaSplineData,
        };
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let tracks = [SongLuaColumnSplineTrack {
            player: 0,
            column: 0,
            time_offset: 0.0,
            frames: [-1.0, 1.0]
                .into_iter()
                .enumerate()
                .map(|(index, sign)| SongLuaColumnSplineFrame {
                    second: index as f32 / 60.0,
                    position: Some(SongLuaSplineData {
                        absolute: true,
                        coefficients: deadsync_gameplay::solve_song_lua_spline(&[
                            [0.0, sign * 200.0, 0.0],
                            [0.0, sign * 100.0, 0.0],
                        ])
                        .into(),
                        constant: false,
                        looping: false,
                        beats_per_t: 1.0,
                        receptor_t: 0.0,
                        subtract_song_beat: true,
                    }),
                    rotation: None,
                    zoom: None,
                })
                .collect::<Vec<_>>()
                .into(),
        }];
        for tick in 0..8 {
            let second = tick as f32 / 240.0;
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.visible_music_time_ns =
                deadsync_core::song_time::song_time_ns_from_seconds(second);
            request.chart.visible_beat = timing.get_song_position(second).beat;
            request.song_lua.column_splines = &tracks;
            let prepared = prepare_notefield(&request).unwrap();
            let expected = if tick < 4 { -200.0 } else { 200.0 };
            assert_eq!(prepared.column_splines(0).unwrap().receptor[1], expected);
            assert_eq!(
                prepared.spline_sample(0, request.chart.visible_beat).0[1],
                expected
            );
        }
    }

    #[test]
    fn position_splines_reach_composed_notes_receptors_and_holds() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_gameplay::{
            SongLuaColumnOffsetWindowRuntime, SongLuaColumnTransformTarget as Target, SongLuaEase,
        };
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("note"))
            .collect();
        ns.mine_layers = vec![vec![TestSlot::new("note")].into(), vec![].into()];
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("note"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].topcap_inactive = Some(TestSlot::new("top"));
        ns.hold_columns[0].bottomcap_inactive = Some(TestSlot::new("bottom"));
        ns.roll_columns = ns.hold_columns.clone();
        let points = [[-12.0, 108.0, 0.0], [36.0, -108.0, 0.2]];
        let absolute_tracks = [deadsync_gameplay::SongLuaColumnSplineTrack {
            player: 0,
            column: 0,
            time_offset: 0.0,
            frames: vec![deadsync_gameplay::SongLuaColumnSplineFrame {
                second: 0.0,
                position: Some(deadsync_gameplay::SongLuaSplineData {
                    absolute: true,
                    coefficients: deadsync_gameplay::solve_song_lua_spline(&points).into(),
                    constant: false,
                    looping: false,
                    beats_per_t: 8.0,
                    receptor_t: 0.0,
                    subtract_song_beat: true,
                }),
                rotation: None,
                zoom: Some(deadsync_gameplay::SongLuaSplineData {
                    absolute: true,
                    coefficients: deadsync_gameplay::solve_song_lua_spline(&[[0.75; 3], [1.25; 3]])
                        .into(),
                    constant: false,
                    looping: false,
                    beats_per_t: 8.0,
                    receptor_t: 0.25,
                    subtract_song_beat: true,
                }),
            }]
            .into(),
        }];
        let mut values = vec![
            (Target::PositionEnabled, 1.0),
            (Target::PositionBeatsPerT, 8.0),
        ];
        for point in 0..2u8 {
            for axis in 0..3u8 {
                values.push((
                    Target::PositionPoint { point, axis },
                    points[usize::from(point)][usize::from(axis)],
                ));
            }
        }
        let windows: Vec<_> = values
            .into_iter()
            .map(|(target, value)| SongLuaColumnOffsetWindowRuntime {
                column: 0,
                target,
                start_second: 0.0,
                end_second: 4.0,
                sustain_end_second: 4.0,
                from_y: value,
                to_y: value,
                easing: SongLuaEase::Linear,
                opt1: None,
                opt2: None,
            })
            .collect();
        let mut flat_spline = windows.clone();
        for window in &mut flat_spline {
            if matches!(window.target, Target::PositionPoint { .. }) {
                window.from_y = 0.0;
                window.to_y = 0.0;
            }
        }
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let index = deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index");
        let lanes = [vec![index], vec![]];
        let render = |request: &NotefieldComposeRequest<'_, TestSlot>| {
            let prepared = prepare_notefield(request).expect("prepare field");
            let frame = NotefieldFieldFrameView {
                feedback: spline_feedback(&[]),
                completed_rows: Default::default(),
            };
            let mut draws = Vec::new();
            compose_notefield_field(
                &mut Vec::new(),
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &mut HoldMeshScratch::with_columns(1),
                &mut CapturedActorScratch::with_capacities(32, 0),
                &mut NotefieldCameraCache::default(),
                request,
                &prepared,
                &frame,
                &source,
            );
            draws
        };
        for kind in [
            NoteType::Tap,
            NoteType::Mine,
            NoteType::Hold,
            NoteType::Roll,
        ] {
            let mut n = note(0);
            n.note_type = kind;
            n.beat = 2.0;
            n.row_index = 96;
            if matches!(kind, NoteType::Hold | NoteType::Roll) {
                n.hold = Some(HoldData {
                    end_row_index: 144,
                    end_beat: 3.0,
                    result: None,
                    life: 1.0,
                    let_go_started_at: None,
                    let_go_starting_life: 1.0,
                    last_held_row_index: 96,
                    last_held_beat: 2.0,
                });
            }
            let notes = [n];
            for placement in [FieldPlacement::P1, FieldPlacement::P2] {
                for direction in [-1.0, 1.0] {
                    for (zoom, move_z) in [(0.5, 0.0), (1.0, 0.0), (1.5, 0.0),
                        (0.5, 0.5), (1.0, -0.25), (1.5, 1.5)] {
                        let mut request =
                            request(&ns, &timing, &notes, &hides, placement, 0, 1, 2, 2);
                        request.chart.lane_note_row_indices = &lanes;
                        request.chart.lane_hold_indices = &lanes;
                        request.chart.note_itg_rows = &[96];
                        request.geometry.column_dirs.fill(direction);
                        request.geometry.field_zoom = zoom;
                        request.visual.visual.move_z_cols[0] = move_z;
                        // Native SetPRZForActor adds ArrowEffects and spline Z
                        // before Player's uniform NoteField Mini scale.
                        let lane_depth = 64.0 * move_z * zoom;
                        let before = render(&request);
                        request.song_lua.column_offsets = &windows;
                        let after = render(&request);
                        let sprite = |draws: &[FlatDraw], key: &str| {
                            draws
                                .iter()
                                .find_map(|draw| match draw {
                                    FlatDraw::Sprite(sprite)
                                        if sprite.source.texture_key() == Some(key) =>
                                    {
                                        Some([sprite.center[0], sprite.center[1], sprite.world_z])
                                    }
                                    _ => None,
                                })
                                .expect("composed sprite")
                        };
                        for key in ["note", "target0"] {
                            assert_eq!(sprite(&before, key)[2], lane_depth);
                        }
                        // Native t=(2-1)/8 gives (-6,81,.025); receptor t=0
                        // gives (-12,108,0). Reverse affects only ArrowEffects.
                        for (key, delta) in [
                            ("note", [-6.0, 81.0, 0.025]),
                            ("target0", [-12.0, 108.0, 0.0]),
                        ] {
                            let a = sprite(&after, key);
                            let b = sprite(&before, key);
                            for axis in 0..3 {
                                assert!(
                                    (a[axis] - b[axis] - delta[axis] * zoom).abs() < 0.001,
                                    "{kind:?}, {placement:?}, dir={direction}, zoom={zoom}, {key}, axis={axis}: {a:?} vs {b:?}"
                                );
                            }
                        }
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            for (part, depth) in [("top", 0.025), ("bottom", 0.05)] {
                                let mesh = after
                                    .iter()
                                    .find_map(|draw| match draw {
                                        FlatDraw::TexturedMesh(mesh)
                                            if mesh.texture.texture_key().expect("asset mesh")
                                                == part =>
                                        {
                                            Some(mesh)
                                        }
                                        _ => None,
                                    })
                                    .expect("spline cap uses mesh");
                                let vertices = match &mesh.vertices {
                                    FlatMeshVertices::Shared(v) => v.as_ref(),
                                    FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                };
                                assert!(!vertices.is_empty());
                                // Native cap rows keep the same beat and advance one unit
                                // along the forward vector after their first row.
                                let step_z = 0.00414175075 * zoom;
                                assert!(
                                    vertices
                                        .iter()
                                        .all(|vertex| (vertex.pos[2] - lane_depth - depth * zoom).abs() < 0.001
                                            || (vertex.pos[2] - lane_depth - depth * zoom - step_z).abs()
                                                < 0.001),
                                    "{part} constant beat"
                                );
                                assert!(
                                    vertices.iter().any(|vertex| (vertex.pos[2]
                                        - lane_depth - depth * zoom
                                        - step_z)
                                        .abs()
                                        < 0.001)
                                );
                            }
                            assert!(after.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh) if mesh.texture.texture_key().expect("asset mesh")=="body")));
                        }
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            request.song_lua.column_offsets = &flat_spline;
                            let flat = render(&request);
                            request.song_lua.column_offsets = &[];
                            assert_eq!(sprite(&flat, "note"), sprite(&before, "note"));
                            assert!(!flat.iter().any(|draw| matches!(draw,
                                FlatDraw::TexturedMesh(mesh) if ["body","top","bottom"].contains(&mesh.texture.texture_key().expect("asset mesh")))));
                        }
                        request.song_lua.column_offsets = &[];
                        let restored = render(&request);
                        assert_eq!(sprite(&restored, "note"), sprite(&before, "note"));
                        request.song_lua.column_splines = &absolute_tracks;
                        request.visual.visual.drunk = 0.7;
                        request.visual.visual.tornado = 0.15;
                        request.visual.scroll.centered = 0.8;
                        let absolute = render(&request);
                        let field = prepare_notefield(&request).expect("absolute field").field;
                        for (key, position) in [
                            ("note", [-6.0, 81.0, 0.025]),
                            ("target0", [-12.0, 108.0, 0.0]),
                        ] {
                            let actual = sprite(&absolute, key);
                            let expected = [
                                field.playfield_center_x + position[0] * zoom,
                                // Player::Load centers NoteField between the
                                // native standard and reversed receptor metrics.
                                f32::midpoint(field.receptor_y_normal, field.receptor_y_reverse)
                                    + position[1] * zoom,
                                position[2] * zoom,
                            ];
                            for axis in 0..3 {
                                assert!(
                                    (actual[axis] - expected[axis]).abs() < 0.001,
                                    "absolute {kind:?}, dir={direction}, zoom={zoom}, {key}: {actual:?} vs {expected:?}"
                                );
                            }
                        }
                        for (key, scale) in [("note", 0.6875), ("target0", 0.875)] {
                            let size = |draws: &[FlatDraw]| {
                                draws
                                    .iter()
                                    .find_map(|draw| match draw {
                                        FlatDraw::Sprite(sprite)
                                            if sprite.source.texture_key() == Some(key) =>
                                        {
                                            Some(sprite.size)
                                        }
                                        _ => None,
                                    })
                                    .expect("spline sprite size")
                            };
                            for axis in 0..2 {
                                assert!(
                                    (size(&absolute)[axis] - 64.0 * zoom * scale).abs() < 0.001,
                                    "absolute zoom {key}"
                                );
                            }
                        }
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            assert!(absolute.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh) if mesh.texture.texture_key().expect("asset mesh")=="body")));
                            for curve in [
                                [points[0]; 4],
                                [points[0], points[0], points[1], points[1]],
                                [[0.0, -135.0, 0.0], [0.0, 135.0, 0.0],
                                    [0.0, 405.0, 0.0], [0.0, 675.0, 0.0]],
                                [[0.0, 135.0, 0.0], [0.0, -135.0, 0.0],
                                    [0.0, -405.0, 0.0], [0.0, -675.0, 0.0]],
                            ]
                            {
                                let constant = curve.iter().all(|point| *point == curve[0]);
                                let mut tracks = absolute_tracks.clone();
                                let mut frames = tracks[0].frames.to_vec();
                                let data = frames[0].position.as_mut().expect("Position");
                                data.coefficients =
                                    deadsync_gameplay::solve_song_lua_spline(&curve).into();
                                data.constant = constant;
                                tracks[0].frames = frames.into();
                                let mut curve_request = self::request(
                                    &ns, &timing, &notes, &hides, placement, 0, 1, 2, 2,
                                );
                                curve_request.chart.lane_note_row_indices = &lanes;
                                curve_request.chart.lane_hold_indices = &lanes;
                                curve_request.chart.note_itg_rows = &[96];
                                curve_request.geometry.column_dirs.fill(direction);
                                curve_request.geometry.field_zoom = zoom;
                                curve_request.song_lua.column_splines = &tracks;
                                let draws = render(&curve_request);
                                assert_eq!(draws.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh) if mesh.texture.texture_key().expect("asset mesh")=="body")), !constant,
                                    "hold path depends on the whole spline");
                                if !constant {
                                    let mesh = draws.iter().find_map(|draw| match draw {
                                        FlatDraw::TexturedMesh(mesh)
                                            if mesh.texture.texture_key() == Some("body") => Some(mesh),
                                        _ => None,
                                    }).unwrap();
                                    let vertices = match &mesh.vertices {
                                        FlatMeshVertices::Shared(v) => v.as_ref(),
                                        FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                    };
                                    let min_x = vertices.iter().map(|v| v.pos[0]).fold(f32::INFINITY, f32::min);
                                    let max_x = vertices.iter().map(|v| v.pos[0]).fold(f32::NEG_INFINITY, f32::max);
                                    assert!(max_x - min_x > 20.0 * zoom,
                                        "absolute {kind:?} dir={direction}: collapsed hold width for {curve:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn close_model_taps_isolate_depth_at_note_boundaries_by_default() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_noteskin::{ModelVertex, NUM_QUANTIZATIONS};

        // Like Cel, each arrow has two materials sharing one genuinely 3D model.
        let mut ns = noteskin();
        let actor = Arc::new(());
        let mesh = ModelMesh {
            vertices: Arc::from(
                [[-32.0, -32.0, 0.0], [32.0, -32.0, 8.0], [0.0, 32.0, 4.0]].map(|pos| {
                    ModelVertex {
                        normal: [0.0, 0.0, 1.0],
                        pos,
                        uv: [0.5; 2],
                        tex_matrix_scale: [1.0; 2],
                    }
                }),
            ),
            bounds: [-32.0, -32.0, 0.0, 32.0, 32.0, 8.0],
            material: None,
        };
        let parts: Arc<[TestSlot]> = Arc::from(["border", "face"].map(|key| TestSlot {
            actor: Some(Arc::clone(&actor)),
            model: Some(mesh.clone()),
            ..TestSlot::new(key)
        }));
        ns.note_layers = vec![parts; 2 * NUM_QUANTIZATIONS];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let notes = [2.0, 2.25].map(|beat| Note {
            beat,
            row_index: (beat * 48.0) as usize,
            note_type: NoteType::Tap,
            ..note(0)
        });
        let lanes = [
            [0, 1]
                .map(|index| deadsync_gameplay::ChartNoteIndex::try_from_usize(index).unwrap())
                .to_vec(),
            vec![],
        ];
        let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.chart.lane_note_row_indices = &lanes;
        request.chart.note_itg_rows = &[96, 108];
        request.geometry.scroll_speed = ScrollSpeedSetting::XMod(0.1);
        let frame = NotefieldFieldFrameView {
            feedback: spline_feedback(&[]),
            completed_rows: Default::default(),
        };

        // Both the generic layer composer and the warmed fixed-model fast path
        // must bracket a whole note, not clear between its materials.
        for warmed in [false, true] {
            let mut cache = if warmed {
                ModelMeshCache::for_noteskins([Some(&ns), None, None, None])
            } else {
                ModelMeshCache::default()
            };
            for fast_note_rendering in [false, true] {
                request.fast_note_rendering = fast_note_rendering;
                let prepared = prepare_notefield(&request).expect("prepare field");
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut cache,
                    &mut HoldMeshScratch::with_columns(2),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let meshes: Vec<_> = draws
                    .iter()
                    .filter_map(|draw| match draw {
                        FlatDraw::TexturedMesh(mesh)
                            if matches!(mesh.texture.texture_key(), Some("border" | "face")) =>
                        {
                            Some(mesh)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(meshes.len(), 4);
                assert!(
                    (meshes[0].offset[1] - meshes[2].offset[1]).abs() < 8.0,
                    "the notes must overlap at the low scroll rate"
                );
                assert_ne!(meshes[0].offset[1], meshes[2].offset[1]);
                for (index, mesh) in meshes.into_iter().enumerate() {
                    assert_eq!(
                        mesh.texture.texture_key(),
                        Some(if index % 2 == 0 { "border" } else { "face" })
                    );
                    assert!(mesh.depth_test && mesh.depth_write);
                    assert_eq!(mesh.clear_depth, !fast_note_rendering && index % 2 == 0);
                    assert_eq!(mesh.clear_depth_after, !fast_note_rendering && index % 2 == 1);
                }
            }
        }
    }

    #[test]
    fn z_buffer_enables_depth_on_composed_hold_bodies_and_caps() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].topcap_inactive = Some(TestSlot::new("top"));
        ns.hold_columns[0].bottomcap_inactive = Some(TestSlot::new("bottom"));
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let index = deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index");
        let lanes = [vec![index], vec![]];
        for kind in [NoteType::Hold, NoteType::Roll] {
            let mut n = note(0);
            n.note_type = kind;
            n.beat = 2.0;
            n.row_index = 96;
            n.hold = Some(HoldData {
                end_row_index: 144,
                end_beat: 3.0,
                result: None,
                life: 1.0,
                let_go_started_at: None,
                let_go_starting_life: 1.0,
                last_held_row_index: 96,
                last_held_beat: 2.0,
            });
            let notes = [n];
            for placement in [FieldPlacement::P1, FieldPlacement::P2] {
                for direction in [-1.0, 1.0] {
                    for enabled in [false, true] {
                        let mut request =
                            request(&ns, &timing, &notes, &hides, placement, 0, 1, 2, 2);
                        request.chart.visible_beat = 1.0;
                        request.chart.search_beat = 1.0;
                        request.chart.lane_hold_indices = &lanes;
                        request.chart.note_itg_rows = &[96];
                        request.geometry.column_dirs.fill(direction);
                        request.visual.visual.z_buffer = enabled;
                        let prepared = prepare_notefield(&request).expect("prepare field");
                        let frame = NotefieldFieldFrameView {
                            feedback: spline_feedback(&[]),
                            completed_rows: Default::default(),
                        };
                        let mut draws = Vec::new();
                        compose_notefield_field(
                            &mut Vec::new(),
                            &mut draws,
                            &mut Vec::new(),
                            &mut ModelMeshCache::default(),
                            &mut HoldMeshScratch::with_columns(1),
                            &mut CapturedActorScratch::with_capacities(32, 0),
                            &mut NotefieldCameraCache::default(),
                            &request,
                            &prepared,
                            &frame,
                            &source,
                        );
                        for part in ["body", "top", "bottom"] {
                            let rendered = draws
                                .iter()
                                .find(|draw| match draw {
                                    FlatDraw::Sprite(sprite) => {
                                        sprite.source.texture_key() == Some(part)
                                    }
                                    FlatDraw::TexturedMesh(mesh) => {
                                        mesh.texture.texture_key().expect("asset mesh") == part
                                    }
                                    _ => false,
                                })
                                .expect("rendered hold part");
                            match rendered {
                                FlatDraw::TexturedMesh(mesh) => {
                                    assert_eq!(mesh.depth_test, enabled)
                                }
                                FlatDraw::Sprite(_) => assert!(!enabled, "ZBuffer requires a mesh"),
                                _ => unreachable!(),
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn draw_size_clips_composed_hold_and_roll_geometry() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("head"))
            .collect();
        ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
        ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
        ns.hold_columns[0].topcap_inactive = Some(TestSlot::new("top"));
        ns.hold_columns[0].bottomcap_inactive = Some(TestSlot::new("bottom"));
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let index = deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index");
        let lanes = [vec![index], vec![]];
        for kind in [NoteType::Hold, NoteType::Roll] {
            for (head, tail) in [(5.0, 14.0), (6.5, 10.0), (5.0, 5.5)] {
                for dir in [-1.0, 1.0] {
                    for zoom in [0.5, 1.0, 1.5] {
                        for (size, back, low, high) in [
                            (0.0, 0.0, -128.0, 256.0),
                            (-0.5, -1.0, 0.0, 128.0),
                            (1.0, 1.0, -256.0, 512.0),
                        ] {
                            let mut n = note(0);
                            n.note_type = kind;
                            n.beat = head;
                            n.row_index = deadsync_core::timing::beat_to_note_row(head) as usize;
                            n.hold = Some(HoldData {
                                end_row_index: (tail * 48.0) as usize,
                                end_beat: tail,
                                result: None,
                                life: 1.0,
                                let_go_started_at: None,
                                let_go_starting_life: 1.0,
                                last_held_row_index: n.row_index,
                                last_held_beat: head,
                            });
                            let notes = [n];
                            let rows = [deadsync_core::timing::beat_to_note_row(head)];
                            let mut request = request(
                                &ns,
                                &timing,
                                &notes,
                                &hides,
                                FieldPlacement::P1,
                                0,
                                1,
                                2,
                                2,
                            );
                            request.geometry.field_zoom = zoom;
                            request.geometry.column_dirs = [dir; MAX_COLS];
                            request.geometry.draw_distance_before_targets = 256.0;
                            request.geometry.draw_distance_after_targets = 128.0;
                            request.chart.visible_beat = 8.0;
                            request.chart.search_beat = 8.0;
                            request.chart.lane_hold_indices = &lanes;
                            request.chart.note_itg_rows = &rows;
                            request.visual.visual.draw_size = size;
                            request.visual.visual.draw_size_back = back;
                            request.visual.visual.move_y_cols[0] = 0.5;
                            request.visual.visual.square_z = 0.25;
                            let prepared = prepare_notefield(&request).expect("prepare hold range");
                            let frame = NotefieldFieldFrameView {
                                feedback: spline_feedback(&[]),
                                completed_rows: Default::default(),
                            };
                            let mut draws = Vec::new();
                            compose_notefield_field(
                                &mut Vec::new(),
                                &mut draws,
                                &mut Vec::new(),
                                &mut ModelMeshCache::default(),
                                &mut HoldMeshScratch::default(),
                                &mut CapturedActorScratch::with_capacities(128, 0),
                                &mut NotefieldCameraCache::default(),
                                &request,
                                &prepared,
                                &frame,
                                &source,
                            );
                            let endpoints = [
                                prepared.field.column_receptor_ys[0] + (dir * low + 32.0) * zoom,
                                prepared.field.column_receptor_ys[0] + (dir * high + 32.0) * zoom,
                            ];
                            let bounds = [
                                endpoints[0].min(endpoints[1]),
                                endpoints[0].max(endpoints[1]),
                            ];
                            let mut vertices = 0;
                            for draw in &draws {
                                let FlatDraw::TexturedMesh(mesh) = draw else {
                                    continue;
                                };
                                let v = match &mesh.vertices {
                                    FlatMeshVertices::Shared(v) => v.as_ref(),
                                    FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                };
                                for vertex in v {
                                    assert!(
                                        vertex.pos[1] >= bounds[0] - 0.001
                                            && vertex.pos[1] <= bounds[1] + 0.001,
                                        "{kind:?} {head}..{tail} size {size} back {back} dir {dir} zoom {zoom}: {} outside {bounds:?}",
                                        vertex.pos[1]
                                    );
                                }
                                vertices += v.len();
                            }
                            assert_eq!(
                                vertices > 0,
                                tail > 6.0 || back == 1.0,
                                "hold range intersection"
                            );
                            assert!(sprite_keys(&draws).contains(&"target0"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stealth_type_selects_fade_travel_in_composed_notes_and_holds() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("note"))
            .collect();
        ns.mines = (0..2).map(|_| Some(TestSlot::new("note"))).collect();
        ns.mine_layers = (0..2).map(|_| vec![TestSlot::new("note")].into()).collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        for (placement, player) in [(FieldPlacement::P1, 0), (FieldPlacement::P2, 1)] {
            let mut lanes = vec![vec![]; 4];
            lanes[player * 2]
                .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let mut n = note(player * 2);
                n.note_type = kind;
                n.beat = 3.1875;
                n.row_index = 153;
                if matches!(kind, NoteType::Hold | NoteType::Roll) {
                    n.hold = Some(HoldData {
                        end_row_index: 165,
                        end_beat: 3.4375,
                        result: None,
                        life: 1.0,
                        let_go_started_at: None,
                        let_go_starting_life: 1.0,
                        last_held_row_index: 153,
                        last_held_beat: 3.1875,
                    });
                }
                let notes = [n];
                for direction in [-1.0, 1.0] {
                    for sudden in [false, true] {
                        for stealth_type in [false, true] {
                            for move_y in [-2.0, 3.0] {
                                for zoom in [0.5, 1.0, 1.5] {
                                    let mut request = request(
                                        &ns, &timing, &notes, &hides, placement, player, 2, 2, 4,
                                    );
                                    request.chart.lane_note_row_indices = &lanes;
                                    request.chart.lane_hold_indices = &lanes;
                                    request.chart.note_itg_rows = &[153];
                                    request.geometry.column_dirs.fill(direction);
                                    request.geometry.field_zoom = zoom;
                                    request.visual.visual.move_y_cols.fill(move_y);
                                    request.visual.visual.tipsy = 8.0;
                                    request.visual.appearance.hidden = f32::from(!sudden);
                                    request.visual.appearance.sudden = f32::from(sudden);
                                    request.visual.appearance.stealth_type = stealth_type;
                                    let prepared =
                                        prepare_notefield(&request).expect("prepare field");
                                    let frame = NotefieldFieldFrameView {
                                        feedback: spline_feedback(&[]),
                                        completed_rows: Default::default(),
                                    };
                                    let mut draws = Vec::new();
                                    compose_notefield_field(
                                        &mut Vec::new(),
                                        &mut draws,
                                        &mut Vec::new(),
                                        &mut ModelMeshCache::default(),
                                        &mut HoldMeshScratch::with_columns(2),
                                        &mut CapturedActorScratch::with_capacities(32, 0),
                                        &mut NotefieldCameraCache::default(),
                                        &request,
                                        &prepared,
                                        &frame,
                                        &source,
                                    );
                                    let visible = !sudden || stealth_type;
                                    let keys = sprite_keys(&draws);
                                    assert_eq!(
                                        keys.contains(&"note"),
                                        visible,
                                        "{placement:?}, {kind:?}, dir={direction}, sudden={sudden}, type={stealth_type}: {keys:?}"
                                    );
                                    assert!(keys.contains(&"target0"), "receptor stays visible");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn judged_taps_follow_the_final_grade_of_their_row() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_gameplay::{
            ChartNoteIndex, CompletedRowVisibility, build_gameplay_row_indices,
            finalized_row_judgment_for_entry,
        };
        use deadsync_noteskin::NUM_QUANTIZATIONS;
        use deadsync_rules::judgment::{Judgment, TimingWindow};

        // Both jumps contain a Great. The second jump finishes with a Decent.
        let great = Judgment {
            time_error_ms: 60.0,
            time_error_music_ns: 60_000_000,
            grade: JudgeGrade::Great,
            window: Some(TimingWindow::W3),
            miss_because_held: false,
        };
        let decent = Judgment {
            time_error_ms: 110.0,
            time_error_music_ns: 110_000_000,
            grade: JudgeGrade::Decent,
            window: Some(TimingWindow::W4),
            miss_because_held: false,
        };
        let tap = |column, row, quantization_idx, result| Note {
            note_type: NoteType::Tap,
            beat: deadsync_core::timing::note_row_to_beat(row),
            row_index: row as usize,
            quantization_idx,
            result: Some(result),
            ..note(column)
        };
        let notes = [
            tap(0, 48, 0, great),
            tap(1, 48, 0, great),
            tap(0, 72, 1, great),
            tap(1, 72, 1, decent),
        ];
        let rows = notes.each_ref().map(|note| note.row_index as i32);
        let times = [500_000_000, 500_000_000, 750_000_000, 750_000_000];
        let (mut entries, _, indices) =
            build_gameplay_row_indices(&notes, &[(0, 4), (4, 4)], &times, 1, 2);
        let mut ns = noteskin();
        ns.notes = vec![TestSlot::new("first"); 2 * NUM_QUANTIZATIONS];
        for lane in 0..2 {
            ns.notes[lane * NUM_QUANTIZATIONS + 1] = TestSlot::new("second");
        }
        let index = |i| ChartNoteIndex::try_from_usize(i).unwrap();
        let lanes = [vec![index(0), index(2)], vec![index(1), index(3)]];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut req = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        req.chart.lane_note_row_indices = &lanes;
        req.chart.note_itg_rows = &rows;
        req.chart.note_row_metadata = &indices;
        req.chart.note_time_cache_ns = &times;
        let prepared = prepare_notefield(&req).unwrap();
        let visible_taps = |completed_rows: CompletedRowVisibility<'_>| {
            let mut draws = Vec::new();
            let frame = NotefieldFieldFrameView {
                feedback: spline_feedback(&[]),
                completed_rows,
            };
            compose_notefield_field(
                &mut Vec::new(),
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &mut HoldMeshScratch::default(),
                &mut CapturedActorScratch::with_capacities(32, 0),
                &mut NotefieldCameraCache::default(),
                &req,
                &prepared,
                &frame,
                &source,
            );
            let keys = sprite_keys(&draws);
            ["first", "second"].map(|key| keys.iter().filter(|&&k| k == key).count())
        };

        assert_eq!(
            visible_taps(CompletedRowVisibility::new(&entries, &indices)),
            [2, 2],
            "individual judgments must wait for row finalization"
        );
        for entry in &mut entries {
            entry.final_outcome = Some(
                finalized_row_judgment_for_entry(&notes, entry)
                    .unwrap()
                    .outcome,
            );
        }
        assert_eq!(
            visible_taps(CompletedRowVisibility::new(&entries, &indices)),
            [0, 2],
            "only the Great row should disappear"
        );
    }

    #[test]
    fn lane_stealth_hides_only_its_notes_in_composed_field() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|index| {
                TestSlot::new(if index < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "lane0"
                } else {
                    "lane1"
                })
            })
            .collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for beat in [0.5, 3.0] {
            let mut notes = [note(0), note(1)];
            for note in &mut notes {
                note.note_type = NoteType::Tap;
                note.beat = beat;
                note.row_index = usize::try_from(deadsync_core::timing::beat_to_note_row(beat))
                    .expect("positive fixture beat");
            }
            for past in [false, true] {
                let mut request =
                    request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.lane_note_row_indices = &lanes;
                let rows = [deadsync_core::timing::beat_to_note_row(beat); 2];
                request.chart.note_itg_rows = &rows;
                request.visual.appearance.stealth = 0.25;
                request.visual.appearance.stealth_cols[0] = 0.75;
                request.visual.appearance.stealth_past_receptors = past;
                let prepared = prepare_notefield(&request).expect("prepared field");
                let frame = NotefieldFieldFrameView {
                    feedback: spline_feedback(&[]),
                    completed_rows: Default::default(),
                };
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &mut HoldMeshScratch::default(),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let keys = sprite_keys(&draws);
                assert!(keys.contains(&"lane1"), "neighbor lane stays visible");
                assert_eq!(
                    keys.contains(&"lane0"),
                    beat < 1.0 && !past,
                    "beat {beat}, past {past}"
                );
                assert!(
                    keys.contains(&"target0"),
                    "Stealth leaves receptors visible"
                );
            }
        }
    }

    #[test]
    fn dizzy_holds_rotates_composed_heads_from_original_note_beat() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![],
        ];
        // Keep the render-state and noteskin-path matrix together: each variation
        // must preserve original-beat rotation while moving the held/let-go head.
        for placement in [FieldPlacement::P1, FieldPlacement::P2] {
            for kind in [NoteType::Hold, NoteType::Roll] {
                for state in 0..3 {
                    let beat = if state == 0 { 1.0 } else { 3.0 };
                    let native_rotation = if state == 0 { -57.2957764 } else { 57.2957764 };
                    let mut n = note(0);
                    n.note_type = kind;
                    n.beat = 2.0;
                    n.row_index = 96;
                    n.hold = Some(HoldData {
                        end_row_index: 240,
                        end_beat: 5.0,
                        result: None,
                        life: 1.0,
                        let_go_started_at: (state == 2).then_some(0),
                        let_go_starting_life: 1.0,
                        last_held_row_index: if state == 2 { 144 } else { 96 },
                        last_held_beat: if state == 2 { 3.0 } else { 2.0 },
                    });
                    let notes = [n];
                    let mut held = active_hold(0);
                    held.note_type = kind;
                    for direction in [-1.0, 1.0] {
                        for path in 0..3 {
                            let mut ns = noteskin();
                            ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
                            ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
                                .map(|_| TestSlot::new("head"))
                                .collect();
                            ns.hold_columns[0].body_inactive = Some(TestSlot::new("body"));
                            ns.hold_columns[0].topcap_inactive = Some(TestSlot::new("top"));
                            ns.hold_columns[0].bottomcap_inactive = Some(TestSlot::new("bottom"));
                            if path == 0 {
                                ns.hold_columns[0].head_inactive = Some(TestSlot::new("head"));
                                ns.hold_columns[0].head_active = Some(TestSlot::new("head"));
                            } else if path == 1 {
                                ns.hold_columns[0].head_inactive_layers =
                                    Some(Arc::from([TestSlot::new("head")]));
                                ns.hold_columns[0].head_active_layers =
                                    Some(Arc::from([TestSlot::new("head")]));
                            }
                            ns.roll_columns = ns.hold_columns.clone();
                            let mut body_before = Vec::new();
                            for enabled in [false, true] {
                                let mut request =
                                    request(&ns, &timing, &notes, &hides, placement, 0, 1, 2, 2);
                                request.geometry.column_dirs.fill(direction);
                                request.chart.lane_note_row_indices = &lanes;
                                request.chart.lane_hold_indices = &lanes;
                                request.chart.note_itg_rows = &[96];
                                request.chart.visible_beat = beat;
                                request.chart.search_beat = beat;
                                request.visual.current_display_beat = beat;
                                request.visual.visual.dizzy = 1.0;
                                request.visual.visual.dizzy_holds = enabled;
                                let prepared = prepare_notefield(&request).expect("prepared field");
                                let mut frame = NotefieldFieldFrameView {
                                    feedback: spline_feedback(&[]),
                                    completed_rows: Default::default(),
                                };
                                if state == 1 {
                                    frame.feedback.lanes[0].active_hold = Some(&held);
                                }
                                let mut draws = Vec::new();
                                let mut scratch = HoldMeshScratch::with_columns(2);
                                compose_notefield_field(
                                    &mut Vec::new(),
                                    &mut draws,
                                    &mut Vec::new(),
                                    &mut ModelMeshCache::default(),
                                    &mut scratch,
                                    &mut CapturedActorScratch::with_capacities(32, 0),
                                    &mut NotefieldCameraCache::default(),
                                    &request,
                                    &prepared,
                                    &frame,
                                    &source,
                                );
                                let mut head_count = 0;
                                let mut body = Vec::new();
                                for draw in &draws {
                                    match draw {
                                        FlatDraw::Sprite(sprite)
                                            if sprite.source.texture_key() == Some("head") =>
                                        {
                                            head_count += 1;
                                            let expected =
                                                if enabled { native_rotation } else { 0.0 };
                                            assert!(
                                                (sprite.rot_z_deg - expected).abs() < 0.0001,
                                                "{placement:?}, {kind:?}, state {state}, path {path}, {enabled}: {}",
                                                sprite.rot_z_deg
                                            );
                                            if state == 1 {
                                                let target = sprite_positions(&draws)
                                                    .into_iter()
                                                    .find(|(key, _)| *key == "target0")
                                                    .expect("receptor")
                                                    .1;
                                                assert_eq!(
                                                    sprite.center, target,
                                                    "held head stays at receptor while rotating"
                                                );
                                            }
                                        }
                                        FlatDraw::Sprite(sprite)
                                            if matches!(
                                                sprite.source.texture_key(),
                                                Some("body" | "top" | "bottom")
                                            ) =>
                                        {
                                            let geometry = sprite
                                                .center
                                                .into_iter()
                                                .chain(sprite.size)
                                                .chain([
                                                    sprite.world_z,
                                                    sprite.rot_x_deg,
                                                    sprite.rot_y_deg,
                                                    sprite.rot_z_deg,
                                                ])
                                                .chain(sprite.tint)
                                                .map(f32::to_bits)
                                                .collect::<Vec<_>>();
                                            body.push((
                                                sprite
                                                    .source
                                                    .texture_key()
                                                    .expect("body texture")
                                                    .to_owned(),
                                                geometry,
                                            ));
                                        }
                                        FlatDraw::TexturedMesh(mesh)
                                            if matches!(
                                                mesh.texture.texture_key().expect("asset mesh"),
                                                "body" | "top" | "bottom"
                                            ) =>
                                        {
                                            let vertices = match &mesh.vertices {
                                                deadlib_present::actors::FlatMeshVertices::Shared(v) => v.as_ref(),
                                                deadlib_present::actors::FlatMeshVertices::Reusable(v) => v.as_slice(),
                                                deadlib_present::actors::FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                            };
                                            let geometry = mesh
                                                .offset
                                                .into_iter()
                                                .chain([mesh.world_z])
                                                .chain(mesh.tint)
                                                .chain(vertices.iter().flat_map(|v| {
                                                    v.pos.into_iter().chain(v.uv).chain(v.color)
                                                }))
                                                .map(f32::to_bits)
                                                .collect::<Vec<_>>();
                                            body.push((
                                                mesh.texture
                                                    .texture_key()
                                                    .expect("asset mesh")
                                                    .to_owned(),
                                                geometry,
                                            ));
                                        }
                                        _ => {}
                                    }
                                }
                                assert_eq!(head_count, 1);
                                assert!(!body.is_empty());
                                if enabled {
                                    assert_eq!(
                                        body, body_before,
                                        "DizzyHolds does not twist the body or its strip caps"
                                    );
                                } else {
                                    body_before = body;
                                }
                                assert_eq!(scratch.stats().buffer_grows, 0);
                                assert_eq!(scratch.stats().capacity_grows, 0);
                                assert_eq!(scratch.stats().saturated_pairs, 0);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn blink_uses_selected_global_timer_in_composed_note_draws() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_gameplay::ModTimerType;
        let mut ns = noteskin();
        ns.notes = (0..4 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("timer-note"))
            .collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut tap = note(0);
        tap.note_type = NoteType::Tap;
        tap.beat = 3.0;
        let notes = [tap];
        let lanes = [vec![
            deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"),
        ]];
        for (mode, mult, offset, time) in [
            (ModTimerType::Game, 0.0, 0.0, 1.25),
            (ModTimerType::Default, 0.0, 0.0, 1.25),
            (ModTimerType::Beat, -0.75, -1.0, 1.25),
            (ModTimerType::Song, -0.75, -1.0, 1.25),
            (ModTimerType::Song, -1.0, 37.0, 0.0),
            (ModTimerType::Song, -0.75, -5.6, 0.1),
        ] {
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.lane_note_row_indices = &lanes;
            request.chart.note_itg_rows = &[144];
            request.arrow_effect_time_s =
                if matches!(mode, ModTimerType::Game | ModTimerType::Default) {
                    1.25
                } else {
                    99.0
                };
            request.visual.current_display_beat = 6.0;
            request.music_time_s = 6.0;
            request.visual.appearance.blink = 0.5;
            request.visual.visual.mod_timer_type = mode;
            request.visual.visual.mod_timer_mult = mult;
            request.visual.visual.mod_timer_offset = offset;
            let prepared = prepare_notefield(&request).expect("field");
            assert!((prepared.arrow_effect_time_s - time).abs() < 0.000001);
            let frame = NotefieldFieldFrameView {
                feedback: spline_feedback(&[]),
                completed_rows: Default::default(),
            };
            let mut draws = Vec::new();
            compose_notefield_field(
                &mut Vec::new(),
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &mut HoldMeshScratch::with_columns(2),
                &mut CapturedActorScratch::with_capacities(16, 0),
                &mut NotefieldCameraCache::default(),
                &request,
                &prepared,
                &frame,
                &source,
            );
            let opacity: Vec<_> = draws.iter().filter_map(|draw| match draw {
                FlatDraw::Sprite(sprite) if matches!(&sprite.source, SpriteSource::TextureHandle {key, ..} if key.as_ref() == "timer-note") => Some((sprite.tint[3], sprite.glow[3])),
                _ => None,
            }).collect();
            // Native Blink treats any nonzero amount as enabled. Quantized
            // sin(12.5) and sin(0) hide the note; sin(1) shows it. The screen
            // clock is 0.1 in every case, so it cannot drive this transition.
            if time == 0.1 {
                assert_eq!(opacity.first(), Some(&(1.0, 0.0)), "{mode:?}");
                // The theme frequency is rounded to 0.3333, retaining a tiny glow.
                assert!(
                    opacity
                        .iter()
                        .skip(1)
                        .all(|&(alpha, glow)| alpha == 0.0 && glow < 0.001)
                );
            } else {
                assert!(opacity.is_empty(), "{mode:?}: {opacity:?}");
            }
        }
    }

    #[test]
    fn native_tipsy_clock_is_independent_in_composed_fields() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("clock-note"))
            .collect();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut tap = note(0);
        tap.note_type = NoteType::Tap;
        tap.beat = 3.0;
        let notes = [tap];
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).unwrap()],
            vec![],
        ];
        let render = |game, tipsy| {
            let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.chart.lane_note_row_indices = &lanes;
            request.chart.note_itg_rows = &[144];
            request.arrow_effect_time_s = game;
            request.arrow_tipsy_time_s = tipsy;
            request.visual.visual.tipsy = 1.0;
            request.visual.visual.drunk = 1.0;
            let prepared = prepare_notefield(&request).expect("field");
            let lane_offset = prepared.notes.as_ref().unwrap().travel.lane_offset(0);
            let frame = NotefieldFieldFrameView {
                feedback: spline_feedback(&[]),
                completed_rows: Default::default(),
            };
            let mut draws = Vec::new();
            compose_notefield_field(
                &mut Vec::new(),
                &mut draws,
                &mut Vec::new(),
                &mut ModelMeshCache::default(),
                &mut HoldMeshScratch::with_columns(2),
                &mut CapturedActorScratch::with_capacities(16, 0),
                &mut NotefieldCameraCache::default(),
                &request,
                &prepared,
                &frame,
                &source,
            );
            let mut arrow = None;
            let mut receptor = None;
            for draw in draws {
                if let FlatDraw::Sprite(sprite) = draw {
                    match sprite.source.texture_key() {
                        Some("clock-note") => arrow = Some(sprite.center),
                        Some("target0") => receptor = Some(sprite.center),
                        _ => {}
                    }
                }
            }
            (arrow.expect("tap"), receptor.expect("receptor"), lane_offset)
        };
        let baseline = render(0.0, None);
        let cache_time = f64::from(std::f32::consts::PI / 1.2);
        let cached = render(0.0, Some(cache_time));
        // Native column-zero Tipsy moves from +25.6 to -25.6 at these times.
        // The travel/culling path and both visible actors must use that cache.
        for (before, after) in [
            (baseline.0[1], cached.0[1]),
            (baseline.1[1], cached.1[1]),
            (baseline.2, cached.2),
        ] {
            assert!((after - before + 51.2).abs() < 0.0001);
        }
        assert_eq!(baseline.0[0], cached.0[0], "Tipsy does not retime note Drunk");
        assert_eq!(
            baseline.1[0], cached.1[0],
            "Tipsy does not retime receptor Drunk"
        );
        // A half-cycle gives both actors a decisive Drunk change, avoiding
        // accidentally near-symmetric note phases around the cosine minimum.
        let later_draw = render(std::f64::consts::PI, Some(cache_time));
        assert_eq!(cached.0[1], later_draw.0[1]);
        assert_eq!(cached.1[1], later_draw.1[1]);
        assert!((cached.0[0] - later_draw.0[0]).abs() > 1.0);
        assert!((cached.1[0] - later_draw.1[0]).abs() > 1.0);
        assert_eq!(render(1.0, None), render(1.0, Some(1.0)), "normal fallback");
    }

    #[test]
    fn wave_variants_move_composed_notes_and_hold_meshes() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|i| TestSlot::new(format!("note{}", i / deadsync_noteskin::NUM_QUANTIZATIONS)))
            .collect();
        ns.mine_layers = (0..2)
            .map(|i| vec![TestSlot::new(format!("note{i}"))].into())
            .collect();
        for col in 0..2 {
            ns.hold_columns[col].head_inactive = Some(TestSlot::new(format!("note{col}")));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new(format!("body{col}")));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new(format!("top{col}")));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new(format!("bottom{col}")));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for placement in [FieldPlacement::P1, FieldPlacement::P2] {
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let notes: Vec<_> = (0..2)
                    .map(|col| {
                        let mut n = note(col);
                        n.note_type = kind;
                        n.beat = 2.0 + col as f32;
                        n.row_index = 96 + col * 48;
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            n.hold = Some(HoldData {
                                end_row_index: n.row_index + 48,
                                end_beat: n.beat + 1.0,
                                result: None,
                                life: 1.0,
                                let_go_started_at: None,
                                let_go_starting_life: 1.0,
                                last_held_row_index: n.row_index,
                                last_held_beat: n.beat,
                            });
                        }
                        n
                    })
                    .collect();
                for direction in [-1.0, 1.0] {
                    for amount in [-0.75, 0.75] {
                        for cosecant in [false, true] {
                            for mode in [
                                deadsync_gameplay::ModTimerType::Default,
                                deadsync_gameplay::ModTimerType::Game,
                                deadsync_gameplay::ModTimerType::Beat,
                                deadsync_gameplay::ModTimerType::Song,
                            ] {
                                let mut request =
                                    request(&ns, &timing, &notes, &hides, placement, 0, 1, 2, 2);
                                request.geometry.column_dirs.fill(direction);
                                request.chart.lane_note_row_indices = &lanes;
                                request.chart.lane_hold_indices = &lanes;
                                request.chart.note_itg_rows = &[96, 144];
                                // The selected global clock is 6; the other clocks differ,
                                // including the player's split beat and screen elapsed time.
                                request.arrow_effect_time_s = if matches!(
                                    mode,
                                    deadsync_gameplay::ModTimerType::Game
                                        | deadsync_gameplay::ModTimerType::Default
                                ) {
                                    6.0
                                } else {
                                    99.0
                                };
                                request.visual.current_display_beat =
                                    if mode == deadsync_gameplay::ModTimerType::Beat {
                                        6.0
                                    } else {
                                        88.0
                                    };
                                request.music_time_s =
                                    if mode == deadsync_gameplay::ModTimerType::Song {
                                        6.0
                                    } else {
                                        77.0
                                    };
                                request.visual.visual = VisualEffects {
                                    mod_timer_type: mode,
                                    mod_timer_mult: -0.75,
                                    mod_timer_offset: -1.0,
                                    bumpy_x: amount / 3.0,
                                    bumpy_x_offset: -0.5,
                                    bumpy_x_period: 0.5,
                                    tan_bumpy_x: amount / 2.0,
                                    tan_bumpy_x_offset: 0.25,
                                    tan_bumpy_x_period: 1.0,
                                    tan_bumpy: amount * 0.75,
                                    tan_bumpy_offset: 0.5,
                                    tan_bumpy_period: 0.25,
                                    tan_drunk: amount,
                                    tan_drunk_offset: 0.75,
                                    tan_drunk_speed: -0.5,
                                    tan_drunk_period: -0.25,
                                    drunk_z: amount,
                                    drunk_z_offset: -0.5,
                                    drunk_z_speed: 0.5,
                                    drunk_z_period: 0.25,
                                    tan_drunk_z: -amount / 2.0,
                                    tan_drunk_z_offset: 0.25,
                                    tan_drunk_z_speed: -0.5,
                                    tan_drunk_z_period: -0.5,
                                    beat: amount,
                                    beat_period: if cosecant { 4.0 } else { -0.5 },
                                    cosecant,
                                    tiny: 1.0,
                                    tipsy: 0.25,
                                    move_y_cols: [0.5; MAX_COLS],
                                    ..VisualEffects::default()
                                };
                                request.visual.accel.wave = 0.5;
                                let prepared = prepare_notefield(&request).expect("prepared field");
                                assert_eq!(prepared.arrow_effect_time_s, 1.25);
                                assert_eq!(
                                    prepared
                                        .notes
                                        .as_ref()
                                        .expect("notes")
                                        .travel
                                        .arrow_effect_time_s(),
                                    1.25
                                );
                                let frame = NotefieldFieldFrameView {
                                    feedback: spline_feedback(&[]),
                                    completed_rows: Default::default(),
                                };
                                let mut draws = Vec::new();
                                let mut scratch = HoldMeshScratch::with_columns(2);
                                compose_notefield_field(
                                    &mut Vec::new(),
                                    &mut draws,
                                    &mut Vec::new(),
                                    &mut ModelMeshCache::default(),
                                    &mut scratch,
                                    &mut CapturedActorScratch::with_capacities(32, 0),
                                    &mut NotefieldCameraCache::default(),
                                    &request,
                                    &prepared,
                                    &frame,
                                    &source,
                                );
                                let positions = sprite_positions(&draws);
                                let mut meshes = [0; 2];
                                for col in 0..2 {
                                    let receptor = positions
                                        .iter()
                                        .find(|(key, _)| *key == format!("target{col}"))
                                        .expect("receptor")
                                        .1;
                                    let wave = |angle: f32| {
                                        if cosecant {
                                            1.0 / angle.sin()
                                        } else {
                                            angle.tan()
                                        }
                                    };
                                    let x_at = |travel: f32| {
                                        amount
                                            * (wave(
                                                0.625 + col as f32 * 0.35 + travel * 7.5 / 480.0,
                                            ) * 32.0)
                                            + amount / 3.0 * 40.0 * ((travel - 50.0) / 24.0).sin()
                                            + amount / 2.0 * 40.0 * wave((travel + 25.0) / 32.0)
                                            // The chart is at beat 1: native Beat alternates sign.
                                            - amount
                                                * 20.0
                                                * (travel / (if cosecant { 75.0 } else { 7.5 })
                                                    + std::f32::consts::FRAC_PI_2)
                                                    .sin()
                                    };
                                    let z_at = |travel: f32| {
                                        amount
                                            * ((1.875 + col as f32 * 0.1 + travel * 12.5 / 480.0)
                                                .cos()
                                                * 32.0)
                                            - amount / 2.0
                                                * (wave(
                                                    0.625
                                                        + col as f32 * 0.25
                                                        + travel * 5.0 / 480.0,
                                                ) * 32.0)
                                            + amount * 0.75 * 40.0 * wave((travel + 50.0) / 20.0)
                                    };
                                    let x_at_y = |y: f32| {
                                        receptor[0]
                                            + (x_at((y - receptor[1]) / direction) - x_at(0.0))
                                                * 0.5
                                    };
                                    let expected_row_x = prepared.field.playfield_center_x
                                        + prepared.column_x_offsets[col]
                                        + (prepared
                                            .notes
                                            .as_ref()
                                            .expect("prepared notes")
                                            .columns()
                                            .col_offsets[col]
                                            + x_at(0.0))
                                            * 0.5;
                                    assert!((receptor[0] - expected_row_x).abs() < 0.0001);
                                    let arrow = positions
                                        .iter()
                                        .find(|(key, _)| *key == format!("note{col}"))
                                        .expect("arrow")
                                        .1;
                                    assert!((arrow[0] - x_at_y(arrow[1])).abs() < 0.001);
                                    for draw in &draws {
                                        if let FlatDraw::Sprite(sprite) = draw {
                                            if let SpriteSource::TextureHandle { key, .. } =
                                                &sprite.source
                                            {
                                                if [format!("target{col}"), format!("note{col}")]
                                                    .contains(&key.to_string())
                                                {
                                                    let expected_z = z_at(
                                                        (sprite.center[1] - receptor[1])
                                                            / direction,
                                                    );
                                                    assert!(
                                                        (sprite.world_z - expected_z).abs()
                                                            < 0.0001 * expected_z.abs().max(1.0),
                                                        "{placement:?}, {kind:?}, col {col}, z {} expected {expected_z}, y {}",
                                                        sprite.world_z,
                                                        sprite.center[1]
                                                    );
                                                }
                                            }
                                        }
                                        let FlatDraw::TexturedMesh(mesh) = draw else {
                                            continue;
                                        };
                                        if ![
                                            format!("body{col}"),
                                            format!("top{col}"),
                                            format!("bottom{col}"),
                                        ]
                                        .contains(
                                            &mesh
                                                .texture
                                                .texture_key()
                                                .expect("asset mesh")
                                                .to_owned(),
                                        ) {
                                            continue;
                                        }
                                        meshes[col] += 1;
                                        assert!(
                                            !mesh.depth_test,
                                            "native depth testing omits DrunkZ and TanBumpy"
                                        );
                                        let vertices = match &mesh.vertices {
                                            FlatMeshVertices::Shared(v) => v.as_ref(),
                                            FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                        };
                                        for quad in vertices.chunks_exact(6) {
                                            for (left, right) in
                                                [(&quad[0], &quad[1]), (&quad[5], &quad[4])]
                                            {
                                                let x = (left.pos[0] + right.pos[0]) * 0.5;
                                                let expected_x = x_at_y(left.pos[1]);
                                                assert!(
                                                    (x - expected_x).abs()
                                                        < 0.002 * expected_x.abs().max(1.0)
                                                );
                                                let expected_z =
                                                    z_at((left.pos[1] - receptor[1]) / direction);
                                                assert!(
                                                    (left.pos[2] - expected_z).abs()
                                                        < 0.001 * expected_z.abs().max(1.0)
                                                );
                                                assert_eq!(right.pos[2], left.pos[2]);
                                            }
                                        }
                                    }
                                }
                                if matches!(kind, NoteType::Hold | NoteType::Roll) {
                                    assert!(
                                        meshes.into_iter().all(|n| n >= 3),
                                        "body and both caps"
                                    );
                                }
                                assert_eq!(scratch.stats().capacity_grows, 0);
                                assert_eq!(scratch.stats().saturated_pairs, 0);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn drunk_z_moves_each_receptor_and_its_live_explosions() {
        let ns = noteskin();
        let timing = TimingData::default();
        let notes = [note(0), note(1)];
        let hides = SongLuaNoteHideWindows::default();
        let holds = [active_hold(0), active_hold(1)];
        let taps = [tap(), tap()];
        let mines = [mine(), mine()];
        let mut feedback = spline_feedback(&taps);
        feedback.lanes[0].active_hold = Some(&holds[0]);
        feedback.lanes[1].active_hold = Some(&holds[1]);
        feedback.mine_explosions = Some(&mines);
        let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
        request.arrow_effect_time_s = 1.25;
        request.visual.visual.drunk_z = 0.75;
        request.visual.visual.drunk_z_offset = -0.5;
        request.visual.visual.drunk_z_speed = 0.5;
        let prepared = prepare_notefield(&request).expect("prepared field");
        let mut draws = Vec::new();
        compose_notefield_feedback(
            &mut draws,
            &mut Vec::new(),
            &mut ModelMeshCache::default(),
            &request,
            &prepared,
            &feedback,
            &source,
        );
        let mut checked = [0; 2];
        let mut mine_depths = Vec::new();
        for draw in draws {
            let FlatDraw::Sprite(sprite) = draw else {
                continue;
            };
            let SpriteSource::TextureHandle { key, .. } = &sprite.source else {
                continue;
            };
            if key.as_ref() == "mine" {
                mine_depths.push(sprite.world_z);
            }
            for col in 0..2 {
                if [
                    format!("target{col}"),
                    format!("hold{col}"),
                    format!("tap{col}"),
                ]
                .contains(&key.to_string())
                {
                    assert!(
                        (sprite.world_z - 24.0 * (1.875 + col as f32 * 0.1).cos()).abs() < 0.00002
                    );
                    checked[col] += 1;
                }
            }
        }
        assert_eq!(checked, [3, 3]);
        assert_eq!(mine_depths.len(), 2);
        mine_depths.sort_by(f32::total_cmp);
        let mut expected = [24.0 * 1.875f32.cos(), 24.0 * 1.975f32.cos()];
        expected.sort_by(f32::total_cmp);
        for (actual, expected) in mine_depths.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 0.00002);
        }
    }

    #[test]
    fn travel_mods_move_composed_notes_receptors_and_hold_meshes() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|i| TestSlot::new(format!("note{}", i / deadsync_noteskin::NUM_QUANTIZATIONS)))
            .collect();
        ns.mine_layers = (0..2)
            .map(|i| vec![TestSlot::new(format!("note{i}"))].into())
            .collect();
        for col in 0..2 {
            ns.hold_columns[col].head_inactive = Some(TestSlot::new(format!("note{col}")));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new(format!("body{col}")));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new(format!("top{col}")));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new(format!("bottom{col}")));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        // P2 can be the only field and still uses the native P2 direction.
        for ((placement, player_idx, players, double, signs), square) in [
            (FieldPlacement::P1, 0, 1, false, [1.0, 1.0]),
            (FieldPlacement::P2, 0, 1, false, [-1.0, -1.0]),
            (FieldPlacement::P1, 0, 2, false, [1.0, 1.0]),
            (FieldPlacement::P2, 1, 2, false, [-1.0, -1.0]),
            (FieldPlacement::P1, 0, 1, true, [1.0, -1.0]),
            (FieldPlacement::P2, 0, 1, true, [1.0, -1.0]),
        ]
        .into_iter()
        .flat_map(|case| [(case, false), (case, true)])
        {
            let col_start = player_idx * 2;
            let mut lanes = vec![vec![]; players * 2];
            for col in 0..2 {
                lanes[col_start + col]
                    .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(col).expect("index"));
            }
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let notes: Vec<_> = (0..2)
                    .map(|col| {
                        let mut n = note(col_start + col);
                        n.note_type = kind;
                        n.beat = 2.0 + col as f32;
                        n.row_index = 96 + col * 48;
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            n.hold = Some(HoldData {
                                end_row_index: n.row_index + 48,
                                end_beat: n.beat + 1.0,
                                result: None,
                                life: 1.0,
                                let_go_started_at: None,
                                let_go_starting_life: 1.0,
                                last_held_row_index: n.row_index,
                                last_held_beat: n.beat,
                            });
                        }
                        n
                    })
                    .collect();
                for direction in [-1.0, 1.0] {
                    for amount in [-2.5, 2.5] {
                        let mut request = request(
                            &ns,
                            &timing,
                            &notes,
                            &hides,
                            placement,
                            player_idx,
                            players,
                            2,
                            players * 2,
                        );
                        request.geometry.double_style = double;
                        request.geometry.single_style = !double;
                        request.geometry.column_dirs.fill(direction);
                        request.chart.lane_note_row_indices = &lanes;
                        request.chart.lane_hold_indices = &lanes;
                        request.chart.note_itg_rows = &[96, 144];
                        if square {
                            request.visual.visual.square = amount;
                            request.visual.visual.square_period = 0.5;
                            request.visual.visual.square_z = -amount;
                            request.visual.visual.square_z_offset = 32.0;
                            request.visual.visual.square_z_period = 1.0;
                        } else {
                            request.visual.visual.xmode = amount;
                        }
                        request.visual.visual.tiny = 1.0;
                        request.visual.visual.tipsy = 0.25;
                        request.visual.visual.move_y_cols = [0.5; MAX_COLS];
                        request.visual.accel.wave = 0.5;
                        let prepared = prepare_notefield(&request).expect("prepared field");
                        let frame = NotefieldFieldFrameView {
                            feedback: spline_feedback(&[]),
                            completed_rows: Default::default(),
                        };
                        let mut draws = Vec::new();
                        let mut scratch = HoldMeshScratch::with_columns(2);
                        compose_notefield_field(
                            &mut Vec::new(),
                            &mut draws,
                            &mut Vec::new(),
                            &mut ModelMeshCache::default(),
                            &mut scratch,
                            &mut CapturedActorScratch::with_capacities(32, 0),
                            &mut NotefieldCameraCache::default(),
                            &request,
                            &prepared,
                            &frame,
                            &source,
                        );
                        let positions = sprite_positions(&draws);
                        let mut meshes = [0; 2];
                        for col in 0..2 {
                            let receptor = positions
                                .iter()
                                .find(|(key, _)| *key == format!("target{col}"))
                                .expect("receptor")
                                .1;
                            let arrow = positions
                                .iter()
                                .find(|(key, _)| *key == format!("note{col}"))
                                .expect("arrow")
                                .1;
                            let native_x = |y: f32| {
                                let travel = (y - receptor[1]) / direction;
                                let extra = if square {
                                    crate::transforms::square_wave_offset(travel, amount, 0.0, 0.5)
                                        - crate::transforms::square_wave_offset(
                                            0.0, amount, 0.0, 0.5,
                                        )
                                } else {
                                    amount * signs[col] * travel
                                };
                                receptor[0] + extra * 0.5
                            };
                            assert!(
                                (arrow[0] - native_x(arrow[1])).abs() < 0.0001,
                                "{placement:?}, {kind:?}, direction {direction}, amount {amount}, col {col}"
                            );
                            let native_z = |y: f32| {
                                if square {
                                    crate::transforms::square_wave_offset(
                                        (y - receptor[1]) / direction,
                                        -amount,
                                        32.0,
                                        1.0,
                                    )
                                } else {
                                    0.0
                                }
                            };
                            let row_extra = if square { -amount * 32.0 } else { 0.0 };
                            let expected_receptor_x = prepared.field.playfield_center_x
                                + prepared.column_x_offsets[col]
                                + (prepared
                                    .notes
                                    .as_ref()
                                    .expect("prepared notes")
                                    .columns()
                                    .col_offsets[col]
                                    + row_extra)
                                    * 0.5;
                            assert!((receptor[0] - expected_receptor_x).abs() < 0.0001);
                            for draw in &draws {
                                if let FlatDraw::Sprite(sprite) = draw {
                                    if let SpriteSource::TextureHandle { key, .. } = &sprite.source
                                    {
                                        if [format!("target{col}"), format!("note{col}")]
                                            .contains(&key.to_string())
                                        {
                                            assert_eq!(sprite.world_z, native_z(sprite.center[1]));
                                        }
                                    }
                                }
                                let FlatDraw::TexturedMesh(mesh) = draw else {
                                    continue;
                                };
                                if ![
                                    format!("body{col}"),
                                    format!("top{col}"),
                                    format!("bottom{col}"),
                                ]
                                .contains(
                                    &mesh.texture.texture_key().expect("asset mesh").to_owned(),
                                ) {
                                    continue;
                                }
                                meshes[col] += 1;
                                assert_eq!(mesh.depth_test, square);
                                let vertices = match &mesh.vertices {
                                    FlatMeshVertices::Shared(v) => v.as_ref(),
                                    FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                };
                                for quad in vertices.chunks_exact(6) {
                                    for (left, right) in
                                        [(&quad[0], &quad[1]), (&quad[5], &quad[4])]
                                    {
                                        let center = (left.pos[0] + right.pos[0]) * 0.5;
                                        assert!((center - native_x(left.pos[1])).abs() < 0.0002);
                                        assert_eq!(left.pos[2], native_z(left.pos[1]));
                                        assert_eq!(right.pos[2], left.pos[2]);
                                    }
                                }
                            }
                        }
                        if matches!(kind, NoteType::Hold | NoteType::Roll) {
                            assert!(
                                meshes.into_iter().all(|count| count >= 3),
                                "body and both caps must follow travel modifiers"
                            );
                        }
                        assert_eq!(scratch.stats().capacity_grows, 0);
                        assert_eq!(scratch.stats().saturated_pairs, 0);
                    }
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_note_travel_matches_native_acceleration_vectors() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/parabola-y-motion.json"
        )).expect("independently compiled native travel vectors");
        let mut ns = noteskin();
        ns.notes = (0..deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|_| TestSlot::new("note0")).collect();
        ns.mine_layers = vec![vec![TestSlot::new("note0")].into()];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")]];
        for vector in native["vectors"].as_array().expect("native vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            if travel < 0.0 { continue; }
            for kind in [NoteType::Tap, NoteType::Mine] {
                for direction in [-1.0, 1.0] {
                    let mut notes = [note(0)];
                    notes[0].note_type = kind;
                    notes[0].beat = 1.0 + travel / 64.0;
                    notes[0].row_index = usize::try_from(deadsync_core::timing::beat_to_note_row(notes[0].beat))
                        .expect("positive fixture beat");
                    let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                    let mut request = request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 1, 1);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.geometry.column_dirs.fill(direction);
                    request.geometry.draw_distance_before_targets = 1536.0;
                    request.geometry.draw_distance_after_targets = 1536.0;
                    request.visual.visual.parabola_y = value("amount");
                    request.visual.accel.boost = value("boost");
                    request.visual.accel.brake = value("brake");
                    request.visual.accel.wave = value("wave");
                    request.visual.accel.wave_period = value("period");
                    request.visual.accel.boomerang = value("boomerang");
                    let prepared = prepare_notefield(&request).expect("prepared native travel field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]), completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(), &mut draws, &mut Vec::new(),
                        &mut ModelMeshCache::default(), &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0), &mut NotefieldCameraCache::default(),
                        &request, &prepared, &frame, &source,
                    );
                    let (mut arrow, mut receptor) = (None, None);
                    for draw in &draws {
                        let FlatDraw::Sprite(sprite) = draw else { continue; };
                        let SpriteSource::TextureHandle { key, .. } = &sprite.source else { continue; };
                        match key.as_ref() {
                            "note0" => arrow = Some(sprite.center[1]),
                            "target0" => receptor = Some(sprite.center[1]),
                            _ => {}
                        }
                    }
                    let actual = (arrow.expect("composed tap or mine") - receptor.expect("composed receptor")) / direction;
                    assert!((actual - value("y")).abs() < 0.001, "{kind:?}, {direction}, {vector}: composed={actual}");
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_attenuation_matches_native_positions() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/attenuate-motion.json"
        ))
        .expect("independently compiled native attenuation positions");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        for vector in native["vectors"].as_array().expect("vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            let col = match value("col_x") {
                -32.0 => 0,
                32.0 => 1,
                _ => continue,
            };
            if travel < 0.0 {
                continue;
            }
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let mut n = note(col);
                n.note_type = kind;
                n.beat = 1.0 + travel / 64.0;
                n.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat)).expect("row");
                if matches!(kind, NoteType::Hold | NoteType::Roll) {
                    n.hold = Some(HoldData {
                        end_row_index: n.row_index + 96,
                        end_beat: n.beat + 2.0,
                        result: None,
                        life: 1.0,
                        let_go_started_at: None,
                        let_go_starting_life: 1.0,
                        last_held_row_index: n.row_index,
                        last_held_beat: n.beat,
                    });
                }
                let notes = [n];
                let mut lanes = [vec![], vec![]];
                lanes[col]
                    .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
                let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                let mut request =
                    request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.lane_note_row_indices = &lanes;
                request.chart.lane_hold_indices = &lanes;
                request.chart.note_itg_rows = &rows;
                request.geometry.column_dirs.fill(value("direction"));
                request.geometry.draw_distance_before_targets = 1536.0;
                request.geometry.draw_distance_after_targets = 1536.0;
                request.visual.visual.attenuate_x = value("amount_x");
                request.visual.visual.attenuate_y = value("amount_y");
                request.visual.visual.attenuate_z = value("amount_z");
                request.visual.visual.tiny = value("tiny");
                request.visual.visual.move_y_cols.fill(0.5);
                request.visual.visual.tipsy = 0.25;
                let prepared = prepare_notefield(&request).expect("prepared attenuation field");
                let frame = NotefieldFieldFrameView {
                    feedback: spline_feedback(&[]),
                    completed_rows: Default::default(),
                };
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &mut HoldMeshScratch::with_columns(2),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let mut arrow = None;
                let mut receptor = None;
                for draw in &draws {
                    if let FlatDraw::Sprite(sprite) = draw {
                        let key = sprite.source.texture_key();
                        if key == Some(if col == 0 { "note0" } else { "note1" }) {
                            arrow = Some([sprite.center[0], sprite.center[1], sprite.world_z]);
                        } else if key == Some(if col == 0 { "target0" } else { "target1" }) {
                            receptor = Some(sprite.center);
                        }
                    }
                }
                let arrow = arrow.expect("composed note or hold head");
                let receptor = receptor.expect("composed receptor");
                let expected = [
                    value("x") - value("col_x") * crate::tiny_spacing_scale(value("tiny")),
                    value("y") - value("lane_offset"),
                    value("z"),
                ];
                let actual = [arrow[0] - receptor[0], arrow[1] - receptor[1], arrow[2]];
                for axis in 0..3 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() < 0.001,
                        "{kind:?}, axis={axis}, {vector}: actual={actual:?}, expected={expected:?}"
                    );
                }
                if matches!(kind, NoteType::Hold | NoteType::Roll)
                    && ["amount_x", "amount_y", "amount_z"]
                        .iter()
                        .any(|key| value(key) != 0.0)
                {
                    assert!(draws.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh)
                        if mesh.texture.texture_key() == Some("body") && mesh.depth_test == (value("amount_z") != 0.0))));
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 896);
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_beat_matches_native_positions() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/beat-family-motion.json"
        ))
        .expect("independently compiled native Beat positions");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        for vector in native["vectors"].as_array().expect("vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            let col = match value("col_x") {
                -32.0 => 0,
                32.0 => 1,
                _ => continue,
            };
            if travel < 0.0 || value("beat") < 0.0 {
                continue;
            }
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let mut n = note(col);
                n.note_type = kind;
                n.beat = value("beat") + travel / 64.0;
                n.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat)).expect("row");
                if matches!(kind, NoteType::Hold | NoteType::Roll) {
                    n.hold = Some(HoldData {
                        end_row_index: n.row_index + 96,
                        end_beat: n.beat + 2.0,
                        result: None,
                        life: 1.0,
                        let_go_started_at: None,
                        let_go_starting_life: 1.0,
                        last_held_row_index: n.row_index,
                        last_held_beat: n.beat,
                    });
                }
                let notes = [n];
                let mut lanes = [vec![], vec![]];
                lanes[col]
                    .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
                let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                let mut request =
                    request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.lane_note_row_indices = &lanes;
                request.chart.lane_hold_indices = &lanes;
                request.chart.note_itg_rows = &rows;
                request.chart.visible_beat = value("beat");
                request.chart.search_beat = value("beat");
                request.visual.current_display_beat = value("beat");
                request.geometry.column_dirs.fill(value("direction"));
                request.geometry.draw_distance_before_targets = 1536.0;
                request.geometry.draw_distance_after_targets = 1536.0;
                request.visual.visual.beat = value("amount_x");
                request.visual.visual.beat_offset = value("offset_x");
                request.visual.visual.beat_mult = value("mult_x");
                request.visual.visual.beat_period = value("period_x");
                request.visual.visual.beat_y = value("amount_y");
                request.visual.visual.beat_y_offset = value("offset_y");
                request.visual.visual.beat_y_mult = value("mult_y");
                request.visual.visual.beat_y_period = value("period_y");
                request.visual.visual.beat_z = value("amount_z");
                request.visual.visual.beat_z_offset = value("offset_z");
                request.visual.visual.beat_z_mult = value("mult_z");
                request.visual.visual.beat_z_period = value("period_z");
                request.visual.visual.tiny = value("tiny");
                request.visual.visual.move_y_cols.fill(0.5);
                request.visual.visual.tipsy = 0.25;
                let prepared = prepare_notefield(&request).expect("prepared Beat field");
                let frame = NotefieldFieldFrameView {
                    feedback: spline_feedback(&[]),
                    completed_rows: Default::default(),
                };
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &mut HoldMeshScratch::with_columns(2),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let mut arrow = None;
                let mut receptor = None;
                for draw in &draws {
                    if let FlatDraw::Sprite(sprite) = draw {
                        let key = sprite.source.texture_key();
                        if key == Some(if col == 0 { "note0" } else { "note1" }) {
                            arrow = Some([sprite.center[0], sprite.center[1], sprite.world_z]);
                        } else if key == Some(if col == 0 { "target0" } else { "target1" }) {
                            receptor = Some(sprite.center);
                        }
                    }
                }
                let arrow = arrow.expect("composed note or hold head");
                let receptor = receptor.expect("composed receptor");
                let expected = [
                    value("x") - value("receptor_x"),
                    value("y") - value("receptor_y"),
                    value("z"),
                ];
                let actual = [arrow[0] - receptor[0], arrow[1] - receptor[1], arrow[2]];
                for axis in 0..3 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() < 0.001,
                        "{kind:?}, axis={axis}, {vector}: actual={actual:?}, expected={expected:?}"
                    );
                }
                if matches!(kind, NoteType::Hold | NoteType::Roll)
                    && ["amount_x", "amount_y", "amount_z"]
                        .iter()
                        .any(|key| value(key) != 0.0)
                {
                    assert!(draws.iter().any(|draw| matches!(draw, FlatDraw::TexturedMesh(mesh)
                        if mesh.texture.texture_key() == Some("body") && mesh.depth_test == (value("amount_z") != 0.0))));
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 6400);
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_z_waves_match_native_positions() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/z-wave-motion.json"
        ))
        .expect("independently compiled native Z wave positions");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        for vector in native["vectors"].as_array().expect("vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            if value("columns") != 2.0 || value("zoom") != 1.0 {
                continue;
            }
            let col = match value("col_x") {
                -32.0 => 0,
                32.0 => 1,
                _ => continue,
            };
            if travel < 0.0 {
                continue;
            }
            for kind in [
                NoteType::Tap,
                NoteType::Mine,
                NoteType::Hold,
                NoteType::Roll,
            ] {
                let mut n = note(col);
                n.note_type = kind;
                n.beat = 0.0 + travel / 64.0;
                n.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat)).expect("row");
                if matches!(kind, NoteType::Hold | NoteType::Roll) {
                    n.hold = Some(HoldData {
                        end_row_index: n.row_index + 96,
                        end_beat: n.beat + 2.0,
                        result: None,
                        life: 1.0,
                        let_go_started_at: None,
                        let_go_starting_life: 1.0,
                        last_held_row_index: n.row_index,
                        last_held_beat: n.beat,
                    });
                }
                let notes = [n];
                let mut lanes = [vec![], vec![]];
                lanes[col]
                    .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
                let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                let mut request =
                    request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                request.chart.lane_note_row_indices = &lanes;
                request.chart.lane_hold_indices = &lanes;
                request.chart.note_itg_rows = &rows;
                request.chart.visible_beat = 0.0;
                request.chart.search_beat = 0.0;
                request.visual.current_display_beat = 0.0;
                request.geometry.column_dirs.fill(1.0);
                request.geometry.draw_distance_before_targets = 1536.0;
                request.geometry.draw_distance_after_targets = 1536.0;
                request.visual.visual.bounce_z = value("bounce_z");
                request.visual.visual.bounce_z_offset = value("bounce_z_offset");
                request.visual.visual.bounce_z_period = value("bounce_z_period");
                request.visual.visual.digital_z = value("digital_z");
                request.visual.visual.digital_z_offset = value("digital_z_offset");
                request.visual.visual.digital_z_period = value("digital_z_period");
                request.visual.visual.digital_z_steps = value("digital_z_steps");
                request.visual.visual.tornado_z = value("tornado_z");
                request.visual.visual.tornado_z_offset = value("tornado_z_offset");
                request.visual.visual.tornado_z_period = value("tornado_z_period");
                request.visual.visual.sawtooth = value("sawtooth");
                request.visual.visual.sawtooth_period = value("sawtooth_period");
                request.visual.visual.sawtooth_z = value("sawtooth_z");
                request.visual.visual.sawtooth_z_period = value("sawtooth_z_period");
                request.visual.visual.tiny = value("tiny");
                let prepared = prepare_notefield(&request).expect("prepared Z wave field");
                let frame = NotefieldFieldFrameView {
                    feedback: spline_feedback(&[]),
                    completed_rows: Default::default(),
                };
                let mut draws = Vec::new();
                compose_notefield_field(
                    &mut Vec::new(),
                    &mut draws,
                    &mut Vec::new(),
                    &mut ModelMeshCache::default(),
                    &mut HoldMeshScratch::with_columns(2),
                    &mut CapturedActorScratch::with_capacities(32, 0),
                    &mut NotefieldCameraCache::default(),
                    &request,
                    &prepared,
                    &frame,
                    &source,
                );
                let mut arrow = None;
                let mut receptor = None;
                let mut receptor_z = None;
                for draw in &draws {
                    if let FlatDraw::Sprite(sprite) = draw {
                        let key = sprite.source.texture_key();
                        if key == Some(if col == 0 { "note0" } else { "note1" }) {
                            arrow = Some([sprite.center[0], sprite.center[1], sprite.world_z]);
                        } else if key == Some(if col == 0 { "target0" } else { "target1" }) {
                            receptor = Some(sprite.center);
                            receptor_z = Some(sprite.world_z);
                        }
                    }
                }
                let arrow = arrow.expect("composed note or hold head");
                let receptor = receptor.expect("composed receptor");
                let expected = [value("x") - value("receptor_x"), travel, value("z")];
                let actual = [arrow[0] - receptor[0], arrow[1] - receptor[1], arrow[2]];
                for axis in 0..3 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() < 0.001,
                        "{kind:?}, axis={axis}, {vector}: actual={actual:?}, expected={expected:?}"
                    );
                }
                assert!(
                    (receptor_z.expect("receptor Z") - value("receptor_z")).abs() < 0.001,
                    "{vector}"
                );
                if matches!(kind, NoteType::Hold | NoteType::Roll)
                    && [
                        "bounce_z",
                        "digital_z",
                        "tornado_z",
                        "sawtooth_z",
                        "sawtooth",
                    ]
                    .iter()
                    .any(|key| value(key) != 0.0)
                {
                    let mut found = false;
                    for draw in &draws {
                        let FlatDraw::TexturedMesh(mesh) = draw else {
                            continue;
                        };
                        if mesh.texture.texture_key() != Some("body") {
                            continue;
                        }
                        assert_eq!(
                            mesh.depth_test,
                            vector["depth"].as_bool().expect("native depth")
                        );
                        let vertices = match &mesh.vertices {
                            FlatMeshVertices::Shared(v) => v.as_ref(),
                            FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                        };
                        for quad in vertices.chunks_exact(6) {
                            for (left, right) in [(&quad[0], &quad[1]), (&quad[5], &quad[4])] {
                                let center = std::array::from_fn::<_, 3, _>(|axis| {
                                    (left.pos[axis] + right.pos[axis]) * 0.5
                                });
                                if (center[1] - receptor[1] - travel).abs() > 0.0001 {
                                    continue;
                                }
                                let actual_x = center[0] - receptor[0];
                                let expected_x = value("x") - value("receptor_x");
                                assert!(
                                    (actual_x - expected_x).abs() < 0.001,
                                    "{kind:?} body X: {vector}; actual={actual_x}"
                                );
                                assert!(
                                    (center[2] - value("z")).abs() < 0.001,
                                    "{kind:?} body Z: {vector}; actual={center:?}"
                                );
                                found = true;
                            }
                        }
                    }
                    assert!(found, "composed hold row missing: {vector}");
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 1152);
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn zoom_spline_matches_native_assignment() {
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/shrink-spline.json"
        ))
        .expect("unchanged native zoom selection and actor assignment");
        let vectors = native["vectors"].as_array().expect("spline vectors");
        assert_eq!(vectors.len(), 216);
        let ns = noteskin();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        for v in vectors {
            let value = |key: &str| v[key].as_f64().expect("native input") as f32;
            let mut request = request(&ns, &timing, &[], &hides, FieldPlacement::P1, 0, 1, 2, 2);
            request.geometry.field_zoom = value("field");
            request.visual.visual.shrink_linear = value("linear");
            let mut prepared = prepare_notefield(&request).expect("prepared spline");
            assert!(prepared.column_splines(0).is_none());
            let columns = prepared
                .splines
                .get_or_insert_with(crate::compose::PreparedSplines::owned_default)
                .as_mut_slice();
            columns[0].zoom = deadsync_gameplay::SongLuaPositionSpline {
                enabled: value("mode") != 0.0,
                absolute: value("mode") == 2.0,
                points: [[value("point"); 3]; 2],
                ..Default::default()
            };
            let cache = crate::lane_note_transform_cache(
                0.0,
                crate::gameplay_visual_effect_params(&request.visual.visual, 0),
            );
            let base =
                crate::visual_arrow_effect_zoom_cached(value("travel"), &cache, value("field"));
            let actual = prepared.spline_zoom(0, 0.0, base);
            assert!(
                (actual - value("zoom")).abs() < 0.0001,
                "{v}; actual={actual}"
            );
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_expand_matches_native_travel() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/expand-motion.json"
        ))
        .expect("independently compiled native Expand travel");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        let mut body_checked = 0;
        for vector in native["vectors"].as_array().expect("vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("raw");
            let speed = value("speed");
            if value("sequence") != 2.0 || travel < 0.0 {
                continue;
            }
            for mini in [0.5, 1.0, 1.5] {
                for depth in [false, true] {
                    for col in 0..2 {
                        for kind in [
                            NoteType::Tap,
                            NoteType::Mine,
                            NoteType::Hold,
                            NoteType::Roll,
                        ] {
                            let mut n = note(col);
                            n.note_type = kind;
                            n.beat = travel / 64.0;
                            n.row_index =
                                usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat))
                                    .expect("row");
                            if matches!(kind, NoteType::Hold | NoteType::Roll) {
                                n.hold = Some(HoldData {
                                    end_row_index: n.row_index + 96,
                                    end_beat: n.beat + 2.0,
                                    result: None,
                                    life: 1.0,
                                    let_go_started_at: None,
                                    let_go_starting_life: 1.0,
                                    last_held_row_index: n.row_index,
                                    last_held_beat: n.beat,
                                });
                            }
                            let notes = [n];
                            let mut lanes = [vec![], vec![]];
                            lanes[col].push(
                                deadsync_gameplay::ChartNoteIndex::try_from_usize(0)
                                    .expect("index"),
                            );
                            let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                            let mut request = request(
                                &ns,
                                &timing,
                                &notes,
                                &hides,
                                FieldPlacement::P1,
                                0,
                                1,
                                2,
                                2,
                            );
                            request.chart.lane_note_row_indices = &lanes;
                            request.chart.lane_hold_indices = &lanes;
                            request.chart.note_itg_rows = &rows;
                            request.chart.visible_beat = 0.0;
                            request.chart.search_beat = 0.0;
                            request.visual.current_display_beat = 0.0;
                            request.geometry.column_dirs.fill(1.0);
                            request.geometry.draw_distance_before_targets = 1536.0;
                            request.geometry.draw_distance_after_targets = 1536.0;
                            request.geometry.field_zoom = mini;
                            request.geometry.draw_distance_before_targets = 4096.0;
                            request.geometry.scroll_speed =
                                deadsync_rules::scroll::ScrollSpeedSetting::XMod(speed);
                            request.visual.visual.z_buffer = depth;
                            request.visual.expand_seconds = value("seconds");
                            request.visual.accel.expand = value("strength");
                            request.visual.accel.expand_period = value("period");
                            request.visual.elapsed_screen_s = 321.0;
                            request.arrow_effect_time_s = 876.0;
                            let prepared =
                                prepare_notefield(&request).expect("prepared Expand field");
                            let frame = NotefieldFieldFrameView {
                                feedback: spline_feedback(&[]),
                                completed_rows: Default::default(),
                            };
                            let mut draws = Vec::new();
                            compose_notefield_field(
                                &mut Vec::new(),
                                &mut draws,
                                &mut Vec::new(),
                                &mut ModelMeshCache::default(),
                                &mut HoldMeshScratch::with_columns(2),
                                &mut CapturedActorScratch::with_capacities(32, 0),
                                &mut NotefieldCameraCache::default(),
                                &request,
                                &prepared,
                                &frame,
                                &source,
                            );
                            let mut arrow = None;
                            let mut receptor = None;

                            for draw in &draws {
                                if let FlatDraw::Sprite(sprite) = draw {
                                    let key = sprite.source.texture_key();
                                    if key == Some(if col == 0 { "note0" } else { "note1" }) {
                                        arrow = Some([
                                            sprite.center[0],
                                            sprite.center[1],
                                            sprite.world_z,
                                        ]);
                                    } else if key
                                        == Some(if col == 0 { "target0" } else { "target1" })
                                    {
                                        receptor = Some(sprite.center);
                                    }
                                }
                            }
                            let arrow = arrow.expect("composed note or hold head");
                            let receptor = receptor.expect("composed receptor");
                            assert!(
                                (arrow[1] - receptor[1] - value("y") * mini).abs() < 0.002,
                                "{kind:?}: {vector}; actual={arrow:?}"
                            );
                            if matches!(kind, NoteType::Hold | NoteType::Roll) {
                                let mut ends = [false; 2];
                                for draw in &draws {
                                    if let FlatDraw::Sprite(sprite) = draw {
                                        if sprite.source.texture_key() == Some("body") {
                                            for y in [
                                                sprite.center[1] - sprite.size[1] * 0.5,
                                                sprite.center[1] + sprite.size[1] * 0.5,
                                            ] {
                                                for (end, key) in ["y", "tail_y"].iter().enumerate()
                                                {
                                                    ends[end] |=
                                                        (y - receptor[1] - mini * value(key)).abs()
                                                            < 0.002;
                                                }
                                            }
                                        }
                                        continue;
                                    }

                                    let FlatDraw::TexturedMesh(mesh) = draw else {
                                        continue;
                                    };
                                    if mesh.texture.texture_key() != Some("body") {
                                        continue;
                                    }
                                    let vertices = match &mesh.vertices {
                                        FlatMeshVertices::Shared(v) => v.as_ref(),
                                        FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                    };
                                    for quad in vertices.chunks_exact(6) {
                                        for (left, right) in
                                            [(&quad[0], &quad[1]), (&quad[5], &quad[4])]
                                        {
                                            let y = (left.pos[1] + right.pos[1]) * 0.5;
                                            for (end, key) in ["y", "tail_y"].iter().enumerate() {
                                                ends[end] |= (y - receptor[1] - mini * value(key))
                                                    .abs()
                                                    < 0.002;
                                            }
                                        }
                                    }
                                }
                                assert_eq!(
                                    ends, [true; 2],
                                    "{kind:?} native hold endpoints (depth={depth}): {vector}"
                                );
                                body_checked += 1;
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 82944);
        assert_eq!(body_checked, 41472);
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_shrink_matches_native_widths() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/shrink-parent.json"
        ))
        .expect("independently compiled native Shrink zoom");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        for vector in native["vectors"].as_array().expect("vectors") {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            let field = value("field");
            if field != 1.0 || travel < 0.0 || travel > 256.0 {
                continue;
            }
            let Some(zoom) = vector["world_zoom"].as_f64().map(|v| v as f32) else {
                continue;
            };
            if zoom.abs() <= f32::EPSILON {
                continue;
            }
            let mini_zoom = value("parent_zoom");
            for col in 0..2 {
                for kind in [
                    NoteType::Tap,
                    NoteType::Mine,
                    NoteType::Hold,
                    NoteType::Roll,
                ] {
                    let mut n = note(col);
                    n.note_type = kind;
                    n.beat = travel / 64.0;
                    n.row_index = usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat))
                        .expect("row");
                    if matches!(kind, NoteType::Hold | NoteType::Roll) {
                        n.hold = Some(HoldData {
                            end_row_index: n.row_index + 96,
                            end_beat: n.beat + 2.0,
                            result: None,
                            life: 1.0,
                            let_go_started_at: None,
                            let_go_starting_life: 1.0,
                            last_held_row_index: n.row_index,
                            last_held_beat: n.beat,
                        });
                    }
                    let notes = [n];
                    let mut lanes = [vec![], vec![]];
                    lanes[col]
                        .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
                    let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.lane_hold_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.chart.visible_beat = 0.0;
                    request.chart.search_beat = 0.0;
                    request.visual.current_display_beat = 0.0;
                    request.geometry.column_dirs.fill(1.0);
                    request.geometry.draw_distance_before_targets = 1536.0;
                    request.geometry.draw_distance_after_targets = 1536.0;
                    request.geometry.field_zoom = mini_zoom;
                    request.visual.visual.shrink_linear = value("linear");
                    request.visual.visual.shrink_mult = value("mult");
                    request.visual.visual.pulse_inner = value("inner");
                    request.visual.visual.pulse_outer = value("outer");
                    request.visual.visual.pulse_offset = value("offset");
                    request.visual.visual.pulse_period = value("period");
                    request.visual.visual.tiny = value("tiny");
                    request.visual.visual.tiny_cols.fill(value("lane_tiny"));
                    let prepared = prepare_notefield(&request).expect("prepared Shrink field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::with_columns(2),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let mut arrow = None;
                    let mut receptor = None;

                    for draw in &draws {
                        if let FlatDraw::Sprite(sprite) = draw {
                            let key = sprite.source.texture_key();
                            if key == Some(if col == 0 { "note0" } else { "note1" }) {
                                // Native world_zoom is signed. Sprite storage
                                // uses positive size plus per-axis UV inversion.
                                arrow = Some([
                                    if sprite.flip_x { -sprite.size[0] } else { sprite.size[0] },
                                    if sprite.flip_y { -sprite.size[1] } else { sprite.size[1] },
                                ]);
                            } else if key == Some(if col == 0 { "target0" } else { "target1" }) {
                                receptor = Some(sprite.center);
                            }
                        }
                    }
                    let arrow = arrow.expect("composed note or hold head");
                    let receptor = receptor.expect("receptor");
                    for actual in arrow {
                        assert!(
                            (actual - 64.0 * zoom).abs() < 0.002,
                            "{kind:?} size: {vector}; actual={actual}"
                        );
                    }
                    if matches!(kind, NoteType::Hold | NoteType::Roll)
                        && (value("linear") != 0.0 || value("mult") != 0.0)
                    {
                        let mut found = false;
                        for draw in &draws {
                            let FlatDraw::TexturedMesh(mesh) = draw else {
                                continue;
                            };
                            if mesh.texture.texture_key() != Some("body") {
                                continue;
                            }
                            let vertices = match &mesh.vertices {
                                FlatMeshVertices::Shared(v) => v.as_ref(),
                                FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                            };
                            for quad in vertices.chunks_exact(6) {
                                for (left, right) in [(&quad[0], &quad[1]), (&quad[5], &quad[4])] {
                                    if ((left.pos[1] + right.pos[1]) * 0.5
                                        - receptor[1]
                                        - mini_zoom * travel)
                                        .abs()
                                        > 0.0001
                                    {
                                        continue;
                                    }
                                    let actual = right.pos[0] - left.pos[0];
                                    assert!(
                                        (actual - 64.0 * zoom).abs() < 0.002,
                                        "{kind:?} strip width: {vector}; actual={actual}"
                                    );
                                    found = true;
                                }
                            }
                        }
                        assert!(found, "native hold-width row missing: {vector}");
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 9072);
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn composed_confusion_matches_native_rotations() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        use deadlib_present::actors::FlatMeshVertices;
        use deadsync_rules::note::HoldData;
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/confusion-spin-rotation.json"
        ))
        .expect("independently compiled native Confusion rotations");
        let strips: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/confusion-spin-strip.json"
        )).expect("native NoteDisplay strip width vectors");
        let strip_vectors = strips["vectors"].as_array().expect("strip vectors");
        let mut ns = noteskin();
        // Native NoteDisplay anchors reversed heads at the original head only
        // when this noteskin metric is enabled.
        ns.note_display_metrics.flip_head_and_tail_when_reverse = true;
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|col| {
                TestSlot::new(if col < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        for col in 0..2 {
            ns.hold_columns[col].head_inactive =
                Some(TestSlot::new(if col == 0 { "note0" } else { "note1" }));
            ns.hold_columns[col].body_inactive = Some(TestSlot::new("body"));
            ns.hold_columns[col].topcap_inactive = Some(TestSlot::new("top"));
            ns.hold_columns[col].bottomcap_inactive = Some(TestSlot::new("bottom"));
        }
        ns.roll_columns = ns.hold_columns.clone();
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let mut checked = 0;
        for (vector_index, vector) in native["vectors"].as_array().expect("vectors").iter().enumerate() {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let travel = value("travel");
            if travel < 0.0 || value("beat") < 0.0 {
                continue;
            }
            let kinds = if vector["hold_cap"].as_bool().expect("cap gate") {
                [NoteType::Hold, NoteType::Roll]
            } else {
                [NoteType::Tap, NoteType::Mine]
            };
            for col in 0..2 {
                for kind in kinds {
                    let mut n = note(col);
                    n.note_type = kind;
                    n.beat = value("beat") + travel / 64.0;
                    n.row_index = usize::try_from(deadsync_core::timing::beat_to_note_row(n.beat))
                        .expect("row");
                    if matches!(kind, NoteType::Hold | NoteType::Roll) {
                        n.hold = Some(HoldData {
                            end_row_index: n.row_index + 96,
                            end_beat: n.beat + 2.0,
                            result: None,
                            life: 1.0,
                            let_go_started_at: None,
                            let_go_starting_life: 1.0,
                            last_held_row_index: n.row_index,
                            last_held_beat: n.beat,
                        });
                    }
                    let notes = [n];
                    let mut lanes = [vec![], vec![]];
                    lanes[col]
                        .push(deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index"));
                    let rows = [deadsync_core::timing::beat_to_note_row(notes[0].beat)];
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.lane_hold_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.chart.visible_beat = value("beat");
                    request.chart.search_beat = value("beat");
                    request.visual.current_display_beat = value("beat");

                    request.geometry.draw_distance_before_targets = 1536.0;
                    request.geometry.draw_distance_after_targets = 1536.0;
                    request.visual.visual.confusion_x = value("strength_x");
                    request.visual.visual.confusion_y = value("strength_y");
                    if col == 0 {
                        request.visual.visual.confusion_x_offset = value("offset_x");
                        request.visual.visual.confusion_y_offset = value("offset_y");
                    } else {
                        // Native ArrowEffects adds lane offsets on the same
                        // axes as global offsets, including hold heads/bodies.
                        request.visual.visual.confusion_x_offset_cols[col] = value("offset_x");
                        request.visual.visual.confusion_y_offset_cols[col] = value("offset_y");
                    }
                    request.visual.visual.roll = value("roll");
                    request.visual.visual.twirl = value("twirl");
                    let prepared = prepare_notefield(&request).expect("prepared Beat field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::with_columns(2),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let mut arrow = None;
                    let mut receptor = None;
                    let mut receptor_center_y = None;
                    for draw in &draws {
                        if let FlatDraw::Sprite(sprite) = draw {
                            let key = sprite.source.texture_key();
                            if key == Some(if col == 0 { "note0" } else { "note1" }) {
                                arrow = Some([sprite.rot_x_deg, sprite.rot_y_deg]);
                            } else if key == Some(if col == 0 { "target0" } else { "target1" }) {
                                receptor = Some([sprite.rot_x_deg, sprite.rot_y_deg]);
                                receptor_center_y = Some(sprite.center[1]);
                            }
                        }
                    }
                    let arrow = arrow.expect("composed note or hold head");
                    let receptor = receptor.expect("composed receptor");
                    for (actual, key) in [
                        (arrow[0], "note_x"),
                        (arrow[1], "note_y"),
                        (receptor[0], "receptor_x"),
                        (receptor[1], "receptor_y"),
                    ] {
                        assert!(
                            (actual - value(key)).abs() < 0.001,
                            "{kind:?} {key}: {vector}; composed={actual}"
                        );
                    }
                    if matches!(kind, NoteType::Hold | NoteType::Roll)
                        && ["strength_y", "offset_y", "twirl"].iter().any(|key| value(key) != 0.0) {
                        let expected = &strip_vectors[vector_index];
                        let receptor_y = receptor_center_y.expect("receptor center");
                        let mut found = false;
                        for draw in &draws {
                            let FlatDraw::TexturedMesh(mesh) = draw else { continue; };
                            if mesh.texture.texture_key() != Some("body") { continue; }
                            assert_eq!(mesh.depth_test, value("twirl") != 0.0);
                            let vertices = match &mesh.vertices {
                                FlatMeshVertices::Shared(v) => v.as_ref(),
                                FlatMeshVertices::Reusable(v) => v.as_slice(),
                            FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                            };
                            for quad in vertices.chunks_exact(6) {
                                for (left, right) in [(&quad[0], &quad[1]), (&quad[5], &quad[4])] {
                                    let row_travel = (left.pos[1] + right.pos[1]) * 0.5 - receptor_y;
                                    if (row_travel - travel).abs() > 0.0001 { continue; }
                                    for (axis,key) in ["dx", "dy", "dz"].into_iter().enumerate() {
                                        let actual = (left.pos[axis] - right.pos[axis]) * 0.5;
                                        let native = expected[key].as_f64().expect("native width") as f32;
                                        assert!((actual - native).abs() < 0.001,
                                            "{kind:?} strip {key}: {vector}; actual={actual}, native={native}");
                                    }
                                    found = true;
                                }
                            }
                        }
                        assert!(found, "composed native strip row missing: {vector}");
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 1440);
    }

    #[test]
    fn parabola_bends_composed_taps_and_mines_before_reverse_and_move_y() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|i| {
                TestSlot::new(if i < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for kind in [NoteType::Tap, NoteType::Mine] {
            let mut notes = [note(0), note(1)];
            for (index, note) in notes.iter_mut().enumerate() {
                note.note_type = kind;
                note.beat = 2.0 + index as f32;
                note.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(note.beat))
                        .expect("positive fixture beat");
            }
            for direction in [-1.0, 1.0] {
                for amount in [-2.5, 2.5] {
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.note_itg_rows = &[96, 144];
                    request.geometry.column_dirs.fill(direction);
                    request.visual.visual.parabola_x = amount;
                    request.visual.visual.parabola_z = -amount;
                    request.visual.visual.tiny = 1.0;
                    request.visual.visual.move_y_cols = [0.5; MAX_COLS];
                    request.visual.accel.wave = 0.5;
                    let prepared = prepare_notefield(&request).expect("prepared field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let mut arrows = [None; 2];
                    let mut receptors = [None; 2];
                    for draw in &draws {
                        let FlatDraw::Sprite(sprite) = draw else {
                            continue;
                        };
                        let SpriteSource::TextureHandle { key, .. } = &sprite.source else {
                            continue;
                        };
                        for col in 0..2 {
                            if key.as_ref() == ["note0", "note1"][col] {
                                arrows[col] = Some((sprite.center, sprite.world_z));
                            } else if key.as_ref() == ["target0", "target1"][col] {
                                receptors[col] = Some(sprite.center);
                                assert_eq!(sprite.world_z, 0.0);
                            }
                        }
                    }
                    for col in 0..2 {
                        let (arrow, z) = arrows[col].expect("visible arrow");
                        let receptor = receptors[col].expect("visible receptor");
                        let travel = (arrow[1] - receptor[1]) / direction;
                        let curve = amount * (travel / 64.0) * (travel / 64.0);
                        assert!((arrow[0] - receptor[0] - curve * 0.5).abs() < 0.0001);
                        assert!((z + curve).abs() < 0.0001);
                        assert!(curve.abs() > 0.5);
                    }
                }
            }
        }
    }

    #[test]
    fn twirl_rotates_composed_taps_and_mines_without_rotating_receptors() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|index| {
                TestSlot::new(if index < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for kind in [NoteType::Tap, NoteType::Mine] {
            let mut notes = [note(0), note(1)];
            for (index, note) in notes.iter_mut().enumerate() {
                note.note_type = kind;
                note.beat = 2.0 + index as f32;
                note.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(note.beat))
                        .expect("positive fixture beat");
            }
            let rows = [96, 144];
            for direction in [-1.0, 1.0] {
                for twirl in [-2.5, 2.5] {
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.geometry.column_dirs.fill(direction);
                    request.visual.visual.twirl = twirl;
                    request.visual.visual.move_y_cols = [0.5; MAX_COLS];
                    let prepared = prepare_notefield(&request).expect("prepared field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let mut checked = [false; 2];
                    for draw in &draws {
                        let FlatDraw::Sprite(sprite) = draw else {
                            continue;
                        };
                        let SpriteSource::TextureHandle { key, .. } = &sprite.source else {
                            continue;
                        };
                        if let Some(col) = ["note0", "note1"]
                            .iter()
                            .position(|name| *name == key.as_ref())
                        {
                            let y_offset =
                                (sprite.center[1] - prepared.field.column_receptor_ys[col] - 32.0)
                                    / prepared.field.column_dirs[col];
                            assert!((sprite.rot_y_deg - twirl * y_offset / 2.0).abs() < 0.0001);
                            assert!(sprite.rot_y_deg.abs() > 1.0);
                            checked[col] = true;
                        } else if key.starts_with("target") {
                            assert_eq!(sprite.rot_y_deg, 0.0);
                        }
                    }
                    assert_eq!(
                        checked, [true; 2],
                        "{kind:?}, direction {direction}, Twirl {twirl}"
                    );
                }
            }
        }
    }
    #[cfg(feature = "reference-tests")]
    #[test]
    fn mini_x_effects_reach_composed_notes_and_receptors() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|index| {
                TestSlot::new(if index < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/bounce-tornado-motion.json"
        ))
        .expect("compiled ArrowEffects control");
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for kind in [NoteType::Tap, NoteType::Mine] {
            let mut notes = [note(0), note(1)];
            for (index, note) in notes.iter_mut().enumerate() {
                note.note_type = kind;
                note.beat = 2.0 + index as f32;
                note.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(note.beat))
                        .expect("positive fixture beat");
            }
            let rows = [96, 144];
            for (direction, field_zoom, drunk) in [
                (-1.0, 1.0, 0.0),
                (1.0, 1.0, 0.0),
                (-1.0, 0.75, 1.5),
                (1.0, 0.75, 1.5),
                (-1.0, -0.5, -1.5),
                (1.0, -0.5, -1.5),
            ] {
                for vector in native["vectors"].as_array().expect("native vectors") {
                    let value = |name: &str| vector[name].as_f64().expect("native float") as f32;
                    if value("columns") != 2.0 || value("column") != 0.0 || value("travel") != 0.0 {
                        continue;
                    }
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.geometry.column_dirs.fill(direction);
                    request.geometry.field_zoom = field_zoom;
                    request.arrow_effect_time_s = 0.37;
                    request.visual.visual.bounce = value("bounce");
                    request.visual.visual.bounce_offset = value("bounce_offset");
                    request.visual.visual.bounce_period = value("bounce_period");
                    request.visual.visual.tornado = value("tornado");
                    request.visual.visual.tornado_offset = value("tornado_offset");
                    request.visual.visual.tornado_period = value("tornado_period");
                    request.visual.visual.drunk = drunk;
                    request.visual.visual.tiny = 1.0;
                    request.visual.visual.move_x_cols = [0.5; MAX_COLS];
                    request.visual.visual.move_y_cols = [0.5; MAX_COLS];
                    let prepared = prepare_notefield(&request).expect("prepared field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let vectors = native["vectors"].as_array().expect("native vectors");
                    let mut checked = [false; 4];
                    for draw in &draws {
                        let FlatDraw::Sprite(sprite) = draw else {
                            continue;
                        };
                        let SpriteSource::TextureHandle { key, .. } = &sprite.source else {
                            continue;
                        };
                        let Some(index) = ["note0", "note1", "target0", "target1"]
                            .iter()
                            .position(|name| *name == key.as_ref())
                        else {
                            continue;
                        };
                        let col = index % 2;
                        let travel = if index < 2 {
                            (col as f32 + 1.0) * 64.0
                        } else {
                            0.0
                        };
                        let sample = vectors
                            .iter()
                            .find(|sample| {
                                sample["case"] == vector["case"]
                                    && sample["columns"] == 2
                                    && sample["column"] == col
                                    && sample["travel"] == travel
                            })
                            .expect("independent note/receptor sample");
                        let native_x = sample["x"].as_f64().expect("native X") as f32;
                        // Native evaluates Drunk with pre-Mini travel, then
                        // scales the whole Tiny/MoveX result with NoteField.
                        let native_drunk = drunk
                            * ((0.37 + col as f32 * 0.2 + travel * 10.0 / 480.0).cos() * 32.0);
                        let expected_x = prepared.field.playfield_center_x
                            + ((native_x + native_drunk) * 0.5 + 32.0) * field_zoom;
                        assert!(
                            (sprite.center[0] - expected_x).abs() < 0.0001,
                            "{kind:?}, Mini={field_zoom}, direction={direction}, {sample}, actual={:?}",
                            sprite.center
                        );
                        let expected_y = prepared.field.column_receptor_ys[col]
                            + (32.0 + direction * travel) * field_zoom;
                        assert!(
                            (sprite.center[1] - expected_y).abs() < 0.00005,
                            "{kind:?}, Mini={field_zoom}, direction={direction}, index={index}",
                        );
                        checked[index] = true;
                    }
                    assert_eq!(checked, [true; 4], "notes and receptors must render");
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn confusion_x_and_roll_match_native() {
        use crate::{
            CapturedActorScratch, HoldMeshScratch, NotefieldCameraCache, NotefieldFieldFrameView,
            compose_notefield_field,
        };
        let mut ns = noteskin();
        ns.notes = (0..2 * deadsync_noteskin::NUM_QUANTIZATIONS)
            .map(|index| {
                TestSlot::new(if index < deadsync_noteskin::NUM_QUANTIZATIONS {
                    "note0"
                } else {
                    "note1"
                })
            })
            .collect();
        ns.mine_layers = vec![
            vec![TestSlot::new("note0")].into(),
            vec![TestSlot::new("note1")].into(),
        ];
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/confusion-x-rotation.json"
        )).expect("compiled ArrowEffects control");
        let timing = TimingData::default();
        let hides = SongLuaNoteHideWindows::default();
        let lanes = [
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(0).expect("index")],
            vec![deadsync_gameplay::ChartNoteIndex::try_from_usize(1).expect("index")],
        ];
        for kind in [NoteType::Tap, NoteType::Mine] {
            let mut notes = [note(0), note(1)];
            for (index, note) in notes.iter_mut().enumerate() {
                note.note_type = kind;
                note.beat = 2.0 + index as f32;
                note.row_index =
                    usize::try_from(deadsync_core::timing::beat_to_note_row(note.beat))
                        .expect("positive fixture beat");
            }
            let rows = [96, 144];
            for direction in [-1.0, 1.0] {
                for vector in native["vectors"].as_array().expect("native vectors") {
                    let value = |name: &str| vector[name].as_f64().expect("native float") as f32;
                    let roll = value("roll");
                    let receptor_x = value("receptor");
                    let mut request =
                        request(&ns, &timing, &notes, &hides, FieldPlacement::P1, 0, 1, 2, 2);
                    request.chart.lane_note_row_indices = &lanes;
                    request.chart.note_itg_rows = &rows;
                    request.geometry.column_dirs.fill(direction);
                    request.visual.visual.roll = roll;
                    request.visual.visual.confusion_x_offset = value("offset");
                    request.visual.accel.wave = 0.5;
                    request.visual.visual.move_y_cols = [0.5; MAX_COLS];
                    let prepared = prepare_notefield(&request).expect("prepared field");
                    let frame = NotefieldFieldFrameView {
                        feedback: spline_feedback(&[]),
                        completed_rows: Default::default(),
                    };
                    let mut draws = Vec::new();
                    compose_notefield_field(
                        &mut Vec::new(),
                        &mut draws,
                        &mut Vec::new(),
                        &mut ModelMeshCache::default(),
                        &mut HoldMeshScratch::default(),
                        &mut CapturedActorScratch::with_capacities(32, 0),
                        &mut NotefieldCameraCache::default(),
                        &request,
                        &prepared,
                        &frame,
                        &source,
                    );
                    let mut checked = [false; 2];
                    let mut receptors = 0;
                    for draw in &draws {
                        let FlatDraw::Sprite(sprite) = draw else {
                            continue;
                        };
                        let SpriteSource::TextureHandle { key, .. } = &sprite.source else {
                            continue;
                        };
                        if let Some(col) = ["note0", "note1"]
                            .iter()
                            .position(|name| *name == key.as_ref())
                        {
                            let y_offset =
                                (sprite.center[1] - prepared.field.column_receptor_ys[col] - 32.0)
                                    / prepared.field.column_dirs[col];
                            let expected = receptor_x
                                + (value("note") - receptor_x) * y_offset / value("travel");
                            assert!((sprite.rot_x_deg - expected).abs() < 0.0001,
                                "{kind:?}, native vector {vector}, actual {}", sprite.rot_x_deg);
                            let deadlib_present::actors::Actor::Sprite { rot_x_deg, .. } =
                                crate::actor_from_flat_draw(draw.clone())
                            else {
                                panic!("proxy capture must retain the sprite")
                            };
                            assert_eq!(rot_x_deg, sprite.rot_x_deg);
                            checked[col] = true;
                        } else if key.starts_with("target") {
                            assert!((sprite.rot_x_deg - receptor_x).abs() < 0.0001);
                            receptors += 1;
                        }
                    }
                    assert_eq!(receptors, 2, "both receptors must render");
                    assert_eq!(
                        checked, [true; 2],
                        "{kind:?}, direction {direction}, Roll {roll}"
                    );
                }
            }
        }
    }
}
