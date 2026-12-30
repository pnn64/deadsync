use super::*;

#[inline(always)]
pub(super) fn eval_graph_x(time: f32, first: f32, last: f32, graph_width: f32) -> f32 {
    let duration = (last - first).max(0.001);
    ((time - first) / duration).clamp(0.0, 1.0) * graph_width.max(0.0)
}

#[inline(always)]
pub(super) fn fail_seconds_remaining(last: f32, fail_time: f32, music_rate: f32) -> f32 {
    ((last - fail_time.max(0.0)) / valid_music_rate(music_rate)).max(0.0)
}

pub(super) fn course_graph_stage_spans(stages: &[CourseGraphStage], graph_width: f32) -> Vec<(f32, f32)> {
    let total = course_graph_raw_seconds(stages);
    let width = graph_width.max(0.0);
    if total <= 0.0 || width <= 0.0 {
        return Vec::new();
    }

    let mut x = 0.0_f32;
    let mut spans = Vec::with_capacity(stages.len());
    for stage in stages {
        let w = course_graph_stage_seconds(stage) / total * width;
        spans.push((x, w));
        x += w;
    }
    spans
}

pub(super) fn build_eval_density_graph_mesh(
    si: &ScoreInfo,
    graph_width: f32,
    graph_height: f32,
) -> Option<Arc<[MeshVertex]>> {
    if si.is_course_summary() {
        return build_course_density_graph_mesh(
            &si.course_graph_stages,
            graph_width,
            graph_height,
            si.music_rate,
        );
    }

    let last_second = si.graph_last_second.max(si.graph_first_second + 0.001);
    let verts = crate::screens::components::shared::density::build_density_histogram_mesh(
        &si.chart.measure_nps_vec,
        si.chart.max_nps,
        &si.chart.measure_seconds_vec,
        si.graph_first_second,
        last_second,
        graph_width,
        graph_height,
        0.0,
        graph_width,
        Some(0.5),
        0.5,
    );
    (!verts.is_empty()).then(|| Arc::from(verts))
}

pub(super) fn build_eval_scatter_mesh(
    si: &ScoreInfo,
    graph_width: f32,
    scale: eval_graphs::ScatterPlotScale,
    palette: deadsync_theme::color::JudgmentPalette,
) -> Option<Arc<[MeshVertex]>> {
    const GRAPH_H: f32 = 64.0;
    let verts = eval_graphs::build_scatter_mesh_with_palette(
        &si.scatter,
        si.graph_first_second,
        si.graph_last_second,
        si.fail_time,
        si.dim_post_fail_scatter,
        graph_width,
        GRAPH_H,
        si.scatter_worst_window_ms,
        scale,
        palette,
    );
    (!verts.is_empty()).then(|| Arc::from(verts))
}

pub(super) fn build_eval_scatter_bg_mesh(
    si: &ScoreInfo,
    graph_width: f32,
    pane: EvalGraphPane,
    palette: deadsync_theme::color::JudgmentPalette,
) -> Option<Arc<[MeshVertex]>> {
    use eval_graphs::{ScatterPlotScale, build_scatter_background_mesh_with_palette};
    let scale = match pane {
        EvalGraphPane::Itg => ScatterPlotScale::Itg,
        EvalGraphPane::Ex => ScatterPlotScale::Ex,
        EvalGraphPane::HardEx => ScatterPlotScale::HardEx,
        EvalGraphPane::Arrow | EvalGraphPane::Quant | EvalGraphPane::FootParity => return None,
    };
    const GRAPH_H: f32 = 64.0;
    let verts = build_scatter_background_mesh_with_palette(
        graph_width,
        GRAPH_H,
        si.scatter_worst_window_ms,
        scale,
        palette,
    );
    (!verts.is_empty()).then(|| Arc::from(verts))
}

pub(super) fn build_eval_timing_hist_mesh(
    si: &ScoreInfo,
    scale: eval_graphs::TimingHistogramScale,
    smooth: bool,
    palette: deadsync_theme::color::JudgmentPalette,
) -> Option<Arc<[MeshVertex]>> {
    const PANE_W: f32 = 300.0;
    const PANE_H: f32 = 180.0;
    const TOP_H: f32 = 26.0;
    const BOT_H: f32 = 13.0;

    let graph_h = (PANE_H - TOP_H - BOT_H).max(0.0);
    let verts = eval_graphs::build_offset_histogram_mesh_with_palette(
        &si.histogram,
        PANE_W,
        graph_h,
        PANE_H,
        scale,
        smooth,
        palette,
    );
    (!verts.is_empty()).then(|| Arc::from(verts))
}

pub(super) fn course_graph_stripe_actors(
    stages: &[CourseGraphStage],
    graph_width: f32,
    graph_height: f32,
    transparent: bool,
) -> Vec<Actor> {
    const STRIPE_RGBA: [f32; 4] = [
        (16.0 / 255.0) * 1.25 * 1.25,
        (21.0 / 255.0) * 1.25 * 1.25,
        (25.0 / 255.0) * 1.25 * 1.25,
        0.5,
    ];
    let stripe_alpha = eval_panes::eval_style_alpha(transparent, STRIPE_RGBA[3], 0.6);

    let spans = course_graph_stage_spans(stages, graph_width);
    let mut actors = Vec::with_capacity(spans.len().div_ceil(2));
    for (idx, (x, w)) in spans.into_iter().enumerate() {
        if idx % 2 != 0 || w <= 0.0 {
            continue;
        }
        actors.push(act!(quad:
            align(0.0, 0.0):
            xy(x, 0.0):
            setsize(w, graph_height):
            diffuse(STRIPE_RGBA[0], STRIPE_RGBA[1], STRIPE_RGBA[2], stripe_alpha):
            // The parent frame sits at z=2; keep local z at 0 so course
            // stripes stay below the scatter mesh at z=3.
            z(0)
        ));
    }
    actors
}


#[inline(always)]
pub(super) fn cached_fail_label_text(seconds_total: f32, stream_progress: Option<(u32, u32)>) -> Arc<str> {
    let seconds_total = if !seconds_total.is_finite() || seconds_total < 0.0 {
        0_u64
    } else {
        seconds_total as u64
    };
    let seconds_key = seconds_total.min(u64::from(u32::MAX)) as u32;
    cached_text(
        &FAIL_LABEL_CACHE,
        (seconds_key, stream_progress),
        TEXT_CACHE_LIMIT,
        || {
            let time = if seconds_total >= 3600 {
                format!(
                    "{}:{:02}:{:02}",
                    seconds_total / 3600,
                    (seconds_total % 3600) / 60,
                    seconds_total % 60
                )
            } else {
                format!("{}:{:02}", seconds_total / 60, seconds_total % 60)
            };
            match stream_progress {
                Some((run, total)) => format!("{time}\n{run}/{total}"),
                None => time,
            }
        },
    )
}

pub(super) fn build_fail_label_text(label: Arc<str>, x: f32, y: f32) -> Actor {
    act!(text:
        font("miso"): settext(label):
        align(0.5, 0.5): xy(x, y):
        zoom(0.625): horizalign(center):
        diffuse(1.0, 0.0, 0.0, 1.0):
        z(8)
    )
}

pub(super) fn eval_life_record_start(si: &ScoreInfo) -> f32 {
    if si.is_course_summary() {
        0.0
    } else {
        si.song.precise_first_second()
    }
}

pub(super) const fn eval_life_graph_first(si: &ScoreInfo) -> f32 {
    if si.is_course_summary() {
        0.0
    } else {
        si.graph_first_second
    }
}

pub(super) fn build_eval_life_graph_mesh(
    si: &ScoreInfo,
    graph_width: f32,
    graph_height: f32,
) -> Option<Arc<[MeshVertex]>> {
    let points = graph_display_life_points(
        &si.life_history,
        eval_life_record_start(si),
        eval_life_graph_first(si),
        si.graph_last_second,
        graph_width,
        graph_height,
    )?;
    let mesh = deadlib_present::line::build_graph_line_mesh(&points, 2.0, [1.0, 1.0, 1.0, 1.0]);
    (!mesh.is_empty()).then_some(mesh)
}

pub(super) fn barely_marker_sample(
    life_history: &[(f32, f32)],
    record_start: f32,
    record_end: f32,
    failed: bool,
) -> Option<usize> {
    // ITGmania GraphDisplay only shows "Barely" if the chart was cleared.
    if failed || life_history.is_empty() {
        return None;
    }

    let sample_end = record_end.max(record_start);
    let sample_duration = sample_end - record_start;
    if !sample_duration.is_finite() || sample_duration <= 0.0 {
        return None;
    }

    let mut min_life = 1.0_f32;
    let mut min_ix = 0usize;
    let sample_step = sample_duration / GRAPH_LIFE_SAMPLE_COUNT as f32;
    let record = LifeRecordSampler::new(life_history, record_start);
    for i in 0..GRAPH_LIFE_SAMPLE_COUNT {
        let t = (i as f32).mul_add(sample_step, record_start);
        let life = record.sample(t);
        if life < min_life {
            min_life = life;
            min_ix = i;
        }
    }

    if min_life <= 0.0 || min_life >= GRAPH_BARELY_LIFE_MAX {
        return None;
    }

    Some(min_ix)
}

pub(super) fn build_barely_marker(origin: [f32; 2], elapsed: f32) -> [Actor; 2] {
    // SL GraphDisplay Barely.lua: sleep(2), accelerate(.2) to y=10,
    // decelerate(.2) to y=-5, accelerate(.2) back to y=10. The origin is
    // GraphDisplay's center, not the life line's minimum y-coordinate.
    let phase = (elapsed - GRAPH_BARELY_ANIM_DELAY_SECONDS) / GRAPH_BARELY_ANIM_SEG_SECONDS;
    let drop = phase.clamp(0.0, 1.0);
    let bounce = (phase - 1.0).clamp(0.0, 1.0);
    let settle = (phase - 2.0).clamp(0.0, 1.0);
    let alpha = drop * drop;
    let y =
        origin[1] - 20.0 + 30.0 * alpha - 15.0 * bounce * (2.0 - bounce) + 15.0 * settle * settle;
    // ITGmania starts diffuseshift immediately, even after sleep(.5): effects
    // are not tween-queued. Its one-second white pulse multiplies parent alpha.
    let pulse = 0.6 + 0.4 * ((elapsed.rem_euclid(1.0) + 0.25) * std::f32::consts::TAU).sin();
    [
        act!(text:
            font("miso"): settext(tr("Evaluation", "Barely")):
            align(0.5, 0.5): xy(origin[0], y): zoom(0.75):
            diffuse(1.0, 1.0, 1.0, alpha): z(113)
        ),
        act!(sprite("meter_arrow.png"):
            align(0.5, 0.5): xy(origin[0], y + 10.0):
            // DeadSync's world-space rotation has the opposite screen-space sign.
            rotationz(-90.0): zoom(0.5):
            diffuse(1.0, 1.0, 1.0, alpha * pulse): z(113)
        ),
    ]
}

