use super::*;

pub(super) fn scaled_block_origin_with_margins() -> (f32, f32, f32) {
    let total_w = LIST_W + SEP_W + DESC_W;
    let total_h = DESC_H;

    let sw = screen_width();
    let sh = screen_height();

    let content_top = BAR_H;
    let content_bottom = sh - BAR_H;
    let content_h = (content_bottom - content_top).max(0.0);

    let avail_w = (sw - LEFT_MARGIN_PX - RIGHT_MARGIN_PX).max(0.0);
    let avail_h = (content_h - FIRST_ROW_TOP_MARGIN_PX - BOTTOM_MARGIN_PX).max(0.0);

    let s_w = if total_w > 0.0 {
        avail_w / total_w
    } else {
        1.0
    };
    let s_h = if total_h > 0.0 {
        avail_h / total_h
    } else {
        1.0
    };
    let s = s_w.min(s_h).max(0.0);

    let ox = LEFT_MARGIN_PX + total_w.mul_add(-s, avail_w).max(0.0);
    let oy = content_top + FIRST_ROW_TOP_MARGIN_PX;
    (s, ox, oy)
}

pub(super) fn indicator_text(id: &str, p1_id: Option<&str>, p2_id: Option<&str>) -> Option<Arc<str>> {
    let is_p1 = p1_id.is_some_and(|p1| p1 == id);
    let is_p2 = p2_id.is_some_and(|p2| p2 == id);
    match (is_p1, is_p2) {
        (true, true) => Some(tr("Profiles", "P1P2Assigned")),
        (true, false) => Some(tr("Profiles", "P1Assigned")),
        (false, true) => Some(tr("Profiles", "P2Assigned")),
        (false, false) => None,
    }
}

pub(super) fn help_for_row(kind: &RowKind, p1_id: Option<&str>, p2_id: Option<&str>) -> (String, String) {
    match kind {
        RowKind::CreateNew => {
            let title = tr("Profiles", "CreateProfileTitle");
            let b1 = tr("Profiles", "EnterProfileNamePrompt");
            let b2 = tr("Profiles", "PressStartConfirm");
            let b3 = tr("Profiles", "PressBackCancel");
            let bullets = make_bullets(&[&b1, &b2, &b3]);
            (title.to_string(), bullets)
        }
        RowKind::Exit => (tr("Profiles", "ReturnToOptions").to_string(), String::new()),
        RowKind::ImportItg => {
            let title = tr("Profiles", "ImportItgTitle");
            let b1 = tr("Profiles", "ImportItgHelp1");
            let b2 = tr("Profiles", "ImportItgHelp2");
            let bullets = make_bullets(&[&b1, &b2]);
            (title.to_string(), bullets)
        }
        RowKind::Profile { id, display_name } => {
            let title =
                tr_fmt("Profiles", "LocalProfileFormat", &[("name", display_name)]).to_string();

            let assigned = match indicator_text(id, p1_id, p2_id) {
                Some(tag) => tr_fmt("Profiles", "AssignedFormat", &[("tag", &tag)]).to_string(),
                None => tr("Profiles", "AssignedNone").to_string(),
            };
            let b1 = tr_fmt("Profiles", "IdFormat", &[("id", id)]).to_string();
            let b3 = tr("Profiles", "OpenActionsPrompt");
            let bullets = make_bullets(&[&b1, &assigned, &b3]);
            (title, bullets)
        }
    }
}

pub(super) fn make_bullets(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut first = true;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !first {
            out.push('\n');
        }
        out.push('•');
        out.push(' ');
        out.push_str(trimmed);
        first = false;
    }
    out
}

pub(super) fn build_row(kind: RowKind, p1_id: Option<&str>, p2_id: Option<&str>) -> Row {
    let label = row_label(&kind);
    let indicator = match &kind {
        RowKind::Profile { id, .. } => indicator_text(id, p1_id, p2_id),
        _ => None,
    };
    let (help_title, help_bullets) = help_for_row(&kind, p1_id, p2_id);
    Row {
        kind,
        presentation: RowPresentation {
            label,
            indicator,
            help_title: Arc::from(help_title),
            help_bullets: Arc::from(help_bullets),
        },
    }
}

pub(super) fn push_desc(ui: &mut Vec<Actor>, state: &State, s: f32, desc_x: f32, list_y: f32) {
    let Some(row) = state.rows.get(state.selected) else {
        return;
    };
    let presentation = &row.presentation;

    let mut cursor_y = DESC_TITLE_TOP_PAD_PX.mul_add(s, list_y);
    let title_x = DESC_TITLE_SIDE_PAD_PX.mul_add(s, desc_x);
    let max_title_w = 2.0f32
        .mul_add(-DESC_TITLE_SIDE_PAD_PX, DESC_W)
        .mul_add(s, 0.0)
        .max(0.0);
    ui.push(act!(text:
        align(0.0, 0.0):
        xy(title_x, cursor_y):
        zoom(DESC_TITLE_ZOOM):
        diffuse(1.0, 1.0, 1.0, 1.0):
        font("miso"):
        maxwidth(max_title_w):
        settext(Arc::clone(&presentation.help_title)):
        horizalign(left)
    ));

    cursor_y = DESC_BULLET_TOP_PAD_PX.mul_add(s, cursor_y);
    if presentation.help_bullets.is_empty() {
        return;
    }

    let bullet_side_pad = DESC_BULLET_SIDE_PAD_PX * s;
    let bullet_x = DESC_BULLET_INDENT_PX.mul_add(s, desc_x + bullet_side_pad);
    let max_bullet_w = 2.0f32
        .mul_add(-DESC_BULLET_SIDE_PAD_PX, DESC_W)
        .mul_add(s, 0.0)
        .max(0.0);
    ui.push(act!(text:
        align(0.0, 0.0):
        xy(bullet_x, cursor_y):
        zoom(DESC_BODY_ZOOM):
        diffuse(1.0, 1.0, 1.0, 1.0):
        font("miso"):
        maxwidth(max_bullet_w):
        settext(Arc::clone(&presentation.help_bullets)):
        horizalign(left)
    ));
}

pub(super) fn push_name_entry_overlay(ui: &mut Vec<Actor>, state: &State) {
    let Some(entry) = &state.name_entry else {
        return;
    };

    let w = screen_width();
    let h = screen_height();
    let accent = color::simply_love_rgba(state.active_color_index);
    // ScreenTextEntry parity: a quarter-screen instruction panel centered
    // 40 px above mid-screen, with a separate 40 px answer field at +16.
    let border = 2.0;
    let box_w = w * 0.75;
    let top_h = h * 0.25;
    let answer_h = 40.0;
    let cx = w * 0.5;
    let cy = h * 0.5;
    let top_cy = cy - 40.0;
    let answer_cy = cy + 16.0;

    push_overlay_backdrop(ui, w, h, 0.5);

    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, top_cy):
        zoomto(box_w, top_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1001)
    ));
    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, top_cy):
        zoomto(2.0f32.mul_add(-border, box_w), 2.0f32.mul_add(-border, top_h)):
        diffuse(accent[0], accent[1], accent[2], 1.0):
        z(1002)
    ));
    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, answer_cy):
        zoomto(box_w, answer_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1001)
    ));
    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, answer_cy):
        zoomto(2.0f32.mul_add(-border, box_w), 2.0f32.mul_add(-border, answer_h)):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(1002)
    ));

    let name_prompt = tr("Profiles", "EnterProfileNamePrompt");
    ui.push(act!(text:
        align(0.5, 0.5):
        xy(cx, cy - 64.0):
        font("miso"):
        zoom(1.0):
        maxwidth((box_w - 40.0).min(600.0)):
        settext(name_prompt):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1003):
        horizalign(center)
    ));

    ui.push(act!(text:
        align(0.5, 0.5):
        xy(cx, answer_cy):
        font("miso"):
        zoom(1.0):
        maxwidth(box_w - 40.0):
        settext(Arc::clone(entry.presentation.text(entry.blink_t))):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1003):
        horizalign(center)
    ));

    let Some(err) = &entry.error else {
        return;
    };
    ui.push(act!(text:
        align(0.5, 0.0):
        xy(cx, answer_cy + answer_h * 0.5 + 8.0):
        font("miso"):
        zoom(0.9):
        maxwidth(box_w - 40.0):
        settext(err.clone()):
        diffuse(1.0, 0.2, 0.2, 1.0):
        z(1003):
        horizalign(center)
    ));
}

pub(super) fn push_delete_confirm_overlay(ui: &mut Vec<Actor>, state: &State) {
    let Some(confirm) = &state.delete_confirm else {
        return;
    };

    let w = screen_width();
    let h = screen_height();
    let box_w = 700.0_f32.min(w * 0.92);
    let box_h = 190.0_f32;
    let cx = w * 0.5;
    let cy = h * 0.5;

    push_overlay_backdrop(ui, w, h, 0.65);
    push_overlay_box(ui, cx, cy, box_w, box_h);

    let prompt = tr_fmt(
        "Profiles",
        "DeleteConfirmFormat",
        &[("name", &confirm.display_name)],
    );
    ui.push(act!(text:
        align(0.5, 0.0):
        xy(cx, box_h.mul_add(-0.5, cy) + 16.0):
        font("miso"):
        zoom(1.0):
        maxwidth(box_w - 40.0):
        settext(prompt):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1002):
        horizalign(center)
    ));
    let cannot_be_undone = tr("Profiles", "CannotBeUndone");
    ui.push(act!(text:
        align(0.5, 0.0):
        xy(cx, box_h.mul_add(-0.5, cy) + 58.0):
        font("miso"):
        zoom(0.9):
        settext(cannot_be_undone):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1002):
        horizalign(center)
    ));
    let yes_no = tr("Profiles", "YesNoPrompt");
    ui.push(act!(text:
        align(0.5, 1.0):
        xy(cx, box_h.mul_add(0.5, cy) - 10.0):
        font("miso"):
        zoom(0.9):
        settext(yes_no):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1002):
        horizalign(center)
    ));

    push_overlay_error(ui, confirm.error.as_ref(), cx, cy, box_w, box_h);
}

pub(super) fn push_overlay_backdrop(ui: &mut Vec<Actor>, w: f32, h: f32, alpha: f32) {
    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, alpha):
        z(1000)
    ));
}

pub(super) fn push_overlay_box(ui: &mut Vec<Actor>, cx: f32, cy: f32, w: f32, h: f32) {
    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(w, h):
        diffuse(0.2, 0.2, 0.2, 1.0):
        z(1001)
    ));
}

/// Backdrop + box matching the app's standard popup look (e.g. the Score Import
/// dialog): a darker full-screen dim and a near-black panel, rather than the
/// lighter gray of the legacy in-screen modals. Used by the import flow popups.
pub(super) fn push_popup_backdrop(ui: &mut Vec<Actor>, w: f32, h: f32) {
    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.82):
        z(1000)
    ));
}

pub(super) fn push_popup_box(ui: &mut Vec<Actor>, cx: f32, cy: f32, w: f32, h: f32) {
    ui.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(w, h):
        diffuse(0.02, 0.02, 0.02, 0.96):
        z(1001)
    ));
}

/// A popup title rendered in the machine Header font, matching the app's
/// standard popup heading. `top` is the popup box's top edge.
pub(super) fn push_popup_title(
    ui: &mut Vec<Actor>,
    text: impl Into<TextContent>,
    cx: f32,
    top: f32,
    max_w: f32,
    header_font: &'static str,
) {
    ui.push(act!(text:
        align(0.5, 0.0):
        xy(cx, top + 14.0):
        font(header_font):
        zoom(0.72):
        maxwidth(max_w):
        settext(text.into()):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1002):
        horizalign(center)
    ));
}

/// A popup footer hint (e.g. "Press Start to continue.") in the standard dimmed
/// white style used by the app's popups.
pub(super) fn push_popup_footer(ui: &mut Vec<Actor>, text: impl Into<TextContent>, cx: f32, baseline_y: f32) {
    ui.push(act!(text:
        align(0.5, 1.0):
        xy(cx, baseline_y):
        font("miso"):
        zoom(0.78):
        settext(text.into()):
        diffuse(1.0, 1.0, 1.0, 0.7):
        z(1003):
        horizalign(center)
    ));
}

pub(super) fn push_overlay_error(
    ui: &mut Vec<Actor>,
    err: Option<&Arc<str>>,
    cx: f32,
    cy: f32,
    box_w: f32,
    box_h: f32,
) {
    let Some(err) = err else {
        return;
    };
    ui.push(act!(text:
        align(0.5, 0.0):
        xy(cx, box_h.mul_add(0.5, cy) - 46.0):
        font("miso"):
        zoom(0.9):
        maxwidth(box_w - 40.0):
        settext(err.clone()):
        diffuse(1.0, 0.2, 0.2, 1.0):
        z(1002):
        horizalign(center)
    ));
}

pub(super) const IMPORT_PICK_MAX_VISIBLE: usize = 8;
pub(super) const IMPORT_PICK_MAX_NAME_REF: &str = "MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";

pub(super) fn push_import_picker_overlay(
    ui: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    header_font: &'static str,
) {
    let Some(picker) = &state.import_picker else {
        return;
    };

    let w = screen_width();
    let h = screen_height();
    let header_h = 56.0_f32;
    let item_h = 34.0_f32;
    let footer_h = 44.0_f32;
    let total = picker.candidates.len();
    let visible = total.min(IMPORT_PICK_MAX_VISIBLE);
    // The list area always shows at least one row (an empty-state hint), plus a
    // trailing "Browse…" row, plus an optional info line.
    let list_rows = visible.max(1);
    let info_h = if picker.info.is_some() { 26.0 } else { 0.0 };
    let box_h = (list_rows as f32).mul_add(item_h, header_h) + item_h + info_h + footer_h;

    // Lay the list out as a centered block: a name column whose width is the
    // widest label (profile names or the "Browse…" row) and, when any profile is
    // already imported, a tag column that begins just past it so every tag lines
    // up at the same x. The whole block is centered in the popup.
    const ROW_ZOOM: f32 = 0.95;
    const TAG_ZOOM: f32 = 0.82;
    const ROW_TAG_GAP: f32 = 24.0;
    const SIDE_PAD: f32 = 56.0;
    let metrics = picker.metrics.get_or_init(|| ImportPickerMetrics {
        widest_label: measure_label_width(asset_manager, IMPORT_PICK_MAX_NAME_REF, ROW_ZOOM).max(
            measure_label_width(asset_manager, &picker.presentation.browse, ROW_ZOOM),
        ),
        tag_w: measure_label_width(asset_manager, &picker.presentation.tag, TAG_ZOOM),
        title_w: measure_text_width(asset_manager, header_font, &picker.presentation.title, 0.72),
        footer_w: measure_label_width(asset_manager, &picker.presentation.prompt, 0.78),
    });
    let widest_label = metrics.widest_label;
    // Always reserve the tag column so the container is the same width whether or
    // not any profile is currently flagged as imported.
    let block_w = widest_label + ROW_TAG_GAP + metrics.tag_w;
    let box_w = (block_w + SIDE_PAD)
        .max(metrics.title_w + 40.0)
        .max(metrics.footer_w + 40.0)
        .clamp(360.0, w * 0.92);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let top = cy - box_h * 0.5;

    push_popup_backdrop(ui, w, h);
    push_popup_box(ui, cx, cy, box_w, box_h);
    push_popup_title(
        ui,
        Arc::clone(&picker.presentation.title),
        cx,
        top,
        box_w - 40.0,
        header_font,
    );

    // Window the candidate list around the selection (clamped so the synthetic
    // "Browse…" row selection still shows the tail of the list).
    let list_sel = picker.selected.min(total.saturating_sub(1));
    let offset = if total <= IMPORT_PICK_MAX_VISIBLE {
        0
    } else {
        list_sel
            .saturating_sub(IMPORT_PICK_MAX_VISIBLE - 1)
            .min(total - IMPORT_PICK_MAX_VISIBLE)
    };
    let accent = color::simply_love_rgba(state.active_color_index);
    // Centered block geometry.
    let block_left = block_w.mul_add(-0.5, cx);
    let tag_x = block_left + widest_label + ROW_TAG_GAP;
    let hl_left = block_w.mul_add(-0.5, cx) - 12.0;
    let hl_w = block_w + 24.0;

    if total == 0 {
        // Empty-state hint, centered where the list would be.
        ui.push(act!(text:
            align(0.5, 0.5):
            xy(cx, item_h.mul_add(0.5, top + header_h)):
            font("miso"):
            zoom(0.9):
            maxwidth(box_w - 40.0):
            settext(Arc::clone(&picker.presentation.empty)):
            diffuse(0.7, 0.7, 0.7, 1.0):
            z(1003):
            horizalign(center)
        ));
    } else {
        for i in 0..visible {
            let idx = offset + i;
            let Some(label) = picker.candidate_labels.get(idx) else {
                debug_assert!(false, "candidate labels must match candidates");
                break;
            };
            let row_y = (i as f32).mul_add(item_h, top + header_h);
            let selected = idx == picker.selected;
            let imported_as = picker.imported_as_at(idx);
            if selected {
                ui.push(act!(quad:
                    align(0.0, 0.0):
                    xy(hl_left, row_y):
                    zoomto(hl_w, item_h):
                    diffuse(0.17, 0.23, 0.28, 0.95):
                    z(1002)
                ));
            }
            // Already-imported rows are dimmed (disabled); otherwise white, or the
            // accent color when selected.
            let text_col = if imported_as.is_some() {
                [0.45, 0.45, 0.45, 1.0]
            } else if selected {
                [accent[0], accent[1], accent[2], 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            // Name in the left column (left-aligned at the block edge).
            ui.push(act!(text:
                align(0.0, 0.5):
                xy(block_left, item_h.mul_add(0.5, row_y)):
                font("miso"):
                zoom(ROW_ZOOM):
                maxwidth(widest_label):
                settext(Arc::clone(label)):
                diffuse(text_col[0], text_col[1], text_col[2], text_col[3]):
                z(1003):
                horizalign(left)
            ));
            // "✔ Imported" tag in the shared tag column (aligned past the widest
            // name / the Browse row, so every tag lines up).
            if imported_as.is_some() {
                ui.push(act!(text:
                    align(0.0, 0.5):
                    xy(tag_x, item_h.mul_add(0.5, row_y)):
                    font("miso"):
                    zoom(TAG_ZOOM):
                    settext(Arc::clone(&picker.presentation.tag)):
                    diffuse(0.55, 0.92, 0.55, 0.85):
                    z(1003):
                    horizalign(left)
                ));
            }
        }
    }

    // Trailing "Browse for game directory…" row.
    let browse_y = (list_rows as f32).mul_add(item_h, top + header_h);
    let browse_selected = picker.browse_selected();
    if browse_selected {
        ui.push(act!(quad:
            align(0.0, 0.0):
            xy(hl_left, browse_y):
            zoomto(hl_w, item_h):
            diffuse(0.17, 0.23, 0.28, 0.95):
            z(1002)
        ));
    }
    let browse_col = if browse_selected {
        [accent[0], accent[1], accent[2], 1.0]
    } else {
        [0.85, 0.85, 0.85, 1.0]
    };
    ui.push(act!(text:
        align(0.0, 0.5):
        xy(block_left, item_h.mul_add(0.5, browse_y)):
        font("miso"):
        zoom(ROW_ZOOM):
        maxwidth(widest_label):
        settext(Arc::clone(&picker.presentation.browse)):
        diffuse(browse_col[0], browse_col[1], browse_col[2], browse_col[3]):
        z(1003):
        horizalign(left)
    ));

    // Optional info notice (e.g. result of a browse, or "already imported"),
    // centered just below the browse row so it sits close to the list.
    if let Some(info) = &picker.info {
        let info_y = (list_rows as f32 + 1.0).mul_add(item_h, top + header_h) + 6.0;
        ui.push(act!(text:
            align(0.5, 0.0):
            xy(cx, info_y):
            font("miso"):
            zoom(0.8):
            maxwidth(box_w - 40.0):
            settext(Arc::clone(info)):
            diffuse(accent[0], accent[1], accent[2], 1.0):
            z(1003):
            horizalign(center)
        ));
    }

    push_popup_footer(
        ui,
        Arc::clone(&picker.presentation.prompt),
        cx,
        cy + box_h * 0.5 - 12.0,
    );
}

pub(super) fn push_import_progress_overlay(ui: &mut Vec<Actor>, state: &State, header_font: &'static str) {
    let Some(job) = state.import_job.as_ref() else {
        return;
    };
    let canceling = job.cancel_requested;
    let w = screen_width();
    let h = screen_height();
    let box_w = 560.0_f32.min(w * 0.92);
    let box_h = 176.0_f32;
    let cx = w * 0.5;
    let cy = h * 0.5;
    let top = box_h.mul_add(-0.5, cy);

    push_popup_backdrop(ui, w, h);
    push_popup_box(ui, cx, cy, box_w, box_h);

    // Heading switches to a "canceling" acknowledgement once Back is pressed.
    let heading = if canceling {
        tr("Profiles", "ImportCanceling")
    } else {
        tr("Profiles", "ImportInProgress")
    };
    push_popup_title(ui, heading, cx, top, box_w - 40.0, header_font);

    // Until scores start being written there's no determinate progress yet
    // (file read, resolver build and in-memory score matching are quick) — leave
    // just the heading. Once the disk-write phase begins, show the progress bar
    // and a "saving" sub-label.
    if let Some((done, total, label)) = &job.progress {
        let progress = if *total > 0 {
            (*done as f32 / *total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let accent = color::simply_love_rgba(state.active_color_index);
        let bar_w = (box_w - 64.0).max(0.0);
        ui.push(loading_bar::build(loading_bar::LoadingBarParams {
            align: [0.5, 0.5],
            offset: [cx, cy],
            width: bar_w,
            height: 22.0,
            progress,
            label: crate::screens::progress_count_text(*done, *total).into(),
            fill_rgba: [accent[0], accent[1], accent[2], 1.0],
            bg_rgba: [0.0, 0.0, 0.0, 1.0],
            border_rgba: [1.0, 1.0, 1.0, 1.0],
            text_rgba: [1.0, 1.0, 1.0, 1.0],
            text_zoom: 0.8,
            z: 1002,
        }));

        let sublabel = if label.is_empty() {
            TextContent::from(saving_status_text(state, *done, *total))
        } else {
            TextContent::from(Arc::clone(label))
        };
        ui.push(act!(text:
            align(0.5, 0.5):
            xy(cx, cy + 34.0):
            font("miso"):
            zoom(0.78):
            maxwidth(box_w - 40.0):
        settext(sublabel):
            diffuse(0.8, 0.8, 0.8, 1.0):
            z(1003):
            horizalign(center)
        ));
    }

    // Cancel hint at the bottom (hidden once cancellation is already underway).
    if !canceling {
        push_popup_footer(
            ui,
            tr("Profiles", "ImportCancelHint"),
            cx,
            box_h.mul_add(0.5, cy) - 12.0,
        );
    }
}

/// Builds the "Saving scores…" sub-label, appending a writes-per-second rate and
/// an ETA once enough of the disk-write phase has elapsed to estimate them.
pub(super) fn saving_status_text(state: &State, done: usize, total: usize) -> String {
    let base = tr("Profiles", "ImportSavingScores").to_string();
    let Some(job) = state.import_job.as_ref() else {
        return base;
    };
    let Some((started, done0)) = job.save_anchor else {
        return base;
    };
    let elapsed = started.elapsed().as_secs_f64();
    let processed = done.saturating_sub(done0);
    // Wait for a short warm-up so the first few file writes don't produce a wild
    // rate/ETA. Also guard against the final tick where nothing remains.
    if elapsed < 0.4 || processed == 0 || done >= total {
        return base;
    }
    let rate = processed as f64 / elapsed;
    if rate <= 0.0 {
        return base;
    }
    let remaining = total.saturating_sub(done);
    let eta_secs = (remaining as f64 / rate).ceil() as u64;
    tr_fmt(
        "Profiles",
        "ImportSavingDetail",
        &[
            ("rate", &format!("{}", rate.round() as u64)),
            ("eta", &format_eta(eta_secs)),
        ],
    )
    .to_string()
}

/// Formats a remaining-seconds estimate as a short `"45s"` or `"1m 05s"` string.
pub(super) fn format_eta(secs: u64) -> String {
    if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

pub(super) fn push_import_message_overlay(
    ui: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    header_font: &'static str,
) {
    let Some(message) = &state.import_message else {
        return;
    };

    let w = screen_width();
    let h = screen_height();
    let box_w = 680.0_f32.min(w * 0.92);
    let line_h = 28.0_f32;
    let header_h = 58.0_f32;
    let footer_h = 44.0_f32;
    let box_h = (message.lines.len().max(1) as f32).mul_add(line_h, header_h) + footer_h;
    let cx = w * 0.5;
    let cy = h * 0.5;
    let top = cy - box_h * 0.5;

    push_popup_backdrop(ui, w, h);
    push_popup_box(ui, cx, cy, box_w, box_h);
    push_popup_title(
        ui,
        Arc::clone(&message.title),
        cx,
        top,
        box_w - 40.0,
        header_font,
    );

    // Two-column ledger, centered as a block: measure the widest label and the
    // widest status so the label/icon/status columns line up, then center the
    // whole table horizontally within the popup.
    const ROW_ZOOM: f32 = 0.9;
    const GAP_LABEL_ICON: f32 = 66.0;
    const GAP_ICON_STATUS: f32 = 12.0;
    let metrics = message.metrics.get_or_init(|| {
        let mut metrics = ImportMessageMetrics {
            widest_label: 0.0,
            widest_status: 0.0,
            icon_w: 0.0,
        };
        for line in &message.lines {
            if let MessageLine::Row {
                label,
                status,
                kind,
            } = line
            {
                metrics.widest_label =
                    metrics
                        .widest_label
                        .max(measure_label_width(asset_manager, label, ROW_ZOOM));
                metrics.widest_status =
                    metrics
                        .widest_status
                        .max(measure_label_width(asset_manager, status, ROW_ZOOM));
                metrics.icon_w =
                    metrics
                        .icon_w
                        .max(measure_label_width(asset_manager, kind.icon(), ROW_ZOOM));
            }
        }
        metrics
    });
    let widest_label = metrics.widest_label;
    let widest_status = metrics.widest_status;
    let icon_w = metrics.icon_w;
    let block_w = widest_label + GAP_LABEL_ICON + icon_w + GAP_ICON_STATUS + widest_status;
    let block_left = block_w.mul_add(-0.5, cx);
    let label_x = block_left;
    let icon_x = block_left + widest_label + GAP_LABEL_ICON;
    let status_x = icon_x + icon_w + GAP_ICON_STATUS;

    for (i, line) in message.lines.iter().enumerate() {
        let line_y = (i as f32).mul_add(line_h, top + header_h);
        match line {
            MessageLine::Center { text, rgba } => {
                ui.push(act!(text:
                    align(0.5, 0.0):
                    xy(cx, line_y):
                    font("miso"):
                            zoom(ROW_ZOOM):
                    maxwidth(box_w - 48.0):
                            settext(Arc::clone(text)):
                            diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
                    z(1002):
                    horizalign(center)
                ));
            }
            MessageLine::Row {
                label,
                status,
                kind,
            } => {
                let c = kind.rgba();
                // Label (left column, near-white for scannability).
                ui.push(act!(text:
                                align(0.0, 0.0):
                                xy(label_x, line_y):
                    font("miso"):
                                zoom(ROW_ZOOM):
                                maxwidth(widest_label + 1.0):
                                settext(Arc::clone(label)):
                                diffuse(0.96, 0.96, 0.96, 1.0):
                    z(1002):
                                horizalign(left)
                ));
                // Status icon (colored by outcome).
                ui.push(act!(text:
                    align(0.0, 0.0):
                    xy(icon_x, line_y):
                    font("miso"):
                    zoom(ROW_ZOOM):
                    settext(kind.icon()):
                    diffuse(c[0], c[1], c[2], c[3]):
                    z(1002):
                    horizalign(left)
                ));
                // Status text (same outcome color).
                ui.push(act!(text:
                    align(0.0, 0.0):
                    xy(status_x, line_y):
                    font("miso"):
                    zoom(ROW_ZOOM):
                    maxwidth(widest_status + 1.0):
                    settext(Arc::clone(status)):
                    diffuse(c[0], c[1], c[2], c[3]):
                    z(1002):
                    horizalign(left)
                ));
            }
        }
    }

    push_popup_footer(
        ui,
        tr("Profiles", "ImportMessageDismiss"),
        cx,
        cy + box_h * 0.5 - 12.0,
    );
}

/// Measures the rendered width (logical px) of `text` in `font_key` at `zoom`.
pub(super) fn measure_text_width(asset_manager: &dyn AssetView, font_key: &str, text: &str, zoom: f32) -> f32 {
    let mut out = 0.0_f32;
    asset_manager.with_fonts(|all_fonts| {
        asset_manager.with_font(font_key, |measure_font| {
            let w = deadlib_present::font::measure_line_width_logical(measure_font, text, all_fonts)
                as f32;
            if w.is_finite() && w > 0.0 {
                out = w * zoom;
            }
        });
    });
    out
}

/// Measures the rendered width (logical px) of a `miso` label at `zoom`.
pub(super) fn measure_label_width(asset_manager: &dyn AssetView, text: &str, zoom: f32) -> f32 {
    measure_text_width(asset_manager, "miso", text, zoom)
}

pub(super) fn push_list_chrome(
    ui: &mut Vec<Actor>,
    col_active_bg: [f32; 4],
    s: f32,
    list_x: f32,
    list_y: f32,
) {
    let list_w = LIST_W * s;
    let sep_w = SEP_W * s;
    let desc_h = DESC_H * s;

    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(list_x + list_w, list_y):
        zoomto(sep_w, desc_h):
        diffuse(col_active_bg[0], col_active_bg[1], col_active_bg[2], col_active_bg[3])
    ));

    let desc_x = list_x + list_w + sep_w;
    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(desc_x, list_y):
        zoomto(DESC_W * s, desc_h):
        diffuse(col_active_bg[0], col_active_bg[1], col_active_bg[2], col_active_bg[3])
    ));
}

pub(super) struct RowColors {
    pub(super) active_bg: [f32; 4],
    pub(super) inactive_bg: [f32; 4],
    pub(super) brand_bg: [f32; 4],
    pub(super) active_text: [f32; 4],
    pub(super) white: [f32; 4],
    pub(super) black: [f32; 4],
}

pub(super) fn row_label(kind: &RowKind) -> Arc<str> {
    match kind {
        RowKind::CreateNew => tr("Profiles", "CreateProfileButton"),
        RowKind::ImportItg => tr("Profiles", "ImportItgButton"),
        RowKind::Exit => tr("Common", "Exit"),
        RowKind::Profile { display_name, .. } => Arc::from(display_name.as_str()),
    }
}

pub(super) const fn row_is_exit(kind: &RowKind) -> bool {
    matches!(kind, RowKind::Exit)
}

pub(super) fn row_width(list_w: f32, sep_w: f32, is_active: bool, is_exit: bool) -> f32 {
    if is_exit {
        list_w - sep_w
    } else if is_active {
        list_w
    } else {
        list_w - sep_w
    }
}

pub(super) const fn row_bg_color(colors: &RowColors, is_active: bool, is_exit: bool) -> [f32; 4] {
    if is_active {
        if is_exit {
            colors.brand_bg
        } else {
            colors.active_bg
        }
    } else {
        colors.inactive_bg
    }
}

pub(super) const fn row_text_color(colors: &RowColors, is_active: bool, is_exit: bool) -> [f32; 4] {
    if is_exit {
        if is_active {
            colors.black
        } else {
            colors.white
        }
    } else if is_active {
        colors.active_text
    } else {
        colors.white
    }
}

pub(super) fn push_row(
    ui: &mut Vec<Actor>,
    row: &Row,
    is_active: bool,
    row_y: f32,
    list_x: f32,
    list_w: f32,
    sep_w: f32,
    s: f32,
    colors: &RowColors,
    assets: &'static crate::visual_styles::Assets,
) {
    let kind = &row.kind;
    let is_exit = row_is_exit(kind);
    let row_mid_y = (0.5 * ROW_H).mul_add(s, row_y);
    let row_w = row_width(list_w, sep_w, is_active, is_exit);
    let bg = row_bg_color(colors, is_active, is_exit);
    let text_col = row_text_color(colors, is_active, is_exit);

    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(list_x, row_y):
        zoomto(row_w, ROW_H * s):
        diffuse(bg[0], bg[1], bg[2], bg[3])
    ));

    if !is_exit {
        let heart_x = HEART_LEFT_PAD.mul_add(s, list_x);
        let heart_tint = if is_active {
            colors.active_text
        } else {
            colors.white
        };
        let texture = assets.select_color;
        let zoom = HEART_ZOOM * (566.0 / assets.select_color_size[1].max(1) as f32);
        ui.push(act!(sprite(texture):
            align(0.0, 0.5):
            xy(heart_x, row_mid_y):
            zoom(zoom):
            diffuse(heart_tint[0], heart_tint[1], heart_tint[2], heart_tint[3])
        ));
    }

    let text_x = TEXT_LEFT_PAD.mul_add(s, list_x);
    ui.push(act!(text:
        align(0.0, 0.5):
        xy(text_x, row_mid_y):
        zoom(ITEM_TEXT_ZOOM):
        diffuse(text_col[0], text_col[1], text_col[2], text_col[3]):
        font("miso"):
        settext(Arc::clone(&row.presentation.label)):
        horizalign(left)
    ));

    if let Some(tag) = row.presentation.indicator.as_ref() {
        ui.push(act!(text:
            align(1.0, 0.5):
            xy(12.0f32.mul_add(-s, list_x + list_w), row_mid_y):
            zoom(0.75):
            diffuse(text_col[0], text_col[1], text_col[2], text_col[3]):
            font("miso"):
            settext(Arc::clone(tag)):
            horizalign(right)
        ));
    }
}

pub(super) fn push_rows(
    ui: &mut Vec<Actor>,
    state: &State,
    s: f32,
    list_x: f32,
    list_y: f32,
    col_active_bg: [f32; 4],
    col_inactive_bg: [f32; 4],
    assets: &'static crate::visual_styles::Assets,
) {
    let list_w = LIST_W * s;
    let sep_w = SEP_W * s;
    let total_rows = state.rows.len();
    let offset = scroll_offset(state.selected, total_rows);
    let colors = RowColors {
        active_bg: col_active_bg,
        inactive_bg: col_inactive_bg,
        brand_bg: color::simply_love_rgba(state.active_color_index),
        active_text: color::simply_love_rgba(state.active_color_index + state.selected as i32),
        white: [1.0, 1.0, 1.0, 1.0],
        black: [0.0, 0.0, 0.0, 1.0],
    };

    for i_vis in 0..VISIBLE_ROWS {
        let row_idx = offset + i_vis;
        if row_idx >= total_rows {
            break;
        }
        let row_y = ((i_vis as f32) * (ROW_H + ROW_GAP)).mul_add(s, list_y);
        let is_active = row_idx == state.selected;
        push_row(
            ui,
            &state.rows[row_idx],
            is_active,
            row_y,
            list_x,
            list_w,
            sep_w,
            s,
            &colors,
            assets,
        );
    }
}

pub(super) fn selected_row_top_y(state: &State, s: f32, list_y: f32) -> f32 {
    if state.rows.is_empty() {
        return list_y;
    }
    let offset = scroll_offset(state.selected, state.rows.len());
    let vis = state.selected.saturating_sub(offset).min(VISIBLE_ROWS - 1);
    ((vis as f32) * (ROW_H + ROW_GAP)).mul_add(s, list_y)
}

pub(super) fn push_profile_menu_overlay(ui: &mut Vec<Actor>, state: &State, s: f32, list_x: f32, list_y: f32) {
    let Some(menu) = &state.profile_menu else {
        return;
    };

    // ScreenMiniMenuContext dims the Manage Profiles screen to 25% brightness.
    push_overlay_backdrop(ui, screen_width(), screen_height(), 0.75);

    let row_top = selected_row_top_y(state, s, list_y);
    let menu_w = PROFILE_MENU_W * s;
    let header_h = PROFILE_MENU_HEADER_H * s;
    let item_h = PROFILE_MENU_ITEM_H * s;
    let row_h = PROFILE_MENU_ROW_H * s;
    let border = PROFILE_MENU_BORDER * s;
    let body_h = item_h * PROFILE_MENU_ACTIONS.len() as f32;
    let menu_h = 2.0f32.mul_add(border, header_h + body_h);
    let mut menu_x = (LIST_W * 0.52).mul_add(s, list_x);
    let mut menu_y = row_top;

    menu_x = menu_x.clamp(10.0, (screen_width() - menu_w - 10.0).max(10.0));
    menu_y = menu_y.clamp(
        BAR_H + 4.0,
        (screen_height() - BAR_H - menu_h - 4.0).max(BAR_H + 4.0),
    );

    let inner_x = menu_x + border;
    let inner_y = menu_y + border;
    let inner_w = 2.0f32.mul_add(-border, menu_w).max(0.0);
    let accent = color::simply_love_rgba(state.active_color_index);

    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(menu_x, menu_y):
        zoomto(menu_w, menu_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1004)
    ));
    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(inner_x, inner_y):
        zoomto(inner_w, header_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1005)
    ));
    ui.push(act!(quad:
        align(0.0, 0.0):
        xy(inner_x, inner_y + header_h):
        zoomto(inner_w, body_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(1005)
    ));
    ui.push(act!(text:
        align(0.0, 0.5):
        xy(14.0_f32.mul_add(s, inner_x), header_h.mul_add(0.5, inner_y)):
        font("miso"):
        zoom(1.0):
        maxwidth(28.0f32.mul_add(-s, inner_w)):
        settext(menu.display_name.clone()):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(1006):
        horizalign(left)
    ));

    for (i, action) in PROFILE_MENU_ACTIONS.iter().enumerate() {
        let row_y = (i as f32).mul_add(item_h, inner_y + header_h);
        let selected = i == menu.selected_action;
        let row_bg = if selected {
            deadlib_present::color::rgba_hex("#293238")
        } else {
            deadlib_present::color::rgba_hex("#071016")
        };
        ui.push(act!(quad:
            align(0.0, 0.5):
            xy(inner_x, item_h.mul_add(0.5, row_y)):
            zoomto(inner_w, row_h):
            diffuse(row_bg[0], row_bg[1], row_bg[2], 0.95):
            z(1005)
        ));
        let text_col = if selected {
            [accent[0], accent[1], accent[2], 1.0]
        } else {
            [1.0, 1.0, 1.0, 1.0]
        };
        ui.push(act!(text:
            align(0.0, 0.5):
            xy(14.0_f32.mul_add(s, inner_x), item_h.mul_add(0.5, row_y)):
            font("miso"):
            zoom(0.8):
            maxwidth(28.0f32.mul_add(-s, inner_w)):
            settext(profile_menu_action_label(*action)):
            diffuse(text_col[0], text_col[1], text_col[2], text_col[3]):
            z(1006):
            horizalign(left)
        ));
    }
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(220);

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    if alpha_multiplier <= 0.0 {
        return;
    }

    let ui_start = actors.len();
    let header_font = machine_font_key(visual_policy.machine_font, FontRole::Header);
    let title = tr("ScreenTitles", "ManageProfiles");
    actors.push(screen_bar::build(screen_bar::ScreenBarParams {
        visual_policy,
        title: &title,
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
        fg_color: [1.0, 1.0, 1.0, 1.0],
    }));

    let col_active_bg = deadlib_present::color::rgba_hex("#333333");
    let base_inactive = deadlib_present::color::rgba_hex("#071016");
    let col_inactive_bg: [f32; 4] = [base_inactive[0], base_inactive[1], base_inactive[2], 0.8];

    let (s, list_x, list_y) = scaled_block_origin_with_margins();
    push_list_chrome(actors, col_active_bg, s, list_x, list_y);
    push_rows(
        actors,
        state,
        s,
        list_x,
        list_y,
        col_active_bg,
        col_inactive_bg,
        visual_policy.assets,
    );

    let list_w = LIST_W * s;
    let sep_w = SEP_W * s;
    let desc_x = list_x + list_w + sep_w;
    push_desc(actors, state, s, desc_x, list_y);
    push_profile_menu_overlay(actors, state, s, list_x, list_y);
    push_name_entry_overlay(actors, state);
    push_delete_confirm_overlay(actors, state);
    push_import_picker_overlay(actors, state, asset_manager, header_font);
    push_import_progress_overlay(actors, state, header_font);
    push_import_message_overlay(actors, state, asset_manager, header_font);

    for actor in &mut actors[ui_start..] {
        actor.mul_alpha(alpha_multiplier);
    }
}

pub fn get_actors(
    state: &State,
    asset_manager: &dyn AssetView,
    alpha_multiplier: f32,
) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(220);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        alpha_multiplier,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

