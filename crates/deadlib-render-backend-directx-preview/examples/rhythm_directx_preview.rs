//! Dependency-free raw Win32 demo and synthetic rhythm deadline benchmark.
#[cfg(not(windows))]
fn main() {
    eprintln!("Direct3D 11 preview requires Windows.");
}
#[cfg(windows)]
#[path = "../tools/benchmark.rs"]
mod benchmark;
#[cfg(windows)]
#[path = "support/window.rs"]
mod window;
#[cfg(windows)]
#[path = "../tools/workload.rs"]
mod workload;
#[cfg(windows)]
fn main() {
    use benchmark::*;
    use deadlib_render_backend_directx_preview::{
        cadence::Cadence,
        waiter::{FrameWaiter, WaitMode},
        *,
    };
    use std::time::{Duration, Instant};
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let has = |k: &str| args.iter().any(|a| a == k);
    let val = |k: &str, d: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .map_or_else(|| d.to_owned(), Clone::clone)
    };
    let n = |k: &str, d: &str| val(k, d).parse::<usize>().unwrap();
    let fps = val("--fps", "240").parse::<f64>().unwrap();
    assert!(
        fps.is_finite() && (fps == 0. || (1. ..=1000.).contains(&fps)),
        "FPS"
    );
    let rate = (fps * 1000.).round() as u64;
    let frames = n("--frames", "2400");
    let warmup = n("--warmup", "240");
    let count = n("--sprites", "1000");
    let width = n("--width", "960") as u32;
    let height = n("--height", "540") as u32;
    let pixels = workload::atlas();
    let atlas = Atlas {
        width: 64,
        height: 64,
        pixels: &pixels,
    };
    let w = has("--visible").then(|| window::Window::new(width, height, true));
    if has("--topmost") {
        w.as_ref().expect("--topmost requires --visible").topmost();
    }
    let (width, height) = w.as_ref().map_or((width, height), |w| w.size());
    let cfg = Config {
        width,
        height,
        max_sprites: count.max(2),
        slots: n("--slots", "2"),
        buffers: n("--buffers", "2") as u32,
        max_frame_latency: n("--latency", "1") as u32,
        vsync: has("--vsync"),
        waitable: !has("--no-waitable"),
        nonblocking: !has("--blocking"),
        tearing: !has("--no-tear"),
        upload: match val("--upload", "discard").as_str() {
            "discard" => UploadMode::Discard,
            "no-overwrite" => UploadMode::NoOverwrite,
            "update" => UploadMode::Update,
            _ => panic!("upload"),
        },
        geometry: match val("--geometry", "indexed").as_str() {
            "indexed" => Geometry::Indexed,
            "strip" => Geometry::Strip,
            _ => panic!("geometry"),
        },
        swap_effect: match val("--swap", "auto").as_str() {
            "auto" => SwapEffect::Auto,
            "flip" => SwapEffect::FlipDiscard,
            "sequential" => SwapEffect::FlipSequential,
            "blit" => SwapEffect::Discard,
            _ => panic!("swap"),
        },
        fence: match val("--fence", "query").as_str() {
            "auto" => FenceMode::Auto,
            "native" => FenceMode::Native,
            "query" => FenceMode::EventQuery,
            _ => panic!("fence"),
        },
        gpu_timing: has("--gpu-timing"),
        warp: has("--warp"),
        debug: has("--debug"),
        max_feature_level: if has("--fl10") { 0xa000 } else { 0xb100 },
    };
    let mut r = match &w {
        Some(w) => unsafe { Renderer::new_win32(w.hwnd(), cfg, &atlas) },
        None => Renderer::new_offscreen(cfg, &atlas),
    }
    .unwrap();
    println!(
        "device={} capabilities={:?} config={:?}",
        r.device(),
        r.capabilities(),
        cfg
    );
    let mut sprites = vec![Sprite::default(); count];
    let draw_capture = |r: &mut Renderer, s: &[Sprite]| {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            if matches!(r.draw(s, end, true).unwrap(), FrameOutcome::Submitted(_)) {
                return r.take_capture().unwrap();
            }
            assert!(Instant::now() < end, "capture never accepted");
            if let Some(w) = &w {
                assert!(w.pump());
            }
        }
    };
    if has("--capture") {
        let full = Sprite {
            center: [0., 0.],
            size: [2., 2.],
            uv: [0., 0., 1., 1.],
            tint: [1.; 4],
        };
        let image = draw_capture(&mut r, &[full]);
        let empty = draw_capture(&mut r, &[]);
        assert!(
            empty
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 0, 255])
        );
        let px = |x: u32, y: u32| &image[((y * width + x) * 4) as usize..][..4];
        assert_eq!(px(width / 4, height / 4), [255; 4]);
        assert_eq!(px(width * 3 / 4, height / 4), [255, 0, 0, 255]);
        assert_eq!(px(width / 4, height * 3 / 4), [0, 255, 0, 255]);
        r.resize(0, 0).unwrap();
        assert!(matches!(
            r.draw(&[full], Instant::now(), false).unwrap(),
            FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                ..
            }
        ));
        if let Some(w) = &w {
            w.resize(321, 201);
            w.pump();
        }
        r.resize(321, 201).unwrap();
        assert_eq!(draw_capture(&mut r, &[full]).len(), 321 * 201 * 4);
        if let Some(w) = &w {
            w.resize(width, height);
            w.pump();
        }
        r.resize(width, height).unwrap();
        assert_eq!(draw_capture(&mut r, &[full]), image);
        r.set_vsync(true);
        r.set_vsync(cfg.vsync);
        r.wait_idle().unwrap();
        drop(r);
        r = match &w {
            Some(w) => unsafe { Renderer::new_win32(w.hwnd(), cfg, &atlas) },
            None => Renderer::new_offscreen(cfg, &atlas),
        }
        .unwrap();
        assert_eq!(draw_capture(&mut r, &[full]), image);
        println!("capture, slot reuse, suspension, resize and recreation passed");
    }
    if has("--capture-out") {
        workload::scene(&mut sprites, 0.125);
        std::fs::write(
            val("--capture-out", "capture.rgba"),
            draw_capture(&mut r, &sprites),
        )
        .unwrap();
        return;
    }
    let mut waiter = FrameWaiter::new(WaitMode::Reusable);
    let spin = Duration::from_micros(n("--spin-us", "500") as u64);
    let budget = Duration::from_micros(n("--budget-us", "2000") as u64);
    let mut warm = Cadence::new(Instant::now(), 240_000).unwrap();
    for _ in 0..warmup {
        if let Some(w) = &w
            && !w.pump()
        {
            return;
        }
        let tick = warm.next(Instant::now());
        waiter.wait(tick.target, spin);
        workload::scene(&mut sprites, 0.125);
        let _ = r.draw(&sprites, Instant::now() + budget, false).unwrap();
    }
    let epoch = Instant::now();
    let mut cadence = Cadence::new(epoch, rate);
    let mut metrics = Metrics::new(frames);
    for _ in 0..frames {
        if let Some(w) = &w
            && !w.pump()
        {
            break;
        }
        let deadline = if let Some(c) = &mut cadence {
            let tick = c.next(Instant::now());
            metrics.missed += tick.missed_ticks;
            metrics.wakes.push(ns(waiter.wait(tick.target, spin)));
            tick.target + budget
        } else {
            Instant::now() + budget
        };
        workload::scene(&mut sprites, epoch.elapsed().as_secs_f32());
        let s = metrics.measure(|| {
            let start = Instant::now();
            let out = r.draw(&sprites, deadline, false).unwrap();
            dx_sample(out, ns(start.elapsed()))
        });
        metrics.push(s, Instant::now());
    }
    let elapsed = epoch.elapsed();
    println!(
        "swap statistics: {:?}; timer={:?} failures={}",
        r.presentation_stats(),
        waiter.mode(),
        waiter.failures()
    );
    metrics.report(elapsed);
    if has("--capture-after") {
        let full = Sprite {
            center: [0., 0.],
            size: [2., 2.],
            uv: [0.1, 0.1, 0.4, 0.4],
            tint: [1.; 4],
        };
        let pixels = draw_capture(&mut r, &[full]);
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| *p == [255; 4]));
        println!("newest capture after pressure passed");
    }
    r.wait_idle().unwrap();
}
