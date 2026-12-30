use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn sync_bias_axis_pos(bias_ms: f64, times_ms: &[f64], axis_len: f32, reverse: bool) -> f32 {
    if times_ms.len() < 2 || axis_len <= 0.0 {
        return axis_len * 0.5;
    }
    let start = times_ms[0];
    let end = *times_ms.last().unwrap_or(&start);
    let span = end - start;
    if !span.is_finite() || span.abs() < f64::EPSILON {
        return axis_len * 0.5;
    }
    let mut t = ((bias_ms - start) / span).clamp(0.0, 1.0) as f32;
    if reverse {
        t = 1.0 - t;
    }
    t * (axis_len - 1.0).max(0.0)
}

pub(in crate::screens::select_music) fn sync_heat_source(overlay: &NullOrDieOverlayData) -> Option<(&[f64], usize, usize)> {
    match overlay.graph_mode {
        SyncGraphMode::Frequency
            if overlay.freq_rows > 0
                && overlay.freq_domain.len() == overlay.freq_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.freq_domain.as_slice(),
                overlay.freq_rows,
                overlay.freq_rows,
            ))
        }
        SyncGraphMode::BeatIndex
            if overlay.digest_rows > 0
                && overlay.beat_digest.len()
                    == overlay.digest_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.beat_digest.as_slice(),
                overlay.total_beats.max(overlay.digest_rows),
                overlay.digest_rows,
            ))
        }
        SyncGraphMode::PostKernelFingerprint
            if overlay.post_rows > 0
                && overlay.post_kernel.len() == overlay.post_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.post_kernel.as_slice(),
                overlay.post_rows,
                overlay.post_rows,
            ))
        }
        SyncGraphMode::PostKernelFingerprint
            if overlay.phase == NullOrDieOverlayPhase::Running
                && overlay.digest_rows > 0
                && overlay.beat_digest.len()
                    == overlay.digest_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.beat_digest.as_slice(),
                overlay.total_beats.max(overlay.digest_rows),
                overlay.digest_rows,
            ))
        }
        _ => None,
    }
}

pub(in crate::screens::select_music) fn sync_beat_axis_rows(overlay: &NullOrDieOverlayData) -> Option<usize> {
    if overlay.graph_orientation != GraphOrientation::Vertical
        || !matches!(
            overlay.graph_mode,
            SyncGraphMode::BeatIndex | SyncGraphMode::PostKernelFingerprint
        )
        || (overlay.graph_mode == SyncGraphMode::PostKernelFingerprint
            && overlay.kernel_target != crate::SimplyLoveSyncKernelTarget::Digest)
    {
        return None;
    }
    let (_, total_rows, _) = sync_heat_source(overlay)?;
    (total_rows > 0).then_some(total_rows)
}

pub(in crate::screens::select_music) fn sync_beat_marker_rows(total_rows: usize) -> [Option<usize>; 3] {
    if total_rows == 0 {
        return [None; 3];
    }
    let last = total_rows - 1;
    [
        Some(0),
        (last > 1).then_some(last / 2),
        (last > 0).then_some(last),
    ]
}

pub(in crate::screens::select_music) fn sync_beat_row_y(
    row: usize,
    total_rows: usize,
    graph_y: f32,
    graph_h: f32,
    origin: GraphOrigin,
) -> f32 {
    let total_rows = total_rows.max(1);
    let row_center = (row.min(total_rows - 1) as f32 + 0.5) / total_rows as f32;
    match origin {
        GraphOrigin::Bottom => graph_h.mul_add(1.0 - row_center, graph_y),
        GraphOrigin::Top => graph_h.mul_add(row_center, graph_y),
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_heat_clim_pct(overlay: &NullOrDieOverlayData) -> Option<(f64, f64)> {
    match overlay.graph_mode {
        SyncGraphMode::Frequency => None,
        SyncGraphMode::BeatIndex if overlay.phase == NullOrDieOverlayPhase::Ready => {
            Some((10.0, 90.0))
        }
        SyncGraphMode::PostKernelFingerprint => Some((3.0, 97.0)),
        _ => None,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_overlay_graph_size() -> (f32, f32) {
    (widescale(520.0, 640.0) - 80.0, 132.0)
}

pub(in crate::screens::select_music) fn set_sync_overlay_phase(overlay: &mut NullOrDieOverlayData, phase: NullOrDieOverlayPhase) {
    if overlay.phase != phase {
        overlay.phase = phase;
        overlay.phase_changed_at = Instant::now();
        exit_confirm_mode(overlay);
        overlay.invalidate_presentation();
    }
}

pub(in crate::screens::select_music) fn sync_beat_rate(overlay: &NullOrDieOverlayData) -> Option<u32> {
    if overlay.phase != NullOrDieOverlayPhase::Running {
        return None;
    }
    if overlay.beats_processed == 0 {
        return None;
    }
    let elapsed = overlay.phase_changed_at.elapsed().as_secs_f32();
    if elapsed < SYNC_BEAT_RATE_MIN_ELAPSED_SECS {
        return None;
    }
    let rate = overlay.beats_processed as f32 / elapsed;
    Some(rate.round().max(0.0) as u32)
}

pub(in crate::screens::select_music) fn sync_overlay_graph_cols(overlay: &NullOrDieOverlayData) -> SyncGraphCols {
    sync_graph_cols(
        overlay.cols,
        &overlay.times_ms,
        overlay.graph_orientation,
        overlay.final_bias_ms.or(overlay.preview_bias_ms),
    )
}

pub(in crate::screens::select_music) fn refresh_sync_overlay_heat_texture(overlay: &NullOrDieOverlayData) {
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let cols = sync_overlay_graph_cols(overlay);
    let Some((matrix, total_rows, data_rows)) = sync_heat_source(overlay) else {
        return;
    };
    let clim_pct = sync_heat_clim_pct(overlay);
    let Some(image) = build_sync_heat_image(
        matrix,
        total_rows,
        data_rows,
        cols,
        [graph_w, graph_h],
        overlay.graph_orientation,
        overlay.graph_origin,
        clim_pct,
    ) else {
        return;
    };
    deadlib_assets::register_generated_texture(
        SYNC_HEAT_TEXTURE_KEY,
        image,
        SamplerDesc {
            filter: SamplerFilter::Nearest,
            ..SamplerDesc::default()
        },
    );
}

pub(in crate::screens::select_music) fn refresh_sync_overlay_curve_mesh(overlay: &mut NullOrDieOverlayData) {
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let cols = sync_overlay_graph_cols(overlay);
    update_sync_curve_mesh(
        &mut overlay.curve_mesh,
        &overlay.convolution,
        overlay.edge_discard,
        cols,
        graph_w,
        graph_h,
        overlay.graph_orientation,
        [1.0, 1.0, 1.0, 1.0],
    );
}

#[derive(Default)]
pub(in crate::screens::select_music) struct NullOrDieOverlayRefresh {
    pub(in crate::screens::select_music) heat: bool,
    pub(in crate::screens::select_music) curve: bool,
}

impl NullOrDieOverlayRefresh {
    #[inline(always)]
    pub(in crate::screens::select_music) const fn heat(&mut self) {
        self.heat = true;
    }

    #[inline(always)]
    pub(in crate::screens::select_music) const fn meshes(&mut self) {
        self.heat = true;
        self.curve = true;
    }

    pub(in crate::screens::select_music) fn flush(self, overlay: &mut NullOrDieOverlayData) {
        if self.heat {
            refresh_sync_overlay_heat_texture(overlay);
        }
        if self.curve {
            refresh_sync_overlay_curve_mesh(overlay);
        }
    }
}

pub(in crate::screens::select_music) fn push_null_or_die_overlay(
    actors: &mut Vec<Actor>,
    overlay: &NullOrDieOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    // Running analysis contains elapsed-time rate text and keeps using the
    // dynamic builder. Ready/error review states are immutable between input
    // or worker events, so share their complete tree across stable frames.
    if overlay.phase == NullOrDieOverlayPhase::Running {
        actors.reserve(36);
        push_null_or_die_overlay_unreserved(actors, overlay, active_color_index, machine_font);
        return;
    }
    let key = NullOrDiePresentationKey {
        revision: overlay.presentation_revision,
        active_color_index,
        machine_font,
        screen_width_bits: screen_width().to_bits(),
        screen_height_bits: screen_height().to_bits(),
    };
    let cached = overlay
        .presentation
        .borrow()
        .as_ref()
        .filter(|presentation| presentation.key == key)
        .map(|presentation| Arc::clone(&presentation.children));
    let children = cached.unwrap_or_else(|| {
        let mut children = Vec::with_capacity(36);
        push_null_or_die_overlay_unreserved(
            &mut children,
            overlay,
            active_color_index,
            machine_font,
        );
        let children = Arc::<[Actor]>::from(children);
        *overlay.presentation.borrow_mut() = Some(NullOrDiePresentation {
            key,
            children: Arc::clone(&children),
        });
        children
    });
    crate::screens::components::select_music::push_retained_overlay(actors, children);
}

pub(in crate::screens::select_music) fn push_null_or_die_overlay_unreserved(
    actors: &mut Vec<Actor>,
    overlay: &NullOrDieOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let pane_w = widescale(520.0, 640.0);
    let pane_h = 430.0;
    let pane_cx = screen_center_x();
    let pane_cy = screen_center_y() - 10.0;
    let pane_left = pane_cx - pane_w * 0.5;
    let pane_top = pane_cy - pane_h * 0.5;
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let graph_x = pane_left + 40.0;
    let graph_y = pane_top + 116.0;
    let graph_center_x = graph_w.mul_add(0.5, graph_x);
    let graph_center_y = graph_h.mul_add(0.5, graph_y);
    let graph_bottom = graph_y + graph_h;

    let in_confirm_mode = overlay.confirm_selection.is_some();
    let title = match overlay.phase {
        NullOrDieOverlayPhase::Running => tr("SelectMusic", "SyncingTitle"),
        NullOrDieOverlayPhase::Ready => {
            if in_confirm_mode {
                tr("SelectMusic", "SyncApplyTitle")
            } else if overlay.result_cached {
                tr("SelectMusic", "SyncCachedTitle")
            } else {
                tr("SelectMusic", "SyncCompleteTitle")
            }
        }
        NullOrDieOverlayPhase::Failed => tr("SelectMusic", "SyncFailedTitle"),
        NullOrDieOverlayPhase::AnalysisUnavailable => tr("SelectMusic", "ManualSyncSongTitle"),
    };
    let subtitle = if overlay.chart_label.is_empty() {
        overlay.song_title.clone()
    } else {
        format!("{}  [{}]", overlay.song_title, overlay.chart_label)
    };

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.85):
        z(SYNC_OVERLAY_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 1)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SYNC_OVERLAY_Z + 2)
    ));
    actors.push(act!(text:
        font(machine_font_key(machine_font, FontRole::Header)):
        settext(title):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 34.0):
        zoom(0.62):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(subtitle):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 62.0):
        zoom(0.9):
        maxwidth(pane_w - 30.0):
        diffuse(0.82, 0.82, 0.82, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(graph_center_x, graph_center_y):
        zoomto(graph_w + 2.0, graph_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(graph_center_x, graph_center_y):
        zoomto(graph_w, graph_h):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(SYNC_OVERLAY_Z + 4)
    ));
    if sync_heat_source(overlay).is_some() {
        actors.push(Actor::Sprite {
            align: [0.0, 0.0],
            vertex_color_encoding: Default::default(),
            offset: [graph_x, graph_y],
            world_z: 0.0,
            size: [SizeSpec::Px(graph_w), SizeSpec::Px(graph_h)],
            source: SpriteSource::TextureStatic(SYNC_HEAT_TEXTURE_KEY),
            tint: [1.0, 1.0, 1.0, SYNC_HEAT_ALPHA],
            glow: [0.0, 0.0, 0.0, 0.0],
            z: SYNC_OVERLAY_Z + 4,
            cell: None,
            grid: None,
            uv_rect: None,
            visible: true,
            flip_x: false,
            flip_y: false,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: 0.0,
            faderight: 0.0,
            fadetop: 0.0,
            fadebottom: 0.0,
            blend: BlendMode::Alpha,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            skew: [0.0, 0.0],
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: deadlib_present::anim::EffectState::default(),
        });
    }
    actors.push(act!(text:
        font("miso"):
        settext(sync_graph_label(overlay)):
        align(0.5, 0.5):
        xy(graph_center_x, graph_y - 14.0):
        zoom(0.8):
        diffuse(0.75, 0.75, 0.75, 1.0):
        z(SYNC_OVERLAY_Z + 5):
        horizalign(center)
    ));
    match overlay.graph_orientation {
        GraphOrientation::Vertical => actors.push(act!(quad:
            align(0.0, 0.5):
            xy(graph_x, graph_center_y):
            zoomto(graph_w, 1.0):
            diffuse(0.25, 0.25, 0.25, 1.0):
            z(SYNC_OVERLAY_Z + 5)
        )),
        GraphOrientation::Horizontal => actors.push(act!(quad:
            align(0.5, 0.0):
            xy(graph_center_x, graph_y):
            zoomto(1.0, graph_h):
            diffuse(0.25, 0.25, 0.25, 1.0):
            z(SYNC_OVERLAY_Z + 5)
        )),
    }

    if let Some(mesh) = overlay.curve_mesh.clone() {
        actors.push(Actor::ReusableMesh {
            vertex_range: None,
            align: [0.0, 0.0],
            offset: [graph_x, graph_y],
            size: [SizeSpec::Px(graph_w), SizeSpec::Px(graph_h)],
            tint: [1.0; 4],
            vertices: mesh,
            vertex_color_encoding: Default::default(),
            visible: true,
            blend: BlendMode::Alpha,
            z: SYNC_OVERLAY_Z + 6,
        });
    } else {
        let placeholder_text = match overlay.phase {
            NullOrDieOverlayPhase::AnalysisUnavailable => {
                tr("SelectMusic", "SyncAnalysisUnavailable")
            }
            NullOrDieOverlayPhase::Ready if overlay.result_cached => {
                tr("SelectMusic", "SyncResultCached")
            }
            _ => tr("SelectMusic", "WaitingForAnalysis"),
        };
        actors.push(act!(text:
            font("miso"):
            settext(placeholder_text):
            align(0.5, 0.5):
            xy(graph_center_x, graph_center_y):
            zoom(0.9):
            maxwidth(graph_w - 30.0):
            diffuse(0.6, 0.6, 0.6, 1.0):
            z(SYNC_OVERLAY_Z + 6):
            horizalign(center)
        ));
    }

    if let Some(bias_ms) = sync_marker_bias_ms(overlay) {
        let cols = sync_overlay_graph_cols(overlay);
        let visible_times = overlay
            .times_ms
            .get(cols.first..cols.end)
            .unwrap_or(overlay.times_ms.as_slice());
        match overlay.graph_orientation {
            GraphOrientation::Vertical => {
                let marker_x = graph_x + sync_bias_axis_pos(bias_ms, visible_times, graph_w, false);
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(marker_x, graph_center_y):
                    zoomto(2.0, graph_h):
                    diffuse(0.9, 0.1, 0.1, 1.0):
                    z(SYNC_OVERLAY_Z + 7)
                ));
            }
            GraphOrientation::Horizontal => {
                let marker_y = graph_y + sync_bias_axis_pos(bias_ms, visible_times, graph_h, true);
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(graph_center_x, marker_y):
                    zoomto(graph_w, 2.0):
                    diffuse(0.9, 0.1, 0.1, 1.0):
                    z(SYNC_OVERLAY_Z + 7)
                ));
            }
        }
    }

    if let Some(total_rows) = sync_beat_axis_rows(overlay) {
        for row in sync_beat_marker_rows(total_rows).into_iter().flatten() {
            let marker_y = sync_beat_row_y(row, total_rows, graph_y, graph_h, overlay.graph_origin);
            let label_y = marker_y.clamp(
                graph_y + SYNC_BEAT_MARKER_INSET,
                graph_bottom - SYNC_BEAT_MARKER_INSET,
            );
            let label_key = if row == 0 {
                "SyncGraphBeatStart"
            } else if row + 1 == total_rows {
                "SyncGraphBeatEnd"
            } else {
                "SyncGraphBeatMarker"
            };
            let beat = row.to_string();
            let label = tr_fmt("SelectMusic", label_key, &[("beat", &beat)]);

            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(graph_x + 1.0, marker_y):
                zoomto(6.0, 1.0):
                diffuse(1.0, 1.0, 1.0, 0.9):
                z(SYNC_OVERLAY_Z + 8)
            ));
            actors.push(act!(text:
                font("miso"):
                settext(label):
                align(0.0, 0.5):
                xy(graph_x + 9.0, label_y):
                zoom(0.58):
                diffuse(1.0, 1.0, 1.0, 0.95):
                strokecolor(0.0, 0.0, 0.0, 1.0):
                shadowlength(0.5):
                z(SYNC_OVERLAY_Z + 8):
                horizalign(left)
            ));
        }
    }

    let status_lines = build_sync_status_lines(overlay);
    let status_y = graph_bottom + 22.0;
    // Right-align labels ending at a fixed x left-of-center, then start the
    // value just past that anchor so the colons of all labeled rows line up.
    let status_center_x = pane_cx;
    let status_max_w = pane_w - 26.0;
    let warning_max_w = pane_w - 30.0;
    let colon_anchor_x = pane_cx - 30.0;
    let value_x = colon_anchor_x + 6.0;
    let value_max_w = pane_w * 0.5 - 10.0;
    for (i, line) in status_lines.iter().enumerate() {
        let line_y = (i as f32).mul_add(SYNC_READY_LINE_STEP, status_y);
        match line {
            SyncStatusLine::Plain(text) => {
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(text)):
                    align(0.5, 0.5):
                    xy(status_center_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(status_max_w):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(center)
                ));
            }
            SyncStatusLine::Labeled { label, value } => {
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(label)):
                    align(1.0, 0.5):
                    xy(colon_anchor_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(right)
                ));
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(value)):
                    align(0.0, 0.5):
                    xy(value_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(value_max_w):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(left)
                ));
            }
        }
    }

    if matches!(overlay.phase, NullOrDieOverlayPhase::Ready)
        && let Some(warning) =
            sync_low_confidence_warning(overlay.final_confidence, overlay.confidence_threshold)
    {
        let warning_y =
            SYNC_READY_LINE_STEP.mul_add(status_lines.len() as f32 - 1.0 + 1.2, status_y);
        actors.push(act!(text:
            font("miso"):
            settext(warning):
            align(0.5, 0.5):
            xy(status_center_x, warning_y):
            zoom(SYNC_READY_TEXT_ZOOM * 0.85):
            maxwidth(warning_max_w):
            diffuse(1.0, 0.9, 0.5, 1.0):
            z(SYNC_OVERLAY_Z + 4):
            horizalign(center)
        ));
    }

    let answer_y = pane_top + pane_h - 48.0;
    let footer_y = pane_top + pane_h - 16.0;

    let confirm_mode = overlay.confirm_selection;

    match overlay.phase {
        NullOrDieOverlayPhase::Ready
        | NullOrDieOverlayPhase::Failed
        | NullOrDieOverlayPhase::AnalysisUnavailable => {
            let action_cy = answer_y - 4.0;

            if let Some(selected) = confirm_mode {
                let button_w = 110.0_f32;
                let button_h = 36.0_f32;
                let button_gap = 12.0_f32;
                let total_w = 2.0f32.mul_add(button_gap, 3.0 * button_w);
                let first_cx = button_w.mul_add(0.5, pane_cx - total_w * 0.5);

                let select_color = color::simply_love_rgba(active_color_index);
                for action in ConfirmAction::ALL {
                    let i = action.index() as f32;
                    let cx = i.mul_add(button_w + button_gap, first_cx);
                    let is_selected = action == selected;

                    // Match the lobby overlay's build_box_row style: white
                    // border + white text by default; selected button gets a
                    // simply-love-tinted border while the label stays white.
                    let border = if is_selected {
                        [select_color[0], select_color[1], select_color[2]]
                    } else {
                        [1.0, 1.0, 1.0]
                    };
                    let text_color = [1.0, 1.0, 1.0];

                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoomto(button_w, button_h):
                        diffuse(border[0], border[1], border[2], 1.0):
                        z(SYNC_OVERLAY_Z + 4)
                    ));
                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoomto(button_w - 2.0, button_h - 2.0):
                        diffuse(0.0, 0.0, 0.0, 1.0):
                        z(SYNC_OVERLAY_Z + 5)
                    ));

                    let label_key = match action {
                        ConfirmAction::Confirm => "SyncButtonConfirm",
                        ConfirmAction::Edit => "SyncButtonEdit",
                        ConfirmAction::Discard => "SyncButtonDiscard",
                    };

                    actors.push(act!(text:
                        font(machine_font_key(machine_font, FontRole::Header)):
                        settext(tr("SelectMusic", label_key)):
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoom(0.46):
                        maxwidth(button_w - 12.0):
                        diffuse(text_color[0], text_color[1], text_color[2], 1.0):
                        z(SYNC_OVERLAY_Z + 6):
                        horizalign(center)
                    ));
                }
            } else {
                // Edit mode hint always shows (even with no pending change),
                // since SELECT now always opens the review surface. Use the
                // &START; glyph (green) because both START and SELECT enter
                // confirm mode and the SELECT glyph renders red in our font.
                actors.push(act!(text:
                    font("miso"):
                    settext(tr("SelectMusic", "SyncEditModeHint")):
                    align(0.5, 0.5):
                    xy(pane_cx, action_cy):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(pane_w - 40.0):
                    diffuse(0.85, 0.85, 0.85, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(center)
                ));
            }

            let footer_key = if confirm_mode.is_some() {
                "SyncReviewHelp"
            } else {
                "SyncSongHelp"
            };
            actors.push(act!(text:
                font("miso"):
                settext(tr("SelectMusic", footer_key)):
                align(0.5, 0.5):
                xy(pane_cx, footer_y):
                zoom(0.74):
                maxwidth(pane_w - 40.0):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(SYNC_OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
        NullOrDieOverlayPhase::Running => {
            actors.push(act!(text:
                font("miso"):
                settext(tr("SelectMusic", "SyncCancelHint")):
                align(0.5, 0.5):
                xy(pane_cx, footer_y):
                zoom(0.82):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(SYNC_OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
    }
}

pub(in crate::screens::select_music) fn push_sync_overlay(
    actors: &mut Vec<Actor>,
    state: &SyncOverlayState,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) -> bool {
    match state {
        SyncOverlayState::Hidden => false,
        SyncOverlayState::NullOrDie(overlay) => {
            push_null_or_die_overlay(actors, overlay, active_color_index, machine_font);
            true
        }
        SyncOverlayState::Manual(overlay) => {
            push_manual_sync_overlay(actors, overlay, active_color_index, machine_font);
            true
        }
    }
}

pub(in crate::screens::select_music) fn push_manual_sync_overlay(
    actors: &mut Vec<Actor>,
    overlay: &ManualSyncOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    actors.reserve(22);
    push_manual_sync_overlay_unreserved(actors, overlay, active_color_index, machine_font);
}

pub(in crate::screens::select_music) fn push_manual_sync_overlay_unreserved(
    actors: &mut Vec<Actor>,
    overlay: &ManualSyncOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let accent = color::simply_love_rgba(active_color_index);
    let pane_w = widescale(520.0, 640.0);
    let pane_h = 440.0;
    let pane_cx = screen_center_x();
    let pane_cy = screen_center_y() - 8.0;
    let pane_top = pane_cy - pane_h * 0.5;
    let title = sync_overlay_title(overlay);
    let subtitle = sync_overlay_subtitle(overlay);
    let prompt = sync_overlay_prompt_text(overlay);
    let can_save = manual_sync_has_change(overlay);
    let answer_y = pane_top + pane_h - 92.0;
    let choice_yes_x = pane_cx - 100.0;
    let choice_no_x = pane_cx + 100.0;
    let cursor_x = if overlay.yes_selected {
        choice_yes_x
    } else {
        choice_no_x
    };

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.85):
        z(SYNC_OVERLAY_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 1)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SYNC_OVERLAY_Z + 2)
    ));
    actors.push(act!(text:
        font(machine_font_key(machine_font, FontRole::Header)):
        settext(title):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 36.0):
        zoom(0.62):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(subtitle):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 76.0):
        zoom(0.9):
        maxwidth(pane_w - 44.0):
        diffuse(0.82, 0.82, 0.82, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(prompt):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 214.0):
        zoom(0.86):
        maxwidth(pane_w - 72.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));

    if can_save {
        actors.push(act!(quad:
            align(0.5, 0.5):
            xy(cursor_x, answer_y):
            zoomto(145.0, 40.0):
            diffuse(accent[0], accent[1], accent[2], 1.0):
            z(SYNC_OVERLAY_Z + 4)
        ));
        actors.push(act!(text:
            font(machine_font_key(machine_font, FontRole::Header)):
            settext(tr("Common", "Yes")):
            align(0.5, 0.5):
            xy(choice_yes_x, answer_y):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SYNC_OVERLAY_Z + 5):
            horizalign(center)
        ));
        actors.push(act!(text:
            font(machine_font_key(machine_font, FontRole::Header)):
            settext(tr("Common", "No")):
            align(0.5, 0.5):
            xy(choice_no_x, answer_y):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SYNC_OVERLAY_Z + 5):
            horizalign(center)
        ));
    }

    actors.push(act!(text:
        font("miso"):
        settext(tr("SelectMusic", "ManualSyncHelp")):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + pane_h - 26.0):
        zoom(0.74):
        maxwidth(pane_w - 40.0):
        diffuse(0.85, 0.85, 0.85, 1.0):
        z(SYNC_OVERLAY_Z + 4):
        horizalign(center)
    ));
}


