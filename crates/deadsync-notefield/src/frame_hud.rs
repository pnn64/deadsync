use crate::actor_builder::{
    CapturedActorScratch, CapturedActorSource, NotefieldHudParts, share_actor_range,
};
use crate::combo_feedback::{
    ComboFeedbackRequest, ComboMilestoneAssets, compose_combo_milestones, compose_combo_number,
};
use crate::compose::{NotefieldComposeRequest, PreparedNotefield};
use crate::error_bar::{
    ErrorBarComposeRequest, ErrorBarState, compose_error_bar, offset_indicator_active,
};
use crate::feedback::{
    JudgmentTiltParams, TapJudgmentRowsParams, judgment_actor_zoom, judgment_tilt_rotation_deg,
    tap_judgment_rows,
};
use crate::field_frame::actor_from_flat_draw;
use crate::hud::{
    CounterHudRequest, MiniIndicatorRequest, compose_counter_hud, compose_mini_indicator,
    zmod_hud_column_width,
};
use crate::judgment_feedback::{
    HoldIndicatorGeometry, IndicatorSprite, JudgmentFeedbackRequest, TapJudgmentFeedback,
    TapJudgmentSprite, compose_judgment_feedback,
};
use crate::mini_indicator::ZmodMeasureCounterText;
use deadlib_present::actors::{Actor, FlatDraw, InlineText, SharedActorFrameScratch, TextContent};
use deadsync_gameplay::{
    ActiveComboMilestone, ErrorBarText, ErrorBarTick, HeldMissRenderInfo, HoldJudgmentRenderInfo,
    JudgmentRenderInfo, OffsetIndicatorText,
};
use deadsync_rules::stream::StreamSegment;
use deadlib_math::{Mat4, Vec3};
use std::ops::Range;

/// The resolved native Judgment/Combo root and its outer wrapper states.
/// Coordinates are local to the Player, before its own transform is applied.
#[derive(Clone, Copy, Debug)]
pub struct HudActorTransform {
    pub matrix: Mat4,
    pub tint: [f32; 4],
}

/// Prepared combo values and renderer-neutral assets for one HUD frame.
pub struct ComboHudFrame<'a> {
    pub milestones: &'a [ActiveComboMilestone],
    pub milestone_assets: Option<&'a ComboMilestoneAssets>,
    pub combo: u32,
    pub miss_combo: u32,
    pub player_color: [f32; 4],
    pub combo_color: [f32; 4],
    pub font: Option<&'static str>,
    pub number_text_slot: u8,
    pub label_text_slot: u8,
    pub recent_tap_age: Option<f32>,
    pub transform: Option<HudActorTransform>,
}

/// Borrowed gameplay error-bar state plus prepared theme text adapters.
pub struct ErrorBarHudFrame<'a> {
    pub mono_ticks: &'a [Option<ErrorBarTick>],
    pub color_ticks: &'a [Option<ErrorBarTick>],
    pub average_ticks: &'a [Option<ErrorBarTick>],
    pub color_bar_started_at: Option<f32>,
    pub average_bar_started_at: Option<f32>,
    pub flash_early: &'a [Option<f32>],
    pub flash_late: &'a [Option<f32>],
    pub timing_windows_s: [f32; 5],
    pub offset_indicator: Option<OffsetIndicatorText>,
    pub long_average_tick: Option<ErrorBarTick>,
    pub long_average_active: bool,
    pub text: Option<ErrorBarText>,
    pub frame_text_slot: u8,
    pub offset_text: fn(f32) -> InlineText,
    pub text_label: fn(bool, bool) -> &'static str,
}

impl ErrorBarHudFrame<'_> {
    /// Whether the retained millisecond indicator is inside its actor lifetime.
    #[inline]
    #[must_use]
    pub fn offset_active(
        indicator: Option<OffsetIndicatorText>,
        elapsed_screen: f32,
        duration: f32,
    ) -> bool {
        indicator
            .is_some_and(|indicator| offset_indicator_active(indicator, elapsed_screen, duration))
    }
}

/// Prepared measure-counter inputs for one HUD frame.
#[derive(Clone, Copy)]
pub struct CounterHudFrame<'a> {
    pub segments: &'a [StreamSegment],
    pub broken_run_lookup: &'a crate::BrokenRunLookup,
    pub current_bpm: f32,
    pub font: &'static str,
    pub frame_text_slot: u8,
    pub counter_text: fn(ZmodMeasureCounterText) -> TextContent,
    pub timer_text: fn(i32, i32, bool) -> TextContent,
}

/// Fully resolved theme-selected mini-indicator content.
pub struct MiniHudFrame {
    pub text: TextContent,
    pub color: [f32; 4],
    pub failed: bool,
    pub font: &'static str,
}

/// A tap judgment paired with its renderer-neutral sheet description.
pub struct TapJudgmentHudFrame<'a> {
    pub render: &'a JudgmentRenderInfo,
    pub sprite: TapJudgmentSprite,
    pub animation: crate::TapJudgmentAnimation,
    pub transform: Option<HudActorTransform>,
}

impl TapJudgmentHudFrame<'_> {
    /// Whether a retained gameplay judgment can still produce a tap actor.
    #[inline]
    #[must_use]
    pub fn render_active(
        render: &JudgmentRenderInfo,
        elapsed_screen: f32,
        animation: crate::TapJudgmentAnimation,
    ) -> bool {
        crate::judgment_feedback::tap_judgment_active(render, elapsed_screen, animation)
    }
}

/// Prepared judgment snapshots and renderer-neutral assets for local lanes.
pub struct JudgmentHudFrame<'a> {
    pub tap: Option<TapJudgmentHudFrame<'a>>,
    pub held_misses: &'a [Option<HeldMissRenderInfo>],
    pub held_miss_sprite: Option<IndicatorSprite>,
    pub hold_judgments: &'a [Option<HoldJudgmentRenderInfo>],
    pub hold_sprite: Option<IndicatorSprite>,
    pub hold_style: Option<&'static deadsync_core::hud_style::HoldFeedbackStyle>,
}

/// Theme-prepared runtime snapshots for the canonical post-chrome HUD pass.
///
/// A concrete theme inserts any theme-owned gameplay chrome before passing this
/// view to [`compose_notefield_hud`]. Lane-indexed judgment slices are
/// local-lane ordered for the player span in `PreparedNotefield::frame_plan`.
pub struct NotefieldHudFrameView<'a> {
    pub combo: Option<ComboHudFrame<'a>>,
    pub error_bar: Option<ErrorBarHudFrame<'a>>,
    pub counter: Option<CounterHudFrame<'a>>,
    pub mini: Option<MiniHudFrame>,
    pub judgment: Option<JudgmentHudFrame<'a>>,
}

impl NotefieldHudFrameView<'_> {
    /// Whether combo preparation can produce actors for this frame.
    #[inline]
    #[must_use]
    pub const fn combo_active(hide_combo: bool, blind: bool, combo_visible: bool) -> bool {
        !hide_combo && !blind && combo_visible
    }

    /// Whether graphical or currently active numeric timing feedback can emit actors.
    #[inline]
    #[must_use]
    pub const fn error_active(blind: bool, error_bar: bool, offset_active: bool) -> bool {
        !blind && (error_bar || offset_active)
    }
}

/// Proxy captures produced while composing the canonical HUD sequence.
#[derive(Default)]
pub struct NotefieldHudComposeResult {
    pub parts: NotefieldHudParts,
    pub combo_actors: Option<CapturedActorSource>,
    pub combo_draw_range: Option<Range<usize>>,
    pub judgment_actors: Option<CapturedActorSource>,
    pub judgment_draw_range: Option<Range<usize>>,
}

/// Compose the complete canonical HUD sequence after concrete theme chrome.
///
/// Theme chrome, error bar, counter and mini indicator form the Underlay
/// prefix. Player combo follows; judgments form the final prefix-free tail.
/// The screen inserts the field between combo and judgments.
pub fn compose_notefield_hud<S>(
    actors: &mut Vec<Actor>,
    draws: &mut Vec<FlatDraw>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &NotefieldHudFrameView<'_>,
    capture_scratch: &mut CapturedActorScratch,
) -> NotefieldHudComposeResult {
    debug_assert!(
        !request.capture_requests.direct_judgment
            || (!request.capture_requests.judgment && !request.capture_requests.player),
        "direct Judgment capture requires a retained HUD draw range"
    );
    debug_assert!(
        !request.capture_requests.direct_combo
            || (!request.capture_requests.combo && !request.capture_requests.player),
        "direct Combo capture requires a retained HUD draw range"
    );
    // Release last frame's capture wrapper before refilling its transform
    // children; otherwise the retained outer capture keeps that scratch shared.
    if frame
        .combo
        .as_ref()
        .is_some_and(|combo| combo.transform.is_some())
    {
        capture_scratch.combo.clear();
    }
    if frame
        .judgment
        .as_ref()
        .and_then(|judgment| judgment.tap.as_ref())
        .is_some_and(|tap| tap.transform.is_some())
    {
        capture_scratch.judgment.clear();
    }
    if let Some(error_bar) = frame.error_bar.as_ref() {
        compose_error(draws, request, prepared, error_bar);
    }

    if let (Some(options), Some(counter)) = (request.options.measure_counter, frame.counter) {
        compose_counter_hud(
            actors,
            draws,
            CounterHudRequest {
                style: request.hud_style.counter_hud,
                segments: counter.segments,
                broken_run_lookup: counter.broken_run_lookup,
                current_beat: prepared.current_beat,
                current_display_beat: request.visual.current_display_beat,
                current_bpm: counter.current_bpm,
                music_rate: request.chart.music_rate,
                lookahead: options.lookahead,
                multiplier: options.multiplier,
                vertical: options.vertical,
                left: options.left,
                broken_run: options.broken_run,
                run_timer: options.run_timer,
                measure_counter_y: prepared.field.hud_layout.zmod_layout.measure_counter_y,
                subtractive_scoring_y: prepared.field.hud_layout.zmod_layout.subtractive_scoring_y,
                playfield_center_x: prepared.field.playfield_center_x,
                column_width: zmod_hud_column_width(prepared.frame_plan.num_cols),
                font: counter.font,
                frame_text_slot: counter.frame_text_slot,
                counter_text: counter.counter_text,
                timer_text: counter.timer_text,
            },
        );
    }

    if let Some(mini) = frame.mini.as_ref() {
        let layout = prepared.field.hud_layout.zmod_layout;
        compose_mini_indicator(
            actors,
            draws,
            MiniIndicatorRequest {
                style: request.hud_style.mini_indicator,
                text: mini.text.clone(),
                color: mini.color,
                failed: mini.failed,
                position: request.options.mini_indicator_position,
                counter_left: request.options.counter_left,
                playfield_center_x: prepared.field.playfield_center_x,
                column_width: zmod_hud_column_width(prepared.frame_plan.num_cols),
                layout_add_x: layout.subtractive_scoring_addx,
                y: layout.subtractive_scoring_y,
                zoom: request.options.mini_indicator_zoom,
                font: mini.font,
            },
        );
    }

    if request.capture_requests.player {
        actors.extend(draws.drain(..).map(actor_from_flat_draw));
    }
    let underlay_actors = actors.len();
    let underlay_draws = draws.len();

    let combo_capture_start = actors.len();
    let combo_draw_start = draws.len();
    if let Some(combo) = frame.combo.as_ref() {
        compose_combo(actors, draws, request, prepared, combo, combo_draw_start);
        if let Some(transform) = combo.transform {
            actors.extend(draws.drain(combo_draw_start..).map(actor_from_flat_draw));
            transform_hud_actors(
                actors,
                combo_capture_start,
                request,
                prepared,
                transform,
                &mut capture_scratch.combo_transform,
            );
        }
    }
    let combo_actors = request
        .capture_requests
        .combo
        .then(|| share_actor_range(actors, combo_capture_start, &mut capture_scratch.combo))
        .flatten();
    let combo_draw_range = request
        .capture_requests
        .direct_combo
        .then_some(combo_draw_start..draws.len())
        .filter(|range| !range.is_empty());

    let combo_actors_len = actors.len() - underlay_actors;
    let combo_draws_len = draws.len() - underlay_draws;

    let judgment_capture_start = actors.len();
    let judgment_draw_start = draws.len();
    let mut judgment_draw_range = None;
    if let Some(judgment) = frame.judgment.as_ref() {
        let tap_draws = compose_judgment(draws, request, prepared, judgment);
        // Only the tap Judgment belongs to that child and its wrapper chain.
        // Hold feedback remains part of the whole-Player draw.
        if let Some(transform) = judgment.tap.as_ref().and_then(|tap| tap.transform) {
            actors.extend(draws.drain(tap_draws).map(actor_from_flat_draw));
            transform_hud_actors(
                actors,
                judgment_capture_start,
                request,
                prepared,
                transform,
                &mut capture_scratch.judgment_transform,
            );
        } else if request.capture_requests.judgment {
            actors.extend(draws.drain(tap_draws).map(actor_from_flat_draw));
        } else if request.capture_requests.direct_judgment && !tap_draws.is_empty() {
            judgment_draw_range = Some(tap_draws);
        }
    }
    let judgment_actors = request
        .capture_requests
        .judgment
        .then(|| {
            share_actor_range(
                actors,
                judgment_capture_start,
                &mut capture_scratch.judgment,
            )
        })
        .flatten();
    if request.capture_requests.player {
        actors.extend(draws.drain(judgment_draw_start..).map(actor_from_flat_draw));
    }

    NotefieldHudComposeResult {
        parts: NotefieldHudParts {
            underlay_actors,
            underlay_draws,
            combo_actors: combo_actors_len,
            combo_draws: combo_draws_len,
        },
        combo_actors,
        combo_draw_range,
        judgment_actors,
        judgment_draw_range,
    }
}

fn transform_hud_actors<S>(
    actors: &mut Vec<Actor>,
    start: usize,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    transform: HudActorTransform,
    scratch: &mut SharedActorFrameScratch,
) {
    let Some(children) = scratch.capture_range(actors, start) else {
        return;
    };
    let geometry = request.geometry;
    let origin = Vec3::new(
        prepared.field.playfield_center_x,
        geometry.screen_center_y,
        0.0,
    );
    let matrix =
        Mat4::from_translation(origin) * transform.matrix * Mat4::from_translation(-origin);
    actors.push(Actor::SharedTransform {
        transform: crate::song_lua_screen_matrix_to_world(
            matrix,
            geometry.screen_width,
            geometry.screen_height,
        ),
        source_view_proj: deadlib_math::Mat4::orthographic_rh_gl(
            -0.5 * geometry.screen_width,
            0.5 * geometry.screen_width,
            -0.5 * geometry.screen_height,
            0.5 * geometry.screen_height,
            -1.0,
            1.0,
        ),
        children,
        isolate_order: false,
        z: 0,
        tint: transform.tint,
        blend: None,
    });
}

fn compose_combo<S>(
    actors: &mut Vec<Actor>,
    draws: &mut Vec<FlatDraw>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &ComboHudFrame<'_>,
    draw_start: usize,
) {
    let show = NotefieldHudFrameView::combo_active(
        request.view.hide_combo,
        prepared.blind_active,
        request.options.combo_visible,
    );
    let milestone_assets =
        (show && !request.options.hide_combo_explosions && !frame.milestones.is_empty())
            .then_some(frame.milestone_assets)
            .flatten();
    let player_color = if milestone_assets.is_some() {
        frame.player_color
    } else {
        [1.0; 4]
    };
    let combo_color = if show
        && frame.miss_combo < request.hud_style.combo_feedback.threshold
        && frame.combo >= request.hud_style.combo_feedback.threshold
    {
        frame.combo_color
    } else {
        [1.0; 4]
    };
    let field = prepared.field;
    let native = frame.transform.is_some();
    let field_feedback = request.hud_style.field_feedback;
    let reverse = usize::from(field.hud_reverse);
    let feedback = ComboFeedbackRequest {
        style: request.hud_style.combo_feedback,
        field_feedback,
        show,
        milestone_assets,
        milestones: frame.milestones,
        combo: frame.combo,
        miss_combo: frame.miss_combo,
        number_xy: if native {
            [
                field.playfield_center_x + request.options.combo_offset[0],
                request.geometry.screen_center_y + request.options.combo_offset[1],
            ]
        } else if let Some(style) = field_feedback {
            [
                field.combo_x,
                request.geometry.screen_center_y
                    + field.notefield_offset_y
                    + style.combo_y[reverse]
                    + field.centered_percent.clamp(0.0, 1.0) * style.combo_centered_add[reverse]
                    + request.options.combo_offset[1],
            ]
        } else {
            [field.combo_x, field.hud_layout.zmod_layout.combo_y]
        },
        milestone_xy: [
            field.playfield_center_x,
            if native {
                request.geometry.screen_center_y
            } else {
                field.hud_layout.zmod_layout.combo_y
            },
        ],
        mini: if native { 0.0 } else { prepared.mini },
        player_color,
        combo_color,
        font: frame.font,
        number_text_slot: frame.number_text_slot,
        label_text_slot: frame.label_text_slot,
        recent_tap_age: frame.recent_tap_age,
    };
    compose_combo_milestones(draws, &feedback);
    compose_combo_number(draws, &feedback);
    if request.capture_requests.combo || request.capture_requests.player {
        actors.extend(draws.drain(draw_start..).map(actor_from_flat_draw));
    }
}

fn compose_error<S>(
    draws: &mut Vec<FlatDraw>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &ErrorBarHudFrame<'_>,
) {
    let field = prepared.field;
    let layout = field.hud_layout;
    let num_cols = prepared
        .frame_plan
        .num_cols
        .min(field.column_receptor_ys.len());
    let average_y = if num_cols == 0 {
        0.0
    } else {
        field.column_receptor_ys[..num_cols].iter().sum::<f32>() / num_cols as f32
    };
    let show = request.options.error_bar;
    compose_error_bar(
        draws,
        ErrorBarComposeRequest {
            style: &request.hud_style.error_bar,
            modes: request.options.error_bar_modes,
            state: ErrorBarState {
                mono_ticks: frame.mono_ticks,
                color_ticks: frame.color_ticks,
                average_ticks: frame.average_ticks,
                color_bar_started_at: frame.color_bar_started_at,
                average_bar_started_at: frame.average_bar_started_at,
                flash_early: frame.flash_early,
                flash_late: frame.flash_late,
            },
            visible: !prepared.blind_active && show,
            elapsed_s: request.visual.elapsed_screen_s,
            position: [field.error_bar_x, layout.error_bar_y],
            average_y,
            max_height: layout.error_bar_max_h,
            mini: prepared.mini,
            timing_windows_s: frame.timing_windows_s,
            blue_fantastic_window_s: Some(request.options.blue_fantastic_window_s),
            max_window_ix: request.options.error_bar_max_window_ix,
            show_fa_plus: request.options.show_fa_plus_window,
            judgment_back: request.options.judgment_back,
            monochrome_background: request.options.monochrome_background,
            multi_tick: request.options.error_bar_multi_tick,
            short_average: request.options.short_average_error_bar,
            center_tick: request.options.center_tick,
            has_error_bar: show,
            offset_indicator: frame.offset_indicator,
            offset_indicator_visible: !prepared.blind_active && request.options.error_ms_display,
            offset_indicator_position: [
                field.playfield_center_x,
                request.geometry.screen_center_y + field.notefield_offset_y,
            ],
            offset_text: frame.offset_text,
            long_average_tick: frame.long_average_tick,
            long_average_visible: !prepared.blind_active
                && show
                && request.options.long_error_bar_enabled
                && frame.long_average_active,
            long_average_intensity: request.options.long_error_bar_intensity,
            text: frame.text,
            frame_text_slot: frame.frame_text_slot,
            text_visible: !prepared.blind_active
                && show
                && request.options.error_bar_text,
            text_label: frame.text_label,
            text_centered: request.options.text_error_bar_centered,
        },
    );
}

fn compose_judgment<S>(
    draws: &mut Vec<FlatDraw>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &JudgmentHudFrame<'_>,
) -> Range<usize> {
    let options = request.options;
    let (tap, tap_sprite) = if prepared.blind_active {
        (None, None)
    } else if let Some(frame) = frame.tap.as_ref() {
        let judgment = &frame.render.judgment;
        let (frame_row, overlay_row) = tap_judgment_rows(TapJudgmentRowsParams {
            grade: judgment.grade,
            window: judgment.window,
            time_error_ms: judgment.time_error_ms,
            frame_rows: frame.sprite.frame_rows,
            show_fa_plus_window: options.show_fa_plus_window,
            fa_plus_10ms_blue_window: options.fa_plus_10ms_blue_window,
            split_15_10ms: options.split_15_10ms,
            custom_fantastic_window: options.custom_fantastic_window,
        });
        let rotation_deg = judgment_tilt_rotation_deg(JudgmentTiltParams {
            enabled: options.judgment_tilt_enabled,
            grade: judgment.grade,
            time_error_ms: judgment.time_error_ms,
            min_threshold_ms: options.judgment_tilt_min_ms,
            max_threshold_ms: options.judgment_tilt_max_ms,
            multiplier: options.judgment_tilt_multiplier,
        });
        (
            Some(TapJudgmentFeedback {
                render: frame.render,
                frame_row,
                overlay_row,
                rotation_deg,
            }),
            Some(&frame.sprite),
        )
    } else {
        (None, None)
    };
    let field = prepared.field;
    let native = frame
        .tap
        .as_ref()
        .is_some_and(|tap| tap.transform.is_some());
    let noteskin_column_xs = prepared
        .notes
        .as_ref()
        .map(|notes| notes.base.column_xs.as_slice());
    compose_judgment_feedback(
        draws,
        JudgmentFeedbackRequest {
            style: request.hud_style.judgment_feedback,
            judgment_animation: frame
                .tap
                .as_ref()
                .map_or(options.judgment_animation, |tap| tap.animation),
            blind: prepared.blind_active,
            elapsed_screen: request.visual.elapsed_screen_s,
            tap,
            tap_sprite,
            tap_xy: if native {
                [
                    field.playfield_center_x + options.judgment_offset[0],
                    request.geometry.screen_center_y + options.judgment_offset[1],
                ]
            } else if let Some(style) = request.hud_style.field_feedback {
                let reverse = usize::from(field.hud_reverse);
                [
                    field.judgment_x,
                    request.geometry.screen_center_y
                        + field.notefield_offset_y
                        + style.judgment_y[reverse]
                        + field.centered_percent.clamp(0.0, 1.0)
                            * style.judgment_centered_add[reverse]
                        + options.judgment_offset[1],
                ]
            } else {
                [field.judgment_x, field.hud_layout.judgment_y]
            },
            judgment_back: options.judgment_back,
            judgment_zoom: judgment_actor_zoom(
                prepared.mini,
                options.judgment_back,
                request.visual.perspective.tilt,
                request.visual.perspective.skew,
            ),
            tap_zoom: native.then_some(1.0),
            held_misses: frame.held_misses,
            held_miss_sprite: frame.held_miss_sprite.as_ref(),
            hold_judgments: frame.hold_judgments,
            hold_sprite: frame.hold_sprite.as_ref(),
            hold_style: frame.hold_style,
            current_beat: prepared.current_beat,
            arrow_effect_time: prepared.arrow_effect_time_s,
            mini: prepared.mini,
            visual: &request.visual.visual,
            noteskin_column_xs,
            prepared_geometry: prepared.notes.as_ref().map(|notes| {
                let columns = notes.columns();
                HoldIndicatorGeometry {
                    col_offsets: &columns.unzoomed_col_offsets[..prepared.frame_plan.num_cols],
                    invert: &columns.invert_distances[..prepared.frame_plan.num_cols],
                    tornado: &columns.tornado_bounds[..prepared.frame_plan.num_cols],
                    beat_factor: notes.beat_factor,
                    field_zoom: prepared.field_zoom,
                }
            }),
            num_cols: prepared.frame_plan.num_cols,
            spacing_multiplier: request.visual.spacing_multiplier,
            field_zoom: prepared.field_zoom,
            playfield_center_x: field.playfield_center_x,
            screen_center_y: request.geometry.screen_center_y,
            screen_height: request.geometry.screen_height,
            field_center_y: field.notefield_offset_y,
            column_reverse_percent: &field.column_reverse_percent[..prepared.frame_plan.num_cols],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_hud_gate_requires_every_visibility_input() {
        let cases = [
            ((false, false, true), true),
            ((true, false, true), false),
            ((false, true, true), false),
            ((false, false, false), false),
        ];
        for ((hide_combo, blind, combo_visible), expected) in cases {
            assert_eq!(
                NotefieldHudFrameView::combo_active(hide_combo, blind, combo_visible),
                expected
            );
        }
    }

    #[test]
    fn error_hud_gate_accepts_either_renderable_output() {
        let cases = [
            ((false, false, false), false),
            ((false, true, false), true),
            ((false, false, true), true),
            ((true, true, true), false),
        ];
        for ((blind, error_bar, error_ms), expected) in cases {
            assert_eq!(
                NotefieldHudFrameView::error_active(blind, error_bar, error_ms),
                expected
            );
        }
    }

    #[test]
    fn offset_indicator_gate_matches_half_open_actor_lifetime() {
        let indicator = Some(OffsetIndicatorText {
            started_at: 1.0,
            offset_ms: 12.0,
            window: deadsync_rules::judgment::TimingWindow::W2,
        });
        assert!(!ErrorBarHudFrame::offset_active(indicator, 0.99, 0.5));
        assert!(ErrorBarHudFrame::offset_active(indicator, 1.0, 0.5));
        assert!(ErrorBarHudFrame::offset_active(indicator, 1.499, 0.5));
        assert!(!ErrorBarHudFrame::offset_active(indicator, 1.5, 0.5));
        assert!(!ErrorBarHudFrame::offset_active(None, 1.0, 0.5));
    }
}
