use super::*;

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );
    push_content(actors, state, false);
}

pub fn get_actors(state: &State) -> Vec<Actor> {
    let mut actors = Vec::new();
    push_actors(
        &mut actors,
        state,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

/// Render the title, pads/messages, and instructions without a background.
/// `as_overlay` adjusts z-order and the footer hints for the Song Select overlay.
pub fn push_content(actors: &mut Vec<Actor>, state: &State, as_overlay: bool) {
    actors.reserve(160);
    let theme = theme(state.active_color_index);
    // As an overlay we draw above Song Select; as a screen we start near 0.
    let zb = if as_overlay { 1450.0 } else { 0.0 };

    let advanced_pad = state.advanced.and_then(|dev| pad_index(state, dev));
    let title = if advanced_pad.is_some() {
        "CONFIGURE PADS  -  ADVANCED"
    } else {
        "CONFIGURE PADS"
    };
    actors.push(act!(text:
        font("miso"):
        settext(crate::i18n::tr_ui(&title)):
        align(0.5, 0.0):
        xy(screen_center_x(), 36.0):
        zoom(1.2):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95):
        z(20.0 + zb)
    ));

    if !state.fsr_enabled {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "Disabled")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() - 16.0):
            zoom(1.0):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.9):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "EnableHint")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() + 14.0):
            zoom(0.7):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.8):
            z(20.0 + zb)
        ));
        push_footer(
            actors,
            Footer::Simple {
                as_overlay,
                advanced_available: false,
                save_available: false,
                threshold_lock: None,
            },
            zb,
        );
        return;
    }

    if state.pads.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "NoPads")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(1.0):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.85):
            z(20.0 + zb)
        ));
        push_footer(
            actors,
            Footer::Simple {
                as_overlay,
                advanced_available: false,
                save_available: false,
                threshold_lock: None,
            },
            zb,
        );
        return;
    }

    // While DeadSync manages pad config, direct edits on the standalone screen are
    // transient (re-applied on launch / profile / pad change). Caption the screen to
    // send the user to the persistent path. The Song Select overlay has its own
    // save/profile flow (`!as_overlay`); the Advanced view's top area is too packed
    // to fit this without clipping the pad name, and you always reach Advanced from
    // the simple view anyway, so only caption the simple view (`advanced_pad.is_none()`).
    if !as_overlay
        && state.managed_active
        && advanced_pad.is_none()
        && selected_device(state).is_some_and(|device| device.backend == BackendKind::Smx)
    {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "TemporaryEdits")):
            align(0.5, 0.0):
            xy(screen_center_x(), 58.0):
            zoom(0.66):
            horizalign(center):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "SaveProfilesHint")):
            align(0.5, 0.0):
            xy(screen_center_x(), 76.0):
            zoom(0.62):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.8):
            z(20.0 + zb)
        ));
    }

    if state.profiles_mode {
        build_profiles(actors, state, &theme, zb);
    } else if let Some(pad_idx) = advanced_pad {
        build_advanced(actors, state, pad_idx, &theme, zb);
    } else {
        build_simple(actors, state, &theme, as_overlay, zb);
    }
    if let Some(draft) = &state.saving {
        push_save_box(actors, state, draft, zb);
    }
    host::push_controls(actors, state, zb);
}

pub fn build_content(state: &State, as_overlay: bool) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(160);
    push_content(&mut actors, state, as_overlay);
    actors
}

/// The "Profiles" management list: the cursor pad's saved configs with Apply /
/// Set default / Rename / Delete actions.
pub(super) fn build_profiles(actors: &mut Vec<Actor>, state: &State, theme: &Theme, zb: f32) {
    let cx = screen_center_x();
    let pad_name = selected_device(state)
        .and_then(|dev| state.pads.iter().find(|p| p.device_id == dev))
        .map_or("", |p| p.device_name.as_ref());
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr_fmt("PadConfig", "ProfilesTitle", &[("pad_name", pad_name)])): align(0.5, 0.0):
        xy(cx, 84.0): zoom(0.95): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95): z(20.0 + zb)
    ));

    let row_h = 34.0;
    let rows = state.profiles.len() + 1;
    let top = (rows as f32 * row_h).mul_add(-0.5, screen_center_y()) - 8.0;
    for row in 0..rows {
        let y = (row as f32).mul_add(row_h, top);
        let selected = state.profiles_sel == row;
        if selected {
            // push_quad is top-anchored; center it on the row's text baseline (y).
            let qh = row_h - 6.0;
            push_quad(
                actors,
                cx,
                y - qh * 0.5,
                540.0,
                qh,
                with_alpha(theme.frame, 0.30),
                9.0 + zb,
            );
        }
        let (label, color) = if row == 0 {
            (crate::i18n::tr("PadConfig", "SaveNew").to_string(), ON_TEXT)
        } else {
            let e = &state.profiles[row - 1];
            // `* ` marks the active (applied) config; `(default)` is independent
            // so a config that is both reads e.g. "* Soft   (default)".
            let mut label = String::new();
            if e.is_active {
                label.push_str("* ");
            }
            label.push_str(&e.name);
            if e.is_default {
                label.push_str(&crate::i18n::tr("PadConfig", "DefaultTag"));
            }
            // The active config is tinted even when the cursor is elsewhere.
            let color = if selected {
                SELECTED_TEXT
            } else if e.is_active {
                ON_TEXT
            } else {
                [1.0, 1.0, 1.0, 0.9]
            };
            (label, color)
        };
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.5):
            xy(cx, y): zoom(0.85): horizalign(center):
            diffuse(color[0], color[1], color[2], color[3]): z(12.0 + zb)
        ));
    }

    // Footer hints (vary with the cursor row + delete-arm state).
    let bottom = screen_height();
    let line = |actors: &mut Vec<Actor>, text: String, y: f32, color: [f32; 4]| {
        actors.push(act!(text:
            font("miso"): settext(text): align(0.5, 0.5):
            xy(cx, y): zoom(0.7): horizalign(center):
            diffuse(color[0], color[1], color[2], color[3]): z(20.0 + zb)
        ));
    };
    line(
        actors,
        crate::i18n::tr("PadConfig", "SelectHint").to_string(),
        bottom - 94.0,
        [1.0, 1.0, 1.0, 0.85],
    );
    if state.profiles_sel == 0 {
        line(
            actors,
            crate::i18n::tr("PadConfig", "NameSaveHint").to_string(),
            bottom - 70.0,
            [1.0, 1.0, 1.0, 0.85],
        );
    } else if state.delete_armed {
        // One line: orange warning + a normal-colored &BACK; glyph. A glyph
        // inherits its actor's diffuse, so split into two actors that meet at the
        // center — orange text right-anchored, gray "&BACK; to cancel" left-anchored.
        let y = bottom - 70.0;
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("PadConfig", "ConfirmDeleteHint")):
            align(1.0, 0.5): xy(cx, y): zoom(0.7): horizalign(right):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("PadConfig", "CancelHint")):
            align(0.0, 0.5): xy(cx, y): zoom(0.7): horizalign(left):
            diffuse(1.0, 1.0, 1.0, 0.85): z(20.0 + zb)
        ));
    } else {
        line(
            actors,
            crate::i18n::tr("PadConfig", "ActivateHint").to_string(),
            bottom - 70.0,
            [1.0, 1.0, 1.0, 0.85],
        );
        line(
            actors,
            crate::i18n::tr("PadConfig", "ProfileActionsHint").to_string(),
            bottom - 46.0,
            [1.0, 1.0, 1.0, 0.85],
        );
    }
    line(
        actors,
        crate::i18n::tr("PadConfig", "ReturnHint").to_string(),
        bottom - 22.0,
        [1.0, 1.0, 1.0, 0.85],
    );
}

/// Modal name-entry box drawn over the Simple view while saving a pad profile.
pub(super) fn push_save_box(actors: &mut Vec<Actor>, state: &State, draft: &SaveDraft, zb: f32) {
    let cx = screen_center_x();
    let cy = screen_center_y();
    // High z so it sits above everything (overlay base z is ~1450).
    let z = 60.0 + zb;
    // Dim + panel.
    push_quad(
        actors,
        cx,
        cy - 90.0,
        520.0,
        180.0,
        [0.0, 0.0, 0.0, 0.92],
        z,
    );
    let pad_name = selected_device(state)
        .and_then(|dev| state.pads.iter().find(|p| p.device_id == dev))
        .map_or("", |p| p.device_name.as_ref());
    let title = if draft.rename_of.is_some() {
        crate::i18n::tr("PadConfig", "RenameTitle").to_string()
    } else {
        crate::i18n::tr_fmt("PadConfig", "SaveTitle", &[("pad_name", pad_name)]).to_string()
    };
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr_ui(&title)): align(0.5, 0.5):
        xy(cx, cy - 64.0): zoom(0.85): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95): z(z + 1.0)
    ));
    // Name with a blinking-ish caret (static underscore is fine).
    let shown = if draft.name.is_empty() {
        "_".to_owned()
    } else {
        format!("{}_", draft.name)
    };
    actors.push(act!(text:
        font("miso"): settext(shown): align(0.5, 0.5):
        xy(cx, cy - 30.0): zoom(1.0): horizalign(center):
        diffuse(SELECTED_TEXT[0], SELECTED_TEXT[1], SELECTED_TEXT[2], SELECTED_TEXT[3]): z(z + 1.0)
    ));
    let (def_label, def_color) = if draft.set_default {
        (crate::i18n::tr("PadConfig", "DefaultOn"), ON_TEXT)
    } else {
        (crate::i18n::tr("PadConfig", "DefaultOff"), OFF_TEXT)
    };
    actors.push(act!(text:
        font("miso"): settext(def_label): align(0.5, 0.5):
        xy(cx, cy): zoom(0.7): horizalign(center):
        diffuse(def_color[0], def_color[1], def_color[2], def_color[3]): z(z + 1.0)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("PadConfig", "ToggleDefaultHint")): align(0.5, 0.5):
        xy(cx, cy + 28.0): zoom(0.62): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.8): z(z + 1.0)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("PadConfig", "SaveCancelHint")): align(0.5, 0.5):
        xy(cx, cy + 50.0): zoom(0.62): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.8): z(z + 1.0)
    ));
}

// ─── Simple view ─────────────────────────────────────────────────────────────

pub(super) fn button_label_text(label: ButtonLabel) -> TextContent {
    match label {
        ButtonLabel::Named(name) => TextContent::Static(name),
        ButtonLabel::Hid(number) => TextContent::inline_format(format_args!("Button {number}"))
            .expect("a u8 HID button label fits inline text"),
        ButtonLabel::Sensor(number) => {
            TextContent::inline_format(format_args!("Sensor {number}")).unwrap()
        }
        ButtonLabel::Group(number) => {
            TextContent::inline_format(format_args!("Group {number}")).unwrap()
        }
    }
}

pub(super) fn simple_group_width(buttons: usize, bar_w: f32, gap: f32) -> f32 {
    if buttons == 0 {
        return 0.0;
    }
    gap.mul_add(buttons.saturating_sub(1) as f32, bar_w * buttons as f32)
}

pub(super) fn build_simple(actors: &mut Vec<Actor>, state: &State, theme: &Theme, as_overlay: bool, zb: f32) {
    let selected_cursor = selected_slot(state);
    let (visible, page, pages) = paging::simple_page(state);
    paging::push_page_indicator(actors, page, pages, 76.0, zb);
    let natural_panel_widths: SmallVec<[f32; 4]> = visible
        .iter()
        .map(|(_, range)| {
            PANEL_PAD_X.mul_add(2.0, simple_group_width(range.len(), BAR_WIDTH, BAR_GAP))
        })
        .collect();
    let natural_w = PAD_GAP.mul_add(
        visible.len().saturating_sub(1) as f32,
        natural_panel_widths.iter().sum::<f32>(),
    );
    let scale = (SCREEN_PAD_X.mul_add(-2.0, screen_width()) / natural_w.max(1.0)).min(1.0);
    let bar_w = BAR_WIDTH * scale;
    let bar_gap = BAR_GAP * scale;
    let pad_gap = PAD_GAP * scale;
    let panel_pad = PANEL_PAD_X * scale;
    let label_zoom = scale.clamp(0.45, 1.0);
    let panel_widths: SmallVec<[f32; 4]> = visible
        .iter()
        .map(|(_, range)| simple_group_width(range.len(), bar_w, bar_gap) + panel_pad * 2.0)
        .collect();
    let total_w =
        panel_widths.iter().sum::<f32>() + pad_gap * visible.len().saturating_sub(1) as f32;
    let panel_h = BAR_HEIGHT + 140.0;
    // Nudge up so the 4-line footer ("...Select Panel") never clips the boxes.
    let top_y = screen_center_y() - panel_h * 0.5 - 14.0;
    let mut panel_left = screen_center_x() - total_w * 0.5;

    for (visible_index, (pad_idx, range)) in visible.iter().enumerate() {
        let pad_idx = *pad_idx;
        let pad = &state.pads[pad_idx];
        let panel_w = panel_widths[visible_index];
        let panel_cx = panel_w.mul_add(0.5, panel_left);
        push_frame(
            actors,
            panel_cx,
            top_y,
            panel_w,
            panel_h,
            theme.frame,
            10.0 + zb,
        );
        actors.push(act!(text:
            font("miso"):
            settext(pad.device_name.clone()):
            align(0.5, 0.0):
            xy(panel_cx, top_y + 14.0):
            zoom(0.82):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.9):
            z(12.0 + zb)
        ));

        if selected_cursor.is_some_and(|slot| slot.pad == pad_idx) {
            paging::push_status(actors, pad, screen_center_x(), screen_height() - 117.0, zb);
        }

        let track_y = top_y + 84.0;
        let group_w = simple_group_width(range.len(), bar_w, bar_gap);
        let left = panel_cx - group_w * 0.5 + bar_w * 0.5;
        for (visible_button, btn_idx) in range.clone().enumerate() {
            let button = &pad.buttons[btn_idx];
            let x = (visible_button as f32).mul_add(bar_w + bar_gap, left);
            // The focused threshold of this button, if the cursor is on it
            // (dual-threshold buttons hold two cursor stops).
            let focused_kind = selected_cursor
                .filter(|s| s.pad == pad_idx && s.button == btn_idx)
                .map(|s| s.kind);
            let selected = focused_kind.is_some();
            let curve = button.value_curve;
            if let Some(live_release) = button.release_threshold {
                // Load cells: four corner readings (numbered) sharing the
                // panel's press/release threshold pair (pending edits are
                // queued as a pair, so both values come from one lookup).
                let (press, release) = pending_threshold_pair(state, pad.device_id, btn_idx)
                    .unwrap_or((button.aggregate_threshold, live_release));
                push_value_cluster(
                    actors,
                    x,
                    track_y,
                    bar_w,
                    label_zoom,
                    button_label_text(button.label),
                    &button.sensors,
                    ClusterThresholds {
                        press_label: TextContent::inline_u16(press),
                        press_norm: curve.normalize(press),
                        release: Some((TextContent::inline_u16(release), curve.normalize(release))),
                        focused: focused_kind,
                        lock_off: state.threshold_lock_off,
                    },
                    button.active,
                    theme,
                    11.0 + zb,
                );
                continue;
            }
            // Single-threshold buttons: a pending whole-button edit shows one
            // value; otherwise show the live per-sensor range ("200-230") so
            // Advanced edits are visible here, with faded ghost lines at the
            // divergent per-sensor thresholds.
            let mut ghost_norms = SmallVec::<[f32; 4]>::new();
            let (threshold_label, threshold_norm) =
                if let Some(v) = pending_simple_threshold(state, pad.device_id, btn_idx) {
                    (TextContent::inline_u16(v), curve.normalize(v))
                } else {
                    let (mn, mx) = sensor_threshold_range(button);
                    let label = if mn == mx {
                        TextContent::inline_u16(mx)
                    } else {
                        ghost_norms = divergent_sensor_threshold_norms(button);
                        threshold_text(mn, mx)
                    };
                    (label, curve.normalize(mx))
                };
            if pad.simple_per_sensor_bars {
                // Per-sensor bars without a separate release threshold.
                push_value_cluster(
                    actors,
                    x,
                    track_y,
                    bar_w,
                    label_zoom,
                    button_label_text(button.label),
                    &button.sensors,
                    ClusterThresholds {
                        press_label: threshold_label,
                        press_norm: threshold_norm,
                        release: None,
                        focused: focused_kind,
                        lock_off: state.threshold_lock_off,
                    },
                    button.active,
                    theme,
                    11.0 + zb,
                );
            } else {
                // A panel with every sensor disabled in Advanced reads as off.
                let disabled =
                    !button.sensors.is_empty() && button.sensors.iter().all(|s| !s.enabled);
                push_bar(
                    actors,
                    button_label_text(button.label),
                    bar_w,
                    label_zoom,
                    button.aggregate_value,
                    curve.normalize(button.aggregate_value),
                    threshold_label,
                    threshold_norm,
                    &ghost_norms,
                    button.active,
                    disabled,
                    x,
                    track_y,
                    theme,
                    selected,
                    11.0 + zb,
                );
            }
        }
        panel_left += panel_w + pad_gap;
    }

    let selected_pad = selected_cursor.and_then(|s| state.pads.get(s.pad));
    let advanced_available = selected_pad.is_some_and(|p| p.supports_advanced);
    // Cursor on a load-cell pad: Start toggles the press/release lock instead.
    let threshold_lock = selected_pad
        .filter(|p| !p.supports_advanced && pad_has_release(p))
        .map(|_| !state.threshold_lock_off);
    push_footer(
        actors,
        Footer::Simple {
            as_overlay,
            advanced_available,
            save_available: state.save_available,
            threshold_lock,
        },
        zb,
    );
}

// ─── Advanced view ───────────────────────────────────────────────────────────

pub(super) fn build_advanced(actors: &mut Vec<Actor>, state: &State, pad_idx: usize, theme: &Theme, zb: f32) {
    let pad = &state.pads[pad_idx];
    let device = pad.device_id;
    let targets = advanced_targets(state);
    let focused = targets.get(state.adv_sel).copied();
    let (visible, page, pages) =
        paging::advanced_page(pad, focused, screen_width() - SCREEN_PAD_X * 2.0);
    paging::push_page_indicator(actors, page, pages, 88.0, zb);
    paging::push_status(actors, pad, screen_center_x(), screen_height() - 117.0, zb);

    actors.push(act!(text:
        font("miso"):
        settext(pad.device_name.clone()):
        align(0.5, 0.0):
        xy(screen_center_x(), 66.0):
        zoom(0.9):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.92):
        z(20.0 + zb)
    ));

    // Total width across the (variable-width) button groups.
    let group_widths: SmallVec<[f32; 16]> = visible
        .iter()
        .map(|(_, range)| group_width(range.len()))
        .collect();
    let gaps = visible.len().saturating_sub(1);
    let bars_w = group_widths.iter().sum::<f32>();
    let group_gap = if gaps == 0 {
        0.0
    } else {
        ADV_GROUP_GAP
            .min(((SCREEN_PAD_X.mul_add(-2.0, screen_width()) - bars_w) / gaps as f32).max(8.0))
    };
    let total_w = bars_w + group_gap * gaps as f32;
    let mut group_left = screen_center_x() - total_w * 0.5;
    let top_y = ADV_TOP_Y;

    for (visible_index, (btn_idx, range)) in visible.iter().enumerate() {
        let btn_idx = *btn_idx;
        let button = &pad.buttons[btn_idx];
        let gw = group_widths[visible_index];
        let group_cx = gw.mul_add(0.5, group_left);
        // Button label above its sensor group.
        actors.push(act!(text:
            font("miso"):
            settext(button_label_text(button.label)):
            align(0.5, 1.0):
            xy(group_cx, top_y - 22.0):
            zoom(0.95):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.95):
            z(22.0 + zb)
        ));

        for (visible_sensor, s) in range.clone().enumerate() {
            let sensor = &button.sensors[s];
            let x = (visible_sensor as f32)
                .mul_add(ADV_BAR_W + ADV_BAR_GAP, ADV_BAR_W.mul_add(0.5, group_left));
            let fw = sensor.firmware_index;
            let pending = current_sensor_threshold(state, device, btn_idx, fw);
            let (threshold, threshold_norm) =
                sensor_threshold_view(sensor, button.value_curve, pending);
            let enabled = current_sensor_enabled(state, device, btn_idx, fw, sensor.enabled);
            let is_focused = matches!(focused, Some(AdvTarget::Sensor { button, sensor } | AdvTarget::SensorRelease { button, sensor }) if button==btn_idx && sensor==s);
            let bar_label = sensor.label.map_or_else(
                || sensor_index_text(sensor.firmware_index),
                TextContent::Static,
            );
            push_sensor_bar(
                actors,
                x,
                top_y,
                bar_label,
                sensor.raw_value,
                sensor.value_norm,
                sensor.active && enabled,
                threshold,
                threshold_norm,
                enabled,
                pad.supports_sensor_toggle,
                is_focused,
                theme,
                23.0 + zb,
            );
            host::push_release_line(
                actors,
                state,
                device,
                btn_idx,
                sensor,
                x,
                top_y,
                button.value_curve,
                focused
                    == Some(AdvTarget::SensorRelease {
                        button: btn_idx,
                        sensor: s,
                    }),
                zb,
            );
        }
        group_left += gw + group_gap;
    }

    // Extra Advanced section (pad-level), anchored just above the footer so it
    // doesn't leave a big gap under the sensor grid.
    let mut ey = screen_height() - 150.0;
    if pad.auto_recalibration.is_some() || pad.debounce_micros.is_some() {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "AdvancedWarning")):
            align(0.5, 0.5):
            xy(screen_center_x(), ey):
            zoom(0.62):
            horizalign(center):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(22.0 + zb)
        ));
        ey += 26.0;
    }
    if pad.auto_recalibration.is_some() {
        let on = current_auto_recal(state, device, pad.auto_recalibration.unwrap_or(true));
        let focused_here = focused == Some(AdvTarget::AutoRecal);
        push_setting_row(
            actors,
            crate::i18n::tr("PadConfig", "AutoRecalibration"),
            TextContent::Shared(crate::i18n::tr("Common", if on { "On" } else { "Off" })),
            on,
            focused_here,
            ey,
            zb,
        );
        ey += 24.0;
    }
    if pad.debounce_micros.is_some() {
        let us = current_debounce(
            state,
            device,
            pad.debounce_micros.unwrap_or(DEBOUNCE_DEFAULT_US),
        );
        let focused_here = focused == Some(AdvTarget::Debounce);
        push_setting_row(
            actors,
            crate::i18n::tr("PadConfig", "DebounceLabel"),
            format_ms_text(us),
            true,
            focused_here,
            ey,
            zb,
        );
    }

    push_footer(
        actors,
        Footer::Advanced {
            supports_toggle: pad.supports_sensor_toggle,
            save_available: state.save_available,
        },
        zb,
    );
}

pub(super) fn sensor_threshold_view(
    sensor: &SensorView,
    curve: ValueCurve,
    pending: Option<u16>,
) -> (u16, f32) {
    pending.map_or((sensor.raw_threshold, sensor.threshold_norm), |value| {
        (value, curve.normalize(value))
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_sensor_bar(
    actors: &mut Vec<Actor>,
    x: f32,
    y: f32,
    sensor_label: TextContent,
    raw_value: u16,
    value_norm: f32,
    active: bool,
    raw_threshold: u16,
    threshold_norm: f32,
    enabled: bool,
    supports_toggle: bool,
    selected: bool,
    theme: &Theme,
    z: f32,
) {
    let value_norm = value_norm.clamp(0.0, 1.0);
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);

    push_quad(actors, x, y, ADV_BAR_W, ADV_BAR_HEIGHT, TRACK_COLOR, z);

    let fill_h = value_norm * ADV_BAR_HEIGHT;
    if fill_h > 0.0 {
        let mut fill = if active { ACTIVE_FILL } else { theme.fill_idle };
        if !enabled {
            fill[3] *= 0.35; // dim a disabled sensor's fill
        }
        push_quad(
            actors,
            x,
            y + ADV_BAR_HEIGHT - fill_h,
            ADV_BAR_W,
            fill_h,
            fill,
            z + 1.0,
        );
    }

    let threshold_h = 2.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(ADV_BAR_HEIGHT, y));
    push_quad(
        actors,
        x,
        threshold_y,
        ADV_BAR_W,
        threshold_h,
        THRESHOLD_COLOR,
        z + 2.0,
    );

    if selected {
        let ox = x - f32::midpoint(ADV_BAR_W, 8.0);
        let oy = y - 16.0;
        let ow = ADV_BAR_W + 8.0;
        let oh = ADV_BAR_HEIGHT + 44.0;
        let t = 2.0_f32;
        let o = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x, oy, ow, t, o, z + 2.5);
        push_quad(actors, x, oy + oh - t, ow, t, o, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
    }

    let text_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.95]
    };
    // Current pressure value above the bar (the threshold sits by its line).
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_value)): align(0.5, 1.0):
        xy(x, y - 2.0): zoom(0.5): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Threshold value next to its line, like the Simple view; flip it below
    // the line near the top of the bar so it can't collide with the pressure.
    let (v_align, label_y) = if threshold_norm > 0.85 {
        (0.0, threshold_y + threshold_h + 1.0)
    } else {
        (1.0, threshold_y - 1.0)
    };
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_threshold)): align(0.5, v_align):
        xy(x, label_y): zoom(0.45): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Sensor identifier (edge label, or 1-based number) directly below the bar.
    actors.push(act!(text:
        font("miso"): settext(sensor_label): align(0.5, 0.0):
        xy(x, y + ADV_BAR_HEIGHT + 4.0): zoom(0.5): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Enable indicator under the identifier (only where the backend supports it).
    if supports_toggle {
        let (label, c) = if enabled {
            ("ON", ON_TEXT)
        } else {
            ("off", OFF_TEXT)
        };
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.0):
            xy(x, y + ADV_BAR_HEIGHT + 17.0): zoom(0.46): horizalign(center):
            diffuse(c[0], c[1], c[2], c[3]): z(z + 3.0)
        ));
    }
}

pub(super) fn push_setting_row(
    actors: &mut Vec<Actor>,
    label: impl Into<TextContent>,
    value: TextContent,
    value_on: bool,
    selected: bool,
    y: f32,
    zb: f32,
) {
    let label: TextContent = label.into();
    let cx = screen_center_x();
    let label_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.92]
    };
    actors.push(act!(text:
        font("miso"): settext(label): align(1.0, 0.5):
        xy(cx - 8.0, y): zoom(0.75): horizalign(right):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(22.0 + zb)
    ));
    let vc = if !value_on {
        OFF_TEXT
    } else if selected {
        SELECTED_TEXT
    } else {
        ON_TEXT
    };
    actors.push(act!(text:
        font("miso"): settext(value): align(0.0, 0.5):
        xy(cx + 8.0, y): zoom(0.75): horizalign(left):
        diffuse(vc[0], vc[1], vc[2], vc[3]): z(22.0 + zb)
    ));
}

