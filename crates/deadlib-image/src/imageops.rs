use crate::{Rgba, RgbaImage};

/// Resize an RGBA raster with a separable triangle filter.
pub fn resize_triangle(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    if width == source_width && height == source_height {
        return image.clone();
    }
    if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
        return RgbaImage::new(width, height);
    }
    let mut vertical = vec![[0.0; 4]; source_width as usize * height as usize];
    let mut weights = Vec::new();
    for (y, row) in vertical.chunks_exact_mut(source_width as usize).enumerate() {
        let start = triangle_weights(source_height, height, y as u32, &mut weights);
        for (x, pixel) in row.iter_mut().enumerate() {
            for (offset, &weight) in weights.iter().enumerate() {
                let source = image.get_pixel(x as u32, start + offset as u32);
                for (dest, value) in pixel.iter_mut().zip(source.0) {
                    *dest += f32::from(value) * weight;
                }
            }
        }
    }
    // Keep the output traversal row-major. The previous column-major pass
    // repeatedly crossed the full intermediate raster and wrote strided pixels.
    let mut horizontal_spans = Vec::with_capacity(width as usize);
    let mut horizontal_weights = Vec::with_capacity(
        (source_width as usize)
            .saturating_mul(2)
            .saturating_add((width as usize).saturating_mul(2)),
    );
    for x in 0..width {
        let start = triangle_weights(source_width, width, x, &mut weights) as usize;
        let begin = horizontal_weights.len();
        horizontal_weights.extend_from_slice(&weights);
        horizontal_spans.push((start, begin, horizontal_weights.len()));
    }
    let output_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .expect("RGBA raster dimensions overflow");
    let mut output = Vec::with_capacity(output_bytes);
    for row in vertical.chunks_exact(source_width as usize) {
        for &(start, begin, end) in &horizontal_spans {
            let mut pixel = [0.0f32; 4];
            for (&source, &weight) in row[start..].iter().zip(&horizontal_weights[begin..end]) {
                for (dest, value) in pixel.iter_mut().zip(source) {
                    *dest += value * weight;
                }
            }
            output.extend_from_slice(&pixel.map(|value| value.round() as u8));
        }
    }
    RgbaImage::from_raw(width, height, output).expect("resized RGBA raster has complete pixels")
}

fn triangle_weights(source: u32, target: u32, index: u32, weights: &mut Vec<f32>) -> u32 {
    let ratio = source as f32 / target as f32;
    let support = ratio.max(1.0);
    let center = (index as f32 + 0.5) * ratio;
    let start = ((center - support).floor() as u32).min(source - 1);
    let end = ((center + support).ceil() as u32).clamp(start + 1, source);
    let comparison = center - 0.5;
    weights.clear();
    let mut total = 0.0;
    for input in start..end {
        let distance = ((input as f32 - comparison) / support).abs();
        let weight = (1.0 - distance).max(0.0);
        weights.push(weight);
        total += weight;
    }
    for weight in weights {
        *weight /= total;
    }
    start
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
    RgbaImage::from_fn(width, height, |x, y| {
        let (left, right, xf) = thumbnail_span(x, x_ratio, source_width);
        let (top, bottom, yf) = thumbnail_span(y, y_ratio, source_height);
        match (left == right, top == bottom) {
            (false, false) => {
                let sum = sum_region(image, left..right, top..bottom);
                let count = u64::from(right - left) * u64::from(bottom - top);
                Rgba(sum.map(|value| ((value + count / 2) / count) as u8))
            }
            (true, false) => {
                let low = left.saturating_sub(1);
                let a = sum_region(image, low..low + 1, top..bottom);
                let b = sum_region(image, left..left + 1, top..bottom);
                mix_thumbnail(a, b, xf, bottom - top)
            }
            (false, true) => {
                let low = top.saturating_sub(1);
                let a = sum_region(image, left..right, low..low + 1);
                let b = sum_region(image, left..right, top..top + 1);
                mix_thumbnail(a, b, yf, right - left)
            }
            (true, true) => {
                let (x0, y0) = (left.saturating_sub(1), top.saturating_sub(1));
                let pixels = [
                    image.get_pixel(left, y0),
                    image.get_pixel(left, top),
                    image.get_pixel(x0, y0),
                    image.get_pixel(x0, top),
                ];
                let weights = [
                    xf * (1.0 - yf),
                    xf * yf,
                    (1.0 - xf) * (1.0 - yf),
                    (1.0 - xf) * yf,
                ];
                Rgba(std::array::from_fn(|channel| {
                    pixels
                        .iter()
                        .zip(weights)
                        .map(|(p, weight)| f32::from(p[channel]) * weight)
                        .sum::<f32>() as u8
                }))
            }
        }
    })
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
        let target_row = &mut target_bytes[target_start..target_start + row_bytes];
        let source_row = &source_bytes[source_start..source_start + row_bytes];
        for (lower, &upper) in target_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(source_row.as_chunks::<4>().0)
        {
            match upper[3] {
                0 => {}
                255 => *lower = upper,
                alpha => {
                    let upper_alpha = f32::from(alpha) / 255.0;
                    let lower_alpha = f32::from(lower[3]) / 255.0;
                    let alpha = lower_alpha + upper_alpha - lower_alpha * upper_alpha;
                    for i in 0..3 {
                        let over = upper_alpha * (f32::from(upper[i]) / 255.0);
                        let under = lower_alpha * (f32::from(lower[i]) / 255.0);
                        let output = (over + under * (1.0 - upper_alpha)) / alpha;
                        lower[i] = (255.0 * output) as u8;
                    }
                    lower[3] = (255.0 * alpha) as u8;
                }
            }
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
