use super::*;

// ─── Footer ──────────────────────────────────────────────────────────────────

pub(super) enum Footer {
    Simple {
        as_overlay: bool,
        advanced_available: bool,
        save_available: bool,
        /// `Some(on)` when the cursor pad edits press/release pairs (load
        /// cell): Start toggles the 10-apart lock instead of Advanced.
        threshold_lock: Option<bool>,
    },
    Advanced {
        supports_toggle: bool,
        save_available: bool,
    },
}

pub(super) fn push_footer(actors: &mut Vec<Actor>, footer: Footer, zb: f32) {
    let cx = screen_center_x();
    let bottom = screen_height();
    let line = |actors: &mut Vec<Actor>, text: std::sync::Arc<str>, y: f32| {
        actors.push(act!(text:
            font("miso"):
            settext(text):
            align(0.5, 0.5):
            xy(cx, y):
            zoom(0.7):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.85):
            z(20.0 + zb)
        ));
    };
    match footer {
        Footer::Simple {
            as_overlay,
            advanced_available,
            save_available,
            threshold_lock,
        } => {
            line(
                actors,
                crate::i18n::tr("PadConfig", "SelectPanelHint"),
                bottom - 94.0,
            );
            // Kept static for the frame path; the regression test below binds
            // the embedded numbers to the edit constants.
            line(
                actors,
                crate::i18n::tr("PadConfig", "ThresholdHint"),
                bottom - 70.0,
            );
            // Combine the Start action (Advanced, or the press/release lock on
            // load-cell pads) + Save on one line; Save only when the cursor pad
            // has a profile to save to (in-session, local profile).
            let action_line = match (threshold_lock, advanced_available, save_available) {
                (Some(true), _, true) => Some(crate::i18n::tr("PadConfig", "LockOnProfilesHint")),
                (Some(false), _, true) => Some(crate::i18n::tr("PadConfig", "LockOffProfilesHint")),
                (Some(true), _, false) => Some(crate::i18n::tr("PadConfig", "LockOnHint")),
                (Some(false), _, false) => Some(crate::i18n::tr("PadConfig", "LockOffHint")),
                (None, true, true) => Some(crate::i18n::tr("PadConfig", "AdvancedProfilesHint")),
                (None, false, true) => Some(crate::i18n::tr("PadConfig", "ProfilesHint")),
                (None, true, false) => Some(crate::i18n::tr("PadConfig", "AdvancedHint")),
                (None, false, false) => None,
            };
            if let Some(action_line) = action_line {
                line(actors, action_line, bottom - 46.0);
            }
            let back = if as_overlay {
                crate::i18n::tr("PadConfig", "ReturnToMusicHint")
            } else {
                crate::i18n::tr("PadConfig", "ReturnToOptionsHint")
            };
            line(actors, back, bottom - 22.0);
        }
        Footer::Advanced {
            supports_toggle,
            save_available,
        } => {
            line(
                actors,
                crate::i18n::tr("PadConfig", "AdvancedThresholdHint"),
                bottom - 70.0,
            );
            let action_line = match (supports_toggle, save_available) {
                (true, true) => Some(crate::i18n::tr("PadConfig", "ToggleProfilesHint")),
                (true, false) => Some(crate::i18n::tr("PadConfig", "ToggleSensorHint")),
                (false, true) => Some(crate::i18n::tr("PadConfig", "ProfilesHint")),
                (false, false) => None,
            };
            if let Some(action_line) = action_line {
                line(actors, action_line, bottom - 46.0);
            }
            line(
                actors,
                crate::i18n::tr("PadConfig", "ReturnToSimpleHint"),
                bottom - 22.0,
            );
        }
    }
}

// ─── Shared drawing ────────────────────────────────────────────────────────────

pub(super) const fn theme(active_color_index: i32) -> Theme {
    Theme {
        frame: with_alpha(color::decorative_rgba(active_color_index - 2), 0.95),
        fill_idle: with_alpha(color::decorative_rgba(active_color_index), 0.95),
    }
}

pub(super) const fn with_alpha(mut rgba: [f32; 4], alpha: f32) -> [f32; 4] {
    rgba[3] = alpha;
    rgba
}

pub(super) fn push_quad(actors: &mut Vec<Actor>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4], z: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    actors.push(act!(quad:
        align(0.5, 0.0):
        xy(x, y):
        zoomto(w, h):
        diffuse(color[0], color[1], color[2], color[3]):
        z(z)
    ));
}

pub(super) fn push_frame(
    actors: &mut Vec<Actor>,
    center_x: f32,
    top_y: f32,
    panel_w: f32,
    panel_h: f32,
    frame_color: [f32; 4],
    z: f32,
) {
    let left = panel_w.mul_add(-0.5, center_x);
    let right = panel_w.mul_add(0.5, center_x);
    push_quad(actors, center_x, top_y, panel_w, panel_h, PANEL_BG, z);
    push_quad(
        actors,
        center_x,
        top_y,
        panel_w,
        PANEL_BORDER_H,
        frame_color,
        z + 1.0,
    );
    push_quad(
        actors,
        center_x,
        top_y + panel_h - PANEL_BORDER_H,
        panel_w,
        PANEL_BORDER_H,
        frame_color,
        z + 1.0,
    );
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(left, top_y):
        zoomto(PANEL_BORDER_H, panel_h):
        diffuse(frame_color[0], frame_color[1], frame_color[2], frame_color[3]):
        z(z + 1.0)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(right - PANEL_BORDER_H, top_y):
        zoomto(PANEL_BORDER_H, panel_h):
        diffuse(frame_color[0], frame_color[1], frame_color[2], frame_color[3]):
        z(z + 1.0)
    ));
}

/// Threshold display inputs for one Simple-view value cluster: the press
/// (high) value and line position, the optional release (low) pair for
/// dual-threshold (load-cell) buttons, and the cursor/lock state that decides
/// which line is highlighted and in what color.
pub(super) struct ClusterThresholds {
    pub(super) press_label: TextContent,
    pub(super) press_norm: f32,
    /// Release label + normalized line position (load-cell buttons only).
    pub(super) release: Option<(TextContent, f32)>,
    /// Which of the pair the cursor is on, when this cluster is selected.
    pub(super) focused: Option<ThresholdKind>,
    pub(super) lock_off: bool,
}

/// Simple-view renderer for load-cell panels: draws each corner sensor as a
/// thin value bar (numbered 1-N) sharing one panel threshold line, inside the
/// same slot a single Simple bar would occupy.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_value_cluster(
    actors: &mut Vec<Actor>,
    x_center: f32,
    y: f32,
    slot_width: f32,
    label_zoom: f32,
    label: TextContent,
    sensors: &[SensorView],
    thresholds: ClusterThresholds,
    button_active: bool,
    theme: &Theme,
    z: f32,
) {
    let ClusterThresholds {
        press_label: threshold_label,
        press_norm: threshold_norm,
        release,
        focused: focused_kind,
        lock_off,
    } = thresholds;
    let selected = focused_kind.is_some();
    // With the press/release lock off, the selection highlight turns red to
    // read as an "at your own risk" state (dual-threshold clusters only).
    let sel = if lock_off && release.is_some() {
        LOCK_OFF_TEXT
    } else {
        SELECTED_TEXT
    };
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);
    let n = sensors.len().max(1);
    let slot_scale = slot_width / BAR_WIDTH;
    let thin_w = 9.0 * slot_scale;
    let gap = 3.0 * slot_scale;
    let total = ((n - 1) as f32).mul_add(gap, n as f32 * thin_w);
    let start_left = x_center - total * 0.5;

    for (i, sensor) in sensors.iter().enumerate() {
        let bx = (i as f32).mul_add(thin_w + gap, start_left + thin_w * 0.5);
        push_quad(actors, bx, y, thin_w, BAR_HEIGHT, TRACK_COLOR, z);
        let vn = sensor.value_norm.clamp(0.0, 1.0);
        let fill_h = vn * BAR_HEIGHT;
        if fill_h > 0.0 {
            // All bars color from the PANEL state (the firmware's own
            // press/release hysteresis on real pads), not per sensor.
            let fill = if button_active {
                ACTIVE_FILL
            } else {
                theme.fill_idle
            };
            push_quad(
                actors,
                bx,
                y + BAR_HEIGHT - fill_h,
                thin_w,
                fill_h,
                fill,
                z + 1.0,
            );
        }
        // Sensor number (1-based) below its bar.
        let nc = if selected { sel } else { [1.0, 1.0, 1.0, 0.9] };
        actors.push(act!(text:
            font("miso"): settext(sensor_index_text(i)): align(0.5, 0.0):
            xy(bx, y + BAR_HEIGHT + 6.0): zoom(0.5): horizalign(center):
            diffuse(nc[0], nc[1], nc[2], nc[3]): z(z + 3.0)
        ));
    }

    // Press (high) threshold line across the whole cluster, plus a dimmer
    // release (low) line when the pad exposes one. The focused line of the
    // pair is highlighted and drawn on top.
    let press_focused = focused_kind == Some(ThresholdKind::Press);
    let release_focused = focused_kind == Some(ThresholdKind::Release);
    let threshold_h = 3.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(BAR_HEIGHT, y));
    let press_line = if press_focused { sel } else { THRESHOLD_COLOR };
    push_quad(
        actors,
        x_center,
        threshold_y,
        slot_width,
        threshold_h,
        press_line,
        z + if press_focused { 2.1 } else { 2.0 },
    );
    if let Some((_, release_norm)) = &release {
        let release_y = threshold_h.mul_add(
            -0.5,
            (1.0 - release_norm.clamp(0.0, 1.0)).mul_add(BAR_HEIGHT, y),
        );
        let release_line = if release_focused { sel } else { OFF_TEXT };
        push_quad(
            actors,
            x_center,
            release_y,
            slot_width,
            threshold_h,
            release_line,
            z + if release_focused { 2.1 } else { 2.0 },
        );
    }

    if selected {
        let ox = x_center - f32::midpoint(slot_width, 12.0 * slot_scale);
        let oy = y - 46.0;
        let ow = 12.0f32.mul_add(slot_scale, slot_width);
        let oh = BAR_HEIGHT + 82.0;
        let t = 2.0_f32;
        let o = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x_center, oy, ow, t, o, z + 2.5);
        push_quad(actors, x_center, oy + oh - t, ow, t, o, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
    }

    let text_color = if selected { sel } else { [1.0, 1.0, 1.0, 0.95] };
    // Current pressure (peak corner reading) above the bars, like the FSR
    // view; smaller, leaving room for the Press/Release caption above it.
    let peak = sensors.iter().map(|s| s.raw_value).max().unwrap_or(0);
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(peak)): align(0.5, 1.0):
        xy(x_center, y - 6.0): zoom(0.68): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    if let Some((release_label, _)) = release {
        // Release / press values side by side above the press line (low on the
        // left, like the official tool), each lit when it is the one focused.
        let plain = [1.0, 1.0, 1.0, 0.95];
        let rc = if release_focused { sel } else { plain };
        let pc = if press_focused { sel } else { plain };
        actors.push(act!(text:
            font("miso"): settext(release_label): align(1.0, 1.0):
            xy(x_center - 4.0, threshold_y - 3.0): zoom(0.68): horizalign(right):
            diffuse(rc[0], rc[1], rc[2], rc[3]): z(z + 3.0)
        ));
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.0, 1.0):
            xy(x_center + 4.0, threshold_y - 3.0): zoom(0.68): horizalign(left):
            diffuse(pc[0], pc[1], pc[2], pc[3]): z(z + 3.0)
        ));
        // Which of the pair the cursor is editing, above the pressure value.
        if let Some(kind) = focused_kind {
            let caption = match kind {
                ThresholdKind::Press => crate::i18n::tr("PadConfig", "PressThreshold"),
                ThresholdKind::Release => crate::i18n::tr("PadConfig", "ReleaseThreshold"),
            };
            actors.push(act!(text:
                font("miso"): settext(caption): align(0.5, 1.0):
                xy(x_center, y - 28.0): zoom(0.5): horizalign(center):
                diffuse(sel[0], sel[1], sel[2], sel[3]): z(z + 3.0)
            ));
        }
    } else {
        // Shared threshold value above the line.
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 1.0):
            xy(x_center, threshold_y - 3.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    }
    // Button label below the cluster.
    let label_color = if button_active {
        ACTIVE_FILL
    } else {
        text_color
    };
    actors.push(act!(text:
        font("miso"): settext(label): align(0.5, 0.0):
        xy(x_center, y + BAR_HEIGHT + 20.0): zoom(label_zoom): horizalign(center):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(z + 3.0)
    ));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_bar(
    actors: &mut Vec<Actor>,
    label: TextContent,
    slot_width: f32,
    label_zoom: f32,
    raw_value: u16,
    value_norm: f32,
    threshold_label: TextContent,
    threshold_norm: f32,
    ghost_norms: &[f32],
    active: bool,
    disabled: bool,
    x: f32,
    y: f32,
    theme: &Theme,
    selected: bool,
    z: f32,
) {
    let value_norm = value_norm.clamp(0.0, 1.0);
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);
    let text_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.95]
    };

    // Single muted track background.
    push_quad(actors, x, y, slot_width, BAR_HEIGHT, TRACK_COLOR, z);

    if selected {
        let slot_scale = slot_width / BAR_WIDTH;
        let ox = x - f32::midpoint(slot_width, 12.0 * slot_scale);
        let oy = y - 42.0;
        let ow = 12.0f32.mul_add(slot_scale, slot_width);
        let oh = BAR_HEIGHT + 78.0;
        let t = 2.0_f32;
        let outline = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x, oy, ow, t, outline, z + 2.5);
        push_quad(actors, x, oy + oh - t, ow, t, outline, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh):
            diffuse(outline[0], outline[1], outline[2], outline[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh):
            diffuse(outline[0], outline[1], outline[2], outline[3]): z(z + 2.5)
        ));
    }

    // Whole panel disabled (every sensor turned off in Advanced): just say so.
    if disabled {
        let off = if selected {
            SELECTED_TEXT
        } else {
            CAUTION_TEXT
        };
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("Common", "Off")): align(0.5, 0.5):
            xy(x, BAR_HEIGHT.mul_add(0.5, y)): zoom(0.82): horizalign(center):
            diffuse(off[0], off[1], off[2], off[3]): z(z + 3.0)
        ));
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.0):
            xy(x, y + BAR_HEIGHT + 8.0): zoom(label_zoom): horizalign(center):
            diffuse(0.6, 0.6, 0.65, 0.9): z(z + 3.0)
        ));
        return;
    }

    // Value fill rising from the bottom; turns green while the panel is
    // actually activated (real pad input state, which uses the firmware's
    // low/high hysteresis).
    let fill_h = value_norm * BAR_HEIGHT;
    if fill_h > 0.0 {
        let fill_color = if active { ACTIVE_FILL } else { theme.fill_idle };
        push_quad(
            actors,
            x,
            y + BAR_HEIGHT - fill_h,
            slot_width,
            fill_h,
            fill_color,
            z + 1.0,
        );
    }

    // Activation-threshold line.
    let threshold_h = 3.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(BAR_HEIGHT, y));
    push_quad(
        actors,
        x,
        threshold_y,
        slot_width,
        threshold_h,
        THRESHOLD_COLOR,
        z + 2.0,
    );
    // Faded ghost lines at per-sensor thresholds that diverge from the main
    // (max) line after Advanced edits, so the spread is visible from Simple.
    for gn in ghost_norms {
        let gy = (1.0 - gn.clamp(0.0, 1.0)).mul_add(BAR_HEIGHT, y) - 1.0;
        push_quad(
            actors,
            x,
            gy,
            slot_width,
            2.0,
            with_alpha(THRESHOLD_COLOR, 0.35),
            z + 1.9,
        );
    }

    // Current pressure value, kept high above the bar so a near-max threshold
    // number doesn't clip into it.
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_value)): align(0.5, 1.0):
        xy(x, y - 20.0): zoom(0.92): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Threshold number sits above its line, except near the top where it would
    // collide with the pressure value — then drop it just below the line.
    if threshold_norm > 0.9 {
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 0.0):
            xy(x, threshold_y + threshold_h + 2.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    } else {
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 1.0):
            xy(x, threshold_y - 3.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    }
    let label_color = if active { ACTIVE_FILL } else { text_color };
    actors.push(act!(text:
        font("miso"): settext(label): align(0.5, 0.0):
        xy(x, y + BAR_HEIGHT + 8.0): zoom(label_zoom): horizalign(center):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(z + 3.0)
    ));
}

