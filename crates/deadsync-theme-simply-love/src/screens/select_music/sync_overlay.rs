use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NullOrDieOverlayPhase {
    Running,
    Ready,
    Failed,
    AnalysisUnavailable,
}

pub(super) struct NullOrDieOverlayData {
    pub(super) simfile_path: PathBuf,
    pub(super) song_title: String,
    pub(super) chart_label: String,
    pub(super) kernel_target: crate::SimplyLoveSyncKernelTarget,
    pub(super) kernel_type: crate::SimplyLoveSyncKernel,
    pub(super) graph_mode: SyncGraphMode,
    pub(super) graph_orientation: GraphOrientation,
    pub(super) graph_origin: GraphOrigin,
    pub(super) confidence_threshold: f64,
    pub(super) cols: usize,
    pub(super) freq_rows: usize,
    pub(super) total_beats: usize,
    pub(super) digest_rows: usize,
    pub(super) times_ms: Vec<f64>,
    pub(super) freq_domain: Vec<f64>,
    pub(super) beat_digest: Vec<f64>,
    pub(super) digest_col_sums: Vec<f64>,
    pub(super) post_rows: usize,
    pub(super) post_kernel: Vec<f64>,
    pub(super) convolution: Vec<f64>,
    pub(super) curve_mesh: Option<Arc<Vec<MeshVertex>>>,
    pub(super) edge_discard: usize,
    pub(super) beats_processed: usize,
    pub(super) preview_bias_ms: Option<f64>,
    pub(super) final_bias_ms: Option<f64>,
    pub(super) final_confidence: Option<f64>,
    pub(super) result_cached: bool,
    pub(super) phase: NullOrDieOverlayPhase,
    pub(super) phase_changed_at: Instant,
    pub(super) error_text: Option<String>,
    pub(super) manual_delta_seconds: f32,
    pub(super) nav_held_dir: Option<i8>,
    pub(super) nav_held_since: Option<Instant>,
    pub(super) nav_last_tick_at: Option<Instant>,
    pub(super) nav_last_sfx_at: Option<Instant>,
    pub(super) confirm_selection: Option<ConfirmAction>,
    /// Game-thread-owned, one-entry review-tree cache. The first non-running
    /// frame warms it; worker/input mutations, color, font, or viewport changes
    /// replace it, and closing the overlay drops it. Its fixed bound needs no
    /// eviction policy or instrumentation.
    pub(super) presentation_revision: u64,
    pub(super) presentation: RefCell<Option<NullOrDiePresentation>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NullOrDiePresentationKey {
    pub(super) revision: u64,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) screen_width_bits: u32,
    pub(super) screen_height_bits: u32,
}

pub(super) struct NullOrDiePresentation {
    pub(super) key: NullOrDiePresentationKey,
    pub(super) children: Arc<[Actor]>,
}

impl NullOrDieOverlayData {
    #[inline(always)]
    pub(super) fn invalidate_presentation(&mut self) {
        self.presentation_revision = self.presentation_revision.wrapping_add(1);
        self.presentation.get_mut().take();
    }
}

pub(super) enum ManualSyncTarget {
    Pack {
        pack_name: String,
        simfile_paths: Vec<PathBuf>,
    },
}

pub(super) struct ManualSyncOverlayData {
    pub(super) target: ManualSyncTarget,
    pub(super) delta_seconds: f32,
    pub(super) yes_selected: bool,
}

pub(super) enum SyncOverlayState {
    Hidden,
    NullOrDie(Box<NullOrDieOverlayData>),
    Manual(ManualSyncOverlayData),
}


#[inline(always)]
pub(super) fn sync_bias_axis_pos(bias_ms: f64, times_ms: &[f64], axis_len: f32, reverse: bool) -> f32 {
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

pub(super) fn sync_heat_source(overlay: &NullOrDieOverlayData) -> Option<(&[f64], usize, usize)> {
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

pub(super) fn sync_beat_axis_rows(overlay: &NullOrDieOverlayData) -> Option<usize> {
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

pub(super) fn sync_beat_marker_rows(total_rows: usize) -> [Option<usize>; 3] {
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

pub(super) fn sync_beat_row_y(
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
pub(super) fn sync_heat_clim_pct(overlay: &NullOrDieOverlayData) -> Option<(f64, f64)> {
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
pub(super) fn sync_overlay_graph_size() -> (f32, f32) {
    (widescale(520.0, 640.0) - 80.0, 132.0)
}

pub(super) fn set_sync_overlay_phase(overlay: &mut NullOrDieOverlayData, phase: NullOrDieOverlayPhase) {
    if overlay.phase != phase {
        overlay.phase = phase;
        overlay.phase_changed_at = Instant::now();
        exit_confirm_mode(overlay);
        overlay.invalidate_presentation();
    }
}

pub(super) fn sync_beat_rate(overlay: &NullOrDieOverlayData) -> Option<u32> {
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

pub(super) fn sync_overlay_graph_cols(overlay: &NullOrDieOverlayData) -> SyncGraphCols {
    sync_graph_cols(
        overlay.cols,
        &overlay.times_ms,
        overlay.graph_orientation,
        overlay.final_bias_ms.or(overlay.preview_bias_ms),
    )
}

pub(super) fn refresh_sync_overlay_heat_texture(overlay: &NullOrDieOverlayData) {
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

pub(super) fn refresh_sync_overlay_curve_mesh(overlay: &mut NullOrDieOverlayData) {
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
pub(super) struct NullOrDieOverlayRefresh {
    pub(super) heat: bool,
    pub(super) curve: bool,
}

impl NullOrDieOverlayRefresh {
    #[inline(always)]
    pub(super) const fn heat(&mut self) {
        self.heat = true;
    }

    #[inline(always)]
    pub(super) const fn meshes(&mut self) {
        self.heat = true;
        self.curve = true;
    }

    pub(super) fn flush(self, overlay: &mut NullOrDieOverlayData) {
        if self.heat {
            refresh_sync_overlay_heat_texture(overlay);
        }
        if self.curve {
            refresh_sync_overlay_curve_mesh(overlay);
        }
    }
}

pub(super) fn push_null_or_die_overlay(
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

pub(super) fn push_null_or_die_overlay_unreserved(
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

pub(super) fn push_sync_overlay(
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

pub(super) fn push_manual_sync_overlay(
    actors: &mut Vec<Actor>,
    overlay: &ManualSyncOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    actors.reserve(22);
    push_manual_sync_overlay_unreserved(actors, overlay, active_color_index, machine_font);
}

pub(super) fn push_manual_sync_overlay_unreserved(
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


#[inline(always)]
pub(super) fn hide_sync_overlay(state: &mut State) {
    if matches!(
        &state.sync_overlay,
        SyncOverlayState::NullOrDie(overlay)
            if overlay.phase == NullOrDieOverlayPhase::Running
    ) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::CancelAnalysis(
                crate::SimplyLoveSyncOwner::SelectMusicSong,
            ),
        );
    }
    state.sync_overlay = SyncOverlayState::Hidden;
}

#[inline(always)]
pub(super) const fn selected_steps_index_for_sync(state: &State) -> usize {
    match (state.session.play_style, state.session.player_side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => state.p2_selected_steps_index,
        _ => state.selected_steps_index,
    }
}


#[inline(always)]
pub(super) fn sync_kernel_row(kind: crate::SimplyLoveSyncKernel) -> [f64; 5] {
    if kind == crate::SimplyLoveSyncKernel::Loudest {
        [1.0, 3.0, 10.0, 3.0, 1.0]
    } else {
        [1.0, 1.0, 0.0, -1.0, -1.0]
    }
}

pub(super) fn sync_convolution_from_digest_sums(
    col_sums: &[f64],
    kind: crate::SimplyLoveSyncKernel,
) -> Vec<f64> {
    let cols = col_sums.len();
    if cols == 0 {
        return Vec::new();
    }
    let kernel = sync_kernel_row(kind);
    let mut out = vec![0.0; cols];
    for (c, out_val) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (k, &weight) in kernel.iter().enumerate() {
            let cc = (c as isize - k as isize + 2).rem_euclid(cols as isize) as usize;
            sum = col_sums[cc].mul_add(weight, sum);
        }
        *out_val = sum * 5.0;
    }
    out
}

pub(super) fn sync_peak_bias_ms(convolution: &[f64], times_ms: &[f64], edge_discard: usize) -> Option<f64> {
    if convolution.is_empty() {
        return None;
    }
    let edge = edge_discard.min(convolution.len().saturating_sub(1) / 2);
    if convolution.len() <= edge.saturating_mul(2) {
        return None;
    }
    let mut peak_ix = edge;
    let mut peak_val = f64::NEG_INFINITY;
    for (i, &value) in convolution
        .iter()
        .enumerate()
        .skip(edge)
        .take(convolution.len().saturating_sub(edge * 2))
    {
        if value > peak_val {
            peak_val = value;
            peak_ix = i;
        }
    }
    if times_ms.len() == convolution.len() {
        times_ms.get(peak_ix).copied()
    } else {
        let half = (convolution.len() / 2) as isize;
        Some((peak_ix as isize - half) as f64)
    }
}

#[inline(always)]
pub(super) fn sync_apply_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    overlay
        .final_bias_ms
        .map(|bias_ms| -(bias_ms as f32) * 0.001)
        .filter(|v| v.is_finite())
}

#[inline(always)]
pub(super) fn sync_delta_seconds_to_bias_ms(delta_seconds: f32) -> f64 {
    -f64::from(delta_seconds) * 1000.0
}

pub(super) fn suggested_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    if overlay.phase != NullOrDieOverlayPhase::Ready {
        return None;
    }
    sync_apply_delta_seconds(overlay)
}

pub(super) fn combined_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> f32 {
    let suggested = suggested_sync_delta_seconds(overlay).unwrap_or(0.0);
    suggested + overlay.manual_delta_seconds
}

pub(super) fn combined_sync_quantized_delta(overlay: &NullOrDieOverlayData) -> f32 {
    sync_quantized_offset(combined_sync_delta_seconds(overlay))
}

pub(super) fn combined_sync_has_change(overlay: &NullOrDieOverlayData) -> bool {
    combined_sync_quantized_delta(overlay).abs() >= 0.000_005
}

pub(super) fn sync_marker_bias_ms(overlay: &NullOrDieOverlayData) -> Option<f64> {
    let combined = combined_sync_delta_seconds(overlay);
    if combined.abs() >= 0.000_001 {
        Some(sync_delta_seconds_to_bias_ms(combined))
    } else {
        overlay.preview_bias_ms
    }
}

#[inline(always)]
pub(super) fn sync_quantized_offset(v: f32) -> f32 {
    (v / 0.000_01).round() * 0.000_01
}

/// Rounds a candidate sync delta to the nearest whole millisecond. Used at
/// apply time for the Sync Song overlay so that the value committed to the
/// simfile lands on a clean 1 ms boundary, even though the LEFT/RIGHT
/// movement behavior accumulates at 0.01 ms granularity for a smooth feel
/// while nudging.
#[inline(always)]
pub(super) fn sync_round_to_ms(v: f32) -> f32 {
    (v * 1_000.0).round() / 1_000.0
}

pub(super) fn sync_song_hold_tick_interval(hold_elapsed: Duration) -> Duration {
    // Each tier fires a single 1 ms nudge at this interval. Effective speeds
    // mirror the legacy 0.01 ms × 30 Hz ramp: 0.3 / 3 / 15 / 30 / 60 ms/sec.
    let secs = hold_elapsed.as_secs_f32();
    if secs < 0.5 {
        Duration::from_nanos(3_333_333_333) // ~0.3 Hz → 0.3 ms/sec
    } else if secs < 1.5 {
        Duration::from_nanos(333_333_333) // ~3 Hz → 3 ms/sec
    } else if secs < 3.0 {
        Duration::from_nanos(66_666_667) // ~15 Hz → 15 ms/sec
    } else if secs < 5.0 {
        Duration::from_nanos(33_333_333) // ~30 Hz → 30 ms/sec
    } else {
        Duration::from_nanos(16_666_667) // ~60 Hz → 60 ms/sec
    }
}

pub(super) fn apply_sync_song_manual_nudge(overlay: &mut NullOrDieOverlayData, delta_seconds: f32) {
    overlay.manual_delta_seconds += delta_seconds;
    overlay.invalidate_presentation();
}

pub(super) fn begin_sync_song_hold(overlay: &mut NullOrDieOverlayData, dir: i8) {
    let now = Instant::now();
    overlay.nav_held_dir = Some(dir);
    overlay.nav_held_since = Some(now);
    overlay.nav_last_tick_at = Some(now);
    overlay.nav_last_sfx_at = Some(now);
}

pub(super) const fn clear_sync_song_hold(overlay: &mut NullOrDieOverlayData) {
    overlay.nav_held_dir = None;
    overlay.nav_held_since = None;
    overlay.nav_last_tick_at = None;
    overlay.nav_last_sfx_at = None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConfirmAction {
    Confirm,
    Edit,
    Discard,
}

impl ConfirmAction {
    const ALL: [Self; 3] = [Self::Edit, Self::Confirm, Self::Discard];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::Edit => 0,
            Self::Confirm => 1,
            Self::Discard => 2,
        }
    }

    pub(super) fn step(self, dir: i8) -> Self {
        let next = (self.index() as i32 + i32::from(dir)).clamp(0, 2) as usize;
        Self::ALL[next]
    }
}

pub(super) fn enter_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        return;
    }
    // Default to the Confirm button (now the middle of [Edit] [Confirm]
    // [Discard]) so SELECT-SELECT activates the most likely intent: apply
    // the change and close. LEFT navigates to Edit (return to nudging),
    // RIGHT to Discard.
    overlay.confirm_selection = Some(ConfirmAction::Confirm);
    overlay.invalidate_presentation();
    // Cancel any in-progress LEFT/RIGHT nudge ramp so it can't keep mutating
    // the sync delta after the user has switched modes.
    clear_sync_song_hold(overlay);
}

pub(super) fn exit_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        overlay.invalidate_presentation();
    }
    overlay.confirm_selection = None;
    clear_sync_song_hold(overlay);
}

#[derive(Default)]
pub(super) struct SyncTickOutcome {
    pub(super) play_hold_sfx: bool,
}

pub(super) fn tick_sync_song_hold(overlay: &mut NullOrDieOverlayData) -> SyncTickOutcome {
    let mut outcome = SyncTickOutcome::default();
    if !matches!(
        overlay.phase,
        NullOrDieOverlayPhase::Ready
            | NullOrDieOverlayPhase::Failed
            | NullOrDieOverlayPhase::AnalysisUnavailable
    ) {
        clear_sync_song_hold(overlay);
        exit_confirm_mode(overlay);
        return outcome;
    }

    // While the user is reviewing in Confirm mode, LEFT/RIGHT navigates
    // buttons rather than nudging — never let an in-flight ramp keep
    // applying nudges to the sync delta in the background.
    if overlay.confirm_selection.is_some() {
        clear_sync_song_hold(overlay);
        return outcome;
    }

    if let Some(dir) = overlay.nav_held_dir {
        let (Some(held_since), Some(last_tick)) =
            (overlay.nav_held_since, overlay.nav_last_tick_at)
        else {
            clear_sync_song_hold(overlay);
            return outcome;
        };

        let now = Instant::now();
        let hold_elapsed = now.saturating_duration_since(held_since);
        let mut nav_should_sfx = false;
        let tick_interval = sync_song_hold_tick_interval(hold_elapsed);
        if hold_elapsed >= SYNC_SONG_HOLD_INITIAL_DELAY
            && now.saturating_duration_since(last_tick) >= tick_interval
        {
            let step = SYNC_SONG_TAP_STEP_SECONDS * f32::from(dir);
            apply_sync_song_manual_nudge(overlay, step);
            overlay.nav_last_tick_at = Some(now);

            nav_should_sfx = match overlay.nav_last_sfx_at {
                None => true,
                Some(t) => now.saturating_duration_since(t) >= SYNC_SONG_HOLD_SFX_INTERVAL,
            };
            if nav_should_sfx {
                overlay.nav_last_sfx_at = Some(now);
            }
        }
        outcome.play_hold_sfx = nav_should_sfx;
    }

    outcome
}

pub(super) fn sync_action_label_short(apply_ms: f32) -> Arc<str> {
    let magnitude = apply_ms.abs();
    if magnitude < 0.5 {
        tr("SelectMusic", "SyncActionNoChange")
    } else if apply_ms > 0.0 {
        tr("SelectMusic", "SyncActionAdvanceShort")
    } else {
        tr("SelectMusic", "SyncActionDelayShort")
    }
}

pub(super) enum SyncStatusLine {
    Plain(Arc<str>),
    Labeled { label: Arc<str>, value: Arc<str> },
}

pub(super) fn build_sync_status_lines(overlay: &NullOrDieOverlayData) -> Vec<SyncStatusLine> {
    let manual_q_seconds = sync_quantized_offset(overlay.manual_delta_seconds);
    let manual_q_ms = manual_q_seconds * 1000.0;
    let has_manual = manual_q_ms.abs() >= 0.001;

    let labeled = |label_key: &str, value: Arc<str>| -> SyncStatusLine {
        SyncStatusLine::Labeled {
            label: tr("SelectMusic", label_key),
            value,
        }
    };

    match overlay.phase {
        NullOrDieOverlayPhase::Running => {
            let progress = match overlay.total_beats.max(overlay.beats_processed) {
                0 => tr("SelectMusic", "BeatZero"),
                total => tr_fmt(
                    "SelectMusic",
                    "BeatProgress",
                    &[
                        ("current", &overlay.beats_processed.min(total).to_string()),
                        ("total", &total.to_string()),
                    ],
                ),
            };
            let line = match sync_beat_rate(overlay) {
                Some(rate) => {
                    let rate_text = tr_fmt(
                        "SelectMusic",
                        "SyncBeatRate",
                        &[("rate", &rate.to_string())],
                    );
                    Arc::from(format!("{progress}  ·  {rate_text}"))
                }
                None => progress,
            };
            vec![SyncStatusLine::Plain(line)]
        }
        NullOrDieOverlayPhase::Ready => {
            let suggested_seconds = sync_apply_delta_seconds(overlay).unwrap_or(0.0);
            let suggested_ms = suggested_seconds * 1000.0;
            let confidence_pct = sync_confidence_percent(overlay.final_confidence);
            let total_seconds = suggested_seconds + manual_q_seconds;
            let apply_ms = sync_round_to_ms(total_seconds) * 1000.0;

            vec![
                labeled(
                    "SyncRowLabelSuggested",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithConfidence",
                        &[
                            ("ms", &format!("{suggested_ms:+.2}")),
                            ("confidence", &confidence_pct.to_string()),
                        ],
                    ),
                ),
                labeled(
                    "SyncRowLabelManual",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueMs",
                        &[("ms", &format!("{manual_q_ms:+.2}"))],
                    ),
                ),
                labeled(
                    "SyncRowLabelAdjust",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithAction",
                        &[
                            ("ms", &format!("{apply_ms:+.0}")),
                            ("action", &sync_action_label_short(apply_ms)),
                        ],
                    ),
                ),
            ]
        }
        NullOrDieOverlayPhase::Failed => {
            let err: Arc<str> = overlay
                .error_text
                .as_deref()
                .map(Arc::from)
                .unwrap_or_else(|| tr("SelectMusic", "UnknownSyncError"));
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    SyncStatusLine::Plain(err),
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(err)]
            }
        }
        NullOrDieOverlayPhase::AnalysisUnavailable => {
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(tr(
                    "SelectMusic",
                    "SyncAnalysisUnavailable",
                ))]
            }
        }
    }
}

#[inline(always)]
pub(super) fn sync_confidence_percent(confidence: Option<f64>) -> u32 {
    (confidence.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32
}

pub(super) fn sync_low_confidence_warning(confidence: Option<f64>, threshold: f64) -> Option<String> {
    let confidence = confidence?;
    if confidence >= threshold {
        return None;
    }
    let confidence_pct = sync_confidence_percent(Some(confidence));
    let threshold_pct = (threshold.clamp(0.0, 1.0) * 100.0).round() as u32;
    Some(
        tr_fmt(
            "SelectMusic",
            "SyncLowConfidenceWarning",
            &[
                ("confidence_pct", &confidence_pct.to_string()),
                ("threshold_pct", &threshold_pct.to_string()),
            ],
        )
        .to_string(),
    )
}

pub(super) fn sync_graph_label(overlay: &NullOrDieOverlayData) -> Arc<str> {
    if overlay.graph_mode == SyncGraphMode::PostKernelFingerprint
        && (overlay.post_rows == 0
            || overlay.post_kernel.len() != overlay.post_rows.saturating_mul(overlay.cols))
    {
        tr("SelectMusic", "PostKernelBuilding")
    } else {
        Arc::from(overlay.graph_mode.label())
    }
}

#[inline(always)]
pub(super) fn manual_sync_has_change(overlay: &ManualSyncOverlayData) -> bool {
    sync_quantized_offset(overlay.delta_seconds).abs() >= 0.000_1
}

pub(super) fn sync_direction(delta: f32) -> &'static str {
    if delta > 0.0 { "earlier" } else { "later" }
}

pub(super) fn sync_overlay_title(overlay: &ManualSyncOverlayData) -> std::sync::Arc<str> {
    match overlay.target {
        ManualSyncTarget::Pack { .. } => tr("SelectMusic", "ManualSyncPackTitle"),
    }
}

pub(super) fn sync_overlay_subtitle(overlay: &ManualSyncOverlayData) -> String {
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => tr_fmt(
            "SelectMusic",
            "ManualSyncPackSubtitle",
            &[
                ("pack", pack_name),
                ("count", &unique_sync_paths(simfile_paths).len().to_string()),
            ],
        )
        .to_string(),
    }
}

pub(super) fn sync_overlay_change_line(overlay: &ManualSyncOverlayData) -> Option<String> {
    let delta = sync_quantized_offset(overlay.delta_seconds);
    if delta.abs() < 0.000_1 {
        return None;
    }
    let direction = sync_direction(delta);
    match &overlay.target {
        ManualSyncTarget::Pack { .. } => Some(format!(
            "Pack offsets move by {delta:+.3} (notes {direction})"
        )),
    }
}

pub(super) fn sync_overlay_prompt_text(overlay: &ManualSyncOverlayData) -> String {
    let Some(change_line) = sync_overlay_change_line(overlay) else {
        return tr("SelectMusic", "ManualSyncNoChange").to_string();
    };

    let mut prompt = String::with_capacity(256);
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => {
            prompt.push_str(&tr_fmt(
                "SelectMusic",
                "ManualSyncPackFilesLine",
                &[("count", &unique_sync_paths(simfile_paths).len().to_string())],
            ));
            prompt.push('\n');
            prompt.push_str(pack_name);
            prompt.push_str(":\n\n");
        }
    }
    prompt.push_str(&change_line);
    prompt.push_str("\n\n");
    prompt.push_str(&tr("SelectMusic", "SyncSaveQuestion"));
    prompt.push('\n');
    prompt.push_str(&tr("SelectMusic", "SyncDiscardWarning"));
    prompt
}

pub(super) fn unique_sync_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut unique = Vec::with_capacity(paths.len());
    for path in paths {
        if !unique.iter().any(|known| known == path) {
            unique.push(path.clone());
        }
    }
    unique
}

pub(super) fn selected_pack_sync_paths(state: &State, target_pack_key: &str) -> Vec<PathBuf> {
    let mut current_pack_key: Option<&str> = None;
    let mut paths = Vec::new();
    for entry in state.group_entries.iter() {
        match entry {
            MusicWheelEntry::PackHeader {
                name,
                pack_key: entry_pack_key,
                ..
            } => {
                current_pack_key = Some(entry_pack_key.as_deref().unwrap_or_else(|| name.as_ref()));
            }
            MusicWheelEntry::Song(song) if current_pack_key == Some(target_pack_key) => {
                paths.push(song.simfile_path.clone());
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    unique_sync_paths(&paths)
}

pub(super) fn prepare_sync_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
}

pub(super) fn sync_overlay_apply_beat(
    overlay: &mut NullOrDieOverlayData,
    beat_seq: usize,
    row: Vec<f64>,
    freq_delta: Option<Vec<f64>>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    if let Some(freq_delta) = freq_delta
        && overlay.phase == NullOrDieOverlayPhase::Running
        && overlay.cols > 0
        && overlay.freq_rows > 0
        && freq_delta.len() == overlay.freq_rows.saturating_mul(overlay.cols)
    {
        if overlay.freq_domain.len() != freq_delta.len() {
            overlay.freq_domain.resize(freq_delta.len(), 0.0);
        }
        for (sum, value) in overlay.freq_domain.iter_mut().zip(freq_delta) {
            *sum += value;
        }
        refresh.heat();
    }

    if overlay.phase != NullOrDieOverlayPhase::Running
        || overlay.kernel_target != crate::SimplyLoveSyncKernelTarget::Digest
        || overlay.cols == 0
        || row.len() != overlay.cols
    {
        return;
    }

    overlay.beats_processed = overlay.beats_processed.max(beat_seq + 1);
    overlay.digest_rows = overlay.beats_processed;
    overlay.beat_digest.extend_from_slice(row.as_slice());
    for (sum, value) in overlay.digest_col_sums.iter_mut().zip(row.iter().copied()) {
        *sum += value;
    }
    overlay.convolution =
        sync_convolution_from_digest_sums(&overlay.digest_col_sums, overlay.kernel_type);
    overlay.preview_bias_ms = sync_peak_bias_ms(
        &overlay.convolution,
        &overlay.times_ms,
        overlay.edge_discard,
    );
    refresh.meshes();
}

pub(super) fn sync_overlay_apply_event(
    overlay: &mut NullOrDieOverlayData,
    event: crate::SimplyLoveSyncStreamEvent,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match event {
        crate::SimplyLoveSyncStreamEvent::Init {
            cols,
            freq_rows,
            planned_beats,
            kernel_target,
            kernel,
            times_ms,
        } => {
            overlay.cols = cols;
            overlay.freq_rows = freq_rows;
            overlay.total_beats = planned_beats;
            overlay.digest_rows = 0;
            overlay.times_ms = times_ms;
            overlay.freq_domain.clear();
            overlay.beat_digest.clear();
            overlay.kernel_target = kernel_target;
            overlay.kernel_type = kernel;
            overlay.digest_col_sums = vec![0.0; cols];
            overlay.post_rows = 0;
            overlay.post_kernel.clear();
            overlay.convolution.clear();
            overlay.curve_mesh = None;
            overlay.beats_processed = 0;
            overlay.preview_bias_ms = None;
        }
        crate::SimplyLoveSyncStreamEvent::Beat {
            beat_seq,
            digest_row,
            freq_delta,
        } => sync_overlay_apply_beat(overlay, beat_seq, digest_row, freq_delta, refresh),
        crate::SimplyLoveSyncStreamEvent::Convolution {
            rows,
            post_kernel,
            convolution,
            edge_discard,
        } => {
            overlay.post_rows = rows;
            overlay.post_kernel = post_kernel;
            overlay.convolution = convolution;
            overlay.edge_discard = edge_discard;
            overlay.preview_bias_ms = sync_peak_bias_ms(
                &overlay.convolution,
                &overlay.times_ms,
                overlay.edge_discard,
            );
            refresh.meshes();
        }
        crate::SimplyLoveSyncStreamEvent::Done(estimate) => {
            overlay.final_bias_ms = Some(estimate.bias_ms);
            overlay.final_confidence = Some(estimate.confidence);
        }
    }
}

pub(super) fn sync_overlay_apply_result(
    overlay: &mut NullOrDieOverlayData,
    result: Result<crate::SimplyLoveSyncSongResult, String>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match result {
        Ok(result) => {
            overlay.result_cached = result.cached;
            if overlay.times_ms.is_empty() {
                overlay.times_ms.clone_from(&result.plot.times_ms);
                overlay.cols = result.plot.cols;
            }
            overlay.freq_rows = result.plot.freq_rows;
            overlay.freq_domain.clone_from(&result.plot.freq_domain);
            overlay.total_beats = overlay.total_beats.max(result.plot.digest_rows);
            overlay.beats_processed = overlay.beats_processed.max(result.plot.digest_rows);
            if overlay.beat_digest.len() != result.plot.beat_digest.len() {
                overlay.beat_digest.clone_from(&result.plot.beat_digest);
            }
            overlay.digest_rows = result.plot.digest_rows;
            overlay.post_rows = result.plot.post_rows;
            overlay.post_kernel.clone_from(&result.plot.post_kernel);
            if overlay.convolution.is_empty() {
                overlay.convolution.clone_from(&result.plot.convolution);
                overlay.edge_discard = result.plot.edge_discard;
            }
            overlay.final_bias_ms = Some(result.estimate.bias_ms);
            overlay.final_confidence = Some(result.estimate.confidence);
            if overlay.preview_bias_ms.is_none() {
                overlay.preview_bias_ms = sync_peak_bias_ms(
                    &overlay.convolution,
                    &overlay.times_ms,
                    overlay.edge_discard,
                );
            }
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Ready);
            refresh.meshes();
        }
        Err(err) => {
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
            overlay.error_text = Some(err);
        }
    }
}

pub(super) fn apply_song_sync_events(
    overlay: &mut NullOrDieOverlayData,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    let has_events = !events.is_empty();
    let mut refresh = NullOrDieOverlayRefresh::default();
    for event in events.drain(..) {
        match event {
            crate::SimplyLoveSyncEvent::SongStream(event) => {
                sync_overlay_apply_event(overlay, event, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::SongFinished(result) => {
                sync_overlay_apply_result(overlay, result, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::RowStarted { .. }
            | crate::SimplyLoveSyncEvent::RowInit { .. }
            | crate::SimplyLoveSyncEvent::RowBeat { .. }
            | crate::SimplyLoveSyncEvent::RowCached { .. }
            | crate::SimplyLoveSyncEvent::RowFinished { .. }
            | crate::SimplyLoveSyncEvent::BatchSaveFinished { .. }
            | crate::SimplyLoveSyncEvent::Finished => {}
            crate::SimplyLoveSyncEvent::Disconnected => {
                if overlay.phase == NullOrDieOverlayPhase::Running {
                    set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
                    overlay.error_text =
                        Some(tr("SelectMusic", "SyncWorkerDisconnected").to_string());
                }
            }
        }
    }
    refresh.flush(overlay);
    if has_events {
        overlay.invalidate_presentation();
    }
}

pub fn apply_sync_analysis_events(
    state: &mut State,
    owner: crate::SimplyLoveSyncOwner,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    match owner {
        crate::SimplyLoveSyncOwner::SelectMusicSong => {
            if let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay {
                apply_song_sync_events(overlay, events);
            } else {
                events.clear();
            }
        }
        crate::SimplyLoveSyncOwner::SelectMusicPack => {
            for event in events.drain(..) {
                crate::screens::pack_sync::apply_event(&mut state.pack_sync_overlay, event);
            }
        }
        crate::SimplyLoveSyncOwner::OptionsPack
        | crate::SimplyLoveSyncOwner::ContentBrowserPack => {
            events.clear();
        }
    }
}

pub(super) fn show_sync_song_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let song = song.clone();
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = selected_steps_index_for_sync(state);
    let chart_ix = selected_chart_ix_for_sync(song.as_ref(), target_chart_type, steps_index);
    let chart = chart_ix.and_then(|ix| song.charts.get(ix));
    let chart_label = chart.map(sync_chart_label).unwrap_or_default();

    prepare_sync_overlay(state);

    let graph_mode = state.sync_graph_mode;
    let graph_orientation = state.sync_graph_orientation;
    let graph_origin = state.sync_graph_origin;
    let confidence_threshold = f64::from(state.sync_confidence_percent) / 100.0;

    let simfile_path = song.simfile_path.clone();
    let song_title = song.display_full_title(false);

    let phase = if let (Some(chart_ix), Some(_)) = (chart_ix, chart) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::StartAnalysis {
                owner: crate::SimplyLoveSyncOwner::SelectMusicSong,
                targets: vec![crate::SimplyLoveSyncTarget {
                    song: song.clone(),
                    chart_ix,
                }],
                emit_freq_delta: matches!(graph_mode, SyncGraphMode::Frequency),
            },
        );
        NullOrDieOverlayPhase::Running
    } else {
        NullOrDieOverlayPhase::AnalysisUnavailable
    };

    state.sync_overlay = SyncOverlayState::NullOrDie(Box::new(NullOrDieOverlayData {
        simfile_path,
        song_title,
        chart_label,
        kernel_target: crate::SimplyLoveSyncKernelTarget::Digest,
        kernel_type: crate::SimplyLoveSyncKernel::Rising,
        graph_mode,
        graph_orientation,
        graph_origin,
        confidence_threshold,
        cols: 0,
        freq_rows: 0,
        total_beats: 0,
        digest_rows: 0,
        times_ms: Vec::new(),
        freq_domain: Vec::new(),
        beat_digest: Vec::new(),
        digest_col_sums: Vec::new(),
        post_rows: 0,
        post_kernel: Vec::new(),
        convolution: Vec::new(),
        curve_mesh: None,
        edge_discard: 2,
        beats_processed: 0,
        preview_bias_ms: None,
        final_bias_ms: None,
        final_confidence: None,
        result_cached: false,
        phase,
        phase_changed_at: Instant::now(),
        error_text: None,
        manual_delta_seconds: 0.0,
        nav_held_dir: None,
        nav_held_since: None,
        nav_last_tick_at: None,
        nav_last_sfx_at: None,
        confirm_selection: None,
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }));
}

pub(super) fn show_sync_pack_overlay(state: &mut State) {
    let Some(MusicWheelEntry::PackHeader { name, pack_key, .. }) =
        state.entries.get(state.selected_index)
    else {
        return;
    };
    let pack_name = name.to_string();
    let pack_key = pack_key.as_deref().unwrap_or_else(|| name.as_ref());
    let simfile_paths = selected_pack_sync_paths(state, pack_key);
    if simfile_paths.is_empty() {
        return;
    }
    prepare_sync_overlay(state);
    state.sync_overlay = SyncOverlayState::Manual(ManualSyncOverlayData {
        target: ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        },
        delta_seconds: 0.0,
        yes_selected: true,
    });
}

pub(super) fn sync_overlay_apply_action(overlay: &ManualSyncOverlayData) -> Option<ThemeEffect> {
    if !overlay.yes_selected || !manual_sync_has_change(overlay) {
        return None;
    }
    let delta_seconds = sync_quantized_offset(overlay.delta_seconds);
    match &overlay.target {
        ManualSyncTarget::Pack { simfile_paths, .. } => {
            let changes = unique_sync_paths(simfile_paths)
                .into_iter()
                .map(|simfile_path| SongOffsetSyncChange {
                    simfile_path,
                    delta_seconds,
                })
                .collect::<Vec<_>>();
            (!changes.is_empty()).then_some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Sync(
                    crate::SimplyLoveSyncRequest::ApplySongOffsetBatch {
                        owner: crate::SimplyLoveSyncOwner::SelectMusicPack,
                        changes,
                    },
                ),
            ))
        }
    }
}

pub(super) fn handle_manual_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }

    let mut close_overlay = false;
    let mut apply_action = None;
    let mut play_change = false;
    let mut play_start = false;

    {
        let SyncOverlayState::Manual(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                overlay.delta_seconds += SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                overlay.delta_seconds -= SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up => {
                if !overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = true;
                    play_change = true;
                }
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down => {
                if overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = false;
                    play_change = true;
                }
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                apply_action = sync_overlay_apply_action(overlay);
                close_overlay = true;
                play_start = true;
            }
            VirtualAction::p1_back
            | VirtualAction::p2_back
            | VirtualAction::p1_select
            | VirtualAction::p2_select => {
                close_overlay = true;
                play_start = true;
            }
            _ => {}
        }
    }

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    apply_action.unwrap_or(ThemeEffect::None)
}

pub(super) fn handle_null_or_die_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    let mut close_overlay = false;
    let mut apply_sync: Option<(PathBuf, f32)> = None;
    let mut play_change = false;
    let mut play_start = false;
    let mut play_unjoin = false;

    {
        let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };

        if !ev.pressed {
            match ev.action {
                VirtualAction::p1_left
                | VirtualAction::p1_menu_left
                | VirtualAction::p2_left
                | VirtualAction::p2_menu_left => {
                    if overlay.nav_held_dir == Some(1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                VirtualAction::p1_right
                | VirtualAction::p1_menu_right
                | VirtualAction::p2_right
                | VirtualAction::p2_menu_right => {
                    if overlay.nav_held_dir == Some(-1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                _ => {}
            }
        } else {
            match overlay.phase {
                NullOrDieOverlayPhase::Running => match ev.action {
                    VirtualAction::p1_start
                    | VirtualAction::p2_start
                    | VirtualAction::p1_back
                    | VirtualAction::p2_back
                    | VirtualAction::p1_select
                    | VirtualAction::p2_select => {
                        close_overlay = true;
                        play_start = true;
                    }
                    _ => {}
                },
                NullOrDieOverlayPhase::Ready
                | NullOrDieOverlayPhase::Failed
                | NullOrDieOverlayPhase::AnalysisUnavailable => match overlay.confirm_selection {
                    Some(selected) => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            let next = selected.step(-1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            let next = selected.step(1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => match selected {
                            ConfirmAction::Confirm => {
                                if combined_sync_has_change(overlay) {
                                    // Movement accumulated at 0.01 ms
                                    // granularity for fine-grained feel, but
                                    // commit to the simfile in clean whole-ms
                                    // increments — sub-ms precision is below
                                    // the audible threshold and below typical
                                    // frame timing, so the rounded value is
                                    // what the player actually experiences.
                                    let delta_seconds =
                                        sync_round_to_ms(combined_sync_quantized_delta(overlay));
                                    if delta_seconds.is_finite() && delta_seconds.abs() >= 0.000_5 {
                                        apply_sync =
                                            Some((overlay.simfile_path.clone(), delta_seconds));
                                    }
                                }
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_start = true;
                            }
                            ConfirmAction::Edit => {
                                exit_confirm_mode(overlay);
                                play_start = true;
                            }
                            ConfirmAction::Discard => {
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_unjoin = true;
                            }
                        },
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            // BACK in Confirm mode now cancels the entire
                            // overlay (matching the on-screen "BACK: CANCEL"
                            // hint) — discarding any pending manual nudge
                            // without applying it.
                            exit_confirm_mode(overlay);
                            close_overlay = true;
                            play_unjoin = true;
                        }
                        _ => {}
                    },
                    None => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            apply_sync_song_manual_nudge(overlay, SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, 1);
                            play_change = true;
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            apply_sync_song_manual_nudge(overlay, -SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, -1);
                            play_change = true;
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => {
                            // Always enter Confirm mode on SELECT/START so the
                            // user reaches a consistent review surface
                            // regardless of whether they nudged the offset.
                            // The Confirm button's apply path re-validates
                            // the delta and is a safe no-op when there is
                            // nothing to apply.
                            enter_confirm_mode(overlay);
                            play_start = true;
                        }
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            close_overlay = true;
                            play_start = true;
                        }
                        _ => {}
                    },
                },
            }
        }
    }

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if play_unjoin {
        queue_sfx(state, "assets/sounds/unjoin.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    if let Some((simfile_path, delta_seconds)) = apply_sync {
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
            crate::SimplyLoveSyncRequest::ApplySongOffset {
                simfile_path,
                delta_seconds,
            },
        ));
    }
    ThemeEffect::None
}

pub(super) fn handle_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match &state.sync_overlay {
        SyncOverlayState::Hidden => ThemeEffect::None,
        SyncOverlayState::Manual(_) => handle_manual_sync_overlay_input(state, ev),
        SyncOverlayState::NullOrDie(_) => handle_null_or_die_overlay_input(state, ev),
    }
}

