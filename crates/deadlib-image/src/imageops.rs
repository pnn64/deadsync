use crate::{Rgba, RgbaImage};

/// Largest `f32` strictly below `0.5` (`0.5 - 2^-25`). For every finite
/// non-negative `x < 2^23`, `(x + HALF_DOWN) as u8` matches `x.round() as u8`
/// bit-for-bit without calling libm `roundf` on SSE2 targets:
/// - `0.5 - 2^-25 + 0.5 - 2^-25 = 1.0 - 2^-24 < 1.0` truncates to `0`.
/// - `0.5 + (0.5 - 2^-25) = 1.0 - 2^-25` rounds to even `1.0`, truncating to `1`.
/// - For all `n >= 1`, ULP at `n + 0.5` is `>= 2^-23`, so `(n + 0.5).next_down() + HALF_DOWN < n + 1`
///   while `(n + 0.5) + HALF_DOWN` rounds to `n + 1`.
const HALF_DOWN: f32 = f32::from_bits(0x3eff_ffff);

#[inline(always)]
fn round_nonneg_u8(value: f32) -> u8 {
    debug_assert!(value >= 0.0);
    (value + HALF_DOWN) as u8
}

#[inline(always)]
fn round_pixel_u8(pixel: [f32; 4]) -> [u8; 4] {
    [
        round_nonneg_u8(pixel[0]),
        round_nonneg_u8(pixel[1]),
        round_nonneg_u8(pixel[2]),
        round_nonneg_u8(pixel[3]),
    ]
}

/// Resize an RGBA raster with a separable triangle filter.
pub fn resize_triangle(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    if width == source_width && height == source_height {
        return image.clone();
    }
    if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
        return RgbaImage::new(width, height);
    }
    let sw = source_width as usize;
    let w = width as usize;
    let h = height as usize;
    let output_pixels = w.checked_mul(h).expect("RGBA raster dimensions overflow");
    output_pixels
        .checked_mul(4)
        .expect("RGBA raster dimensions overflow");

    let src_bytes = image.as_raw().as_slice();
    let src_pixels = src_bytes.as_chunks::<4>().0;
    let row_bytes = sw * 4;
    let mut output = vec![[0u8; 4]; output_pixels];

    // Horizontal-only resize: vertical triangle weights at 1:1 are [1.0] with
    // zero neighbors, so each input row filters directly into the output with
    // no intermediate `[f32; 4]` row buffer.
    if height == source_height {
        let plan = build_horizontal_plan(source_width, width);
        for (y, out_row) in output.chunks_exact_mut(w).enumerate() {
            let src_row = &src_pixels[y * sw..(y + 1) * sw];
            filter_horizontal_u8(src_row, &plan, out_row);
        }
        return RgbaImage::from_raw(width, height, output.into_flattened())
            .expect("resized RGBA raster has complete pixels");
    }

    // Stream one vertically-filtered `[f32; 4]` row at a time (`sw * 16` bytes,
    // L1-resident) instead of allocating a full `sw * h * 16` intermediate image.
    let mut vertical_row = vec![[0.0f32; 4]; sw];
    let max_v_taps = (2.0 * (source_height as f32 / height as f32).max(1.0)).ceil() as usize + 2;
    let mut v_stack = [0.0f32; 32];
    let mut v_heap = if max_v_taps > v_stack.len() {
        Vec::with_capacity(max_v_taps)
    } else {
        Vec::new()
    };

    if width == source_width {
        for (y, out_row) in output.chunks_exact_mut(w).enumerate() {
            let (start, v_weights) = compute_vertical_weights(
                source_height,
                height,
                y as u32,
                &mut v_stack,
                &mut v_heap,
            );
            filter_vertical_row(
                src_bytes,
                row_bytes,
                start,
                v_weights,
                vertical_row.as_flattened_mut(),
            );
            for (dst, &pixel) in out_row.iter_mut().zip(&vertical_row) {
                *dst = round_pixel_u8(pixel);
            }
        }
        return RgbaImage::from_raw(width, height, output.into_flattened())
            .expect("resized RGBA raster has complete pixels");
    }

    let plan = build_horizontal_plan(source_width, width);
    for (y, out_row) in output.chunks_exact_mut(w).enumerate() {
        let (start, v_weights) =
            compute_vertical_weights(source_height, height, y as u32, &mut v_stack, &mut v_heap);
        filter_vertical_row(
            src_bytes,
            row_bytes,
            start,
            v_weights,
            vertical_row.as_flattened_mut(),
        );
        filter_horizontal_f32(&vertical_row, &plan, out_row);
    }
    RgbaImage::from_raw(width, height, output.into_flattened())
        .expect("resized RGBA raster has complete pixels")
}

#[derive(Clone, Copy)]
struct AxisSpan {
    start: u32,
    begin: u32,
    len: u32,
}

#[derive(Clone, Copy)]
struct TwoTapSpan {
    s0: u32,
    s1: u32,
    w0: f32,
    w1: f32,
}

enum HorizontalPlan {
    TwoTap(Vec<TwoTapSpan>),
    General {
        spans: Vec<AxisSpan>,
        weights: Vec<f32>,
    },
}

fn build_horizontal_plan(source: u32, target: u32) -> HorizontalPlan {
    // When upscaling (`target >= source`), triangle support is 1.0 so every
    // output pixel blends at most 2 source pixels. Packing `(s0, s1, w0, w1)`
    // inline removes the secondary weight-buffer allocation and indirection.
    if target >= source {
        let mut taps = Vec::with_capacity(target as usize);
        let mut tmp = [0.0f32; 4];
        let mut heap = Vec::new();
        for index in 0..target {
            let (start, w) = compute_vertical_weights(source, target, index, &mut tmp, &mut heap);
            let tap = if w.len() == 1 {
                TwoTapSpan {
                    s0: start as u32,
                    s1: start as u32,
                    w0: w[0],
                    w1: 0.0,
                }
            } else {
                debug_assert_eq!(w.len(), 2);
                TwoTapSpan {
                    s0: start as u32,
                    s1: (start + 1) as u32,
                    w0: w[0],
                    w1: w[1],
                }
            };
            taps.push(tap);
        }
        return HorizontalPlan::TwoTap(taps);
    }
    let mut spans = Vec::with_capacity(target as usize);
    let est_taps = (2.0 * (source as f32 / target as f32).max(1.0)).ceil() as usize + 2;
    let mut weights = Vec::with_capacity((target as usize).saturating_mul(est_taps));
    for index in 0..target {
        let begin = weights.len();
        let start = push_triangle_weights(source, target, index, &mut weights);
        let len = weights.len() - begin;
        spans.push(AxisSpan {
            start,
            begin: begin as u32,
            len: len as u32,
        });
    }
    HorizontalPlan::General { spans, weights }
}

fn compute_vertical_weights<'a, const N: usize>(
    source: u32,
    target: u32,
    index: u32,
    stack: &'a mut [f32; N],
    heap: &'a mut Vec<f32>,
) -> (usize, &'a [f32]) {
    let ratio = source as f32 / target as f32;
    let support = ratio.max(1.0);
    let center = (index as f32 + 0.5) * ratio;
    let raw_start = ((center - support).floor() as u32).min(source - 1);
    let raw_end = ((center + support).ceil() as u32).clamp(raw_start + 1, source);
    let count = (raw_end - raw_start) as usize;
    if count <= stack.len() {
        let comparison = center - 0.5;
        let mut total = 0.0f32;
        for (i, slot) in stack[..count].iter_mut().enumerate() {
            let input = raw_start + i as u32;
            let distance = ((input as f32 - comparison) / support).abs();
            let weight = (1.0 - distance).max(0.0);
            *slot = weight;
            total += weight;
        }
        let mut first = 0usize;
        let mut last = count;
        while first + 1 < last && stack[first] == 0.0 {
            first += 1;
        }
        while last > first + 1 && stack[last - 1] == 0.0 {
            last -= 1;
        }
        for weight in &mut stack[first..last] {
            *weight /= total;
        }
        ((raw_start as usize) + first, &stack[first..last])
    } else {
        heap.clear();
        let start = push_triangle_weights(source, target, index, heap);
        (start as usize, heap.as_slice())
    }
}

fn push_triangle_weights(source: u32, target: u32, index: u32, out: &mut Vec<f32>) -> u32 {
    let ratio = source as f32 / target as f32;
    let support = ratio.max(1.0);
    let center = (index as f32 + 0.5) * ratio;
    let start = ((center - support).floor() as u32).min(source - 1);
    let end = ((center + support).ceil() as u32).clamp(start + 1, source);
    let comparison = center - 0.5;
    let begin = out.len();
    let mut total = 0.0f32;
    for input in start..end {
        let distance = ((input as f32 - comparison) / support).abs();
        let weight = (1.0 - distance).max(0.0);
        out.push(weight);
        total += weight;
    }
    // Trim leading/trailing exact-zero taps. Since pixel channels and weights
    // are non-negative, `acc + val * 0.0 == acc` bit-for-bit in IEEE-754.
    let slice = &mut out[begin..];
    let mut first = 0usize;
    let mut last = slice.len();
    while first + 1 < last && slice[first] == 0.0 {
        first += 1;
    }
    while last > first + 1 && slice[last - 1] == 0.0 {
        last -= 1;
    }
    let kept = last - first;
    if first > 0 {
        out.copy_within(begin + first..begin + last, begin);
    }
    out.truncate(begin + kept);
    for weight in &mut out[begin..] {
        *weight /= total;
    }
    start + first as u32
}

/// Row-major vertical pass over flat channel slices (`&[u8]` -> `&mut [f32]`)
/// so LLVM's loop vectorizer widens contiguous `u8` runs directly via SIMD
/// unpacks (`punpcklbw`/`punpcklwd` + `cvtdq2ps`) instead of byte-wise `pinsrw`.
/// Preserves exact left-to-right `f32` summation order.
fn filter_vertical_row(
    src_bytes: &[u8],
    row_bytes: usize,
    start_row: usize,
    weights: &[f32],
    vertical_row: &mut [f32],
) {
    debug_assert_eq!(vertical_row.len(), row_bytes);
    let len = weights.len();
    let mut tap = match len {
        1 => {
            let w0 = weights[0];
            let r0 = &src_bytes[start_row * row_bytes..(start_row + 1) * row_bytes];
            for (dst, &s0) in vertical_row.iter_mut().zip(r0) {
                *dst = f32::from(s0) * w0;
            }
            return;
        }
        2 => {
            let (w0, w1) = (weights[0], weights[1]);
            let r0 = &src_bytes[start_row * row_bytes..(start_row + 1) * row_bytes];
            let r1 = &src_bytes[(start_row + 1) * row_bytes..(start_row + 2) * row_bytes];
            for ((dst, &s0), &s1) in vertical_row.iter_mut().zip(r0).zip(r1) {
                *dst = f32::from(s0) * w0 + f32::from(s1) * w1;
            }
            return;
        }
        3 => {
            let (w0, w1, w2) = (weights[0], weights[1], weights[2]);
            let r0 = &src_bytes[start_row * row_bytes..(start_row + 1) * row_bytes];
            let r1 = &src_bytes[(start_row + 1) * row_bytes..(start_row + 2) * row_bytes];
            let r2 = &src_bytes[(start_row + 2) * row_bytes..(start_row + 3) * row_bytes];
            for (((dst, &s0), &s1), &s2) in vertical_row.iter_mut().zip(r0).zip(r1).zip(r2) {
                *dst = (f32::from(s0) * w0 + f32::from(s1) * w1) + f32::from(s2) * w2;
            }
            return;
        }
        _ => {
            let (w0, w1, w2, w3) = (weights[0], weights[1], weights[2], weights[3]);
            let r0 = &src_bytes[start_row * row_bytes..(start_row + 1) * row_bytes];
            let r1 = &src_bytes[(start_row + 1) * row_bytes..(start_row + 2) * row_bytes];
            let r2 = &src_bytes[(start_row + 2) * row_bytes..(start_row + 3) * row_bytes];
            let r3 = &src_bytes[(start_row + 3) * row_bytes..(start_row + 4) * row_bytes];
            for ((((dst, &s0), &s1), &s2), &s3) in
                vertical_row.iter_mut().zip(r0).zip(r1).zip(r2).zip(r3)
            {
                *dst = ((f32::from(s0) * w0 + f32::from(s1) * w1) + f32::from(s2) * w2)
                    + f32::from(s3) * w3;
            }
            4
        }
    };
    while tap + 4 <= len {
        let (w0, w1, w2, w3) = (
            weights[tap],
            weights[tap + 1],
            weights[tap + 2],
            weights[tap + 3],
        );
        let row = start_row + tap;
        let r0 = &src_bytes[row * row_bytes..(row + 1) * row_bytes];
        let r1 = &src_bytes[(row + 1) * row_bytes..(row + 2) * row_bytes];
        let r2 = &src_bytes[(row + 2) * row_bytes..(row + 3) * row_bytes];
        let r3 = &src_bytes[(row + 3) * row_bytes..(row + 4) * row_bytes];
        for ((((dst, &s0), &s1), &s2), &s3) in
            vertical_row.iter_mut().zip(r0).zip(r1).zip(r2).zip(r3)
        {
            *dst = (((*dst + f32::from(s0) * w0) + f32::from(s1) * w1) + f32::from(s2) * w2)
                + f32::from(s3) * w3;
        }
        tap += 4;
    }
    while tap < len {
        let w = weights[tap];
        let row = start_row + tap;
        let r = &src_bytes[row * row_bytes..(row + 1) * row_bytes];
        for (dst, &s) in vertical_row.iter_mut().zip(r) {
            *dst += f32::from(s) * w;
        }
        tap += 1;
    }
}

fn filter_horizontal_f32(row: &[[f32; 4]], plan: &HorizontalPlan, out_row: &mut [[u8; 4]]) {
    match plan {
        HorizontalPlan::TwoTap(taps) => {
            for (dst, &tap) in out_row.iter_mut().zip(taps) {
                let s0 = row[tap.s0 as usize];
                let s1 = row[tap.s1 as usize];
                let (w0, w1) = (tap.w0, tap.w1);
                *dst = round_pixel_u8([
                    s0[0] * w0 + s1[0] * w1,
                    s0[1] * w0 + s1[1] * w1,
                    s0[2] * w0 + s1[2] * w1,
                    s0[3] * w0 + s1[3] * w1,
                ]);
            }
        }
        HorizontalPlan::General { spans, weights } => {
            for (dst, &span) in out_row.iter_mut().zip(spans) {
                let start = span.start as usize;
                let begin = span.begin as usize;
                let len = span.len as usize;
                let src = &row[start..start + len];
                let w = &weights[begin..begin + len];
                let mut acc = [0.0f32; 4];
                for (&s, &weight) in src.iter().zip(w) {
                    acc[0] += s[0] * weight;
                    acc[1] += s[1] * weight;
                    acc[2] += s[2] * weight;
                    acc[3] += s[3] * weight;
                }
                *dst = round_pixel_u8(acc);
            }
        }
    }
}

fn filter_horizontal_u8(row: &[[u8; 4]], plan: &HorizontalPlan, out_row: &mut [[u8; 4]]) {
    match plan {
        HorizontalPlan::TwoTap(taps) => {
            for (dst, &tap) in out_row.iter_mut().zip(taps) {
                let s0 = row[tap.s0 as usize];
                let s1 = row[tap.s1 as usize];
                let (w0, w1) = (tap.w0, tap.w1);
                *dst = round_pixel_u8([
                    f32::from(s0[0]) * w0 + f32::from(s1[0]) * w1,
                    f32::from(s0[1]) * w0 + f32::from(s1[1]) * w1,
                    f32::from(s0[2]) * w0 + f32::from(s1[2]) * w1,
                    f32::from(s0[3]) * w0 + f32::from(s1[3]) * w1,
                ]);
            }
        }
        HorizontalPlan::General { spans, weights } => {
            for (dst, &span) in out_row.iter_mut().zip(spans) {
                let start = span.start as usize;
                let begin = span.begin as usize;
                let len = span.len as usize;
                let src = &row[start..start + len];
                let w = &weights[begin..begin + len];
                let mut acc = [0.0f32; 4];
                for (&s, &weight) in src.iter().zip(w) {
                    acc[0] += f32::from(s[0]) * weight;
                    acc[1] += f32::from(s[1]) * weight;
                    acc[2] += f32::from(s[2]) * weight;
                    acc[3] += f32::from(s[3]) * weight;
                }
                *dst = round_pixel_u8(acc);
            }
        }
    }
}

/// Fit a raster inside the supplied bounds and average source pixels.
pub fn thumbnail_fit(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    let ratio = (f64::from(width) / f64::from(source_width))
        .min(f64::from(height) / f64::from(source_height));
    let target_width = ((f64::from(source_width) * ratio).round() as u32).max(1);
    let target_height = ((f64::from(source_height) * ratio).round() as u32).max(1);
    thumbnail_region(
        image,
        source_width,
        source_height,
        target_width,
        target_height,
    )
}

/// Resize the top-left frame of a raster, without copying that frame first.
pub fn thumbnail_region(
    image: &RgbaImage,
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> RgbaImage {
    assert!(source_width <= image.width() && source_height <= image.height());
    if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
        return RgbaImage::new(width, height);
    }
    // At 1:1 every span is exactly one pixel while its integer endpoints remain
    // representable in f32. Larger dimensions retain the original rounding path.
    if width == source_width && height == source_height && width <= (1 << 24) && height <= (1 << 24)
    {
        let row_bytes = width as usize * 4;
        let output_bytes = row_bytes
            .checked_mul(height as usize)
            .expect("RGBA raster dimensions overflow");
        let source = image.as_raw();
        let bytes = if width == image.width() {
            // The existing thumbnail drops storage beyond the requested raster.
            source[..output_bytes].to_vec()
        } else {
            let source_stride = image.width() as usize * 4;
            let mut bytes = Vec::with_capacity(output_bytes);
            for row in source.chunks_exact(source_stride).take(height as usize) {
                bytes.extend_from_slice(&row[..row_bytes]);
            }
            bytes
        };
        return RgbaImage::from_raw(width, height, bytes)
            .expect("thumbnail RGBA raster has complete pixels");
    }
    let x_ratio = source_width as f32 / width as f32;
    let y_ratio = source_height as f32 / height as f32;
    let w = width as usize;
    let h = height as usize;
    let output_pixels = w.checked_mul(h).expect("RGBA raster dimensions overflow");
    output_pixels
        .checked_mul(4)
        .expect("RGBA raster dimensions overflow");

    let src_pixels = image.as_raw().as_chunks::<4>().0;
    let stride = image.width() as usize;
    let mut output = vec![[0u8; 4]; output_pixels];

    // Tile output columns on the stack so each tile's source-column span stays
    // within `SRC_STRIP` (512 pixels = 8 KiB of `[u32; 4]` accumulators on the
    // stack, zero extra heap allocations). Summing `top..bottom` vertically
    // first over flat 1D `&mut [u32]` / `&[u8]` slices lets LLVM auto-vectorize
    // contiguous byte widening instead of running short inner pixel loops.
    const TILE: usize = 256;
    const SRC_STRIP: usize = 512;
    let mut x_spans = [(0u32, 0u32, 0.0f32); TILE];
    let mut col_sums_u16 = [[0u16; 4]; SRC_STRIP];
    let mut col_sums_u32 = [[0u32; 4]; SRC_STRIP];

    let mut x_base = 0usize;
    while x_base < w {
        let mut tw = 0usize;
        let mut all_box = true;
        let mut all_point = true;
        let mut max_dx = 0u32;
        let first_span = thumbnail_span(x_base as u32, x_ratio, source_width);
        let strip_start = first_span.0 as usize;
        let mut strip_end = first_span.1 as usize;
        while x_base + tw < w && tw < TILE {
            let s = if tw == 0 {
                first_span
            } else {
                thumbnail_span((x_base + tw) as u32, x_ratio, source_width)
            };
            let next_end = strip_end.max(s.1 as usize);
            if tw > 0 && next_end.saturating_sub(strip_start) > SRC_STRIP {
                break;
            }
            strip_end = next_end;
            x_spans[tw] = s;
            let dx = s.1 - s.0;
            all_box &= dx != 0;
            all_point &= dx == 0;
            max_dx = max_dx.max(dx);
            tw += 1;
        }
        let strip_px = strip_end.saturating_sub(strip_start);
        let src_bytes = image.as_raw().as_slice();
        let row_stride_bytes = stride * 4;

        for (y, out_row) in output.chunks_exact_mut(w).enumerate() {
            let out_tile = &mut out_row[x_base..x_base + tw];
            let (top, bottom, yf) = thumbnail_span(y as u32, y_ratio, source_height);
            let dy = bottom - top;

            if dy != 0 && all_box {
                let max_count = u64::from(max_dx) * u64::from(dy);
                if max_count <= 16_777_216 && strip_px <= SRC_STRIP {
                    let strip_bytes = strip_px * 4;
                    let mut cached_count = 0u32;
                    let mut cached_recip = 0u64;
                    if dy <= 255 {
                        // Every column sum fits in `u16` (`255 * 255 = 65_025 <= u16::MAX`),
                        // doubling SSE2 lane width (8 channels per `paddw`) and cutting
                        // accumulator sweeps 4x via 4-row vertical batches.
                        let col_flat =
                            &mut col_sums_u16[..strip_px].as_flattened_mut()[..strip_bytes];
                        sum_vertical_strip_u16(
                            src_bytes,
                            row_stride_bytes,
                            strip_start * 4,
                            strip_bytes,
                            top as usize,
                            bottom as usize,
                            col_flat,
                        );
                        for (dst, &(left, right, _)) in out_tile.iter_mut().zip(&x_spans[..tw]) {
                            let rel_l = left as usize - strip_start;
                            let rel_r = right as usize - strip_start;
                            let mut acc = [0u32; 4];
                            for &c in &col_sums_u16[rel_l..rel_r] {
                                acc[0] += u32::from(c[0]);
                                acc[1] += u32::from(c[1]);
                                acc[2] += u32::from(c[2]);
                                acc[3] += u32::from(c[3]);
                            }
                            *dst = divide_thumbnail_u32(
                                acc,
                                (right - left) * dy,
                                &mut cached_count,
                                &mut cached_recip,
                            );
                        }
                    } else {
                        let col_flat =
                            &mut col_sums_u32[..strip_px].as_flattened_mut()[..strip_bytes];
                        let first_off = (top as usize) * row_stride_bytes + strip_start * 4;
                        let first_row = &src_bytes[first_off..first_off + strip_bytes];
                        for (dst, &s) in col_flat.iter_mut().zip(first_row) {
                            *dst = u32::from(s);
                        }
                        for sy in top as usize + 1..bottom as usize {
                            let off = sy * row_stride_bytes + strip_start * 4;
                            let src_slice = &src_bytes[off..off + strip_bytes];
                            for (dst, &s) in col_flat.iter_mut().zip(src_slice) {
                                *dst += u32::from(s);
                            }
                        }
                        for (dst, &(left, right, _)) in out_tile.iter_mut().zip(&x_spans[..tw]) {
                            let rel_l = left as usize - strip_start;
                            let rel_r = right as usize - strip_start;
                            let mut acc = [0u32; 4];
                            for &c in &col_sums_u32[rel_l..rel_r] {
                                acc[0] += c[0];
                                acc[1] += c[1];
                                acc[2] += c[2];
                                acc[3] += c[3];
                            }
                            *dst = divide_thumbnail_u32(
                                acc,
                                (right - left) * dy,
                                &mut cached_count,
                                &mut cached_recip,
                            );
                        }
                    }
                    continue;
                }
            } else if dy == 0 && all_point {
                let y0 = top.saturating_sub(1) as usize;
                let y1 = top as usize;
                let row0 = &src_pixels[y0 * stride..y0 * stride + source_width as usize];
                let row1 = &src_pixels[y1 * stride..y1 * stride + source_width as usize];
                for (dst, &(left, _, xf)) in out_tile.iter_mut().zip(&x_spans[..tw]) {
                    let x0 = left.saturating_sub(1) as usize;
                    let x1 = left as usize;
                    *dst = bilinear_thumbnail_pixel(row0[x1], row1[x1], row0[x0], row1[x0], xf, yf);
                }
                continue;
            }

            // General / mixed / upscaling-with-1px-spans path.
            let y0 = top.saturating_sub(1) as usize;
            let y1 = top as usize;
            let row0 = &src_pixels[y0 * stride..y0 * stride + source_width as usize];
            let row1 = &src_pixels[y1 * stride..y1 * stride + source_width as usize];
            for (dst, &(left, right, xf)) in out_tile.iter_mut().zip(&x_spans[..tw]) {
                let dx = right - left;
                *dst = match (dx == 0, dy == 0) {
                    (false, false) => {
                        if dx == 1 && dy == 1 {
                            row1[left as usize]
                        } else {
                            let sum = sum_region(image, left..right, top..bottom);
                            let count = u64::from(dx) * u64::from(dy);
                            sum.map(|value| ((value + count / 2) / count) as u8)
                        }
                    }
                    (true, false) => {
                        let low = left.saturating_sub(1) as usize;
                        let hi = left as usize;
                        if dy == 1 {
                            mix_u8_pair(row1[low], row1[hi], xf)
                        } else {
                            let a = sum_region(image, low as u32..low as u32 + 1, top..bottom);
                            let b = sum_region(image, left..left + 1, top..bottom);
                            mix_thumbnail(a, b, xf, dy).0
                        }
                    }
                    (false, true) => {
                        if dx == 1 {
                            let x = left as usize;
                            mix_u8_pair(row0[x], row1[x], yf)
                        } else {
                            let low = top.saturating_sub(1);
                            let a = sum_region(image, left..right, low..low + 1);
                            let b = sum_region(image, left..right, top..top + 1);
                            mix_thumbnail(a, b, yf, dx).0
                        }
                    }
                    (true, true) => {
                        let x0 = left.saturating_sub(1) as usize;
                        let x1 = left as usize;
                        bilinear_thumbnail_pixel(row0[x1], row1[x1], row0[x0], row1[x0], xf, yf)
                    }
                };
            }
        }
        x_base += tw;
    }

    RgbaImage::from_raw(width, height, output.into_flattened())
        .expect("thumbnail RGBA raster has complete pixels")
}

#[inline(always)]
fn divide_thumbnail_u32(
    acc: [u32; 4],
    count: u32,
    cached_count: &mut u32,
    cached_recip: &mut u64,
) -> [u8; 4] {
    let half = count / 2;
    // For `count < 4096`, `((v * ceil(2^32 / count)) >> 32)` is exact for all
    // `v <= 255 * count + count / 2` because `v * (count - 1) / count < 256 * count < 2^32 / count`.
    if count < 4096 {
        if count != *cached_count {
            *cached_count = count;
            *cached_recip = ((1u64 << 32) + u64::from(count) - 1) / u64::from(count);
        }
        let recip = *cached_recip;
        [
            ((u64::from(acc[0] + half) * recip) >> 32) as u8,
            ((u64::from(acc[1] + half) * recip) >> 32) as u8,
            ((u64::from(acc[2] + half) * recip) >> 32) as u8,
            ((u64::from(acc[3] + half) * recip) >> 32) as u8,
        ]
    } else {
        [
            ((acc[0] + half) / count) as u8,
            ((acc[1] + half) / count) as u8,
            ((acc[2] + half) / count) as u8,
            ((acc[3] + half) / count) as u8,
        ]
    }
}

fn sum_vertical_strip_u16(
    src_bytes: &[u8],
    row_stride_bytes: usize,
    strip_byte_start: usize,
    strip_bytes: usize,
    top: usize,
    bottom: usize,
    col_flat: &mut [u16],
) {
    let rows = bottom - top;
    let mut sy = match rows {
        1 => {
            let off0 = top * row_stride_bytes + strip_byte_start;
            let r0 = &src_bytes[off0..off0 + strip_bytes];
            for (dst, &s0) in col_flat.iter_mut().zip(r0) {
                *dst = u16::from(s0);
            }
            return;
        }
        2 => {
            let off0 = top * row_stride_bytes + strip_byte_start;
            let off1 = (top + 1) * row_stride_bytes + strip_byte_start;
            let r0 = &src_bytes[off0..off0 + strip_bytes];
            let r1 = &src_bytes[off1..off1 + strip_bytes];
            for ((dst, &s0), &s1) in col_flat.iter_mut().zip(r0).zip(r1) {
                *dst = u16::from(s0) + u16::from(s1);
            }
            return;
        }
        3 => {
            let off0 = top * row_stride_bytes + strip_byte_start;
            let off1 = (top + 1) * row_stride_bytes + strip_byte_start;
            let off2 = (top + 2) * row_stride_bytes + strip_byte_start;
            let r0 = &src_bytes[off0..off0 + strip_bytes];
            let r1 = &src_bytes[off1..off1 + strip_bytes];
            let r2 = &src_bytes[off2..off2 + strip_bytes];
            for (((dst, &s0), &s1), &s2) in col_flat.iter_mut().zip(r0).zip(r1).zip(r2) {
                *dst = u16::from(s0) + u16::from(s1) + u16::from(s2);
            }
            return;
        }
        _ => {
            let off0 = top * row_stride_bytes + strip_byte_start;
            let off1 = (top + 1) * row_stride_bytes + strip_byte_start;
            let off2 = (top + 2) * row_stride_bytes + strip_byte_start;
            let off3 = (top + 3) * row_stride_bytes + strip_byte_start;
            let r0 = &src_bytes[off0..off0 + strip_bytes];
            let r1 = &src_bytes[off1..off1 + strip_bytes];
            let r2 = &src_bytes[off2..off2 + strip_bytes];
            let r3 = &src_bytes[off3..off3 + strip_bytes];
            for ((((dst, &s0), &s1), &s2), &s3) in
                col_flat.iter_mut().zip(r0).zip(r1).zip(r2).zip(r3)
            {
                *dst = u16::from(s0) + u16::from(s1) + u16::from(s2) + u16::from(s3);
            }
            top + 4
        }
    };
    while sy + 4 <= bottom {
        let off0 = sy * row_stride_bytes + strip_byte_start;
        let off1 = (sy + 1) * row_stride_bytes + strip_byte_start;
        let off2 = (sy + 2) * row_stride_bytes + strip_byte_start;
        let off3 = (sy + 3) * row_stride_bytes + strip_byte_start;
        let r0 = &src_bytes[off0..off0 + strip_bytes];
        let r1 = &src_bytes[off1..off1 + strip_bytes];
        let r2 = &src_bytes[off2..off2 + strip_bytes];
        let r3 = &src_bytes[off3..off3 + strip_bytes];
        for ((((dst, &s0), &s1), &s2), &s3) in col_flat.iter_mut().zip(r0).zip(r1).zip(r2).zip(r3) {
            *dst += u16::from(s0) + u16::from(s1) + u16::from(s2) + u16::from(s3);
        }
        sy += 4;
    }
    while sy < bottom {
        let off = sy * row_stride_bytes + strip_byte_start;
        let r = &src_bytes[off..off + strip_bytes];
        for (dst, &s) in col_flat.iter_mut().zip(r) {
            *dst += u16::from(s);
        }
        sy += 1;
    }
}

#[inline(always)]
fn bilinear_thumbnail_pixel(
    p0: [u8; 4],
    p1: [u8; 4],
    p2: [u8; 4],
    p3: [u8; 4],
    xf: f32,
    yf: f32,
) -> [u8; 4] {
    let inv_xf = 1.0 - xf;
    let inv_yf = 1.0 - yf;
    let w0 = xf * inv_yf;
    let w1 = xf * yf;
    let w2 = inv_xf * inv_yf;
    let w3 = inv_xf * yf;
    [
        (((f32::from(p0[0]) * w0 + f32::from(p1[0]) * w1) + f32::from(p2[0]) * w2)
            + f32::from(p3[0]) * w3) as u8,
        (((f32::from(p0[1]) * w0 + f32::from(p1[1]) * w1) + f32::from(p2[1]) * w2)
            + f32::from(p3[1]) * w3) as u8,
        (((f32::from(p0[2]) * w0 + f32::from(p1[2]) * w1) + f32::from(p2[2]) * w2)
            + f32::from(p3[2]) * w3) as u8,
        (((f32::from(p0[3]) * w0 + f32::from(p1[3]) * w1) + f32::from(p2[3]) * w2)
            + f32::from(p3[3]) * w3) as u8,
    ]
}

#[inline(always)]
fn mix_u8_pair(a: [u8; 4], b: [u8; 4], fraction: f32) -> [u8; 4] {
    let a_weight = 1.0 - fraction;
    let b_weight = fraction;
    [
        (f32::from(a[0]) * a_weight + f32::from(b[0]) * b_weight) as u8,
        (f32::from(a[1]) * a_weight + f32::from(b[1]) * b_weight) as u8,
        (f32::from(a[2]) * a_weight + f32::from(b[2]) * b_weight) as u8,
        (f32::from(a[3]) * a_weight + f32::from(b[3]) * b_weight) as u8,
    ]
}

fn thumbnail_span(index: u32, ratio: f32, source: u32) -> (u32, u32, f32) {
    let start = index as f32 * ratio;
    let end = start + ratio;
    let low = (start.ceil() as u32).min(source - 1);
    let high = (end.ceil() as u32).clamp(low, source);
    (low, high, (start.fract() + end.fract()) / 2.0)
}

fn sum_region(image: &RgbaImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> [u64; 4] {
    let mut sum = [0; 4];
    let bytes = image.as_raw();
    let row_stride = image.width() as usize * 4;
    let first = x.start as usize * 4;
    let last = x.end as usize * 4;
    for row in y {
        let start = row as usize * row_stride;
        let (pixels, _) = bytes[start + first..start + last].as_chunks::<4>();
        for &pixel in pixels {
            for (total, value) in sum.iter_mut().zip(pixel) {
                *total += u64::from(value);
            }
        }
    }
    sum
}

fn mix_thumbnail(a: [u64; 4], b: [u64; 4], fraction: f32, count: u32) -> Rgba {
    let a_weight = (1.0 - fraction) / count as f32;
    let b_weight = fraction / count as f32;
    Rgba(std::array::from_fn(|i| {
        (a[i] as f32 * a_weight + b[i] as f32 * b_weight) as u8
    }))
}

/// Exact compile-time `i as f32 / 255.0` lookup table (1 KiB, L1-resident),
/// eliminating 8 of the 11 `f32` divisions per semi-transparent overlay pixel.
const U8_NORM: [f32; 256] = {
    let mut table = [0.0f32; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = i as f32 / 255.0;
        i += 1;
    }
    table
};

#[inline(always)]
fn blend_pixel(lower: &mut [u8; 4], upper: [u8; 4]) {
    match upper[3] {
        0 => {}
        255 => *lower = upper,
        alpha => {
            let upper_alpha = U8_NORM[alpha as usize];
            let lower_alpha = U8_NORM[lower[3] as usize];
            let out_alpha = lower_alpha + upper_alpha - lower_alpha * upper_alpha;
            let inv_upper = 1.0 - upper_alpha;
            // Express the 4 channels uniformly as a 4-lane vector so LLVM's SLP
            // vectorizer emits a single SSE2 `divps` + `mulps` instead of three
            // serial scalar `divss` instructions.
            let num = [
                upper_alpha * U8_NORM[upper[0] as usize]
                    + (lower_alpha * U8_NORM[lower[0] as usize]) * inv_upper,
                upper_alpha * U8_NORM[upper[1] as usize]
                    + (lower_alpha * U8_NORM[lower[1] as usize]) * inv_upper,
                upper_alpha * U8_NORM[upper[2] as usize]
                    + (lower_alpha * U8_NORM[lower[2] as usize]) * inv_upper,
                out_alpha,
            ];
            let den = [out_alpha, out_alpha, out_alpha, 1.0];
            let res = [
                255.0 * (num[0] / den[0]),
                255.0 * (num[1] / den[1]),
                255.0 * (num[2] / den[2]),
                255.0 * (num[3] / den[3]),
            ];
            *lower = [res[0] as u8, res[1] as u8, res[2] as u8, res[3] as u8];
        }
    }
}

/// Composite a straight-alpha raster at a nonnegative destination offset.
pub fn overlay(target: &mut RgbaImage, source: &RgbaImage, x: u32, y: u32) {
    let width = source.width().min(target.width().saturating_sub(x));
    let height = source.height().min(target.height().saturating_sub(y));
    if width == 0 || height == 0 {
        return;
    }
    let target_stride = target.width() as usize * 4;
    let source_stride = source.width() as usize * 4;
    let row_bytes = width as usize * 4;
    let source_bytes = source.as_raw();
    let target_bytes = target.as_mut();
    for row in 0..height as usize {
        let target_start = (y as usize + row) * target_stride + x as usize * 4;
        let source_start = row * source_stride;
        let target_pixels = target_bytes[target_start..target_start + row_bytes]
            .as_chunks_mut::<4>()
            .0;
        let source_pixels = source_bytes[source_start..source_start + row_bytes]
            .as_chunks::<4>()
            .0;
        let (dst_chunks, dst_tail) = target_pixels.as_chunks_mut::<4>();
        let (src_chunks, src_tail) = source_pixels.as_chunks::<4>();
        for (dst_chunk, src_chunk) in dst_chunks.iter_mut().zip(src_chunks) {
            let p0 = u32::from_le_bytes(src_chunk[0]);
            let p1 = u32::from_le_bytes(src_chunk[1]);
            let p2 = u32::from_le_bytes(src_chunk[2]);
            let p3 = u32::from_le_bytes(src_chunk[3]);
            if (p0 | p1 | p2 | p3) & 0xff00_0000 == 0 {
                continue;
            }
            if (p0 & p1 & p2 & p3) & 0xff00_0000 == 0xff00_0000 {
                dst_chunk.copy_from_slice(src_chunk);
                continue;
            }
            for (lower, &upper) in dst_chunk.iter_mut().zip(src_chunk) {
                blend_pixel(lower, upper);
            }
        }
        for (lower, &upper) in dst_tail.iter_mut().zip(src_tail) {
            blend_pixel(lower, upper);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_resize_preserves_corners_and_two_axis_interpolation() {
        let source = RgbaImage::from_raw(
            2,
            2,
            vec![
                0, 5, 50, 255, 100, 15, 100, 255, 200, 25, 150, 255, 255, 35, 200, 255,
            ],
        )
        .unwrap();
        let resized = resize_triangle(&source, 3, 3);
        assert_eq!(resized.get_pixel(0, 0), Rgba([0, 5, 50, 255]));
        assert_eq!(resized.get_pixel(2, 0), Rgba([100, 15, 100, 255]));
        assert_eq!(resized.get_pixel(0, 2), Rgba([200, 25, 150, 255]));
        assert_eq!(resized.get_pixel(2, 2), Rgba([255, 35, 200, 255]));
        assert_eq!(resized.get_pixel(1, 1), Rgba([139, 20, 125, 255]));
    }

    #[test]
    fn thumbnail_region_uses_actual_image_row_stride() {
        let source = RgbaImage::from_fn(5, 4, |x, y| Rgba([(10 * y + x) as u8, 1, 2, 255]));
        let resized = thumbnail_region(&source, 3, 4, 1, 1);
        assert_eq!(resized.get_pixel(0, 0), Rgba([16, 1, 2, 255]));
    }

    #[test]
    fn identity_thumbnail_copies_only_the_requested_pixels() {
        let pixels = RgbaImage::from_fn(5, 4, |x, y| {
            Rgba([
                (17 * x + 31 * y) as u8,
                (13 * x + 7 * y) as u8,
                (x ^ y) as u8,
                [0, 127, 255][((x + y) % 3) as usize],
            ])
        });
        for trailing in [0, 1, 4, 7] {
            let mut bytes = pixels.as_raw().clone();
            bytes.extend(std::iter::repeat_n(0xa5, trailing));
            let source = RgbaImage::from_raw(5, 4, bytes).unwrap();
            for (width, height) in [(5, 4), (5, 2), (3, 4), (3, 2)] {
                let expected = RgbaImage::from_fn(width, height, |x, y| source.get_pixel(x, y));
                assert_eq!(
                    thumbnail_region(&source, width, height, width, height),
                    expected,
                    "region={width}x{height}, trailing={trailing}"
                );
            }
            for (width, height) in [(5, 4), (5, 7), (9, 4)] {
                assert_eq!(
                    thumbnail_fit(&source, width, height),
                    pixels,
                    "fit={width}x{height}, trailing={trailing}"
                );
            }
        }
    }

    #[test]
    fn thumbnail_empty_outputs_keep_region_validation() {
        let source = RgbaImage::from_pixel(3, 2, Rgba([19, 37, 71, 127]));
        for (sw, sh, width, height) in [
            (0, 2, 3, 4),
            (3, 0, 4, 3),
            (0, 0, 1, 1),
            (3, 2, 0, 2),
            (3, 2, 3, 0),
            (3, 2, 0, 0),
        ] {
            assert_eq!(
                thumbnail_region(&source, sw, sh, width, height),
                RgbaImage::new(width, height)
            );
        }
        for (sw, sh) in [(4, 2), (3, 3)] {
            assert!(
                std::panic::catch_unwind(|| thumbnail_region(&source, sw, sh, 0, 0)).is_err(),
                "invalid region {sw}x{sh} must be rejected before the empty-output return"
            );
        }
    }

    #[test]
    fn thumbnail_identity_spans_require_exact_f32_endpoints() {
        let limit = 1 << 24;
        for index in [limit - 2, limit - 1] {
            assert_eq!(thumbnail_span(index, 1.0, limit), (index, index + 1, 0.0));
        }
        assert_eq!(thumbnail_span(limit, 1.0, limit + 1), (limit, limit, 0.0));
    }

    #[test]
    fn overlay_matches_pixel_reference_for_alpha_clipping_and_empty_rasters() {
        for dw in [0, 1, 7, 23] {
            for dh in [0, 1, 5, 17] {
                for sw in [0, 1, 4, 29] {
                    let source = RgbaImage::from_fn(sw, 11, |x, y| {
                        let seed = x.wrapping_mul(1103515245) ^ y.wrapping_mul(12345);
                        Rgba([
                            seed as u8,
                            (seed >> 8) as u8,
                            (seed >> 16) as u8,
                            [0, 1, 17, 127, 254, 255][((seed >> 12) % 6) as usize],
                        ])
                    });
                    for (x, y) in [(0, 0), (1, 2), (21, 4), (u32::MAX, u32::MAX)] {
                        let mut actual = RgbaImage::from_fn(dw, dh, |x, y| {
                            Rgba([x as u8, y as u8, (x ^ y) as u8, (x * 53 + y * 17) as u8])
                        });
                        let mut expected = actual.clone();
                        let width = source.width().min(expected.width().saturating_sub(x));
                        let height = source.height().min(expected.height().saturating_sub(y));
                        for row in 0..height {
                            for column in 0..width {
                                let upper = source.get_pixel(column, row);
                                match upper[3] {
                                    0 => {}
                                    255 => expected.put_pixel(x + column, y + row, upper),
                                    a => {
                                        let lower = expected.get_pixel(x + column, y + row);
                                        let upper_alpha = f32::from(a) / 255.0;
                                        let lower_alpha = f32::from(lower[3]) / 255.0;
                                        let alpha =
                                            lower_alpha + upper_alpha - lower_alpha * upper_alpha;
                                        let mut pixel = [0; 4];
                                        for i in 0..3 {
                                            let over = upper_alpha * (f32::from(upper[i]) / 255.0);
                                            let under = lower_alpha * (f32::from(lower[i]) / 255.0);
                                            let output =
                                                (over + under * (1.0 - upper_alpha)) / alpha;
                                            pixel[i] = (255.0 * output) as u8;
                                        }
                                        pixel[3] = (255.0 * alpha) as u8;
                                        expected.put_pixel(x + column, y + row, Rgba(pixel));
                                    }
                                }
                            }
                        }
                        overlay(&mut actual, &source, x, y);
                        assert_eq!(
                            actual, expected,
                            "dst={dw}x{dh}, src width={sw}, at={x},{y}"
                        );
                    }
                }
            }
        }
    }
}
