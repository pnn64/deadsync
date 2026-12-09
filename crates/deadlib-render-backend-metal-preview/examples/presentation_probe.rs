//! Real visible-window presentation stress and lifecycle probe. It floods
//! the actual driver, then returns to paced rendering; a particular OS stall
//! is not forced or asserted. Portable mailbox tests cover deterministic
//! stalls independently of driver behavior.
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("requires macOS");
}
#[cfg(target_os = "macos")]
mod mac {
    use deadlib_render_backend_metal_preview::{appkit::Window, cadence::Cadence, *};
    use std::time::{Duration, Instant};
    pub fn run() -> Result<()> {
        let mode = if std::env::args().nth(1).as_deref() == Some("direct") {
            AcquireMode::Direct
        } else {
            AcquireMode::Demand
        };
        let n = std::env::args()
            .nth(2)
            .map_or(1200, |s| s.parse::<usize>().unwrap());
        let window = Window::new(960, 540, "Metal presentation stress probe")?;
        let [w, h] = [
            (960. * window.scale()).round() as u32,
            (540. * window.scale()).round() as u32,
        ];
        let mut r = unsafe {
            Renderer::new_view(
                window.view(),
                window.scale(),
                Config {
                    width: w,
                    height: h,
                    slots: 2,
                    drawables: 3,
                    acquire: mode,
                    capture: true,
                    present_feedback: true,
                    ..Default::default()
                },
                &Atlas {
                    width: 1,
                    height: 1,
                    rgba: &[255; 4],
                },
            )
        }?;
        let sprites: Vec<_> = (0..1000)
            .map(|i| Sprite {
                center: [
                    (i % 8) as f32 * 0.24 - 0.84,
                    ((i / 8) as f32 * 0.075).rem_euclid(2.2) - 1.1,
                    0.,
                    1.,
                ],
                size: [0.12, 0.04],
                rot_sin_cos: [0., 1.],
                tint: [0.8, 0.9, 1., 0.75],
                uv_scale: [1.; 2],
                local_offset_rot_sin_cos: [0., 1.],
                ..Default::default()
            })
            .collect();
        let runs = [Run {
            first: 0,
            count: sprites.len() as u32,
            blend: Blend::Alpha,
            camera: 0,
        }];
        let f = Frame {
            sprites: &sprites,
            runs: &runs,
            cameras: &[],
            projection: IDENTITY,
            clear: [0., 0., 0., 1.],
        };
        let mut batch = [PresentedSample::default(); 128];
        let mut warm = Cadence::from_rate(Instant::now(), 240, 1).unwrap();
        for _ in 0..120 {
            window.pump();
            let t = warm.next(Instant::now()).target;
            Cadence::wait(t - Duration::from_micros(250), Duration::from_micros(600));
            r.prepare_drawable();
            Cadence::wait(t, Duration::from_micros(600));
            r.draw(&f, t + Duration::from_millis(2), false)?;
            r.poll_presented(&mut batch);
        }
        let mut times = Vec::with_capacity(n);
        let mut submitted = 0;
        let mut reasons = [0usize; 4];
        let epoch = Instant::now();
        for _ in 0..n {
            if !window.pump() {
                break;
            }
            let start = Instant::now();
            match r.draw(&f, start + Duration::from_millis(2), false)? {
                FrameOutcome::Submitted(_) => submitted += 1,
                FrameOutcome::Deferred { reason, .. } => {
                    reasons[match reason {
                        DeferredReason::Suspended => 0,
                        DeferredReason::GpuBusy => 1,
                        DeferredReason::DrawableUnavailable => 2,
                        DeferredReason::DrawablePending => 3,
                    }] += 1
                }
            }
            times.push(start.elapsed().as_nanos() as u64);
            r.poll_presented(&mut batch);
        }
        times.sort_unstable();
        let p = |q: usize| times[(times.len() * q).div_ceil(1000) - 1] as f64 / 1000.;
        println!(
            "mode={mode:?} device={} attempts={} submitted={submitted} seconds={:.3} deferred(suspend,gpu,unavailable,pending)={reasons:?}",
            r.device(),
            times.len(),
            epoch.elapsed().as_secs_f64()
        );
        println!(
            "draw_us p50={:.2} p99={:.2} max={:.2} acquisition={:?}",
            p(500),
            p(990),
            p(1000),
            r.acquire_stats()
        );

        // Explicit cold lifecycle drain. No queued scenes survive it.
        r.resize(0, 0)?;
        assert!(matches!(
            r.draw(&f, Instant::now(), false)?,
            FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                ..
            }
        ));
        r.resize(w, h)?;
        r.wait_idle()?;
        let latest = Frame {
            sprites: &[],
            runs: &[],
            cameras: &[],
            projection: IDENTITY,
            clear: [0., 1., 0., 1.],
        };
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            window.pump();
            if matches!(
                r.draw(&latest, Instant::now() + Duration::from_millis(8), true)?,
                FrameOutcome::Submitted(_)
            ) {
                break;
            }
            assert!(Instant::now() < limit, "no recovery after pressure");
            std::thread::sleep(Duration::from_millis(1));
        }
        let (rw, rh, rgba) = r.take_capture().unwrap();
        assert_eq!((rw, rh), (w, h));
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 255, 0, 255])
        );
        r.set_vsync(true)?;
        let mut cadence = Cadence::from_rate(Instant::now(), 60, 1).unwrap();
        let mut paced = 0;
        for _ in 0..60 {
            window.pump();
            let t = cadence.next(Instant::now()).target;
            Cadence::wait(t - Duration::from_micros(250), Duration::from_micros(600));
            r.prepare_drawable();
            Cadence::wait(t, Duration::from_micros(600));
            if matches!(
                r.draw(&latest, t + Duration::from_millis(12), false)?,
                FrameOutcome::Submitted(_)
            ) {
                paced += 1;
            }
            r.poll_presented(&mut batch);
        }
        r.set_vsync(false)?;
        r.wait_idle()?;
        for _ in 0..12 {
            window.pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        let feedback = r.poll_presented(&mut batch);
        println!(
            "resumed_vsync_submissions={paced} acquisition={:?} feedback={feedback:?}",
            r.acquire_stats()
        );
        for s in &batch[..feedback.drained.min(4)] {
            println!("sample={s:?}");
        }
        assert!(paced > 0);
        println!("latest scene readback, suspend/resume and VSync reconfiguration passed");
        Ok(())
    }
}
#[cfg(target_os = "macos")]
fn main() -> deadlib_render_backend_metal_preview::Result<()> {
    mac::run()
}
