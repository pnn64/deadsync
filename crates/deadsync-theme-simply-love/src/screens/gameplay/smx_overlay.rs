use super::*;


// ─── SMX sensor display ────────────────────────────────────────────────────────

// Gameplay panels in display order (L, D, U, R) matching pad layout.
pub(super) const SMX_SENSOR_DISP_PANELS: [(usize, &str); 4] = [(3, "L"), (7, "D"), (1, "U"), (5, "R")];
pub(super) const SMX_SENSOR_BAR_W: f32 = 8.0;
pub(super) const SMX_SENSOR_BAR_H: f32 = 40.0;
pub(super) const SMX_SENSOR_BAR_GAP: f32 = 3.0;
pub(super) const SMX_SENSOR_MARGIN: f32 = 10.0;
// Lift the whole group above the bottom screen-bar footer (BAR_H = 32 in
// screen_bar) and its player avatar so the bars never sit on top of them.
// Kept low enough that the top numeric row clears the vertical life bar.
pub(super) const SMX_SENSOR_FOOTER_CLEAR: f32 = 26.0;
// Live numeric pressure value sits just above each bar.
pub(super) const SMX_SENSOR_VALUE_H: f32 = 9.0;
pub(super) const SMX_SENSOR_VALUE_GAP: f32 = 2.0;
pub(super) const SMX_SENSOR_VALUE_ZOOM: f32 = 0.28;
// Panel letter (L/D/U/R) drawn on the bar itself, near the bottom.
pub(super) const SMX_SENSOR_LABEL_ZOOM: f32 = 0.32;
pub(super) const SMX_SENSOR_LETTER_INSET: f32 = 2.0;
// Drop shadow keeps the letter legible over both the dark track and bright fill.
pub(super) const SMX_SENSOR_LETTER_SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 0.9];
pub(super) const SMX_SENSOR_VALUE_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
pub(super) const SMX_SENSOR_VALUE_IDLE_COLOR: [f32; 4] = [0.7, 0.7, 0.75, 0.6];
// FSR calibrated values are right-shifted by 2, so 0-1000 raw => 0-250 after calibration.
pub(super) const SMX_SENSOR_VALUE_SCALE: f32 = 250.0;
pub(super) const SMX_SENSOR_Z: f32 = 2102.0;

pub(super) const SMX_SENSOR_TRACK: [f32; 4] = [0.0, 0.0, 0.0, 0.55];
pub(super) const SMX_SENSOR_FILL_IDLE: [f32; 4] = [0.25, 0.75, 0.25, 0.8];
pub(super) const SMX_SENSOR_FILL_ACTIVE: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
pub(super) const SMX_SENSOR_THRESHOLD: [f32; 4] = [1.0, 0.45, 0.0, 1.0];
pub(super) const SMX_SENSOR_BG: [f32; 4] = [0.0, 0.0, 0.0, 0.35];

#[inline(always)]
pub(super) const fn smx_sensor_value_content(value: Option<u16>) -> (TextContent, [f32; 4]) {
    match value {
        Some(value) => (TextContent::prewarmed_u16(value, 0), SMX_SENSOR_VALUE_COLOR),
        None => (TextContent::Static("--"), SMX_SENSOR_VALUE_IDLE_COLOR),
    }
}

// Gaps between a player's notefield edge and an SMX overlay placed beside it.
// Outer = FSR sensor display (away from center); inner = input mini-pad (toward
// center). The doubles branches reuse the outer gap.
pub(super) const SMX_OVERLAY_FIELD_GAP: f32 = 14.0;
pub(super) const SMX_OVERLAY_INNER_GAP: f32 = 5.0;
// Extra rightward shift for the P2 FSR group so its outer (R) bar lines up with
// the P2 life meter; the versus notefields are not symmetric about center, so
// the outer gap alone leaves P2 short. Tunable.
pub(super) const SMX_FSR_P2_NUDGE: f32 = 15.0;

/// X for an SMX overlay of width `w` placed `gap` outside a player's notefield.
/// `outer` = away from screen center (FSR sensor display); otherwise toward
/// center (input mini-pad). Mirrors by player side and clamps to stay on-screen.
pub(super) fn smx_overlay_x(
    side: profile_data::PlayerSide,
    field_left: f32,
    field_right: f32,
    w: f32,
    outer: bool,
    gap: f32,
) -> f32 {
    let on_left = matches!(
        (side, outer),
        (profile_data::PlayerSide::P1, true) | (profile_data::PlayerSide::P2, false)
    );
    let x = if on_left {
        field_left - gap - w
    } else {
        field_right + gap
    };
    x.clamp(SMX_SENSOR_MARGIN, screen_width() - SMX_SENSOR_MARGIN - w)
}

// Width of one pad's 4-bar FSR group (unscaled).
pub(super) fn smx_fsr_group_w() -> f32 {
    3.0f32.mul_add(SMX_SENSOR_BAR_GAP, 4.0 * SMX_SENSOR_BAR_W)
}

// Enlarged, vertically-stacked layout for a centered single player: a big FSR
// group over a big mini-pad, centered in the open side gutter (P1 left, P2
// right). Returns (scale, fsr_x, fsr_top, mini_x, mini_y).
pub(super) const SMX_CENTERED_SCALE: f32 = 2.0;
pub(super) const SMX_CENTERED_STACK_GAP: f32 = 16.0;
// Gap between the two pads' groups in a Doubles pair.
pub(super) const SMX_DOUBLES_PAIR_GAP: f32 = 10.0;
// Doubles stacks the FSR pair over the mini pair, centered on the playfield, with
// the top of the stack this fraction down the screen (clear of the side gutters
// so negative-Mini notes don't overlap). Tunable.
pub(super) const SMX_DOUBLES_STACK_TOP_FRAC: f32 = 0.6;
pub(super) const SMX_DOUBLES_STACK_GAP: f32 = 12.0;
// Extra downward nudge for the Doubles FSR pair only (mini stays put). Tunable.
pub(super) const SMX_DOUBLES_FSR_Y_OFFSET: f32 = 5.0;
pub(super) fn smx_centered_layout(
    side: profile_data::PlayerSide,
    field_left: f32,
    field_right: f32,
) -> (f32, f32, f32, f32, f32) {
    let scale = SMX_CENTERED_SCALE;
    let fsr_w = smx_fsr_group_w() * scale;
    let fsr_h = (SMX_SENSOR_VALUE_H + SMX_SENSOR_VALUE_GAP + SMX_SENSOR_BAR_H) * scale;
    let mini_w = 2.0f32.mul_add(SMX_PAD_INPUT_GAP, 3.0 * SMX_PAD_INPUT_CELL) * scale;
    let total_h = fsr_h + SMX_CENTERED_STACK_GAP + mini_w;
    let top_y = screen_center_y() - total_h * 0.5;
    let gutter_center = match side {
        profile_data::PlayerSide::P1 => field_left * 0.5,
        profile_data::PlayerSide::P2 => f32::midpoint(field_right, screen_width()),
    };
    (
        scale,
        fsr_w.mul_add(-0.5, gutter_center),
        top_y,
        gutter_center - mini_w * 0.5,
        top_y + fsr_h + SMX_CENTERED_STACK_GAP,
    )
}

pub(super) fn push_smx_sensor_display(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    field_geom: &[Option<(profile_data::PlayerSide, f32, f32)>; 2],
    is_doubles: bool,
    is_centered_single: bool,
) {
    let bar_y = screen_height() - SMX_SENSOR_FOOTER_CLEAR - SMX_SENSOR_MARGIN - SMX_SENSOR_BAR_H;
    // Top of the numeric value row that sits above the bars (used for bg + values).
    let group_top = bar_y - SMX_SENSOR_VALUE_GAP - SMX_SENSOR_VALUE_H;
    let pad_group_w = smx_fsr_group_w();

    if is_centered_single {
        // Big FSR group stacked over the mini-pad in the open side gutter.
        for pad in 0..2usize {
            if !state.profiles()[pad].smx_fsr_display {
                continue;
            }
            let Some((side, field_left, field_right)) = field_geom[pad] else {
                continue;
            };
            let (scale, fsr_x, fsr_top, _, _) = smx_centered_layout(side, field_left, field_right);
            draw_smx_fsr_group(actors, state, pad, fsr_x, fsr_top, scale);
        }
        return;
    }

    if is_doubles {
        // One player drives both pads. Show both pad groups (pad 0 left, pad 1
        // right) beside each other, centered on the playfield with the stack top
        // 3/5 down the screen (under the judgement), clear of the gutters. Gated
        // on the doubles player's toggle (profile 0); sensor arrays are keyed by
        // SDK pad here (see on_enter).
        if !state.profiles()[0].smx_fsr_display {
            return;
        }
        let Some((_, field_left, _)) = field_geom[0] else {
            return;
        };
        // Centered in the left gutter (to the left of the wide notefield).
        let center_x = field_left * 0.5;
        let group_gap = SMX_DOUBLES_PAIR_GAP;
        let total_w = pad_group_w.mul_add(2.0, group_gap);
        let start_x = center_x - total_w * 0.5;
        let top_y = screen_height().mul_add(SMX_DOUBLES_STACK_TOP_FRAC, SMX_DOUBLES_FSR_Y_OFFSET);
        for sdk_pad in 0..2usize {
            let gx = (sdk_pad as f32).mul_add(pad_group_w + group_gap, start_x);
            draw_smx_fsr_group(actors, state, sdk_pad, gx, top_y, 1.0);
        }
        return;
    }

    for pad in 0..2usize {
        if !state.profiles()[pad].smx_fsr_display {
            continue;
        }
        // Place this pad's group just outside the outer edge of its notefield.
        let Some((side, field_left, field_right)) = field_geom[pad] else {
            continue;
        };
        let mut group_x = smx_overlay_x(
            side,
            field_left,
            field_right,
            pad_group_w,
            true,
            SMX_OVERLAY_FIELD_GAP,
        );
        if side == profile_data::PlayerSide::P2 {
            group_x =
                (group_x + SMX_FSR_P2_NUDGE).min(screen_width() - SMX_SENSOR_MARGIN - pad_group_w);
        }
        draw_smx_fsr_group(actors, state, pad, group_x, group_top, 1.0);
    }
}

/// Draws one pad's FSR bar group with its value row top at `group_top`, scaled
/// by `scale`. `idx` indexes the sensor arrays (profile index in non-Doubles
/// modes, SDK pad in Doubles). No-op if no config.
pub(super) fn draw_smx_fsr_group(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    idx: usize,
    group_x: f32,
    group_top: f32,
    scale: f32,
) {
    let Some(view) = state.presentation().smx_sensor_views[idx].as_ref() else {
        return;
    };

    let bar_w = SMX_SENSOR_BAR_W * scale;
    let bar_h = SMX_SENSOR_BAR_H * scale;
    let bar_gap = SMX_SENSOR_BAR_GAP * scale;
    let bar_y = (SMX_SENSOR_VALUE_H + SMX_SENSOR_VALUE_GAP).mul_add(scale, group_top);
    let pad_group_w = 3.0f32.mul_add(bar_gap, 4.0 * bar_w);

    // Background behind this pad's label + bar group.
    let bg_pad = 3.0 * scale;
    push_smx_quad(
        actors,
        group_x - bg_pad,
        group_top - bg_pad,
        pad_group_w + bg_pad * 2.0,
        (bar_y + bar_h) - group_top + bg_pad * 2.0,
        SMX_SENSOR_BG,
        SMX_SENSOR_Z - 1.0,
    );

    for (slot, &(panel, label)) in SMX_SENSOR_DISP_PANELS.iter().enumerate() {
        let x = (slot as f32).mul_add(bar_w + bar_gap, group_x);

        // Panel high threshold (max across sensors for FSR), computed once and
        // used for both the active check and the threshold line.
        let panel_view = view.panels[panel];
        let threshold = panel_view.threshold;
        let threshold_norm = (f32::from(threshold) / SMX_SENSOR_VALUE_SCALE).clamp(0.0, 1.0);

        let raw_value = panel_view.value;
        let value_norm = raw_value
            .map_or(0.0, |value| f32::from(value) / SMX_SENSOR_VALUE_SCALE)
            .clamp(0.0, 1.0);
        let active = raw_value.is_some_and(|value| value >= threshold && threshold > 0);

        // Track background.
        push_smx_quad(
            actors,
            x,
            bar_y,
            bar_w,
            bar_h,
            SMX_SENSOR_TRACK,
            SMX_SENSOR_Z,
        );

        // Pressure fill from bottom.
        let fill_h = value_norm * bar_h;
        if fill_h > 0.0 {
            let fill = if active {
                SMX_SENSOR_FILL_ACTIVE
            } else {
                SMX_SENSOR_FILL_IDLE
            };
            push_smx_quad(
                actors,
                x,
                bar_y + bar_h - fill_h,
                bar_w,
                fill_h,
                fill,
                SMX_SENSOR_Z + 1.0,
            );
        }

        // Threshold line.
        let threshold_h = 2.0_f32 * scale;
        let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(bar_h, bar_y));
        push_smx_quad(
            actors,
            x,
            threshold_y,
            bar_w,
            threshold_h,
            SMX_SENSOR_THRESHOLD,
            SMX_SENSOR_Z + 2.0,
        );

        // Live pressure value centered above the bar (replaces the old letter
        // row); "--" when no sample has arrived for this panel yet.
        let (value_text, value_color) = smx_sensor_value_content(raw_value);
        actors.push(act!(text:
            font(machine_font_key(state.presentation().machine_font(), FontRole::Normal)): settext(value_text):
            align(0.5, 0.0): xy(bar_w.mul_add(0.5, x), group_top):
            zoom(SMX_SENSOR_VALUE_ZOOM * scale):
            diffuse(value_color[0], value_color[1], value_color[2], value_color[3]):
            z(SMX_SENSOR_Z + 2.0)
        ));

        // Panel letter (L/D/U/R) drawn on the bar near its bottom; the drop
        // shadow keeps it legible over both the dark track and bright fill.
        actors.push(act!(text:
            font(machine_font_key(state.presentation().machine_font(), FontRole::Normal)): settext(label):
            align(0.5, 1.0):
            xy(bar_w.mul_add(0.5, x), SMX_SENSOR_LETTER_INSET.mul_add(-scale, bar_y + bar_h)):
            zoom(SMX_SENSOR_LABEL_ZOOM * scale):
            shadowlength(1.0):
            shadowcolor(
                SMX_SENSOR_LETTER_SHADOW[0],
                SMX_SENSOR_LETTER_SHADOW[1],
                SMX_SENSOR_LETTER_SHADOW[2],
                SMX_SENSOR_LETTER_SHADOW[3]
            ):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SMX_SENSOR_Z + 3.0)
        ));
    }
}

pub(super) fn push_smx_quad(actors: &mut Vec<Actor>, x: f32, y: f32, w: f32, h: f32, c: [f32; 4], z: f32) {
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x, y): zoomto(w, h):
        diffuse(c[0], c[1], c[2], c[3]): z(z)
    ));
}

// ─── SMX pad-input display ──────────────────────────────────────────────────
// A tiny per-pad layout whose panels light up straight from the live inputs we
// receive (like the input tester), independent of the FSR sensor display.

pub(super) const SMX_PAD_INPUT_CELL: f32 = 9.0;
pub(super) const SMX_PAD_INPUT_GAP: f32 = 1.5;
// One 4-panel pad as a 3x3 grid: (column offset, grid-x cell, grid-y cell) for
// Left/Down/Up/Right. Column order within a pad is L, D, U, R.
pub(super) const SMX_PAD_INPUT_PANELS: [(usize, f32, f32); 4] =
    [(0, 0.0, 1.0), (1, 1.0, 2.0), (2, 1.0, 0.0), (3, 2.0, 1.0)];
pub(super) const SMX_PAD_INPUT_BG: [f32; 4] = [0.0, 0.0, 0.0, 0.35];
pub(super) const SMX_PAD_INPUT_CELL_IDLE: [f32; 4] = [0.25, 0.25, 0.30, 0.7];
pub(super) const SMX_PAD_INPUT_CELL_LIT: [f32; 4] = [1.0, 1.0, 1.0, 0.95];

pub(super) fn push_smx_pad_input_display(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    field_geom: &[Option<(profile_data::PlayerSide, f32, f32)>; 2],
    is_doubles: bool,
    is_centered_single: bool,
) {
    let mini_w = 2.0f32.mul_add(SMX_PAD_INPUT_GAP, 3.0 * SMX_PAD_INPUT_CELL);
    // Vertically center the mini-pad on the FSR sensor display group, so the two
    // read as aligned when shown together (regardless of whether the FSR display
    // is actually shown). Lifted above the footer so it clears the avatar.
    let fsr_bottom = screen_height() - SMX_SENSOR_FOOTER_CLEAR - SMX_SENSOR_MARGIN;
    let fsr_group_h = SMX_SENSOR_BAR_H + SMX_SENSOR_VALUE_GAP + SMX_SENSOR_VALUE_H;
    let y0 = fsr_group_h.mul_add(-0.5, fsr_bottom) - mini_w * 0.5;

    if is_centered_single {
        // Big mini-pad stacked under the FSR group in the open side gutter.
        for slot in 0..2usize {
            if slot * 4 >= state.num_cols() || !state.profiles()[slot].smx_pad_input_display {
                continue;
            }
            let Some((side, field_left, field_right)) = field_geom[slot] else {
                continue;
            };
            let (scale, _, _, mini_x, mini_y) = smx_centered_layout(side, field_left, field_right);
            draw_smx_mini_pad(actors, state, slot * 4, mini_x, mini_y, scale);
        }
        return;
    }

    if is_doubles {
        // One player drives both pads. Show both mini-pads (pad 0 left, pad 1
        // right) beside each other, centered on the playfield directly under the
        // FSR pair. Gated on the doubles player's toggle (profile 0).
        if !state.profiles()[0].smx_pad_input_display {
            return;
        }
        let Some((_, field_left, _)) = field_geom[0] else {
            return;
        };
        // Centered in the left gutter, aligned under the FSR pair.
        let center_x = field_left * 0.5;
        let group_gap = SMX_DOUBLES_PAIR_GAP;
        let total_w = mini_w * 2.0 + group_gap;
        let start_x = center_x - total_w * 0.5;
        // Below the FSR pair (which starts SMX_DOUBLES_STACK_TOP_FRAC down).
        let fsr_group_h = SMX_SENSOR_VALUE_H + SMX_SENSOR_VALUE_GAP + SMX_SENSOR_BAR_H;
        let mini_top = screen_height().mul_add(SMX_DOUBLES_STACK_TOP_FRAC, fsr_group_h)
            + SMX_DOUBLES_STACK_GAP;
        // When the FSR pair is also shown, center each mini under its FSR group
        // above it; otherwise use the natural (tighter) mini-pair spacing so a
        // mini-only display doesn't look oddly spread out.
        let fsr_active = state.profiles()[0].smx_fsr_display;
        let fsr_group_w = smx_fsr_group_w();
        let fsr_start_x = center_x - f32::midpoint(fsr_group_w * 2.0, group_gap);
        for half in 0..2usize {
            let x0 = if fsr_active {
                let fsr_center = fsr_group_w.mul_add(
                    0.5,
                    (half as f32).mul_add(fsr_group_w + group_gap, fsr_start_x),
                );
                fsr_center - mini_w * 0.5
            } else {
                (half as f32).mul_add(mini_w + group_gap, start_x)
            };
            draw_smx_mini_pad(actors, state, half * 4, x0, mini_top, 1.0);
        }
        return;
    }

    // Each active pad slot (0 = P1, 1 = P2) owns a 4-column block; gated on the
    // owning player's toggle and the columns actually existing. Placed just
    // outside the inner edge of that player's notefield (mirrors the FSR display
    // on the outer edge).
    for slot in 0..2usize {
        if slot * 4 >= state.num_cols() || !state.profiles()[slot].smx_pad_input_display {
            continue;
        }
        let Some((side, field_left, field_right)) = field_geom[slot] else {
            continue;
        };
        // P1 wants a tight 5px inner gap; P2 looked right at the original 14px
        // (versus notefields are not symmetric about center).
        let inner_gap = if side == profile_data::PlayerSide::P2 {
            SMX_OVERLAY_FIELD_GAP
        } else {
            SMX_OVERLAY_INNER_GAP
        };
        let x0 = smx_overlay_x(side, field_left, field_right, mini_w, false, inner_gap);
        draw_smx_mini_pad(actors, state, slot * 4, x0, y0, 1.0);
    }
}

/// Draws one input-driven mini-pad (4 panels lit from columns `base..base+4`)
/// at `x0, y0`, scaled by `scale`.
pub(super) fn draw_smx_mini_pad(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    base: usize,
    x0: f32,
    y0: f32,
    scale: f32,
) {
    let cell = SMX_PAD_INPUT_CELL * scale;
    let gap = SMX_PAD_INPUT_GAP * scale;
    let mini_w = 2.0f32.mul_add(gap, 3.0 * cell);
    let bg_pad = 3.0 * scale;
    push_smx_quad(
        actors,
        x0 - bg_pad,
        y0 - bg_pad,
        mini_w + bg_pad * 2.0,
        mini_w + bg_pad * 2.0,
        SMX_PAD_INPUT_BG,
        SMX_SENSOR_Z - 1.0,
    );
    for &(col_off, gx, gy) in SMX_PAD_INPUT_PANELS.iter() {
        let cx = gx.mul_add(cell + gap, x0);
        let cy = gy.mul_add(cell + gap, y0);
        let pressed = state.lane_pressed(base + col_off);
        let color = if pressed {
            SMX_PAD_INPUT_CELL_LIT
        } else {
            SMX_PAD_INPUT_CELL_IDLE
        };
        push_smx_quad(actors, cx, cy, cell, cell, color, SMX_SENSOR_Z);
    }
}

