#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("The Metal preview example requires macOS.");
}

#[cfg(target_os = "macos")]
fn main() -> deadlib_render_backend_metal_preview::Result<()> {
    use deadlib_render_backend_metal_preview::{appkit::Window, cadence::Cadence, *};
    use std::time::{Duration, Instant};

    let args: Vec<_> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|x| x == name);
    let number = |name: &str, default: u64| {
        args.windows(2)
            .find(|a| a[0] == name)
            .map_or(default, |a| a[1].parse().expect("numeric argument"))
    };
    if flag("--timer-only") {
        let fps = number("--fps", 240);
        let frames = number("--frames", 1200);
        let epoch = Instant::now();
        let mut cadence = Cadence::from_rate(epoch, fps, 1).expect("1..=1000 Hz");
        let mut lateness = Vec::with_capacity(frames as usize);
        let mut missed = 0;
        let spin = Duration::from_micros(number("--spin-us", 600));
        for _ in 0..frames {
            let d = cadence.next(Instant::now());
            missed += d.missed_ticks;
            let delay = if flag("--std-sleep") {
                let rem = d.target.saturating_duration_since(Instant::now());
                if rem > spin {
                    std::thread::sleep(rem - spin);
                }
                while Instant::now() < d.target {
                    std::hint::spin_loop();
                }
                Instant::now().saturating_duration_since(d.target)
            } else {
                Cadence::wait(d.target, spin)
            };
            lateness.push(delay.as_nanos() as u64);
        }
        lateness.sort_unstable();
        let p = |q: usize| lateness[(lateness.len() * q).div_ceil(1000) - 1] as f64 / 1000.;
        println!(
            "timer={} fps={fps} missed={missed} wake_late_us p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
            if flag("--std-sleep") {
                "std_sleep"
            } else {
                "mach_staged_wait"
            },
            p(500),
            p(950),
            p(990),
            p(999),
            p(1000)
        );
        return Ok(());
    }
    let visible = flag("--visible");
    let smoke = flag("--smoke");
    let (width, height) = (if smoke { 96 } else { 960 }, if smoke { 96 } else { 540 });
    let mut config = Config {
        width,
        height,
        capture: smoke,
        slots: number("--slots", 2) as usize,
        vsync: flag("--vsync"),
        gpu_timing: flag("--gpu-timing"),
        geometry: if flag("--indexed") {
            Geometry::Indexed
        } else {
            Geometry::NonIndexed
        },
        wait: if flag("--spin") {
            WaitMode::Spin
        } else {
            WaitMode::Adaptive
        },
        ..Config::default()
    };
    let atlas = Atlas {
        width: 1,
        height: 1,
        rgba: &[255; 4],
    };
    let window = if visible {
        Some(Window::new(width, height, "Metal deadline preview")?)
    } else {
        None
    };
    if let Some(w) = &window {
        config.width = (f64::from(width) * w.scale()).round() as u32;
        config.height = (f64::from(height) * w.scale()).round() as u32;
    }
    let mut renderer = if let Some(window) = &window {
        unsafe { Renderer::new_view(window.view(), window.scale(), config, &atlas) }?
    } else {
        Renderer::new_offscreen(config, &atlas)?
    };
    println!("Metal device: {}", renderer.device());

    let sprite = Sprite {
        center: [0., 0., 0., 1.],
        size: [1., 1.],
        rot_sin_cos: [0., 1.],
        tint: [1., 0., 0., 1.],
        uv_scale: [1., 1.],
        uv_offset: [0., 0.],
        local_offset: [0., 0.],
        local_offset_rot_sin_cos: [0., 1.],
        edge_fade: [0.; 4],
        texture_mask: 0.,
    };
    let mut sprites = vec![sprite; if smoke { 2 } else { 1000 }];
    let mut runs = [Run {
        first: 0,
        count: sprites.len() as u32,
        blend: Blend::Alpha,
        camera: 0,
    }];
    let clear = [0., 0., 0., 1.];
    let timeout = || Instant::now() + Duration::from_secs(2);
    if smoke {
        sprites[1].tint = [0., 1., 0., 1.];
        sprites[1].size = [0.5, 0.5];
        if let Some(w) = &window {
            w.pump();
        }
        let frame = Frame {
            sprites: &sprites,
            runs: &runs,
            cameras: &[],
            projection: IDENTITY,
            clear,
        };
        assert!(matches!(
            renderer.draw(&frame, timeout(), true)?,
            FrameOutcome::Submitted(_)
        ));
        let (w, h, image) = renderer.take_capture().expect("readback");
        let pixel =
            |x: u32, y: u32| &image[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
        assert_eq!(pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(w / 2, h / 2), [0, 255, 0, 255]);
        assert_eq!(pixel(w / 3, h / 3), [255, 0, 0, 255]);
        renderer.resize(0, 0)?;
        assert!(matches!(
            renderer.draw(&frame, timeout(), false)?,
            FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                ..
            }
        ));
        renderer.resize(64, 64)?;
        if window.is_none() {
            assert!(matches!(
                renderer.draw(&frame, timeout(), true)?,
                FrameOutcome::Submitted(_)
            ));
            assert_eq!(
                renderer.take_capture().map(|(w, h, _)| (w, h)),
                Some((64, 64))
            );
        }
        runs[0].count = 3;
        let invalid = Frame {
            sprites: &sprites,
            runs: &runs,
            cameras: &[],
            projection: IDENTITY,
            clear,
        };
        assert!(matches!(
            renderer.draw(&invalid, timeout(), false),
            Err(Error::Invalid(_))
        ));
        renderer.wait_idle()?;
        println!("smoke passed: readback, ordered overlap, suspension, resize, invalid range");
        return Ok(());
    }

    let frames = number("--frames", 2400);
    let fps = number("--fps", 240);
    // Warm the actual render path and drawable pool before the timing epoch.
    let update = |sprites: &mut [Sprite], elapsed: f32| {
        for (i, s) in sprites.iter_mut().enumerate() {
            s.center[0] = (i % 8) as f32 * 0.24 - 0.84;
            s.center[1] = ((i / 8) as f32 * 0.075 - elapsed * 0.5).rem_euclid(2.2) - 1.1;
            s.size = [0.12, 0.04];
            s.tint = [0.8, 0.9, 1., 0.75];
        }
    };
    update(&mut sprites, 0.);
    let warm_epoch = Instant::now();
    let mut warm =
        Cadence::from_rate(warm_epoch, if fps == 0 { 240 } else { fps }, 1).expect("1..=1000 Hz");
    for _ in 0..120 {
        if window.as_ref().is_some_and(|w| !w.pump()) {
            return Ok(());
        }
        let d = warm.next(Instant::now());
        Cadence::wait(d.target, Duration::from_micros(600));
        renderer.draw(
            &Frame {
                sprites: &sprites,
                runs: &runs,
                cameras: &[],
                projection: IDENTITY,
                clear,
            },
            d.target + Duration::from_millis(2),
            false,
        )?;
    }
    renderer.wait_idle()?;
    let epoch = Instant::now();
    let mut cadence = if fps == 0 {
        None
    } else {
        Some(Cadence::from_rate(epoch, fps, 1).expect("1..=1000 Hz"))
    };
    let mut draw_ns = Vec::with_capacity(frames as usize);
    let mut gpu_ns = Vec::with_capacity(frames as usize);
    let mut missed = 0;
    let mut deferred = 0;
    for _ in 0..frames {
        if window.as_ref().is_some_and(|w| !w.pump()) {
            break;
        }
        let deadline = if let Some(c) = &mut cadence {
            let d = c.next(Instant::now());
            missed += d.missed_ticks;
            Cadence::wait(d.target, Duration::from_micros(600));
            d.target + Duration::from_millis(2)
        } else {
            Instant::now() + Duration::from_millis(250)
        };
        update(&mut sprites, epoch.elapsed().as_secs_f32());
        let f = Frame {
            sprites: &sprites,
            runs: &runs,
            cameras: &[],
            projection: IDENTITY,
            clear,
        };
        let start = Instant::now();
        match renderer.draw(&f, deadline, false)? {
            FrameOutcome::Submitted(r) => {
                if let Some(gpu) = r.retired_gpu_ns {
                    gpu_ns.push(gpu);
                }
            }
            FrameOutcome::Deferred { .. } => deferred += 1,
        }
        draw_ns.push(start.elapsed().as_nanos() as u64);
    }
    renderer.wait_idle()?;
    println!(
        "requests={} submitted={} missed_ticks={missed} deferred={deferred} elapsed={:.3}s",
        draw_ns.len(),
        draw_ns.len() - deferred,
        epoch.elapsed().as_secs_f64()
    );
    for (name, data) in [("cpu_draw", &mut draw_ns), ("retired_gpu", &mut gpu_ns)] {
        if !data.is_empty() {
            data.sort_unstable();
            let p = |q: usize| data[(data.len() * q).div_ceil(1000) - 1] as f64 / 1000.;
            println!(
                "{name}_us p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
                p(500),
                p(950),
                p(990),
                p(999),
                p(1000)
            );
        }
    }
    Ok(())
}
