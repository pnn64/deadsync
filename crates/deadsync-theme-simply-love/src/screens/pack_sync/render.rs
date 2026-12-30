use super::*;

pub fn push_overlay(
    actors: &mut Vec<Actor>,
    state: &OverlayState,
    active_color_index: i32,
    machine_font: MachineFont,
) -> bool {
    let OverlayState::Visible(overlay) = state else {
        return false;
    };
    let key = PackSyncPresentationKey {
        revision: overlay.presentation_revision,
        active_color_index,
        machine_font,
        screen_width_bits: deadlib_present::space::screen_width().to_bits(),
        screen_height_bits: deadlib_present::space::screen_height().to_bits(),
    };
    let cached = overlay
        .presentation
        .borrow()
        .as_ref()
        .filter(|presentation| presentation.key == key)
        .map(|presentation| Arc::clone(&presentation.children));
    let children = cached.unwrap_or_else(|| {
        let mut children = Vec::with_capacity(96);
        push_overlay_unreserved(&mut children, overlay, active_color_index, machine_font);
        let children = Arc::<[Actor]>::from(children);
        *overlay.presentation.borrow_mut() = Some(PackSyncPresentation {
            key,
            children: Arc::clone(&children),
        });
        children
    });
    crate::screens::components::select_music::push_retained_overlay(actors, children);
    true
}

pub(super) fn push_overlay_unreserved(
    actors: &mut Vec<Actor>,
    overlay: &OverlayStateData,
    active_color_index: i32,
    machine_font: MachineFont,
) {
    let pane_w = widescale(580.0, 760.0);
    let pane_h = 470.0;
    let pane_cx = screen_center_x();
    let pane_cy = screen_center_y();
    let pane_left = pane_cx - pane_w * 0.5;
    let pane_top = pane_cy - pane_h * 0.5;
    let pane_right = pane_cx + pane_w * 0.5;
    let accent = color::simply_love_rgba(active_color_index);
    let fill = color::decorative_rgba(active_color_index);
    let view_rows = view_rows(overlay);
    let start = overlay
        .scroll_index
        .min(scroll_limit(overlay.rows.len(), view_rows));
    let counts_maxwidth = if overlay.text.pagination.is_some() {
        pane_w - 240.0
    } else {
        pane_w - 56.0
    };
    let song_x = pane_left + 28.0;
    let bar_x = pane_left + widescale(250.0, 360.0);
    let result_x = pane_right - 28.0;
    let row_top = pane_top + 138.0;

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(0.0, 0.0, 0.0, 0.88):
        z(OVERLAY_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(OVERLAY_Z + 1)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(OVERLAY_Z + 2)
    ));
    actors.push(act!(text:
        font(machine_font_key(machine_font, FontRole::Header)):
        settext(overlay.text.title.clone()):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 28.0):
        zoom(0.6):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(overlay.text.pack_name.clone()):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 56.0):
        zoom(0.92):
        maxwidth(pane_w - 120.0):
        diffuse(0.82, 0.82, 0.82, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(overlay.text.counts.clone()):
        align(0.0, 0.5):
        xy(song_x, pane_top + 86.0):
        zoom(0.8):
        maxwidth(counts_maxwidth):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(left)
    ));
    if let Some(scroll_text) = &overlay.text.pagination {
        actors.push(act!(text:
            font("miso"):
            settext(scroll_text.clone()):
            align(1.0, 0.5):
            xy(result_x, pane_top + 86.0):
            zoom(0.8):
            diffuse(0.82, 0.82, 0.82, 1.0):
            z(OVERLAY_Z + 3):
            horizalign(right)
        ));
    }
    actors.push(act!(text:
        font("miso"):
        settext(overlay.text.song_column.clone()):
        align(0.0, 0.5):
        xy(song_x, row_top - 20.0):
        zoom(0.75):
        diffuse(0.6, 0.6, 0.6, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(left)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(overlay.text.progress_column.clone()):
        align(0.0, 0.5):
        xy(bar_x, row_top - 20.0):
        zoom(0.75):
        diffuse(0.6, 0.6, 0.6, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(left)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(overlay.text.result_column.clone()):
        align(1.0, 0.5):
        xy(result_x, row_top - 20.0):
        zoom(0.75):
        diffuse(0.6, 0.6, 0.6, 1.0):
        z(OVERLAY_Z + 3):
        horizalign(right)
    ));

    for (slot, row) in overlay.rows.iter().skip(start).take(view_rows).enumerate() {
        let row_index = start + slot;
        let row_y = ROW_STEP.mul_add(slot as f32, row_top);
        let disposition = row_disposition(row, overlay.min_confidence);
        if overlay.current_row == Some(row_index) && overlay.phase == OverlayPhase::Running {
            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(song_x - 8.0, row_y + 2.0):
                zoomto(pane_w - 40.0, 38.0):
                diffuse(accent[0], accent[1], accent[2], 0.18):
                z(OVERLAY_Z + 2)
            ));
        }

        let result_rgba = match disposition {
            RowDisposition::AlreadyApplied | RowDisposition::Saved => [0.62, 0.82, 0.62, 1.0],
            RowDisposition::BelowThreshold => [1.0, 0.82, 0.32, 1.0],
            RowDisposition::NoChange => [0.72, 0.72, 0.72, 1.0],
            RowDisposition::ReadOnly => [1.0, 0.82, 0.32, 1.0],
            RowDisposition::Failed
            | RowDisposition::SaveFailed
            | RowDisposition::CacheRefreshFailed => [1.0, 0.35, 0.35, 1.0],
            _ => [1.0, 1.0, 1.0, 1.0],
        };

        actors.push(act!(text:
            font("miso"):
            settext(row.text.title.clone()):
            align(0.0, 0.5):
            xy(song_x, row_y - 6.0):
            zoom(0.84):
            maxwidth(widescale(200.0, 310.0)):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(OVERLAY_Z + 4):
            horizalign(left)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(row.text.chart.clone()):
            align(0.0, 0.5):
            xy(song_x, row_y + 12.0):
            zoom(0.7):
            maxwidth(widescale(200.0, 310.0)):
            diffuse(0.72, 0.72, 0.72, 1.0):
            z(OVERLAY_Z + 4):
            horizalign(left)
        ));
        actors.push(loading_bar::build(loading_bar::LoadingBarParams {
            align: [0.0, 0.5],
            offset: [bar_x, row_y + 2.0],
            width: widescale(160.0, 220.0),
            height: 18.0,
            progress: progress(row),
            label: row.text.bar.clone(),
            fill_rgba: [fill[0], fill[1], fill[2], 1.0],
            bg_rgba: [0.0, 0.0, 0.0, 1.0],
            border_rgba: [1.0, 1.0, 1.0, 1.0],
            text_rgba: [1.0, 1.0, 1.0, 1.0],
            text_zoom: 0.72,
            z: OVERLAY_Z + 4,
        }));
        actors.push(act!(text:
            font("miso"):
            settext(row.text.result.clone()):
            align(1.0, 0.5):
            xy(result_x, row_y + 2.0):
            zoom(0.72):
            maxwidth(widescale(140.0, 180.0)):
            diffuse(result_rgba[0], result_rgba[1], result_rgba[2], result_rgba[3]):
            z(OVERLAY_Z + 4):
            horizalign(right)
        ));
        actors.push(act!(quad:
            align(0.0, 0.5):
            xy(song_x, row_y + 25.0):
            zoomto(pane_w - 56.0, 1.0):
            diffuse(1.0, 1.0, 1.0, 0.25):
            z(OVERLAY_Z + 2)
        ));
    }

    match overlay.phase {
        OverlayPhase::Running => {
            actors.push(act!(text:
                font("miso"):
                settext(overlay.text.help.clone()):
                align(0.5, 0.5):
                xy(pane_cx, pane_top + pane_h - 24.0):
                zoom(0.8):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
        OverlayPhase::Review => {
            if can_save(overlay) {
                let answer_y = pane_top + pane_h - 44.0;
                let choice_yes_x = pane_cx - 100.0;
                let choice_no_x = pane_cx + 100.0;
                let cursor_x = if overlay.yes_selected {
                    choice_yes_x
                } else {
                    choice_no_x
                };

                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(cursor_x, answer_y):
                    zoomto(145.0, 36.0):
                    diffuse(accent[0], accent[1], accent[2], 1.0):
                    z(OVERLAY_Z + 4)
                ));
                actors.push(act!(text:
                    font("miso"):
                    settext(overlay.text.prompt.clone()):
                    align(0.5, 0.5):
                    xy(pane_cx, pane_top + pane_h - 92.0):
                    zoom(0.86):
                    maxwidth(pane_w - 90.0):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
                actors.push(act!(text:
                    font(machine_font_key(machine_font, FontRole::Header)):
                    settext(overlay.text.yes_option.clone()):
                    align(0.5, 0.5):
                    xy(choice_yes_x, answer_y):
                    zoom(0.72):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
                actors.push(act!(text:
                    font(machine_font_key(machine_font, FontRole::Header)):
                    settext(overlay.text.no_option.clone()):
                    align(0.5, 0.5):
                    xy(choice_no_x, answer_y):
                    zoom(0.72):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
                actors.push(act!(text:
                    font("miso"):
                    settext(overlay.text.help.clone()):
                    align(0.5, 0.5):
                    xy(pane_cx, pane_top + pane_h - 18.0):
                    zoom(0.74):
                    diffuse(0.85, 0.85, 0.85, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
            } else {
                actors.push(act!(text:
                    font("miso"):
                    settext(overlay.text.prompt.clone()):
                    align(0.5, 0.5):
                    xy(pane_cx, pane_top + pane_h - 56.0):
                    zoom(0.84):
                    maxwidth(pane_w - 90.0):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
                actors.push(act!(text:
                    font("miso"):
                    settext(overlay.text.help.clone()):
                    align(0.5, 0.5):
                    xy(pane_cx, pane_top + pane_h - 18.0):
                    zoom(0.74):
                    diffuse(0.85, 0.85, 0.85, 1.0):
                    z(OVERLAY_Z + 4):
                    horizalign(center)
                ));
            }
        }
        OverlayPhase::Saving | OverlayPhase::Result => {
            actors.push(act!(text:
                font("miso"):
                settext(overlay.text.prompt.clone()):
                align(0.5, 0.5):
                xy(pane_cx, pane_top + pane_h - 56.0):
                zoom(0.84):
                maxwidth(pane_w - 90.0):
                diffuse(1.0, 1.0, 1.0, 1.0):
                z(OVERLAY_Z + 4):
                horizalign(center)
            ));
            actors.push(act!(text:
                font("miso"):
                settext(overlay.text.help.clone()):
                align(0.5, 0.5):
                xy(pane_cx, pane_top + pane_h - 18.0):
                zoom(0.74):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
    }
}

