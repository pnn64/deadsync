use crate::draw_list::push_draw;
use crate::{
    NoteXParams, TornadoBounds, beat_factor, compute_active_note_geometry, fill_lane_col_offsets,
    held_miss_zoom, hold_indicator_column_x, player_metric_y,
};
use deadlib_math::Fma;
use deadlib_present::actors::{FlatDraw, FlatSprite, SpriteSource};
use deadlib_render_core::BlendMode;
use deadsync_core::hud_style::{HoldFeedbackStyle, JudgmentFeedbackStyle, TapFeedbackTween};
use deadsync_core::input::MAX_COLS;
use deadsync_gameplay::{
    HELD_MISS_TOTAL_DURATION, HOLD_JUDGMENT_TOTAL_DURATION, HeldMissRenderInfo,
    HoldJudgmentRenderInfo, JudgmentRenderInfo, VisualEffects,
};
use deadsync_rules::note::HoldResult;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TapJudgmentAnimation {
    #[default]
    Default,
    Still,
    Itg,
    Tween(&'static TapFeedbackTween),
}

impl TapJudgmentAnimation {
    const fn duration(self) -> f32 {
        match self {
            Self::Default | Self::Still => 0.9,
            Self::Itg => 1.0,
            Self::Tween(tween) => tween.end_s,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TapJudgmentSprite {
    pub source: SpriteSource,
    pub frame_size: [f32; 2],
    pub frame_cols: usize,
    pub frame_rows: usize,
}

#[derive(Clone, Debug)]
pub struct IndicatorSprite {
    pub source: SpriteSource,
    pub frame_size: [f32; 2],
    pub frame_cols: usize,
    pub frame_rows: usize,
    pub scale: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct TapJudgmentFeedback<'a> {
    pub render: &'a JudgmentRenderInfo,
    pub frame_row: usize,
    pub overlay_row: Option<usize>,
    pub rotation_deg: f32,
}

/// Pre-Mini geometry borrowed from note preparation for the active lane span.
pub(crate) struct HoldIndicatorGeometry<'a> {
    pub col_offsets: &'a [f32],
    pub invert: &'a [f32],
    pub tornado: &'a [TornadoBounds],
    pub beat_factor: f32,
    pub field_zoom: f32,
}

pub(crate) struct JudgmentFeedbackRequest<'a> {
    pub style: JudgmentFeedbackStyle,
    pub blind: bool,
    pub elapsed_screen: f32,
    pub tap: Option<TapJudgmentFeedback<'a>>,
    pub tap_sprite: Option<&'a TapJudgmentSprite>,
    pub tap_xy: [f32; 2],
    pub judgment_back: bool,
    pub judgment_zoom: f32,
    pub tap_zoom: Option<f32>,
    pub judgment_animation: TapJudgmentAnimation,
    pub held_misses: &'a [Option<HeldMissRenderInfo>],
    pub held_miss_sprite: Option<&'a IndicatorSprite>,
    pub hold_judgments: &'a [Option<HoldJudgmentRenderInfo>],
    pub hold_sprite: Option<&'a IndicatorSprite>,
    pub hold_style: Option<&'static HoldFeedbackStyle>,
    pub current_beat: f32,
    pub arrow_effect_time: f32,
    pub mini: f32,
    pub visual: &'a VisualEffects,
    pub noteskin_column_xs: Option<&'a [i32]>,
    pub prepared_geometry: Option<HoldIndicatorGeometry<'a>>,
    pub num_cols: usize,
    pub spacing_multiplier: f32,
    pub field_zoom: f32,
    pub playfield_center_x: f32,
    pub screen_center_y: f32,
    pub screen_height: f32,
    pub field_center_y: f32,
    pub column_reverse_percent: &'a [f32],
}

/// Compose tap judgments, held-miss indicators, and hold-result indicators
/// from renderer-neutral sprite sources and gameplay snapshots.
pub(crate) fn compose_judgment_feedback(
    draws: &mut Vec<FlatDraw>,
    request: JudgmentFeedbackRequest<'_>,
) -> std::ops::Range<usize> {
    let start = draws.len();
    if request.blind {
        return start..start;
    }
    append_tap_judgment(draws, &request);
    let end = draws.len();
    append_hold_indicators(draws, &request);
    start..end
}

fn append_tap_judgment(draws: &mut Vec<FlatDraw>, request: &JudgmentFeedbackRequest<'_>) {
    let (Some(feedback), Some(sprite)) = (request.tap, request.tap_sprite) else {
        return;
    };
    let elapsed = (request.elapsed_screen - feedback.render.started_at_screen_s).max(0.0);
    let Some(scale) = tap_judgment_scale(
        elapsed,
        request.tap_zoom.unwrap_or(request.judgment_zoom),
        request.judgment_animation,
    ) else {
        return;
    };
    let columns = sprite.frame_cols.max(1);
    let col = usize::from(columns > 1 && feedback.render.judgment.time_error_ms >= 0.0);
    let frame_index = (feedback.frame_row * columns + col) as u32;
    let z = if request.judgment_back {
        request.style.tap_back_z
    } else {
        request.style.tap_front_z
    };
    append_tap_sprite(
        draws,
        sprite,
        request.tap_xy,
        z,
        feedback.rotation_deg,
        frame_index,
        scale,
        1.0,
    );
    if let Some(overlay_row) = feedback.overlay_row {
        append_tap_sprite(
            draws,
            sprite,
            request.tap_xy,
            z,
            feedback.rotation_deg,
            (overlay_row * columns + col) as u32,
            scale,
            request.style.split_overlay_alpha,
        );
    }
}

/// Whether the most recent tap judgment is still inside its actor lifetime.
#[inline]
pub(crate) fn tap_judgment_active(
    render: &JudgmentRenderInfo,
    elapsed_screen: f32,
    animation: TapJudgmentAnimation,
) -> bool {
    (elapsed_screen - render.started_at_screen_s).max(0.0) < animation.duration()
}

fn tap_judgment_scale(
    elapsed: f32,
    zoom_mod: f32,
    animation: TapJudgmentAnimation,
) -> Option<[f32; 2]> {
    if elapsed >= animation.duration() {
        return None;
    }
    let (start_scale, resting_scale, settle_duration, shrink_start, shrink_duration) =
        match animation {
            TapJudgmentAnimation::Default => ([0.8_f32; 2], 0.75, 0.1, 0.7, 0.2),
            TapJudgmentAnimation::Still => return Some([0.75 * zoom_mod; 2]),
            TapJudgmentAnimation::Itg => ([1.0; 2], 0.75, 0.2, 0.8, 0.2),
            TapJudgmentAnimation::Tween(tween) => (
                tween.initial_scale,
                1.0,
                tween.settle_s,
                tween.shrink_start_s,
                tween.end_s - tween.shrink_start_s,
            ),
        };
    let scale = if elapsed < settle_duration {
        let t = elapsed / settle_duration;
        let ease = (1.0 - t).fma(-(1.0 - t), 1.0);
        start_scale.map(|start| (resting_scale - start).fma(ease, start))
    } else if elapsed < shrink_start {
        [resting_scale; 2]
    } else {
        let t = (elapsed - shrink_start) / shrink_duration;
        [resting_scale * t.fma(-t, 1.0); 2]
    };
    Some(scale.map(|axis| axis * zoom_mod))
}

#[allow(clippy::too_many_arguments)]
fn append_tap_sprite(
    draws: &mut Vec<FlatDraw>,
    sprite: &TapJudgmentSprite,
    xy: [f32; 2],
    z: i16,
    rotation_deg: f32,
    frame_index: u32,
    scale: [f32; 2],
    alpha: f32,
) {
    append_sprite(
        draws,
        sprite.source.clone(),
        xy,
        [
            sprite.frame_size[0] * scale[0],
            sprite.frame_size[1] * scale[1],
        ],
        z,
        rotation_deg,
        frame_uv(frame_index, sprite.frame_cols, sprite.frame_rows),
        [1.0, 1.0, 1.0, alpha],
    );
}

fn append_hold_indicators(draws: &mut Vec<FlatDraw>, request: &JudgmentFeedbackRequest<'_>) {
    if request.held_miss_sprite.is_none() && request.hold_sprite.is_none() {
        return;
    }
    let num_cols = request
        .num_cols
        .min(MAX_COLS)
        .min(request.column_reverse_percent.len());
    if (request.held_miss_sprite.is_none()
        || !request.held_misses.iter().take(num_cols).any(Option::is_some))
        && (request.hold_sprite.is_none()
            || !request.hold_judgments.iter().take(num_cols).any(Option::is_some))
    {
        return;
    }
    let mut fallback_offsets;
    let mut fallback_invert;
    let mut fallback_tornado;
    let (col_offsets, invert, tornado, beat_push, field_zoom) =
        if let Some(geometry) = request.prepared_geometry.as_ref() {
            (
                geometry.col_offsets,
                geometry.invert,
                geometry.tornado,
                geometry.beat_factor,
                geometry.field_zoom,
            )
        } else {
            fallback_offsets = [0.0; MAX_COLS];
            fallback_invert = [0.0; MAX_COLS];
            fallback_tornado = [TornadoBounds::default(); MAX_COLS];
            fill_lane_col_offsets(
                &mut fallback_offsets,
                request.noteskin_column_xs,
                num_cols,
                request.spacing_multiplier,
                1.0,
            );
            compute_active_note_geometry(
                request.visual,
                &fallback_offsets[..num_cols],
                &mut fallback_invert[..num_cols],
                &mut fallback_tornado[..num_cols],
            );
            // Flip mirrors against the last active lane, not the backing buffer's end.
            (
                &fallback_offsets[..num_cols],
                &fallback_invert[..num_cols],
                &fallback_tornado[..num_cols],
                beat_factor(
                    request.current_beat,
                    request.visual.beat_offset,
                    request.visual.beat_mult,
                ),
                request.field_zoom,
            )
        };

    if let Some(sprite) = request.held_miss_sprite {
        for (i, feedback) in request.held_misses.iter().take(num_cols).enumerate() {
            let Some(feedback) = feedback else { continue };
            let elapsed = (request.elapsed_screen - feedback.started_at_screen_s).max(0.0);
            if elapsed >= HELD_MISS_TOTAL_DURATION {
                continue;
            }
            let (zoom_x, zoom_y) = held_miss_zoom(elapsed, request.mini);
            let zoom = [zoom_x, zoom_y];
            if zoom[0] <= f32::EPSILON || zoom[1] <= f32::EPSILON {
                continue;
            }
            let xy = [
                indicator_x(request, i, beat_push, col_offsets, invert, tornado, field_zoom),
                player_metric_y(
                    request.screen_center_y,
                    request.field_center_y,
                    request.column_reverse_percent[i],
                    request.style.held_miss_normal_y,
                    request.style.held_miss_reverse_y,
                ),
            ];
            append_indicator_sprite(draws, sprite, xy, request.style.held_miss_z, 0, zoom, 0.0);
        }
    }

    if let Some(sprite) = request.hold_sprite {
        let (initial_zoom, final_zoom, release_rotation, show_missed_head) = request.hold_style.map_or(
            (
                request.style.hold_initial_zoom,
                request.style.hold_final_zoom,
                0.0,
                true,
            ),
            |style| {
                (style.initial_zoom, style.final_zoom, style.release_rotation_deg, style.show_missed_head)
            },
        );
        for (i, feedback) in request.hold_judgments.iter().take(num_cols).enumerate() {
            let Some(feedback) = feedback else { continue };
            let elapsed = (request.elapsed_screen - feedback.started_at_screen_s).max(0.0);
            if elapsed >= HOLD_JUDGMENT_TOTAL_DURATION
                || (feedback.result == HoldResult::Missed && !show_missed_head)
            {
                continue;
            }
            let progress = (elapsed / 0.3).clamp(0.0, 1.0);
            let zoom = (initial_zoom + progress * (final_zoom - initial_zoom))
                * request.judgment_zoom;
            let frame_index = u32::from(feedback.result != HoldResult::Held);
            let rotation = if release_rotation != 0.0 && feedback.result == HoldResult::LetGo {
                if feedback.alternate {
                    release_rotation
                } else {
                    -release_rotation
                }
            } else {
                0.0
            };
            let xy = [
                indicator_x(request, i, beat_push, col_offsets, invert, tornado, field_zoom),
                player_metric_y(
                    request.screen_center_y,
                    request.field_center_y,
                    request.column_reverse_percent[i],
                    request.style.hold_normal_y,
                    request.style.hold_reverse_y,
                ),
            ];
            append_indicator_sprite(
                draws,
                sprite,
                xy,
                request.style.hold_z,
                frame_index,
                [zoom, zoom],
                rotation,
            );
        }
    }
}

fn indicator_x(
    request: &JudgmentFeedbackRequest<'_>,
    local_col: usize,
    beat_push: f32,
    col_offsets: &[f32],
    invert: &[f32],
    tornado: &[TornadoBounds],
    field_zoom: f32,
) -> f32 {
    // Player::Update applies Mini after GetXPos, independently of HUD zoom.
    let offset = hold_indicator_column_x(
        0.0,
        local_col,
        beat_push,
        request.arrow_effect_time,
        col_offsets,
        invert,
        tornado,
        &request.visual.move_x_cols,
        &NoteXParams {
            screen_height: request.screen_height,
            tornado: request.visual.tornado,
            tornado_period: request.visual.tornado_period,
            tornado_offset: request.visual.tornado_offset,
            bounce: request.visual.bounce,
            bounce_period: request.visual.bounce_period,
            bounce_offset: request.visual.bounce_offset,
            drunk: request.visual.drunk,
            drunk_offset: request.visual.drunk_offset,
            drunk_speed: request.visual.drunk_speed,
            drunk_period: request.visual.drunk_period,
            cosecant: request.visual.cosecant,
            bumpy_x: request.visual.bumpy_x,
            bumpy_x_offset: request.visual.bumpy_x_offset,
            bumpy_x_period: request.visual.bumpy_x_period,
            tan_bumpy_x: request.visual.tan_bumpy_x,
            tan_bumpy_x_offset: request.visual.tan_bumpy_x_offset,
            tan_bumpy_x_period: request.visual.tan_bumpy_x_period,
            tan_drunk: request.visual.tan_drunk,
            tan_drunk_offset: request.visual.tan_drunk_offset,
            tan_drunk_speed: request.visual.tan_drunk_speed,
            tan_drunk_period: request.visual.tan_drunk_period,
            flip: request.visual.flip,
            invert: request.visual.invert,
            beat: request.visual.beat,
            beat_period: request.visual.beat_period,
            parabola_x: request.visual.parabola_x,
            square: request.visual.square,
            digital: request.visual.digital,
            zigzag: request.visual.zigzag,
            zigzag_offset: request.visual.zigzag_offset,
            zigzag_period: request.visual.zigzag_period,
            square_offset: request.visual.square_offset,
            digital_offset: request.visual.digital_offset,
            digital_steps: request.visual.digital_steps,
            square_period: request.visual.square_period,
            digital_period: request.visual.digital_period,
            ..NoteXParams::default()
        },
        request.visual.tiny,
    );
    request.playfield_center_x + offset * field_zoom
}

fn append_indicator_sprite(
    draws: &mut Vec<FlatDraw>,
    sprite: &IndicatorSprite,
    xy: [f32; 2],
    z: i16,
    frame_index: u32,
    zoom: [f32; 2],
    rotation: f32,
) {
    append_sprite(
        draws,
        sprite.source.clone(),
        xy,
        [
            sprite.frame_size[0] * zoom[0] * sprite.scale,
            sprite.frame_size[1] * zoom[1] * sprite.scale,
        ],
        z,
        rotation,
        frame_uv(frame_index, sprite.frame_cols, sprite.frame_rows),
        [1.0; 4],
    );
}

fn append_sprite(
    draws: &mut Vec<FlatDraw>,
    source: SpriteSource,
    center: [f32; 2],
    size: [f32; 2],
    z: i16,
    rot_z_deg: f32,
    uv_rect: [f32; 4],
    tint: [f32; 4],
) {
    push_draw(draws, || {
        FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: Default::default(),
            center,
            world_z: 0.0,
            size,
            source,
            tint,
            glow: [1.0, 1.0, 1.0, 0.0],
            uv_rect,
            flip_x: false,
            flip_y: false,
            fade: [0.0; 4],
            blend: BlendMode::Alpha,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg,
            z,
        })
    });
}

#[inline(always)]
fn frame_uv(frame_index: u32, frame_cols: usize, frame_rows: usize) -> [f32; 4] {
    let cols = frame_cols.max(1) as u32;
    let rows = frame_rows.max(1) as u32;
    if cols <= 2 && cols != 0 {
        let (col, row, cell_width) = if cols == 1 {
            (0, frame_index, 1.0)
        } else {
            (frame_index & 1, frame_index >> 1, 0.5)
        };
        let row = row.min(rows - 1);
        let height = 1.0 / rows as f32;
        let left = col as f32 * cell_width;
        let top = row as f32 * height;
        return [left, top, left + cell_width, top + height];
    }
    let col = frame_index % cols;
    let row = (frame_index / cols).min(rows - 1);
    let cell = [1.0 / cols as f32, 1.0 / rows as f32];
    let left = col as f32 * cell[0];
    let top = row as f32 * cell[1];
    [left, top, left + cell[0], top + cell[1]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_present::actors::SpriteSource;
    use deadsync_rules::judgment::{JudgeGrade, Judgment, TimingWindow};
    use std::sync::Arc;

    fn style() -> JudgmentFeedbackStyle {
        JudgmentFeedbackStyle {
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
        }
    }

    fn judgment_info(started_at_screen_s: f32) -> JudgmentRenderInfo {
        JudgmentRenderInfo {
            judgment: Judgment {
                time_error_ms: -12.0,
                time_error_music_ns: -12_000_000,
                grade: JudgeGrade::Great,
                window: Some(TimingWindow::W3),
                miss_because_held: false,
            },
            started_at_screen_s,
        }
    }

    fn source(name: &str) -> SpriteSource {
        SpriteSource::Texture(Arc::from(name))
    }

    fn assert_sprite(
        draw: &FlatDraw,
        key: &str,
        center: [f32; 2],
        size: [f32; 2],
        tint: [f32; 4],
        uv_rect: [f32; 4],
        rot_z_deg: f32,
        z: i16,
    ) {
        match draw {
            FlatDraw::Sprite(sprite) => {
                assert_eq!(sprite.center, center);
                assert_eq!(sprite.world_z, 0.0);
                for (actual, expected) in sprite.size.into_iter().zip(size) {
                    assert!(
                        (actual - expected).abs() <= 1e-5,
                        "expected size component {expected}, got {actual}"
                    );
                }
                assert_eq!(sprite.source.texture_key(), Some(key));
                assert_eq!(sprite.tint, tint);
                assert_eq!(sprite.glow, [1.0, 1.0, 1.0, 0.0]);
                for (actual, expected) in sprite.uv_rect.into_iter().zip(uv_rect) {
                    assert!((actual - expected).abs() <= 1e-6);
                }
                assert!(!sprite.flip_x);
                assert!(!sprite.flip_y);
                assert_eq!(sprite.fade, [0.0; 4]);
                assert_eq!(sprite.blend, BlendMode::Alpha);
                assert_eq!(sprite.rot_y_deg, 0.0);
                assert_eq!(sprite.rot_z_deg, rot_z_deg);
                assert_eq!(sprite.z, z);
            }
            other => panic!("expected direct judgment sprite, got {other:?}"),
        }
    }

    static DEFAULT_VISUAL: std::sync::LazyLock<VisualEffects> =
        std::sync::LazyLock::new(VisualEffects::default);

    fn empty_request<'a>(
        held_misses: &'a [Option<HeldMissRenderInfo>],
        hold_judgments: &'a [Option<HoldJudgmentRenderInfo>],
    ) -> JudgmentFeedbackRequest<'a> {
        JudgmentFeedbackRequest {
            style: style(),
            blind: false,
            elapsed_screen: 2.2,
            tap: None,
            tap_sprite: None,
            tap_xy: [320.0, 150.0],
            judgment_back: false,
            judgment_zoom: 1.0,
            tap_zoom: None,
            judgment_animation: TapJudgmentAnimation::Default,
            held_misses,
            held_miss_sprite: None,
            hold_judgments,
            hold_sprite: None,
            hold_style: None,
            current_beat: 4.0,
            arrow_effect_time: 10.0,
            mini: 0.0,
            visual: &DEFAULT_VISUAL,
            noteskin_column_xs: Some(&[-96, -32, 32, 96]),
            prepared_geometry: None,
            num_cols: 4,
            spacing_multiplier: 1.0,
            field_zoom: 1.0,
            playfield_center_x: 320.0,
            screen_center_y: 240.0,
            screen_height: 480.0,
            field_center_y: 5.0,
            column_reverse_percent: &[0.0, 1.0, 0.0, 1.0],
        }
    }

    #[test]
    fn themed_hold_style_uses_the_correct_cell_tween_and_release_angle() {
        static STYLE: HoldFeedbackStyle = HoldFeedbackStyle {
            initial_zoom: 1.25,
            final_zoom: 1.0,
            release_rotation_deg: 20.0,
            show_missed_head: false,
        };
        let atlas = IndicatorSprite {
            source: source("themed hold"),
            frame_size: [78.0, 44.0],
            frame_cols: 1,
            frame_rows: 2,
            scale: 1.0,
        };
        let mut draws = Vec::new();
        for (result, alternate, elapsed, scale, angle, row) in [
            (HoldResult::Held, false, 0.0, 1.25, 0.0, 0),
            (HoldResult::LetGo, false, 0.15, 1.125, -20.0, 1),
            (HoldResult::LetGo, true, 0.3, 1.0, 20.0, 1),
            (HoldResult::Held, true, 0.799, 1.0, 0.0, 0),
            (HoldResult::Missed, false, 0.15, 0.0, 0.0, 1),
            (HoldResult::Held, false, 0.8, 0.0, 0.0, 0),
        ] {
            let holds = [Some(HoldJudgmentRenderInfo { result, started_at_screen_s: 0.0, alternate })];
            let mut request = empty_request(&[], &holds);
            request.hold_sprite = Some(&atlas);
            request.hold_style = Some(&STYLE);
            request.elapsed_screen = elapsed;
            draws.clear();
            assert!(compose_judgment_feedback(&mut draws, request).is_empty());
            if scale == 0.0 {
                assert!(draws.is_empty());
                continue;
            }
            assert_eq!(draws.len(), 1);
            assert_sprite(
                &draws[0], "themed hold", [224.0, 155.0], [78.0 * scale, 44.0 * scale],
                [1.0; 4], frame_uv(row, 1, 2), angle, 195,
            );
        }
    }

    #[test]
    fn tap_judgment_draw_fingerprint_preserves_sheet_and_overlay() {
        let info = judgment_info(2.0);
        let mut request = empty_request(&[], &[]);
        request.tap = Some(TapJudgmentFeedback {
            render: &info,
            frame_row: 3,
            overlay_row: Some(1),
            rotation_deg: -7.5,
        });
        let tap_sprite = TapJudgmentSprite {
            source: source("judgment"),
            frame_size: [200.0, 28.0],
            frame_cols: 2,
            frame_rows: 7,
        };
        request.tap_sprite = Some(&tap_sprite);
        let mut draws = Vec::new();

        compose_judgment_feedback(&mut draws, request);

        assert_eq!(draws.len(), 2);
        assert_sprite(
            &draws[0],
            "judgment",
            [320.0, 150.0],
            [150.0, 21.0],
            [1.0; 4],
            [0.0, 3.0 / 7.0, 0.5, 4.0 / 7.0],
            -7.5,
            200,
        );
        assert_sprite(
            &draws[1],
            "judgment",
            [320.0, 150.0],
            [150.0, 21.0],
            [1.0, 1.0, 1.0, 0.5],
            [0.0, 1.0 / 7.0, 0.5, 2.0 / 7.0],
            -7.5,
            200,
        );
    }

    #[test]
    fn tap_judgment_activity_matches_actor_lifetime_boundary() {
        let info = judgment_info(2.0);
        for (animation, end) in [
            (TapJudgmentAnimation::Default, 2.9),
            (TapJudgmentAnimation::Still, 2.9),
            (TapJudgmentAnimation::Itg, 3.0),
        ] {
            assert!(tap_judgment_active(&info, 1.5, animation));
            assert!(tap_judgment_active(&info, end - 0.001, animation));
            assert!(!tap_judgment_active(&info, end, animation));
            assert!(!tap_judgment_active(&info, 3.5, animation));
        }
    }

    #[test]
    fn tap_judgment_animation_matches_arrow_cloud_tweens() {
        for (animation, samples) in [
            (
                TapJudgmentAnimation::Default,
                [
                    (0.0, 0.8),
                    (0.05, 0.7625),
                    (0.1, 0.75),
                    (0.7, 0.75),
                    (0.8, 0.5625),
                ],
            ),
            (
                TapJudgmentAnimation::Still,
                [
                    (0.0, 0.75),
                    (0.05, 0.75),
                    (0.1, 0.75),
                    (0.7, 0.75),
                    (0.899, 0.75),
                ],
            ),
            (
                TapJudgmentAnimation::Itg,
                [
                    (0.0, 1.0),
                    (0.1, 0.8125),
                    (0.2, 0.75),
                    (0.8, 0.75),
                    (0.9, 0.5625),
                ],
            ),
        ] {
            for (elapsed, expected) in samples {
                let [zoom, zoom_y] = tap_judgment_scale(elapsed, 1.5, animation).unwrap();
                assert_eq!(zoom, zoom_y);
                assert!(
                    (zoom - expected * 1.5).abs() < 0.00001,
                    "{animation:?} at {elapsed}"
                );
            }
            assert_eq!(
                tap_judgment_scale(animation.duration(), 1.5, animation),
                None
            );
        }
    }

    #[test]
    fn stretch_settles_each_axis_then_shrinks() {
        let animation = TapJudgmentAnimation::Tween(&TapFeedbackTween {
            initial_scale: [1.3, 1.7],
            settle_s: 0.1,
            shrink_start_s: 1.1,
            end_s: 1.3,
        });
        assert_eq!(tap_judgment_scale(0.0, 1.0, animation), Some([1.3, 1.7]));
        assert_eq!(tap_judgment_scale(0.1, 1.0, animation), Some([1.0; 2]));
        assert_eq!(tap_judgment_scale(1.09, 1.0, animation), Some([1.0; 2]));
        let scale = tap_judgment_scale(1.2, 1.0, animation).unwrap();
        assert!((scale[0] - 0.75).abs() < 0.000_01);
        assert_eq!(scale[0], scale[1]);
        assert_eq!(tap_judgment_scale(1.3, 1.0, animation), None);
    }

    #[test]
    fn still_judgment_and_split_overlay_keep_their_size_until_hidden() {
        let info = judgment_info(0.0);
        let sprite = TapJudgmentSprite {
            source: source("judgment"),
            frame_size: [200.0, 28.0],
            frame_cols: 2,
            frame_rows: 7,
        };
        for elapsed in [0.0, 0.05, 0.7, 0.899, 0.9] {
            let mut request = empty_request(&[], &[]);
            request.elapsed_screen = elapsed;
            request.judgment_animation = TapJudgmentAnimation::Still;
            request.tap = Some(TapJudgmentFeedback {
                render: &info,
                frame_row: 3,
                overlay_row: Some(1),
                rotation_deg: 0.0,
            });
            request.tap_sprite = Some(&sprite);
            let mut draws = Vec::new();
            compose_judgment_feedback(&mut draws, request);
            if elapsed >= 0.9 {
                assert!(draws.is_empty());
            } else {
                assert_eq!(draws.len(), 2);
                for (index, row, alpha) in [(0, 3.0, 1.0), (1, 1.0, 0.5)] {
                    assert_sprite(
                        &draws[index],
                        "judgment",
                        [320.0, 150.0],
                        [150.0, 21.0],
                        [1.0, 1.0, 1.0, alpha],
                        [0.0, row / 7.0, 0.5, (row + 1.0) / 7.0],
                        0.0,
                        200,
                    );
                }
            }
        }
    }

    #[test]
    fn hold_indicator_draw_fingerprint_preserves_lane_and_reverse_metrics() {
        let held_misses = [
            Some(HeldMissRenderInfo {
                started_at_screen_s: 2.0,
            }),
            Some(HeldMissRenderInfo {
                started_at_screen_s: 2.0,
            }),
        ];
        let hold_judgments = [
            None,
            Some(HoldJudgmentRenderInfo {
                result: HoldResult::LetGo,
                started_at_screen_s: 2.05,
                alternate: false,
            }),
        ];
        let mut request = empty_request(&held_misses, &hold_judgments);
        let held_miss_sprite = IndicatorSprite {
            source: source("held-miss"),
            frame_size: [100.0, 40.0],
            frame_cols: 1,
            frame_rows: 1,
            scale: 0.5,
        };
        request.held_miss_sprite = Some(&held_miss_sprite);
        let hold_sprite = IndicatorSprite {
            source: source("hold-judgment"),
            frame_size: [120.0, 30.0],
            frame_cols: 1,
            frame_rows: 2,
            scale: 1.0,
        };
        request.hold_sprite = Some(&hold_sprite);
        let mut draws = Vec::new();

        compose_judgment_feedback(&mut draws, request);

        assert_eq!(draws.len(), 3);
        for (draw, center) in draws[..2].iter().zip([[224.0, 195.0], [288.0, 355.0]]) {
            assert_sprite(
                draw,
                "held-miss",
                center,
                [37.5, 15.0],
                [1.0; 4],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                196,
            );
        }
        let hold_zoom = 28.8 / 140.0;
        assert_sprite(
            &draws[2],
            "hold-judgment",
            [288.0, 335.0],
            [120.0 * hold_zoom, 30.0 * hold_zoom],
            [1.0; 4],
            [0.0, 0.5, 1.0, 1.0],
            0.0,
            195,
        );
    }

    #[test]
    fn hold_labels_follow_flip_using_active_columns() {
        let holds = [Some(HoldJudgmentRenderInfo {
            result: HoldResult::Held,
            started_at_screen_s: 2.0,
            alternate: false,
        }); MAX_COLS];
        let misses = [Some(HeldMissRenderInfo {
            started_at_screen_s: 2.0,
        }); MAX_COLS];
        let reverse = [0.0; MAX_COLS];
        let columns = [
            &[-96, -32, 32, 96][..],
            &[-224, -160, -96, -32, 32, 96, 160, 224][..],
            &[-288, -224, -160, -96, -32, 32, 96, 160, 224, 288][..],
        ];
        for xs in columns {
            for flip in [-0.5, 0.0, 0.25, 0.5, 1.0] {
                let visual = VisualEffects {
                    flip,
                    ..VisualEffects::default()
                };
                let mut request = empty_request(&misses, &holds);
                request.noteskin_column_xs = Some(xs);
                request.num_cols = xs.len();
                request.column_reverse_percent = &reverse;
                request.visual = &visual;
                request.field_zoom = 1.5;
                let hold_sprite = IndicatorSprite {
                    source: source("hold-judgment"),
                    frame_size: [120.0, 30.0],
                    frame_cols: 1,
                    frame_rows: 2,
                    scale: 1.0,
                };
                request.hold_sprite = Some(&hold_sprite);
                request.held_miss_sprite = request.hold_sprite;
                let mut draws = Vec::new();
                compose_judgment_feedback(&mut draws, request);
                assert_eq!(draws.len(), xs.len() * 2);
                for (i, draw) in draws.iter().enumerate() {
                    let col = i % xs.len();
                    // Player::Update uses GetXPos(col, 0). ArrowEffects mirrors
                    // against the style's last active column, not MAX_COLS.
                    let native_x =
                        xs[col] as f32 + (xs[xs.len() - 1 - col] - xs[col]) as f32 * flip;
                    let expected_x = 320.0 + native_x * 1.5;
                    let FlatDraw::Sprite(sprite) = draw else {
                        panic!("expected hold label sprite");
                    };
                    assert_eq!(
                        sprite.center[0],
                        expected_x,
                        "{col} of {} at {flip}",
                        xs.len()
                    );
                    assert_eq!(sprite.center[1], if i < xs.len() { 195.0 } else { 155.0 });
                    assert_eq!(sprite.rot_z_deg, 0.0, "labels stay upright");
                }
            }
        }
    }

    #[test]
    fn ten_column_graphical_maximum_is_twenty_two_draws() {
        let held_misses = [Some(HeldMissRenderInfo {
            started_at_screen_s: 2.0,
        }); MAX_COLS];
        let hold_judgments = [Some(HoldJudgmentRenderInfo {
            result: HoldResult::Held,
            started_at_screen_s: 2.0,
            alternate: false,
        }); MAX_COLS];
        let reverse = [0.0; MAX_COLS];
        let info = judgment_info(2.0);
        let mut request = empty_request(&held_misses, &hold_judgments);
        request.tap = Some(TapJudgmentFeedback {
            render: &info,
            frame_row: 3,
            overlay_row: Some(1),
            rotation_deg: 0.0,
        });
        let tap_sprite = TapJudgmentSprite {
            source: source("judgment"),
            frame_size: [200.0, 28.0],
            frame_cols: 2,
            frame_rows: 7,
        };
        request.tap_sprite = Some(&tap_sprite);
        let held_miss_sprite = IndicatorSprite {
            source: source("held-miss"),
            frame_size: [100.0, 40.0],
            frame_cols: 1,
            frame_rows: 1,
            scale: 0.5,
        };
        request.held_miss_sprite = Some(&held_miss_sprite);
        let hold_sprite = IndicatorSprite {
            source: source("hold-judgment"),
            frame_size: [120.0, 30.0],
            frame_cols: 1,
            frame_rows: 2,
            scale: 1.0,
        };
        request.hold_sprite = Some(&hold_sprite);
        request.noteskin_column_xs = None;
        request.num_cols = MAX_COLS;
        request.column_reverse_percent = &reverse;
        let mut draws = Vec::new();

        compose_judgment_feedback(&mut draws, request);

        assert_eq!(draws.len(), 2 + MAX_COLS * 2);
    }

    #[test]
    fn blind_and_expired_feedback_emit_nothing() {
        let held_misses = [Some(HeldMissRenderInfo {
            started_at_screen_s: 0.0,
        })];
        let mut request = empty_request(&held_misses, &[]);
        request.blind = true;
        let held_miss_sprite = IndicatorSprite {
            source: source("held-miss"),
            frame_size: [100.0, 40.0],
            frame_cols: 1,
            frame_rows: 1,
            scale: 1.0,
        };
        request.held_miss_sprite = Some(&held_miss_sprite);
        let mut draws = Vec::new();
        compose_judgment_feedback(&mut draws, request);
        assert!(draws.is_empty());
    }

    #[test]
    fn mini_hold_indicator_x_matches_native_player_scaling() {
        let visual = VisualEffects {
            drunk: 1.0,
            flip: 0.5,
            tiny: 1.0,
            ..VisualEffects::default()
        };
        let mut request = empty_request(&[], &[]);
        request.arrow_effect_time = 0.0;
        request.visual = &visual;
        let columns = [-96.0, -32.0, 32.0, 96.0];
        // Native GetXPos at col 0, time/travel zero: 100% Drunk adds 32,
        // 50% Flip cancels the -96 lane offset, then 100% Tiny halves X.
        // Player.cpp1000-1004 applies Mini to the resulting 16 pixels.
        for zoom in [0.0, 0.005, -0.005, 0.75, 1.0, -0.5] {
            let actual = indicator_x(
                &request,
                0,
                0.0,
                &columns,
                &[0.0; 4],
                &[TornadoBounds::default(); 4],
                zoom,
            );
            assert_eq!(actual, request.playfield_center_x + 16.0 * zoom);
        }
    }

    #[test]
    fn prepared_hold_geometry_matches_fallback_draws_bitwise() {
        let holds = [Some(HoldJudgmentRenderInfo {
            result: HoldResult::LetGo,
            started_at_screen_s: 2.0,
            alternate: false,
        }); MAX_COLS];
        let misses = [Some(HeldMissRenderInfo {
            started_at_screen_s: 2.0,
        }); MAX_COLS];
        let reverse = std::array::from_fn::<_, MAX_COLS, _>(|i| (i % 3) as f32 * 0.5);
        let sprite = IndicatorSprite {
            source: source("indicator"),
            frame_size: [120.0, 30.0],
            frame_cols: 1,
            frame_rows: 2,
            scale: 0.75,
        };
        for columns in [None, Some(&[-121, -37, 35, 119][..])] {
            for num_cols in [0, 1, 4, 5, 8, MAX_COLS] {
                for amount in [0.0, 0.35, -0.75] {
                    for elapsed in [2.0, 2.05, 2.2, 2.49, 3.0] {
                        let mut visual = VisualEffects {
                            tornado: amount,
                            invert: -amount,
                            flip: amount,
                            drunk: -amount,
                            beat: amount,
                            tiny: 0.7,
                            ..VisualEffects::default()
                        };
                        visual.move_x_cols[0] = -0.2;
                        let mut request = empty_request(&misses, &holds);
                        request.noteskin_column_xs = columns;
                        request.num_cols = num_cols;
                        request.column_reverse_percent = &reverse[..num_cols];
                        request.elapsed_screen = elapsed;
                        request.hold_sprite = Some(&sprite);
                        request.held_miss_sprite = Some(&sprite);
                        request.spacing_multiplier = 1.17;
                        request.field_zoom = 0.73;
                        request.current_beat = 4.05;
                        request.visual = &visual;
                        let mut expected = Vec::new();
                        append_hold_indicators(&mut expected, &request);

                        let mut offsets = [0.0; MAX_COLS];
                        let mut invert = [0.0; MAX_COLS];
                        let mut tornado = [TornadoBounds::default(); MAX_COLS];
                        fill_lane_col_offsets(&mut offsets, columns, num_cols, 1.17, 1.0);
                        compute_active_note_geometry(
                            request.visual,
                            &offsets[..num_cols],
                            &mut invert[..num_cols],
                            &mut tornado[..num_cols],
                        );
                        request.prepared_geometry = Some(HoldIndicatorGeometry {
                            col_offsets: &offsets[..num_cols],
                            invert: &invert[..num_cols],
                            tornado: &tornado[..num_cols],
                            beat_factor: beat_factor(
                                request.current_beat,
                                request.visual.beat_offset,
                                request.visual.beat_mult,
                            ),
                            field_zoom: request.field_zoom,
                        });
                        // Prepared geometry must bypass all fallback calculations.
                        request.spacing_multiplier = f32::NAN;
                        request.field_zoom = f32::NAN;
                        request.current_beat = f32::NAN;
                        let mut actual = Vec::new();
                        append_hold_indicators(&mut actual, &request);
                        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
                        for (actual, expected) in actual.iter().zip(&expected) {
                            let (FlatDraw::Sprite(actual), FlatDraw::Sprite(expected)) =
                                (actual, expected)
                            else {
                                panic!("expected indicator sprites");
                            };
                            assert_eq!(
                                actual.center.map(f32::to_bits),
                                expected.center.map(f32::to_bits)
                            );
                        }
                        request.blind = true;
                        actual.clear();
                        compose_judgment_feedback(&mut actual, request);
                        assert!(actual.is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn hold_indicator_routes_beat_factor_before_arrow_time() {
        let visual = VisualEffects {
            beat: 1.0,
            drunk: 1.0,
            bumpy_x: 0.75,
            bumpy_x_offset: 0.5,
            bumpy_x_period: 0.25,
            tan_bumpy_x: -0.125,
            tan_bumpy_x_offset: 0.25,
            tan_bumpy_x_period: 1.0,
            ..VisualEffects::default()
        };
        let mut request = empty_request(&[], &[]);
        request.arrow_effect_time = 0.37;
        request.visual = &visual;
        let col_offsets = [-96.0, -32.0, 32.0, 96.0];
        let invert = [0.0; 4];
        let tornado = [TornadoBounds::default(); 4];
        let beat_push = 12.0;

        let actual = indicator_x(&request, 1, beat_push, &col_offsets, &invert, &tornado, 1.0);
        let params = NoteXParams {
            screen_height: request.screen_height,
            tornado: request.visual.tornado,
            tornado_period: request.visual.tornado_period,
            tornado_offset: request.visual.tornado_offset,
            bounce: request.visual.bounce,
            bounce_period: request.visual.bounce_period,
            bounce_offset: request.visual.bounce_offset,
            drunk: request.visual.drunk,
            drunk_offset: request.visual.drunk_offset,
            drunk_speed: request.visual.drunk_speed,
            drunk_period: request.visual.drunk_period,
            cosecant: request.visual.cosecant,
            bumpy_x: request.visual.bumpy_x,
            bumpy_x_offset: request.visual.bumpy_x_offset,
            bumpy_x_period: request.visual.bumpy_x_period,
            tan_bumpy_x: request.visual.tan_bumpy_x,
            tan_bumpy_x_offset: request.visual.tan_bumpy_x_offset,
            tan_bumpy_x_period: request.visual.tan_bumpy_x_period,
            tan_drunk: request.visual.tan_drunk,
            tan_drunk_offset: request.visual.tan_drunk_offset,
            tan_drunk_speed: request.visual.tan_drunk_speed,
            tan_drunk_period: request.visual.tan_drunk_period,
            flip: request.visual.flip,
            invert: request.visual.invert,
            beat: request.visual.beat,
            beat_period: request.visual.beat_period,
            parabola_x: request.visual.parabola_x,
            square: request.visual.square,
            digital: request.visual.digital,
            square_offset: request.visual.square_offset,
            digital_offset: request.visual.digital_offset,
            digital_steps: request.visual.digital_steps,
            square_period: request.visual.square_period,
            digital_period: request.visual.digital_period,
            ..NoteXParams::default()
        };
        let expected = hold_indicator_column_x(
            request.playfield_center_x,
            1,
            beat_push,
            request.arrow_effect_time,
            &col_offsets,
            &invert,
            &tornado,
            &request.visual.move_x_cols,
            &params,
            request.visual.tiny,
        );
        let swapped = hold_indicator_column_x(
            request.playfield_center_x,
            1,
            request.arrow_effect_time,
            beat_push,
            &col_offsets,
            &invert,
            &tornado,
            &request.visual.move_x_cols,
            &params,
            request.visual.tiny,
        );

        assert!((actual - expected).abs() <= 1e-6);
        assert!((actual - swapped).abs() > 1e-3);
    }
}
