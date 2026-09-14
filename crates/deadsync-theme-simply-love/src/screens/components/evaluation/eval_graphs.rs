use crate::color;
use deadlib_render_core::MeshVertex;
use deadsync_rules::timing::{self, HistogramMs, ScatterFoot, ScatterPoint};
use deadsync_theme::color::{JudgmentColorRole as Role, JudgmentPalette};

use super::utils::arrow_code_rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimingHistogramScale {
    Itg,
    Ex,
    HardEx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScatterPlotScale {
    Itg,
    Ex,
    HardEx,
    Arrow,
    Quant,
    FootParity,
}

const HIST_BIN_MS: f32 = 1.0;
const SCATTER_EXACT_CAPACITY_MIN_POINTS: usize = 4096;

#[inline(always)]
fn hard_ex_display_window_ms(worst_window_ms: f32) -> f32 {
    worst_window_ms.min(timing::effective_windows_ms()[1])
}

#[inline(always)]
pub(crate) fn timing_display_window_ms(worst_window_ms: f32, scale: TimingHistogramScale) -> f32 {
    let display = match scale {
        TimingHistogramScale::HardEx => hard_ex_display_window_ms(worst_window_ms),
        TimingHistogramScale::Itg | TimingHistogramScale::Ex => worst_window_ms,
    };
    display.max(1.0)
}

#[inline(always)]
fn color_for_abs_ms(
    abs_ms: f32,
    timing_windows_ms: [f32; 5],
    scale: TimingHistogramScale,
    palette: JudgmentPalette,
) -> [f32; 4] {
    let w1 = timing_windows_ms[0];
    let w2 = timing_windows_ms[1];
    let w3 = timing_windows_ms[2];
    let w4 = timing_windows_ms[3];
    let w0 = timing::FA_PLUS_W0_MS;
    let w010 = timing::FA_PLUS_W010_MS;

    match scale {
        TimingHistogramScale::Itg => {
            if abs_ms <= w1 {
                palette.color(Role::FantasticBlue)
            } else if abs_ms <= w2 {
                palette.color(Role::Excellent)
            } else if abs_ms <= w3 {
                palette.color(Role::Great)
            } else if abs_ms <= w4 {
                palette.color(Role::Decent)
            } else {
                palette.color(Role::WayOff)
            }
        }
        TimingHistogramScale::Ex => {
            if abs_ms <= w0 {
                palette.color(Role::FantasticBlue)
            } else if abs_ms <= w1 {
                palette.color(Role::FantasticWhite)
            } else if abs_ms <= w2 {
                palette.color(Role::Excellent)
            } else if abs_ms <= w3 {
                palette.color(Role::Great)
            } else if abs_ms <= w4 {
                palette.color(Role::Decent)
            } else {
                palette.color(Role::WayOff)
            }
        }
        TimingHistogramScale::HardEx => {
            if abs_ms <= w010 {
                color::HARD_EX_SCORE_RGBA
            } else if abs_ms <= w0 {
                palette.color(Role::FantasticBlue)
            } else if abs_ms <= w1 {
                palette.color(Role::FantasticWhite)
            } else if abs_ms <= w2 {
                palette.color(Role::Excellent)
            } else if abs_ms <= w3 {
                palette.color(Role::Great)
            } else if abs_ms <= w4 {
                palette.color(Role::Decent)
            } else {
                palette.color(Role::WayOff)
            }
        }
    }
}

#[inline(always)]
fn color_for_quant(quantization_idx: u8) -> [f32; 4] {
    match quantization_idx {
        0 => [232.0 / 255.0, 0.0, 0.0, 1.0],
        1 => [0.0, 102.0 / 255.0, 1.0, 1.0],
        2 => [149.0 / 255.0, 0.0, 1.0, 1.0],
        3 => [0.0, 1.0, 0.0, 1.0],
        4 => [1.0, 102.0 / 255.0, 153.0 / 255.0, 1.0],
        5 => [1.0, 1.0, 0.0, 1.0],
        6 => [1.0, 205.0 / 255.0, 224.0 / 255.0, 1.0],
        7 | 8 => [0.0, 232.0 / 255.0, 229.0 / 255.0, 1.0],
        _ => [0.0, 0.0, 0.0, 1.0],
    }
}

#[inline(always)]
const fn color_for_foot(parity_foot: ScatterFoot) -> [f32; 4] {
    match parity_foot {
        ScatterFoot::Left => [1.0, 0.0, 0.0, 1.0],
        ScatterFoot::Right => [0.0, 0.0, 1.0, 1.0],
        ScatterFoot::Both | ScatterFoot::Unknown => [0.0, 0.0, 0.0, 1.0],
    }
}

#[inline(always)]
fn color_for_scatter(
    sp: &ScatterPoint,
    abs_ms: f32,
    timing_windows_ms: [f32; 5],
    scale: ScatterPlotScale,
    palette: JudgmentPalette,
) -> [f32; 4] {
    match scale {
        ScatterPlotScale::Itg => color_for_abs_ms(
            abs_ms,
            timing_windows_ms,
            TimingHistogramScale::Itg,
            palette,
        ),
        ScatterPlotScale::Ex => {
            color_for_abs_ms(abs_ms, timing_windows_ms, TimingHistogramScale::Ex, palette)
        }
        ScatterPlotScale::HardEx => color_for_abs_ms(
            abs_ms,
            timing_windows_ms,
            TimingHistogramScale::HardEx,
            palette,
        ),
        ScatterPlotScale::Arrow => arrow_code_rgba(sp.direction_code),
        ScatterPlotScale::Quant => color_for_quant(sp.quantization_idx),
        ScatterPlotScale::FootParity => color_for_foot(sp.parity_foot),
    }
}

#[inline(always)]
fn miss_color_for_scatter(
    sp: &ScatterPoint,
    scale: ScatterPlotScale,
    palette: JudgmentPalette,
) -> [f32; 4] {
    match scale {
        ScatterPlotScale::Itg | ScatterPlotScale::Ex | ScatterPlotScale::HardEx => {
            palette.color(Role::Miss)
        }
        ScatterPlotScale::Arrow => arrow_code_rgba(sp.direction_code),
        ScatterPlotScale::Quant => color_for_quant(sp.quantization_idx),
        ScatterPlotScale::FootParity => color_for_foot(sp.parity_foot),
    }
}

#[inline(always)]
const fn scatter_hit_alpha(scale: ScatterPlotScale) -> f32 {
    match scale {
        ScatterPlotScale::Itg | ScatterPlotScale::Ex | ScatterPlotScale::HardEx => 1.0,
        ScatterPlotScale::Arrow | ScatterPlotScale::Quant | ScatterPlotScale::FootParity => 0.666,
    }
}

#[inline(always)]
fn hist_bin_abs_ms(bin: i32) -> f32 {
    if bin < 0 {
        bin.unsigned_abs() as f32 - 0.5
    } else if bin > 0 {
        bin as f32 + 0.5
    } else {
        0.0
    }
}

#[inline(always)]
fn push_quad(out: &mut Vec<MeshVertex>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
    let x1 = x + w;
    let y1 = y + h;
    out.extend_from_slice(&[
        MeshVertex { pos: [x, y], color },
        MeshVertex {
            pos: [x1, y],
            color,
        },
        MeshVertex {
            pos: [x1, y1],
            color,
        },
        MeshVertex { pos: [x, y], color },
        MeshVertex {
            pos: [x1, y1],
            color,
        },
        MeshVertex {
            pos: [x, y1],
            color,
        },
    ]);
}

#[must_use]
pub fn build_scatter_background_mesh(
    graph_width: f32,
    graph_height: f32,
    worst_window_ms: f32,
    scale: ScatterPlotScale,
) -> Vec<MeshVertex> {
    build_scatter_background_mesh_with_palette(
        graph_width,
        graph_height,
        worst_window_ms,
        scale,
        crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE,
    )
}

#[must_use]
pub fn build_scatter_background_mesh_with_palette(
    graph_width: f32,
    graph_height: f32,
    worst_window_ms: f32,
    scale: ScatterPlotScale,
    palette: JudgmentPalette,
) -> Vec<MeshVertex> {
    let w = graph_width.max(0.0);
    let h = graph_height.max(0.0);
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }

    // Use the same display-window cap the scatter mesh uses so the bands and
    // the plotted points share the same vertical mapping.
    let worst = match scale {
        ScatterPlotScale::HardEx => hard_ex_display_window_ms(worst_window_ms),
        _ => worst_window_ms,
    }
    .max(1.0);

    let timing_windows_ms = timing::effective_windows_ms();
    let w0 = timing::FA_PLUS_W0_MS;
    let w010 = timing::FA_PLUS_W010_MS;

    // (outer_ms, color) ordered innermost to outermost. The inner edge of
    // each band is the outer edge of the previous band (0 for the first).
    let bands: &[(f32, [f32; 4])] = match scale {
        ScatterPlotScale::Itg => &[
            (timing_windows_ms[0], palette.color(Role::FantasticBlue)),
            (timing_windows_ms[1], palette.color(Role::Excellent)),
            (timing_windows_ms[2], palette.color(Role::Great)),
            (timing_windows_ms[3], palette.color(Role::Decent)),
            (timing_windows_ms[4], palette.color(Role::WayOff)),
        ],
        ScatterPlotScale::Ex => &[
            (w0, palette.color(Role::FantasticBlue)),
            (timing_windows_ms[0], palette.color(Role::FantasticWhite)),
            (timing_windows_ms[1], palette.color(Role::Excellent)),
            (timing_windows_ms[2], palette.color(Role::Great)),
            (timing_windows_ms[3], palette.color(Role::Decent)),
            (timing_windows_ms[4], palette.color(Role::WayOff)),
        ],
        ScatterPlotScale::HardEx => &[
            (w010, color::HARD_EX_SCORE_RGBA),
            (w0, palette.color(Role::FantasticBlue)),
            (timing_windows_ms[0], palette.color(Role::FantasticWhite)),
            (timing_windows_ms[1], palette.color(Role::Excellent)),
            (timing_windows_ms[2], palette.color(Role::Great)),
            (timing_windows_ms[3], palette.color(Role::Decent)),
            (timing_windows_ms[4], palette.color(Role::WayOff)),
        ],
        ScatterPlotScale::Arrow | ScatterPlotScale::Quant | ScatterPlotScale::FootParity => {
            return Vec::new();
        }
    };

    // Matches Simply Love's `diffusealpha(0.1)` on its judgment-region quads.
    const BAND_ALPHA: f32 = 0.1;

    let mut out: Vec<MeshVertex> = Vec::with_capacity(bands.len() * 12);
    let half = h * 0.5;
    let mut inner_ms: f32 = 0.0;
    for &(outer_ms, c) in bands {
        let outer = outer_ms.min(worst);
        if outer <= inner_ms {
            continue;
        }
        let inner_frac = (inner_ms / worst).clamp(0.0, 1.0);
        let outer_frac = (outer / worst).clamp(0.0, 1.0);
        let band_h = (outer_frac - inner_frac) * half;
        let top_y = (1.0 - outer_frac) * half;
        let bot_y = half + inner_frac * half;
        let col = [c[0], c[1], c[2], BAND_ALPHA];
        push_quad(&mut out, 0.0, top_y, w, band_h, col);
        push_quad(&mut out, 0.0, bot_y, w, band_h, col);
        inner_ms = outer;
        if outer_ms >= worst {
            break;
        }
    }

    out
}

#[must_use]
pub fn build_scatter_mesh(
    scatter: &[ScatterPoint],
    first_second: f32,
    last_second: f32,
    fail_time: Option<f32>,
    dim_post_fail_scatter: bool,
    graph_width: f32,
    graph_height: f32,
    worst_window_ms: f32,
    scale: ScatterPlotScale,
) -> Vec<MeshVertex> {
    build_scatter_mesh_with_palette(
        scatter,
        first_second,
        last_second,
        fail_time,
        dim_post_fail_scatter,
        graph_width,
        graph_height,
        worst_window_ms,
        scale,
        crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE,
    )
}

#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn build_scatter_mesh_with_palette(
    scatter: &[ScatterPoint],
    first_second: f32,
    last_second: f32,
    fail_time: Option<f32>,
    dim_post_fail_scatter: bool,
    graph_width: f32,
    graph_height: f32,
    worst_window_ms: f32,
    scale: ScatterPlotScale,
    palette: JudgmentPalette,
) -> Vec<MeshVertex> {
    let w = graph_width.max(0.0);
    let h = graph_height.max(0.0);
    if scatter.is_empty() || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }

    let denom = ((last_second + 0.05) - first_second).max(0.001);
    let worst = match scale {
        ScatterPlotScale::HardEx => hard_ex_display_window_ms(worst_window_ms),
        _ => worst_window_ms,
    }
    .max(1.0);
    let timing_windows_ms = timing::effective_windows_ms();
    const POINT_W: f32 = 1.5;
    const POINT_H: f32 = 1.5;
    const MISS_W: f32 = 1.0;

    // Discard a rejected prefix before allocating. NaN offsets remain visible,
    // matching the drawing pass; an entirely rejected plot needs no storage.
    let Some(first_visible) = scatter
        .iter()
        .position(|sp| !sp.offset_ms.is_some_and(|off| off.abs() > worst))
    else {
        return Vec::new();
    };
    let scatter = &scatter[first_visible..];
    // Count long plots exactly to avoid reserving a full chart for a narrow
    // display window. Small plots avoid a second scan and retain a bounded
    // upper estimate of less than 4,096 points (576 KiB of vertices).
    let visible_count = if scatter.len() < SCATTER_EXACT_CAPACITY_MIN_POINTS {
        scatter.len()
    } else {
        scatter
            .iter()
            .filter(|sp| !sp.offset_ms.is_some_and(|off| off.abs() > worst))
            .count()
    };
    let mut out: Vec<MeshVertex> = Vec::with_capacity(visible_count.saturating_mul(6));

    for sp in scatter {
        if let Some(off_ms) = sp.offset_ms
            && off_ms.abs() > worst
        {
            continue;
        }

        let x_time = match sp.offset_ms {
            Some(off_ms) => sp.time_sec - (off_ms / 1000.0),
            None => sp.time_sec - (worst / 1000.0),
        };
        let x = ((x_time - first_second) / denom).clamp(0.0, 1.0) * w;
        let post_fail = dim_post_fail_scatter && fail_time.is_some_and(|fail| x_time > fail);

        match sp.offset_ms {
            Some(off_ms) => {
                let t = ((worst - off_ms) / (2.0 * worst)).clamp(0.0, 1.0);
                let x = x.clamp(0.0, (w - POINT_W).max(0.0));
                let y = (t * (h - POINT_H).max(0.0)).clamp(0.0, (h - POINT_H).max(0.0));
                let base = color_for_scatter(sp, off_ms.abs(), timing_windows_ms, scale, palette);
                let alpha = if post_fail {
                    0.333
                } else {
                    scatter_hit_alpha(scale)
                };
                let c = [base[0], base[1], base[2], alpha];
                push_quad(&mut out, x, y, POINT_W, POINT_H, c);
            }
            None => {
                let x = x.clamp(0.0, (w - MISS_W).max(0.0));
                let base = miss_color_for_scatter(sp, scale, palette);
                let miss_alpha = if post_fail { 0.08 } else { 0.3 };
                let c = [base[0], base[1], base[2], miss_alpha];
                let h1 = if sp.miss_because_held { h * 0.5 } else { 0.0 };
                let h2 = if sp.miss_because_held { h } else { h * 0.5 };
                push_quad(&mut out, x, h1, MISS_W, (h2 - h1).max(0.0), c);
            }
        }
    }

    out
}

#[inline(always)]
fn hist_worst_observed_bin(histogram: &HistogramMs, worst_bin: i32) -> i32 {
    let mut worst_observed = 0;
    for &(bin, _) in &histogram.bins {
        if bin < -worst_bin {
            continue;
        }
        if bin > worst_bin {
            break;
        }
        worst_observed = worst_observed.max(bin.abs());
    }
    worst_observed
}

#[inline(always)]
const fn hist_raw_y(bins: &[(i32, u32)], raw_ix: &mut usize, bin: i32) -> f32 {
    while *raw_ix < bins.len() && bins[*raw_ix].0 < bin {
        *raw_ix += 1;
    }
    if *raw_ix < bins.len() && bins[*raw_ix].0 == bin {
        bins[*raw_ix].1 as f32
    } else {
        0.0
    }
}

#[inline(always)]
fn push_hist_segment(
    out: &mut Vec<MeshVertex>,
    ax: f32,
    atop: f32,
    bx: f32,
    btop: f32,
    bottom_y: f32,
    color: [f32; 4],
) {
    out.extend_from_slice(&[
        MeshVertex {
            pos: [ax, bottom_y],
            color,
        },
        MeshVertex {
            pos: [ax, atop],
            color,
        },
        MeshVertex {
            pos: [bx, bottom_y],
            color,
        },
        MeshVertex {
            pos: [ax, atop],
            color,
        },
        MeshVertex {
            pos: [bx, btop],
            color,
        },
        MeshVertex {
            pos: [bx, bottom_y],
            color,
        },
    ]);
}

#[must_use]
pub fn build_offset_histogram_mesh(
    histogram: &HistogramMs,
    pane_width: f32,
    graph_height: f32,
    pane_height: f32,
    scale: TimingHistogramScale,
    use_smoothing: bool,
) -> Vec<MeshVertex> {
    build_offset_histogram_mesh_with_palette(
        histogram,
        pane_width,
        graph_height,
        pane_height,
        scale,
        use_smoothing,
        crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE,
    )
}

#[must_use]
pub fn build_offset_histogram_mesh_with_palette(
    histogram: &HistogramMs,
    pane_width: f32,
    graph_height: f32,
    pane_height: f32,
    scale: TimingHistogramScale,
    use_smoothing: bool,
    palette: JudgmentPalette,
) -> Vec<MeshVertex> {
    let pw = pane_width.max(0.0);
    let gh = graph_height.max(0.0);
    let ph = pane_height.max(0.0);
    if pw <= 0.0 || gh <= 0.0 || ph <= 0.0 {
        return Vec::new();
    }

    let display_window_ms = timing_display_window_ms(histogram.worst_window_ms, scale);
    let worst_bin = (display_window_ms / HIST_BIN_MS).round() as i32;
    if worst_bin <= 0 {
        return Vec::new();
    }
    let total_bins = (worst_bin * 2 + 1).max(1);
    let w = pw / (total_bins as f32);
    let worst_observed = hist_worst_observed_bin(histogram, worst_bin);
    if worst_observed <= 0 {
        return Vec::new();
    }
    let peak = histogram.max_count.max(1) as f32;

    let timing_windows_ms = timing::effective_windows_ms();
    let height_max = ph * 0.75;
    let bottom_y = gh;
    let x_for = |bin: i32| (bin + worst_bin + 1) as f32 * w;
    let top_y_for = |y: f32| (y / peak).mul_add(-height_max, gh).max(0.0);
    let first_bin = -worst_observed;
    let mut out: Vec<MeshVertex> = Vec::with_capacity((worst_observed as usize).saturating_mul(12));

    if use_smoothing {
        let smoothed_zero = (histogram.smoothed.len() / 2) as i32;
        let mut prev_x = x_for(first_bin);
        let mut prev_top = top_y_for(histogram.smoothed[(first_bin + smoothed_zero) as usize].1);
        let mut prev_color = color_for_abs_ms(
            hist_bin_abs_ms(first_bin),
            timing_windows_ms,
            scale,
            palette,
        );

        for bin in (first_bin + 1)..=worst_observed {
            let x = x_for(bin);
            let top = top_y_for(histogram.smoothed[(bin + smoothed_zero) as usize].1);
            push_hist_segment(&mut out, prev_x, prev_top, x, top, bottom_y, prev_color);
            prev_x = x;
            prev_top = top;
            prev_color = color_for_abs_ms(hist_bin_abs_ms(bin), timing_windows_ms, scale, palette);
        }
    } else {
        let mut raw_ix = 0usize;
        while raw_ix < histogram.bins.len() && histogram.bins[raw_ix].0 < first_bin {
            raw_ix += 1;
        }

        let mut prev_x = x_for(first_bin);
        let mut prev_top = top_y_for(hist_raw_y(&histogram.bins, &mut raw_ix, first_bin));
        let mut prev_color = color_for_abs_ms(
            hist_bin_abs_ms(first_bin),
            timing_windows_ms,
            scale,
            palette,
        );

        for bin in (first_bin + 1)..=worst_observed {
            let x = x_for(bin);
            let top = top_y_for(hist_raw_y(&histogram.bins, &mut raw_ix, bin));
            push_hist_segment(&mut out, prev_x, prev_top, x, top, bottom_y, prev_color);
            prev_x = x;
            prev_top = top;
            prev_color = color_for_abs_ms(hist_bin_abs_ms(bin), timing_windows_ms, scale, palette);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scatter_point(offset_ms: f32) -> ScatterPoint {
        ScatterPoint {
            time_sec: 1.0,
            offset_ms: Some(offset_ms),
            direction_code: 1,
            miss_because_held: false,
            row_index: 0,
            quantization_idx: 0,
            parity_foot: ScatterFoot::Unknown,
        }
    }

    fn miss_point() -> ScatterPoint {
        ScatterPoint {
            offset_ms: None,
            ..scatter_point(0.0)
        }
    }

    #[test]
    fn judgment_scatter_hits_use_full_alpha() {
        let verts = build_scatter_mesh(
            &[scatter_point(120.0)],
            0.0,
            2.0,
            None,
            false,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Itg,
        );

        assert_eq!(verts.len(), 6);
        assert!(verts.iter().all(|v| v.color
            == [
                color::JUDGMENT_RGBA[3][0],
                color::JUDGMENT_RGBA[3][1],
                color::JUDGMENT_RGBA[3][2],
                1.0,
            ]));
    }

    #[test]
    fn judgment_scatter_uses_the_selected_custom_palette() {
        let custom = crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE.with_color(
            Role::Decent,
            deadlib_present::color::Color::rgb(0.1, 0.2, 0.3).to_rgba(),
            crate::color::JUDGMENT_PRESET.dim_peaks,
        );
        let verts = build_scatter_mesh_with_palette(
            &[scatter_point(120.0)],
            0.0,
            2.0,
            None,
            false,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Itg,
            custom,
        );

        assert_eq!(verts.len(), 6);
        assert!(
            verts
                .iter()
                .all(|vertex| vertex.color == [0.1, 0.2, 0.3, 1.0])
        );
    }

    #[test]
    fn arrow_scatter_hits_keep_reference_alpha() {
        let verts = build_scatter_mesh(
            &[scatter_point(10.0)],
            0.0,
            2.0,
            None,
            false,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Arrow,
        );

        assert_eq!(verts.len(), 6);
        assert!(verts.iter().all(|v| v.color == [1.0, 0.0, 0.0, 0.666]));
    }

    #[test]
    fn arrow_scatter_doubles_fifth_column_uses_p2_color() {
        let mut point = scatter_point(10.0);
        point.direction_code = 5;
        let verts = build_scatter_mesh(
            &[point],
            0.0,
            2.0,
            None,
            false,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Arrow,
        );

        assert_eq!(verts.len(), 6);
        let purple = deadlib_present::color::rgba_hex("#B54DFF");
        assert!(
            verts
                .iter()
                .all(|v| v.color == [purple[0], purple[1], purple[2], 0.666])
        );
    }

    #[test]
    fn quant_scatter_uses_simply_love_palette() {
        assert_eq!(color_for_quant(0), [232.0 / 255.0, 0.0, 0.0, 1.0]);
        assert_eq!(color_for_quant(6), [1.0, 205.0 / 255.0, 224.0 / 255.0, 1.0]);
        assert_eq!(color_for_quant(7), color_for_quant(8));
        assert_eq!(color_for_quant(u8::MAX), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn foot_scatter_colors_real_parity() {
        assert_eq!(color_for_foot(ScatterFoot::Left), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(color_for_foot(ScatterFoot::Right), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(color_for_foot(ScatterFoot::Both), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(color_for_foot(ScatterFoot::Unknown), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn post_fail_scatter_uses_reference_hit_and_miss_alpha() {
        let hit = build_scatter_mesh(
            &[scatter_point(10.0)],
            0.0,
            2.0,
            Some(0.5),
            true,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Itg,
        );
        let miss = build_scatter_mesh(
            &[miss_point()],
            0.0,
            2.0,
            Some(0.5),
            true,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Arrow,
        );

        assert!(hit.iter().all(|v| v.color[3] == 0.333));
        assert!(miss.iter().all(|v| v.color[3] == 0.08));
    }

    #[test]
    fn post_fail_scatter_dim_can_be_disabled() {
        let verts = build_scatter_mesh(
            &[miss_point()],
            0.0,
            2.0,
            Some(0.5),
            false,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Arrow,
        );

        assert!(verts.iter().all(|v| v.color[3] == 0.3));
    }

    #[test]
    fn scatter_point_at_fail_time_is_not_dimmed() {
        let verts = build_scatter_mesh(
            &[scatter_point(0.0)],
            0.0,
            2.0,
            Some(1.0),
            true,
            100.0,
            50.0,
            180.0,
            ScatterPlotScale::Itg,
        );

        assert!(verts.iter().all(|v| v.color[3] == 1.0));
    }
}
