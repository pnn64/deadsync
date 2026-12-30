use super::*;

/* -------------------------------- drawing -------------------------------- */

#[inline(always)]
pub(super) fn slot_pulse_zoom_and_color(
    pulse_opt: Option<f32>,
    capture_slot: Option<ActiveSlot>,
    slot: ActiveSlot,
    base_zoom: f32,
    base_color: [f32; 4],
    col_white: [f32; 4],
) -> (f32, [f32; 4]) {
    let Some(pulse) = pulse_opt else {
        return (base_zoom, base_color);
    };
    if capture_slot != Some(slot) {
        return (base_zoom, base_color);
    }
    // Zoom out (shrink) instead of in: scale from 1.0 down to ~0.8.
    let scale = 0.20f32.mul_add(-pulse, 1.0);
    let brighten = 0.35 * pulse;
    let mut color = base_color;
    color[0] = (col_white[0] - base_color[0]).mul_add(brighten, base_color[0]);
    color[1] = (col_white[1] - base_color[1]).mul_add(brighten, base_color[1]);
    color[2] = (col_white[2] - base_color[2]).mul_add(brighten, base_color[2]);
    (base_zoom * scale, color)
}

#[inline(always)]
pub(super) fn format_binding_for_display(binding: InputBinding) -> String {
    match binding {
        InputBinding::Key(code) => format!("{code:?}"),
        // Any-pad bindings
        InputBinding::PadDir(dir) => crate::i18n::tr_fmt("UiMessages", "DirDir", &[("dir", &format!("{:?}", dir))]).to_string(),
        // Device-specific bindings, aligned with "Pad N Btn 0x.." style.
        InputBinding::PadDirOn { device, dir } => {
            crate::i18n::tr_fmt("UiMessages", "PadDeviceDirDir", &[("device", &(device).to_string()), ("dir", &format!("{:?}", dir))]).to_string()
        }
        InputBinding::GamepadCode(binding) => {
            // Prefer a friendly SMX label (e.g. "SMX[40ea] R") when the binding
            // belongs to a connected StepManiaX pad; otherwise fall back to the
            // generic "Pad N Btn 0x.." form.
            if let Some(label) = binding
                .device
                .and_then(|dev| deadsync_input::raw_button_label(dev, binding.code_u32))
            {
                return label;
            }
            let dev = binding.device.unwrap_or(0);
            // Display the full code but cropped at the first non-zero hex
            // digit for readability, e.g.:
            //   0x00000016 → "0x16"
            //   0x00010131 → "0x10131"
            let mut hex = format!("{:08X}", binding.code_u32);
            while hex.len() > 1 && hex.starts_with('0') {
                hex.remove(0);
            }
            let mut label = crate::i18n::tr_fmt("UiMessages", "PadDevBtn0xHex", &[("dev", &(dev).to_string()), ("hex", &(hex).to_string())]).to_string();
            // Soft max-width to avoid overflowing the column; in practice the
            // cropped code is short so this rarely triggers.
            const MAX_LABEL_CHARS: usize = 18;
            if label.len() > MAX_LABEL_CHARS {
                label.truncate(MAX_LABEL_CHARS);
            }
            label
        }
    }
}

#[inline]
pub(super) fn mapping_row_strings(game: GameFlag, keymap: &Keymap, row_idx: usize) -> [String; 6] {
    let (p1_action, p2_action) = row_actions(game, row_idx);
    let p1_slots = p1_action.map(|action| editable_slot_indices_for_action(keymap, action));
    let p2_slots = p2_action.map(|action| editable_slot_indices_for_action(keymap, action));
    let binding = |action: Option<VirtualAction>, index: usize| {
        action
            .and_then(|action| keymap.binding_at(action, index))
            .map_or_else(|| "------".to_string(), format_binding_for_display)
    };
    let default = |action: Option<VirtualAction>| {
        action
            .and_then(|action| protected_default_key_for_action(keymap, action))
            .map_or_else(|| "------".to_string(), |code| format!("{code:?}"))
    };
    [
        binding(p1_action, p1_slots.map_or(1, |slots| slots.0)),
        binding(p1_action, p1_slots.map_or(2, |slots| slots.1)),
        binding(p2_action, p2_slots.map_or(1, |slots| slots.0)),
        binding(p2_action, p2_slots.map_or(2, |slots| slots.1)),
        default(p1_action),
        default(p2_action),
    ]
}

#[inline]
pub(super) fn retained_text(text: String) -> TextContent {
    TextContent::inline_str(&text).unwrap_or_else(|| TextContent::Shared(Arc::from(text)))
}

#[inline(always)]
pub(super) fn editable_slot_indices_for_action(keymap: &Keymap, action: VirtualAction) -> (usize, usize) {
    editable_key_binding_slot_indices(keymap, action)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(256);

    /* -------------------------- HEART BACKGROUND -------------------------- */
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            // Keep hearts always visible for actor-only fades; UI rows fade separately.
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    if alpha_multiplier <= 0.0 {
        return;
    }

    let ui_start = actors.len();

    /* ------------------------------ TOP BAR ------------------------------- */
    const FG: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    actors.push(screen_bar::build(screen_bar::ScreenBarParams {
        visual_policy,
        title: &crate::i18n::tr_ui("KEYBOARD/PAD MAPPINGS"),
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
        fg_color: FG,
    }));

    /* --------------------------- MAIN CONTENT UI -------------------------- */

    // Colors
    let col_active_bg = deadlib_present::color::rgba_hex("#333333");
    let base_inactive = deadlib_present::color::rgba_hex("#071016");
    let col_inactive_bg: [f32; 4] = [base_inactive[0], base_inactive[1], base_inactive[2], 0.8];
    let col_white = [1.0, 1.0, 1.0, 1.0];
    let col_gray = deadlib_present::color::rgba_hex("#808080");

    // Compute available content area between top/bottom bars and side margins.
    let sw = screen_width();
    let sh = screen_height();

    let content_top = BAR_H;
    let content_bottom = sh - BAR_H;
    let content_h = (content_bottom - content_top).max(0.0);

    let content_left = LEFT_MARGIN_PX;
    let content_right = sw - RIGHT_MARGIN_PX;
    let avail_w = (content_right - content_left).max(0.0);
    let avail_h = (content_h - FIRST_ROW_TOP_MARGIN_PX - BOTTOM_MARGIN_PX).max(0.0);

    // Base layout extents (unscaled).
    let total_w_base = SIDE_GAP_BASE.mul_add(2.0, SIDE_W_BASE.mul_add(2.0, DESC_W_BASE * 0.8));
    // Only VISIBLE_ROWS participate in vertical fit; the list scrolls inside.
    let rows_h_base = (VISIBLE_ROWS as f32).mul_add(ROW_H, ((VISIBLE_ROWS - 1) as f32) * ROW_GAP);

    let s_w = if total_w_base > 0.0 {
        avail_w / total_w_base
    } else {
        1.0
    };
    let s_h = if rows_h_base > 0.0 {
        avail_h / rows_h_base
    } else {
        1.0
    };
    let s = s_w.min(s_h).max(0.0);

    let desc_w = DESC_W_BASE * 0.8 * s;
    let side_w = SIDE_W_BASE * s;
    let gap = SIDE_GAP_BASE * s;

    let content_center_x = content_left + avail_w * 0.5;
    let first_row_y = content_top + FIRST_ROW_TOP_MARGIN_PX + TABLE_TOP_EXTRA_PX;

    let desc_x = content_center_x - desc_w * 0.5;
    let p1_side_x = desc_x - gap - side_w;
    let p2_side_x = desc_x + desc_w + gap;

    // Scrolling window (like PlayerOptions): only VISIBLE_ROWS rows shown.
    let mapping_rows = mapping_row_count(state.runtime.game);
    let total = total_rows(state.runtime.game);
    let anchor_row: usize = 4;
    let max_offset = total.saturating_sub(VISIBLE_ROWS);
    let offset_rows = if total <= VISIBLE_ROWS {
        0
    } else {
        state
            .selected_row
            .saturating_sub(anchor_row)
            .min(max_offset)
    };

    // Description height should end at the last visible mapping row (not including Exit).
    let mut visible_mapping_rows = 0_usize;
    for i_vis in 0..VISIBLE_ROWS {
        let row_idx = offset_rows + i_vis;
        if row_idx >= mapping_rows {
            break;
        }
        visible_mapping_rows += 1;
    }
    let desc_rows_h_base = if visible_mapping_rows == 0 {
        0.0
    } else {
        (visible_mapping_rows as f32).mul_add(
            ROW_H,
            ((visible_mapping_rows.saturating_sub(1)) as f32) * ROW_GAP,
        )
    };
    let desc_h = desc_rows_h_base * s;

    // Description box (center) – height matched to visible mapping rows only.
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(desc_x, first_row_y):
        zoomto(desc_w, desc_h):
        diffuse(col_active_bg[0], col_active_bg[1], col_active_bg[2], col_active_bg[3])
    ));

    // Description content: per-row labels aligned with mapping rows.
    {
        let labels_center_x = desc_x + desc_w * 0.5;
        for i_vis in 0..VISIBLE_ROWS {
            let row_idx = offset_rows + i_vis;
            if row_idx >= mapping_rows {
                break;
            }
            let row_center_y = (0.5 * ROW_H).mul_add(
                s,
                ((i_vis as f32) * (ROW_H + ROW_GAP)).mul_add(s, first_row_y),
            );
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(labels_center_x, row_center_y):
                zoom(DESC_BODY_ZOOM):
                diffuse(1.0, 1.0, 1.0, 1.0):
                font("miso"): settext(mapping_label(state.runtime.game, row_idx)):
                horizalign(center)
            ));
        }
    }

    // Side columns: three columns per side (Primary, Secondary, Default).
    let col_w = side_w / 3.0;
    let value_zoom = 0.9_f32;

    // Wendy-style column headers above each side's three columns.
    // First line: "Player 1"/"Player 2" centered over each side.
    // Second line: "Primary"/"Secondary"/"Default" per column.
    let header_sub_y = COLUMN_HEADER_OFFSET_PX.mul_add(-s, first_row_y);
    let header_main_y = PLAYER_HEADER_GAP_PX.mul_add(-s, header_sub_y);
    let p1_primary_x = p1_side_x + col_w * 0.5;
    let p1_secondary_x = p1_side_x + col_w * 1.5;
    let p1_default_x = p1_side_x + col_w * 2.5;
    let p2_primary_x = p2_side_x + col_w * 0.5;
    let p2_secondary_x = p2_side_x + col_w * 1.5;
    let p2_default_x = p2_side_x + col_w * 2.5;

    let header_zoom = 0.25_f32;
    let header_main_zoom = 0.65_f32;
    let p1_center_x = p1_side_x + side_w * 0.5;
    let p2_center_x = p2_side_x + side_w * 0.5;

    // Helper for computing the cursor center X for a given row index and slot.
    let slot_center_x_for_row = |row_idx: usize, slot: ActiveSlot| -> f32 {
        if row_idx >= total {
            content_center_x
        } else if row_idx == mapping_rows {
            // Exit row always uses the centered Exit label.
            content_center_x
        } else {
            match slot {
                ActiveSlot::P1Primary => p1_primary_x,
                ActiveSlot::P1Secondary => p1_secondary_x,
                ActiveSlot::P2Primary => p2_primary_x,
                ActiveSlot::P2Secondary => p2_secondary_x,
            }
        }
    };

    // Top line: Player labels (Wendy, white).
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p1_center_x, header_main_y):
        zoom(header_main_zoom):
        diffuse(1.0, 1.0, 1.0, 1.0):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("OptionsInput", "SmxSinglePadPlayerP1")):
        horizalign(center)
    ));
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p2_center_x, header_main_y):
        zoom(header_main_zoom):
        diffuse(1.0, 1.0, 1.0, 1.0):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("OptionsInput", "SmxSinglePadPlayerP2")):
        horizalign(center)
    ));

    // Column headers: Primary / Secondary / Default in decorative Wendy color.
    let mut header_dec = color::decorative_rgba(state.active_color_index);
    header_dec[3] = 1.0;

    // P1 headers
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p1_primary_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Mappings", "Primary")):
        horizalign(center)
    ));
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p1_secondary_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Mappings", "Secondary")):
        horizalign(center)
    ));
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p1_default_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Common", "Default")):
        horizalign(center)
    ));

    // P2 headers
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p2_primary_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Mappings", "Primary")):
        horizalign(center)
    ));
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p2_secondary_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Mappings", "Secondary")):
        horizalign(center)
    ));
    actors.push(act!(text:
        align(0.5, 0.5):
        xy(p2_default_x, header_sub_y):
        zoom(header_zoom):
        diffuse(header_dec[0], header_dec[1], header_dec[2], header_dec[3]):
        font(machine_font_key(state.runtime.machine_font, FontRole::Header)): settext(crate::i18n::tr("Common", "Default")):
        horizalign(center)
    ));

    for i_vis in 0..VISIBLE_ROWS {
        let row_idx = offset_rows + i_vis;
        if row_idx >= total {
            break;
        }

        let is_exit = row_idx == total - 1;
        let row_y = ((i_vis as f32) * (ROW_H + ROW_GAP)).mul_add(s, first_row_y);
        let row_mid_y = (0.5 * ROW_H).mul_add(s, row_y);
        let is_active = row_idx == state.selected_row;

        if !is_exit && row_idx >= mapping_rows {
            continue;
        }
        let show_mapping_row = !is_exit;

        if show_mapping_row {
            let bg = if is_active {
                col_active_bg
            } else {
                col_inactive_bg
            };

            // Row backgrounds for P1 and P2 sides.
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(p1_side_x, row_y):
                zoomto(side_w, ROW_H * s):
                diffuse(bg[0], bg[1], bg[2], bg[3])
            ));
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(p2_side_x, row_y):
                zoomto(side_w, ROW_H * s):
                diffuse(bg[0], bg[1], bg[2], bg[3])
            ));

            // Label-style default columns (third column on each side).
            let default_bg_color = [0.0, 0.0, 0.0, 0.25];
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(2.0f32.mul_add(col_w, p1_side_x), row_y):
                zoomto(col_w, ROW_H * s):
                diffuse(default_bg_color[0], default_bg_color[1], default_bg_color[2], default_bg_color[3])
            ));
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(2.0f32.mul_add(col_w, p2_side_x), row_y):
                zoomto(col_w, ROW_H * s):
                diffuse(default_bg_color[0], default_bg_color[1], default_bg_color[2], default_bg_color[3])
            ));

            let row_text = &state.mapping_text.rows[row_idx];
            let active_value_color = if is_active { col_white } else { col_gray };

            // Heartbeat-style pulse for the slot currently being captured.
            let pulse_opt = if state.capture_active && state.capture_row == Some(row_idx) {
                let t = state.capture_pulse_t.sin().mul_add(0.5, 0.5);
                Some(t.clamp(0.0, 1.0))
            } else {
                None
            };

            let (p1_primary_zoom, p1_primary_color) = slot_pulse_zoom_and_color(
                pulse_opt,
                state.capture_slot,
                ActiveSlot::P1Primary,
                value_zoom,
                active_value_color,
                col_white,
            );
            let (p1_secondary_zoom, p1_secondary_color) = slot_pulse_zoom_and_color(
                pulse_opt,
                state.capture_slot,
                ActiveSlot::P1Secondary,
                value_zoom,
                active_value_color,
                col_white,
            );
            let (p2_primary_zoom, p2_primary_color) = slot_pulse_zoom_and_color(
                pulse_opt,
                state.capture_slot,
                ActiveSlot::P2Primary,
                value_zoom,
                active_value_color,
                col_white,
            );
            let (p2_secondary_zoom, p2_secondary_color) = slot_pulse_zoom_and_color(
                pulse_opt,
                state.capture_slot,
                ActiveSlot::P2Secondary,
                value_zoom,
                active_value_color,
                col_white,
            );

            // P1 columns: Primary, Secondary, Default.
            // P1 primary / secondary (editable).
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p1_primary_x, row_mid_y):
                zoom(p1_primary_zoom):
                diffuse(p1_primary_color[0], p1_primary_color[1], p1_primary_color[2], p1_primary_color[3]):
                font("miso"):
                settext(row_text.p1_primary.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p1_secondary_x, row_mid_y):
                zoom(p1_secondary_zoom):
                diffuse(p1_secondary_color[0], p1_secondary_color[1], p1_secondary_color[2], p1_secondary_color[3]):
                font("miso"):
                settext(row_text.p1_secondary.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));

            // P1 default (non-selectable).
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p1_default_x, row_mid_y):
                zoom(value_zoom):
                diffuse(col_white[0], col_white[1], col_white[2], col_white[3]):
                font("miso"):
                settext(row_text.p1_default.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));

            // P2 primary / secondary (editable).
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p2_primary_x, row_mid_y):
                zoom(p2_primary_zoom):
                diffuse(p2_primary_color[0], p2_primary_color[1], p2_primary_color[2], p2_primary_color[3]):
                font("miso"):
                settext(row_text.p2_primary.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p2_secondary_x, row_mid_y):
                zoom(p2_secondary_zoom):
                diffuse(p2_secondary_color[0], p2_secondary_color[1], p2_secondary_color[2], p2_secondary_color[3]):
                font("miso"):
                settext(row_text.p2_secondary.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));

            // P2 default (non-selectable).
            actors.push(act!(text:
                align(0.5, 0.5):
                xy(p2_default_x, row_mid_y):
                zoom(value_zoom):
                diffuse(col_white[0], col_white[1], col_white[2], col_white[3]):
                font("miso"):
                settext(row_text.p2_default.clone()):
                maxwidth(col_w * 0.8):
                horizalign(center)
            ));

            // Selection ring around active slot.
            if is_active {
                let center_x_target = slot_center_x_for_row(row_idx, state.active_slot);
                let mut center_x = center_x_target;
                let mut center_y = row_mid_y;

                // Base ring size (current fixed behavior) – used as an upper bound
                // so the cursor never grows larger than the existing standard.
                let base_ring_w = col_w * 0.9;
                let base_ring_h = ROW_H * s * 0.9;

                // Measure the active slot's text and adapt the ring size to it,
                // clamped so it never exceeds the base size.
                let (active_text, active_zoom) = match state.active_slot {
                    ActiveSlot::P1Primary => (row_text.p1_primary.as_str(), p1_primary_zoom),
                    ActiveSlot::P1Secondary => (row_text.p1_secondary.as_str(), p1_secondary_zoom),
                    ActiveSlot::P2Primary => (row_text.p2_primary.as_str(), p2_primary_zoom),
                    ActiveSlot::P2Secondary => (row_text.p2_secondary.as_str(), p2_secondary_zoom),
                };
                let ring_text_zoom = if state.capture_active {
                    value_zoom
                } else {
                    active_zoom
                };

                let border_w = widescale(2.0, 2.5);
                let mut ring_w = base_ring_w;
                let mut ring_h = base_ring_h;

                asset_manager.with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |metrics_font| {
                        let mut text_w =
                            font::measure_line_width_logical(metrics_font, active_text, all_fonts)
                                as f32;
                        if !text_w.is_finite() || text_w <= 0.0 {
                            text_w = 1.0;
                        }
                        let text_h = (metrics_font.height as f32).max(1.0);
                        let draw_w = text_w * ring_text_zoom;
                        let draw_h = text_h * ring_text_zoom;

                        let pad_y = widescale(6.0, 8.0);
                        let min_pad_x = widescale(2.0, 3.0);
                        let max_pad_x = widescale(22.0, 28.0);
                        let width_ref = widescale(180.0, 220.0);
                        let t = (draw_w / width_ref).clamp(0.0, 1.0);
                        let mut pad_x = (max_pad_x - min_pad_x).mul_add(t, min_pad_x);
                        // Ensure the ring does not invade adjacent inline column space.
                        let max_pad_by_spacing = (INLINE_SPACING - border_w).max(min_pad_x);
                        if pad_x > max_pad_by_spacing {
                            pad_x = max_pad_by_spacing;
                        }

                        let desired_w = draw_w + pad_x * 2.0;
                        let desired_h = draw_h + pad_y * 2.0;
                        ring_w = desired_w.min(base_ring_w);
                        ring_h = desired_h.min(base_ring_h);
                    });
                });

                // Vertical + (optional) diagonal tween between rows.
                if state.cursor_row_anim_t < 1.0 {
                    if let Some(from_row) = state.cursor_row_anim_from_row {
                        let t = ease_out_cubic(state.cursor_row_anim_t);
                        let from_x = slot_center_x_for_row(from_row, state.active_slot);
                        let from_y = state.cursor_row_anim_from_y;
                        center_x = (center_x_target - from_x).mul_add(t, from_x);
                        center_y = (row_mid_y - from_y).mul_add(t, from_y);
                    }
                } else if state.slot_anim_t < 1.0 {
                    // Horizontal tween within the current row when changing slots.
                    let t = ease_out_cubic(state.slot_anim_t);
                    let from_x = slot_center_x_for_row(row_idx, state.slot_anim_from);
                    let to_x = slot_center_x_for_row(row_idx, state.slot_anim_to);
                    center_x = (to_x - from_x).mul_add(t, from_x);
                }

                let left = center_x - ring_w * 0.5;
                let right = center_x + ring_w * 0.5;
                let top = center_y - ring_h * 0.5;
                let bottom = center_y + ring_h * 0.5;
                let mut ring_color = color::decorative_rgba(state.active_color_index);
                ring_color[3] = 1.0;

                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(center_x, top + border_w * 0.5):
                    zoomto(ring_w, border_w):
                    diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                    z(101)
                ));
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(center_x, bottom - border_w * 0.5):
                    zoomto(ring_w, border_w):
                    diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                    z(101)
                ));
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(left + border_w * 0.5, center_y):
                    zoomto(border_w, ring_h):
                    diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                    z(101)
                ));
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(right - border_w * 0.5, center_y):
                    zoomto(border_w, ring_h):
                    diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                    z(101)
                ));
            }
        } else {
            // Exit row: full-width background across the content area and centered text,
            // similar in spirit to PlayerOptions.
            let exit_label = "Exit";
            let exit_y = row_mid_y;
            let choice_color = if is_active { col_white } else { col_gray };
            let exit_center_x = content_center_x;

            // Full-width background from content_left to content_right.
            let exit_row_left = content_left;
            let exit_row_width = (content_right - content_left).max(0.0);
            let exit_bg = if is_active {
                col_active_bg
            } else {
                col_inactive_bg
            };
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(exit_row_left, row_y):
                zoomto(exit_row_width, ROW_H * s):
                diffuse(exit_bg[0], exit_bg[1], exit_bg[2], exit_bg[3])
            ));

            actors.push(act!(text:
                align(0.5, 0.5):
                xy(exit_center_x, exit_y):
                zoom(0.835):
                diffuse(choice_color[0], choice_color[1], choice_color[2], choice_color[3]):
                font("miso"):
                settext(exit_label):
                horizalign(center)
            ));

            if is_active {
                let value_zoom = 0.835_f32;
                asset_manager.with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |metrics_font| {
                        let mut text_w =
                            font::measure_line_width_logical(metrics_font, exit_label, all_fonts)
                                as f32;
                        if !text_w.is_finite() || text_w <= 0.0 {
                            text_w = 1.0;
                        }
                        let text_h = (metrics_font.height as f32).max(1.0) * value_zoom;
                        let draw_w = text_w * value_zoom;
                        let draw_h = text_h;

                        let pad_y = widescale(6.0, 8.0);
                        let min_pad_x = widescale(2.0, 3.0);
                        let max_pad_x = widescale(22.0, 28.0);
                        let width_ref = widescale(180.0, 220.0);
                        let mut size_t = draw_w / width_ref;
                        if !size_t.is_finite() {
                            size_t = 0.0;
                        }
                        size_t = size_t.clamp(0.0, 1.0);
                        let mut pad_x = (max_pad_x - min_pad_x).mul_add(size_t, min_pad_x);
                        let border_w = widescale(2.0, 2.5);
                        let max_pad_by_spacing = (INLINE_SPACING - border_w).max(min_pad_x);
                        if pad_x > max_pad_by_spacing {
                            pad_x = max_pad_by_spacing;
                        }
                        let mut ring_w = draw_w + pad_x * 2.0;
                        let mut ring_h = draw_h + pad_y * 2.0;

                        let mut center_x = exit_center_x;
                        let mut center_y = exit_y;

                        // Diagonal tween from the previous row's cursor center
                        // (mapping slot or the previous Exit) to this Exit row.
                        if state.cursor_row_anim_t < 1.0
                            && let Some(from_row) = state.cursor_row_anim_from_row
                        {
                            let t = ease_out_cubic(state.cursor_row_anim_t);
                            let from_x = slot_center_x_for_row(from_row, state.active_slot);
                            let from_y = state.cursor_row_anim_from_y;
                            center_x = (exit_center_x - from_x).mul_add(t, from_x);
                            center_y = (exit_y - from_y).mul_add(t, from_y);

                            // Interpolate ring size from a mapping-sized
                            // cursor to the Exit-sized cursor.
                            let ring_w_from = col_w * 0.9;
                            let ring_h_from = ROW_H * s * 0.9;
                            let tsize = t;
                            ring_w = (ring_w - ring_w_from).mul_add(tsize, ring_w_from);
                            ring_h = (ring_h - ring_h_from).mul_add(tsize, ring_h_from);
                        }

                        let left = center_x - ring_w * 0.5;
                        let right = center_x + ring_w * 0.5;
                        let top = center_y - ring_h * 0.5;
                        let bottom = center_y + ring_h * 0.5;
                        let mut ring_color = color::decorative_rgba(state.active_color_index);
                        ring_color[3] = 1.0;

                        actors.push(act!(quad:
                            align(0.5, 0.5):
                            xy(center_x, top + border_w * 0.5):
                            zoomto(ring_w, border_w):
                            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                            z(101)
                        ));
                        actors.push(act!(quad:
                            align(0.5, 0.5):
                            xy(center_x, bottom - border_w * 0.5):
                            zoomto(ring_w, border_w):
                            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                            z(101)
                        ));
                        actors.push(act!(quad:
                            align(0.5, 0.5):
                            xy(left + border_w * 0.5, center_y):
                            zoomto(border_w, ring_h):
                            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                            z(101)
                        ));
                        actors.push(act!(quad:
                            align(0.5, 0.5):
                            xy(right - border_w * 0.5, center_y):
                            zoomto(border_w, ring_h):
                            diffuse(ring_color[0], ring_color[1], ring_color[2], ring_color[3]):
                            z(101)
                        ));
                    });
                });
            }
        }
    }

    let combined_alpha = alpha_multiplier;
    for actor in &mut actors[ui_start..] {
        actor.mul_alpha(combined_alpha);
    }
}

pub fn get_actors(
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(256);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        alpha_multiplier,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

