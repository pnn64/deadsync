//! Correctness, allocation, and manual cycle benchmarks for `deadlib-image`.
//! Run the manual benchmark on Windows with:
//! `cargo test -p deadlib-image --release --test perf_tests image_cycle_bench -- --ignored --nocapture`

use deadlib_image::imageops::{overlay, resize_triangle, thumbnail_fit, thumbnail_region};
use deadlib_image::qr::{QrCode, QrCodeEcc};
use deadlib_image::{Rgba, RgbaImage};
use std::hint::black_box;

#[path = "../../../tests/support/allocations.rs"]
mod allocations;

fn fnv64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    h
}

fn qr_hash(qr: &QrCode) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let size = qr.size();
    h = (h ^ qr.version() as u64).wrapping_mul(0x100000001b3);
    h = (h ^ qr.mask() as u64).wrapping_mul(0x100000001b3);
    for y in 0..size {
        for x in 0..size {
            h = (h ^ u64::from(qr.get_module(x, y))).wrapping_mul(0x100000001b3);
        }
    }
    h
}

fn make_image(width: u32, height: u32, seed: u32) -> RgbaImage {
    let mut state = seed.wrapping_add(0x9e37_79b9);
    let mut raw = vec![0u8; width as usize * height as usize * 4];
    for chunk in raw.as_chunks_mut::<4>().0 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = state ^ (state >> 16);
        chunk[0] = x as u8;
        chunk[1] = (x >> 8) as u8;
        chunk[2] = (x >> 16) as u8;
        chunk[3] = (x >> 24) as u8;
    }
    RgbaImage::from_raw(width, height, raw).unwrap()
}

fn make_sparse_sprite(width: u32, height: u32) -> RgbaImage {
    let mut raw = vec![0u8; width as usize * height as usize * 4];
    let mut state = 0x1234_5678u32;
    for y in 0..height as usize {
        for x in 0..width as usize {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let idx = (y * width as usize + x) * 4;
            let band = (x + y * 3) % 10;
            let alpha = match band {
                0..=6 => 0,
                7 | 8 => 255,
                _ => ((state >> 24) as u8).clamp(1, 254),
            };
            raw[idx] = (state >> 16) as u8;
            raw[idx + 1] = (state >> 8) as u8;
            raw[idx + 2] = state as u8;
            raw[idx + 3] = alpha;
        }
    }
    RgbaImage::from_raw(width, height, raw).unwrap()
}

fn make_blend_sprite(width: u32, height: u32) -> RgbaImage {
    let mut raw = vec![0u8; width as usize * height as usize * 4];
    let mut state = 0xdead_beefu32;
    for chunk in raw.as_chunks_mut::<4>().0 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        chunk[0] = (state >> 24) as u8;
        chunk[1] = (state >> 16) as u8;
        chunk[2] = (state >> 8) as u8;
        chunk[3] = (state as u8).clamp(1, 254);
    }
    RgbaImage::from_raw(width, height, raw).unwrap()
}

#[cfg(windows)]
mod timing {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
        fn SetThreadAffinityMask(thread: *mut std::ffi::c_void, mask: usize) -> usize;
    }

    pub fn pin() -> Option<usize> {
        std::env::var("DEADLIB_IMAGE_BENCH_CPU").ok().map(|cpu| {
            let mask = 1usize << cpu.parse::<u32>().unwrap();
            let prev = unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) };
            assert_ne!(prev, 0);
            prev
        })
    }

    pub fn unpin(prev: Option<usize>) {
        if let Some(mask) = prev {
            assert_ne!(
                unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) },
                0
            );
        }
    }

    pub fn cycles() -> u64 {
        let mut count = 0u64;
        assert_ne!(
            unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut count) },
            0
        );
        count
    }
}

#[cfg(not(windows))]
mod timing {
    use std::time::Instant;

    pub fn pin() -> Option<usize> {
        None
    }
    pub fn unpin(_: Option<usize>) {}
    pub fn cycles() -> u64 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

fn measure<T>(name: &str, repeats: usize, mut run: impl FnMut() -> T, hash_fn: impl Fn(&T) -> u64) {
    let (sample_out, churn) = allocations::measure(&mut run);
    let hash = hash_fn(&sample_out);
    drop(sample_out);

    for _ in 0..(repeats / 10).max(1) {
        black_box(run());
    }
    let mut samples = [0.0; 7];
    for sample in &mut samples {
        let start = timing::cycles();
        for _ in 0..repeats {
            black_box(run());
        }
        *sample = (timing::cycles() - start) as f64 / repeats as f64;
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{name:26} {:11.2} cyc/op [{:.2}, {:.2}] | hash={hash:016x} | allocs={} reallocs={} bytes={} peak={}",
        samples[3],
        samples[0],
        samples[6],
        churn.allocs,
        churn.reallocs,
        churn.allocated_bytes,
        churn.peak_bytes,
    );
}

#[test]
#[ignore = "manual release benchmark"]
fn image_cycle_bench() {
    let prior = timing::pin();

    let hd = make_image(1920, 1080, 1);
    let sq512 = make_image(512, 512, 2);
    let sq256 = make_image(256, 256, 3);
    let rect512x256 = make_image(512, 256, 4);
    let sq128 = make_image(128, 128, 5);

    measure(
        "resize-1080p-to-512x288",
        4,
        || resize_triangle(black_box(&hd), 512, 288),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "resize-512-to-128",
        20,
        || resize_triangle(black_box(&sq512), 128, 128),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "resize-256-to-512",
        12,
        || resize_triangle(black_box(&sq256), 512, 512),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "resize-512x256-horiz",
        25,
        || resize_triangle(black_box(&rect512x256), 256, 256),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "resize-512x256-vert",
        25,
        || resize_triangle(black_box(&rect512x256), 512, 128),
        |img| fnv64(img.as_raw()),
    );

    measure(
        "thumb-1080p-fit-256",
        10,
        || thumbnail_fit(black_box(&hd), 256, 256),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "thumb-512-region-60",
        30,
        || thumbnail_region(black_box(&sq512), 384, 384, 60, 60),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "thumb-128-up-256",
        30,
        || thumbnail_region(black_box(&sq128), 128, 128, 256, 256),
        |img| fnv64(img.as_raw()),
    );

    let sparse512 = make_sparse_sprite(512, 512);
    let blend256 = make_blend_sprite(256, 256);
    let opaque512 = RgbaImage::from_pixel(512, 512, Rgba([40, 120, 200, 255]));
    let mut canvas512 = sq512.clone();
    let mut canvas256 = sq256.clone();

    {
        let mut fresh = sq512.clone();
        overlay(&mut fresh, &sparse512, 0, 0);
        println!("overlay-sparse-512-hash    {:016x}", fnv64(fresh.as_raw()));
    }
    measure(
        "overlay-sparse-512",
        30,
        || {
            overlay(black_box(&mut canvas512), black_box(&sparse512), 0, 0);
            canvas512.as_raw()[0]
        },
        |&b| u64::from(b),
    );
    {
        let mut fresh = sq256.clone();
        overlay(&mut fresh, &blend256, 0, 0);
        println!("overlay-blend-256-hash     {:016x}", fnv64(fresh.as_raw()));
    }
    measure(
        "overlay-blend-256",
        30,
        || {
            overlay(black_box(&mut canvas256), black_box(&blend256), 0, 0);
            canvas256.as_raw()[0]
        },
        |&b| u64::from(b),
    );
    {
        let mut fresh = sq512.clone();
        overlay(&mut fresh, &opaque512, 0, 0);
        println!("overlay-opaque-512-hash    {:016x}", fnv64(fresh.as_raw()));
    }
    measure(
        "overlay-opaque-512",
        50,
        || {
            overlay(black_box(&mut canvas512), black_box(&opaque512), 0, 0);
            canvas512.as_raw()[0]
        },
        |&b| u64::from(b),
    );

    measure(
        "from-pixel-128",
        200,
        || RgbaImage::from_pixel(128, 128, black_box(Rgba([17, 42, 99, 255]))),
        |img| fnv64(img.as_raw()),
    );
    measure(
        "from-pixel-256",
        100,
        || RgbaImage::from_pixel(256, 256, black_box(Rgba([17, 42, 99, 255]))),
        |img| fnv64(img.as_raw()),
    );

    let url = "https://arrowcloud.example/scores/9f8e7d6c5b4a3210?rate=1.25";
    let text200 = "DEADSYNC-SCORE-V1:0123456789ABCDEF-".repeat(6);
    let bin600: Vec<u8> = (0..600).map(|i| (i * 73 + 19) as u8).collect();

    measure(
        "qr-url-v3",
        200,
        || QrCode::encode_text(black_box(url), QrCodeEcc::Medium).unwrap(),
        qr_hash,
    );
    measure(
        "qr-text-v10",
        50,
        || QrCode::encode_text(black_box(&text200), QrCodeEcc::Medium).unwrap(),
        qr_hash,
    );
    measure(
        "qr-binary-v20",
        20,
        || QrCode::encode_binary(black_box(&bin600), QrCodeEcc::Medium).unwrap(),
        qr_hash,
    );

    timing::unpin(prior);
}

#[test]
fn wsl_perf_workload() {
    let hd = make_image(1280, 720, 11);
    let sq512 = make_image(512, 512, 12);
    let sparse512 = make_sparse_sprite(512, 512);
    let mut canvas = sq512.clone();
    let r = resize_triangle(black_box(&hd), 320, 180);
    let t = thumbnail_fit(black_box(&hd), 256, 256);
    overlay(&mut canvas, &sparse512, 0, 0);
    let qr = QrCode::encode_text(
        "https://arrowcloud.example/scores/9f8e7d6c5b4a3210?rate=1.25",
        QrCodeEcc::Medium,
    )
    .unwrap();
    black_box((r, t, canvas, qr));
}

fn reference_resize_triangle(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    if width == source_width && height == source_height {
        return image.clone();
    }
    if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
        return RgbaImage::new(width, height);
    }
    fn weights_for(source: u32, target: u32, index: u32) -> (u32, Vec<f32>) {
        let ratio = source as f32 / target as f32;
        let support = ratio.max(1.0);
        let center = (index as f32 + 0.5) * ratio;
        let start = ((center - support).floor() as u32).min(source - 1);
        let end = ((center + support).ceil() as u32).clamp(start + 1, source);
        let comparison = center - 0.5;
        let mut weights = Vec::new();
        let mut total = 0.0f32;
        for input in start..end {
            let distance = ((input as f32 - comparison) / support).abs();
            let w = (1.0 - distance).max(0.0);
            weights.push(w);
            total += w;
        }
        for w in &mut weights {
            *w /= total;
        }
        (start, weights)
    }
    let mut vertical = vec![[0.0f32; 4]; source_width as usize * height as usize];
    for (y, row) in vertical.chunks_exact_mut(source_width as usize).enumerate() {
        let (start, weights) = weights_for(source_height, height, y as u32);
        for (x, pixel) in row.iter_mut().enumerate() {
            for (offset, &weight) in weights.iter().enumerate() {
                let source = image.get_pixel(x as u32, start + offset as u32);
                for (dest, value) in pixel.iter_mut().zip(source.0) {
                    *dest += f32::from(value) * weight;
                }
            }
        }
    }
    let mut output = Vec::with_capacity(width as usize * height as usize * 4);
    for row in vertical.chunks_exact(source_width as usize) {
        for x in 0..width {
            let (start, weights) = weights_for(source_width, width, x);
            let mut pixel = [0.0f32; 4];
            for (&source, &weight) in row[start as usize..].iter().zip(&weights) {
                for (dest, value) in pixel.iter_mut().zip(source) {
                    *dest += value * weight;
                }
            }
            output.extend_from_slice(&pixel.map(|value| value.round() as u8));
        }
    }
    RgbaImage::from_raw(width, height, output).unwrap()
}

fn reference_thumbnail_region(
    image: &RgbaImage,
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> RgbaImage {
    if width == 0 || height == 0 || source_width == 0 || source_height == 0 {
        return RgbaImage::new(width, height);
    }
    fn span(index: u32, ratio: f32, source: u32) -> (u32, u32, f32) {
        let start = index as f32 * ratio;
        let end = start + ratio;
        let low = (start.ceil() as u32).min(source - 1);
        let high = (end.ceil() as u32).clamp(low, source);
        (low, high, (start.fract() + end.fract()) / 2.0)
    }
    fn sum_box(image: &RgbaImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> [u64; 4] {
        let mut sum = [0u64; 4];
        for row in y {
            for col in x.clone() {
                let p = image.get_pixel(col, row).0;
                for i in 0..4 {
                    sum[i] += u64::from(p[i]);
                }
            }
        }
        sum
    }
    fn mix(a: [u64; 4], b: [u64; 4], fraction: f32, count: u32) -> Rgba {
        let aw = (1.0 - fraction) / count as f32;
        let bw = fraction / count as f32;
        Rgba(std::array::from_fn(|i| {
            (a[i] as f32 * aw + b[i] as f32 * bw) as u8
        }))
    }
    let xr = source_width as f32 / width as f32;
    let yr = source_height as f32 / height as f32;
    RgbaImage::from_fn(width, height, |x, y| {
        let (l, r, xf) = span(x, xr, source_width);
        let (t, b, yf) = span(y, yr, source_height);
        match (l == r, t == b) {
            (false, false) => {
                let sum = sum_box(image, l..r, t..b);
                let count = u64::from(r - l) * u64::from(b - t);
                Rgba(sum.map(|v| ((v + count / 2) / count) as u8))
            }
            (true, false) => {
                let low = l.saturating_sub(1);
                mix(
                    sum_box(image, low..low + 1, t..b),
                    sum_box(image, l..l + 1, t..b),
                    xf,
                    b - t,
                )
            }
            (false, true) => {
                let low = t.saturating_sub(1);
                mix(
                    sum_box(image, l..r, low..low + 1),
                    sum_box(image, l..r, t..t + 1),
                    yf,
                    r - l,
                )
            }
            (true, true) => {
                let (x0, y0) = (l.saturating_sub(1), t.saturating_sub(1));
                let pixels = [
                    image.get_pixel(l, y0),
                    image.get_pixel(l, t),
                    image.get_pixel(x0, y0),
                    image.get_pixel(x0, t),
                ];
                let weights = [
                    xf * (1.0 - yf),
                    xf * yf,
                    (1.0 - xf) * (1.0 - yf),
                    (1.0 - xf) * yf,
                ];
                Rgba(std::array::from_fn(|c| {
                    pixels
                        .iter()
                        .zip(weights)
                        .map(|(p, w)| f32::from(p[c]) * w)
                        .sum::<f32>() as u8
                }))
            }
        }
    })
}

#[test]
fn resize_triangle_matches_reference_across_aspect_and_axis_modes() {
    for (sw, sh, w, h) in [
        (1, 1, 5, 3),
        (5, 3, 1, 1),
        (17, 13, 17, 7),
        (17, 13, 9, 13),
        (37, 29, 11, 19),
        (29, 37, 63, 71),
        (97, 83, 24, 19),
        (128, 96, 32, 24),
        (64, 64, 128, 128),
        (600, 35, 37, 11),
    ] {
        let src = make_image(sw, sh, sw * 31 + sh);
        assert_eq!(
            resize_triangle(&src, w, h),
            reference_resize_triangle(&src, w, h),
            "resize {sw}x{sh} -> {w}x{h}"
        );
    }
}

#[test]
fn thumbnail_region_matches_reference_across_box_bilinear_and_mixed_modes() {
    let full = make_image(600, 320, 77);
    for (sw, sh, w, h) in [
        (1, 1, 5, 3),
        (5, 3, 1, 1),
        (37, 29, 11, 19),
        (29, 37, 63, 71),
        (64, 64, 128, 128),
        (64, 64, 128, 17),
        (64, 64, 17, 128),
        (550, 300, 73, 41),
        (600, 320, 257, 130),
        (600, 320, 3, 1),
    ] {
        assert_eq!(
            thumbnail_region(&full, sw, sh, w, h),
            reference_thumbnail_region(&full, sw, sh, w, h),
            "thumb region {sw}x{sh} -> {w}x{h}"
        );
    }
}

#[test]
fn hot_path_allocation_bounds() {
    let hd = make_image(1280, 720, 99);
    let (_, resize_churn) = allocations::measure(|| resize_triangle(&hd, 320, 180));
    assert_eq!(resize_churn.reallocs, 0);
    // Output is 320*180*4 = 230_400 B; single streaming row + tables stay well under 300 KiB
    // (vs >3.9 MiB with a full intermediate `[f32; 4]` raster).
    assert!(
        resize_churn.peak_bytes < 300 * 1024,
        "unexpected resize peak memory: {resize_churn:?}"
    );

    let (_, thumb_churn) = allocations::measure(|| thumbnail_fit(&hd, 256, 256));
    assert_eq!(thumb_churn.allocs, 1);
    assert_eq!(thumb_churn.reallocs, 0);

    let sparse = make_sparse_sprite(256, 256);
    let mut canvas = make_image(256, 256, 100);
    allocations::assert_no_churn(|| overlay(&mut canvas, &sparse, 0, 0));

    for payload in [
        "https://arrowcloud.example/scores/9f8e7d6c5b4a3210?rate=1.25",
        &"DEADSYNC-SCORE-V1:0123456789ABCDEF-".repeat(6),
        &"X".repeat(600),
    ] {
        let (_, qr_churn) =
            allocations::measure(|| QrCode::encode_text(payload, QrCodeEcc::Medium).unwrap());
        assert_eq!(
            qr_churn.allocs, 1,
            "QR encode should only allocate final rows"
        );
        assert_eq!(qr_churn.reallocs, 0);
    }
}
