//! Dependency-free Win32 window, synthetic rhythm workload, and pacing trace.
#[cfg(not(windows))]
fn main() {
    eprintln!(
        "The standalone demo currently has a Win32 host. The renderer also accepts a caller-provided current desktop GL context."
    );
}
#[cfg(windows)]
#[path = "support/window.rs"]
mod window;
#[cfg(windows)]
#[path = "../tools/workload.rs"]
mod workload;
#[cfg(windows)]
mod demo {
    use super::{window, workload};
    use deadlib_render_backend_gl_preview::{
        Atlas, Config, DeferredReason, FrameOutcome, Renderer, Sprite, UploadMode, WglOptions,
        WglProfile,
        cadence::Cadence,
        dwm::CompositionClock,
        waiter::{FrameWaiter, WaitMode},
    };
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        io::{BufWriter, Write},
        sync::atomic::{AtomicU64, Ordering::Relaxed},
        time::{Duration, Instant},
    };
    static ALLOCS: AtomicU64 = AtomicU64::new(0);
    static REALLOCS: AtomicU64 = AtomicU64::new(0);
    struct CountAlloc;
    unsafe impl GlobalAlloc for CountAlloc {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            ALLOCS.fetch_add(1, Relaxed);
            unsafe { System.alloc(l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            ALLOCS.fetch_add(1, Relaxed);
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            REALLOCS.fetch_add(1, Relaxed);
            unsafe { System.realloc(p, l, n) }
        }
    }
    #[global_allocator]
    static ALLOC: CountAlloc = CountAlloc;
    fn ns(d: Duration) -> u64 {
        d.as_nanos() as u64
    }
    #[derive(Default, Clone, Copy)]
    struct Trace {
        tick: u64,
        draw_start_ns: u64,
        missed: u64,
        late: u64,
        late_swap_wait: u64,
        late_swap_waited: bool,
        sample_to_swap: u64,
        draw: u64,
        wait: u64,
        upload: u64,
        record: u64,
        present: u64,
        gpu: Option<u64>,
        accepted: bool,
        interval: u64,
    }
    fn stats(name: &str, mut values: Vec<u64>) {
        if values.is_empty() {
            return;
        }
        values.sort_unstable();
        let q = |p: usize| values[(values.len() * p).div_ceil(1000) - 1] as f64 / 1000.;
        println!(
            "{name} us: p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
            q(500),
            q(950),
            q(990),
            q(999),
            q(1000)
        );
    }
    fn captured(r: &mut Renderer, s: &[Sprite]) -> Vec<u8> {
        let FrameOutcome::Presented(_) = r
            .draw(s, Instant::now() + Duration::from_secs(2), true)
            .unwrap()
        else {
            panic!("capture deferred")
        };
        r.take_capture().unwrap()
    }
    fn pixel(image: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * width as usize + x as usize) * 4;
        image[i..i + 4].try_into().unwrap()
    }
    fn capture_tests(r: &mut Renderer, w: &window::Window, capacity: usize) {
        let (width, height) = r.extent();
        let black = captured(r, &[]);
        assert!(
            black
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 0, 255])
        );
        let full = Sprite {
            center: [0., 0.],
            size: [2., 2.],
            uv: [0., 0., 1., 1.],
            tint: [1.; 4],
        };
        let image = captured(r, &[full]);
        for (x, y, c) in [
            (width / 4, height / 4, [255, 255, 255, 255]),
            (3 * width / 4, height / 4, [255, 0, 0, 255]),
            (width / 4, 3 * height / 4, [0, 255, 0, 255]),
            (3 * width / 4, 3 * height / 4, [180, 180, 180, 255]),
        ] {
            assert_eq!(pixel(&image, width, x, y), c);
        }
        let base = Sprite {
            uv: [0.1, 0.1, 0.4, 0.4],
            ..full
        };
        let red = Sprite {
            size: [1., 1.],
            uv: [0.6, 0.1, 0.9, 0.4],
            tint: [1., 1., 1., 0.5],
            ..full
        };
        let blended = captured(r, &[base, red]);
        let center = pixel(&blended, width, width / 2, height / 2);
        assert_eq!(center[0], 255);
        assert!((127..=128).contains(&center[1]) && (127..=128).contains(&center[2]));
        assert_eq!(center[3], 255);
        for _ in 0..6 {
            assert_eq!(captured(r, &[full]), image);
            assert_eq!(captured(r, &[base, red]), blended);
            assert_eq!(captured(r, &[]), black);
        }
        let too_many = vec![Sprite::default(); capacity + 1];
        assert!(r.draw(&too_many, Instant::now(), false).is_err());
        r.resize(0, 0).unwrap();
        assert!(matches!(
            r.draw(&[full], Instant::now(), false).unwrap(),
            FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                ..
            }
        ));
        w.resize(321, 201);
        w.pump();
        let (nw, nh) = w.size();
        r.resize(nw, nh).unwrap();
        let resized = captured(r, &[full]);
        assert_eq!(resized.len(), nw as usize * nh as usize * 4);
        assert_eq!(pixel(&resized, nw, nw / 4, nh / 4), [255; 4]);
        w.resize(width, height);
        w.pump();
        r.resize(width, height).unwrap();
        assert_eq!(captured(r, &[full]), image);
        r.wait_idle().unwrap();
        println!(
            "capture tests: UV orientation, alpha painter order, variable counts, slot reuse, capacity, empty, suspend/resume, resize passed"
        );
    }
    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let has = |k: &str| args.iter().any(|s| s == k);
        let get = |k: &str, d: &str| {
            args.iter()
                .position(|v| v == k)
                .and_then(|i| args.get(i + 1))
                .map_or_else(|| d.to_owned(), String::clone)
        };
        let frames: usize = get("--frames", "12000").parse().unwrap();
        let warmup: usize = get("--warmup", "120").parse().unwrap();
        let count: usize = get("--sprites", "1000").parse().unwrap();
        assert!(count >= 2 && frames > 0);
        let fps: f64 = get("--fps", "240").parse().unwrap();
        assert!(fps == 0. || (1. ..=1000.).contains(&fps));
        let rate = (fps * 1000.).round() as u64;
        let width: u32 = get("--width", "960").parse().unwrap();
        let height: u32 = get("--height", "540").parse().unwrap();
        assert!(width >= 32 && height >= 32);
        let slots: usize = get("--slots", "2").parse().unwrap();
        let mode = match get("--upload", "auto").as_str() {
            "auto" => UploadMode::Auto,
            "persistent" => UploadMode::Persistent,
            "subdata" => UploadMode::SubData,
            "mapped" => UploadMode::Mapped,
            "orphan" => UploadMode::Orphan,
            _ => panic!("unknown upload strategy"),
        };
        let mut waiter = FrameWaiter::new(match get("--wait", "standard").as_str() {
            "standard" => WaitMode::Standard,
            "reusable" => WaitMode::Reusable,
            "spin" => WaitMode::Spin,
            _ => panic!("unknown wait mode"),
        });
        println!("host wait mode={:?}", waiter.mode());
        let spin = Duration::from_micros(get("--spin-us", "800").parse().unwrap());
        let budget = Duration::from_micros(
            get("--budget-us", if rate == 0 { "250000" } else { "1200" })
                .parse()
                .unwrap(),
        );
        let vsync = has("--vsync") || has("--adaptive");
        let late_us: u64 = get("--late-us", "0").parse().unwrap();
        assert!(
            late_us == 0 || (vsync && rate == 0),
            "late swap wait needs --fps 0 and synchronized swap"
        );
        let options = WglOptions {
            profile: match get("--profile", "compatibility").as_str() {
                "compatibility" => WglProfile::Compatibility,
                "core" => WglProfile::Core,
                _ => panic!("unknown WGL profile"),
            },
            pixel_format: {
                let index = get("--pixel-format", "0").parse::<i32>().unwrap();
                assert!(index >= 0);
                (index != 0).then_some(index)
            },
            adaptive: has("--adaptive"),
        };
        let phase_us =
            has("--dwm-phase-us").then(|| get("--dwm-phase-us", "").parse::<u64>().unwrap());
        let phase_every: usize = get("--dwm-resample-frames", "0").parse().unwrap();
        assert!(
            phase_every == 0 || phase_us.is_some(),
            "phase resampling requires --dwm-phase-us"
        );
        let visible = has("--visible");
        assert!(
            phase_us.is_none() || (visible && !vsync && rate != 0 && late_us == 0),
            "DWM phase requires visible window, VSync off and refresh-rate FPS cap"
        );

        let w = window::Window::new(width, height, visible);
        if has("--topmost") {
            assert!(visible);
            w.topmost();
        }
        let (width, height) = w.size();
        let atlas = workload::atlas();
        let cfg = Config {
            width,
            height,
            max_sprites: count,
            slots,
            vsync,
            upload: mode,
            gpu_timing: has("--gpu-timing"),
        };
        let atlas = Atlas {
            width: 64,
            height: 64,
            pixels: &atlas,
        };
        let mut r =
            unsafe { Renderer::new_win32_with_options(w.hwnd(), cfg, atlas, options) }.unwrap();
        println!(
            "OpenGL {} | {} | upload {:?} | slots={slots} | extent={width}x{height} | visible={visible} | vsync={}",
            r.version(),
            r.device(),
            r.upload_mode(),
            vsync
        );
        println!(
            "WGL profile={:?} format={:?} interval={:?} late_us={late_us}",
            options.profile,
            r.wgl_format().unwrap(),
            r.wgl_swap_interval().unwrap()
        );
        if has("--probe") {
            println!("WGL capabilities: {:?}", r.wgl_capabilities().unwrap());
            println!("WGL extensions: {}", r.wgl_extensions().unwrap());
            println!("OML timing: {:?}", r.wgl_sync_sample());
            println!("DWM timing: {:?}", unsafe {
                CompositionClock::sample(w.hwnd())
            });
            for f in r.wgl_compatible_formats().unwrap() {
                println!("format {f:?}");
            }
            return;
        }
        if has("--capture") {
            capture_tests(&mut r, &w, count);
        }
        let mut sprites = vec![Sprite::default(); count];
        let capture_out = get("--capture-out", "");
        if !capture_out.is_empty() {
            workload::scene(&mut sprites, 0.125);
            std::fs::write(capture_out, captured(&mut r, &sprites)).unwrap();
            return;
        }
        let mut trace = Vec::with_capacity(frames);
        let mut resizes = 0usize;
        for _ in 0..warmup {
            if !w.pump() {
                return;
            }
            if late_us != 0 {
                r.delay_before_swap(Duration::from_micros(late_us)).unwrap();
            }
            workload::scene(&mut sprites, 0.125);
            let _ = r
                .draw(&sprites, Instant::now() + Duration::from_secs(2), false)
                .unwrap();
        }
        r.wait_idle().unwrap();
        let (mut phase_clock, mut cadence) = if let Some(us) = phase_us {
            let sample = unsafe { CompositionClock::sample(w.hwnd()) }.unwrap();
            assert!(
                (sample.refresh_hz() - fps).abs() / fps < 0.01,
                "FPS cap must match the DWM refresh rate"
            );
            let now = Instant::now();
            let c = sample.cadence(now, Duration::from_micros(us)).unwrap();
            println!(
                "DWM phase reference: rate={:.8} Hz, period_ns={}, offset_us={us}, sample={sample:?}",
                sample.refresh_hz(),
                sample.period().as_nanos()
            );
            (Some(sample), Some(c))
        } else {
            (None, Cadence::new(Instant::now(), rate))
        };
        let epoch = Instant::now();
        let mut phase_applied = 0usize;
        let mut phase_deferred = 0usize;
        let mut phase_rejected = 0usize;
        let mut phase_query_max = 0u64;
        let mut phase_slew_total = 0i64;

        let a = ALLOCS.load(Relaxed);
        let re = REALLOCS.load(Relaxed);
        let mut prev = None::<Instant>;
        for i in 0..frames {
            if !w.pump() {
                break;
            }
            let size = w.size();
            if size != r.extent() {
                r.resize(size.0, size.1).unwrap();
                resizes += 1;
            }
            if phase_every != 0
                && i != 0
                && i % phase_every == 0
                && let (Some(previous), Some(c), Some(us)) =
                    (phase_clock, cadence.as_mut(), phase_us)
            {
                let slack = c.next_target().saturating_duration_since(Instant::now());
                if slack < spin + Duration::from_millis(2) {
                    phase_deferred += 1;
                } else {
                    match unsafe { CompositionClock::sample(w.hwnd()) } {
                        Ok(sample)
                            if (sample.refresh_hz() - previous.refresh_hz()).abs()
                                / previous.refresh_hz()
                                < 0.001
                                && sample.bridge_uncertainty_ns <= 50_000 =>
                        {
                            phase_query_max = phase_query_max.max(sample.query_ns);
                            if let Ok(error) =
                                sample.correction_ns(c.next_target(), Duration::from_micros(us))
                            {
                                if error.abs() <= 1_000_000 {
                                    let slew = error.clamp(-50_000, 50_000);
                                    if c.adjust_phase_ns(slew) {
                                        phase_applied += 1;
                                        phase_slew_total += slew;
                                        phase_clock = Some(sample);
                                    } else {
                                        phase_rejected += 1;
                                    }
                                } else {
                                    phase_rejected += 1;
                                }
                            } else {
                                phase_rejected += 1;
                            }
                        }
                        _ => phase_rejected += 1,
                    }
                }
            }
            let mut t = Trace {
                tick: i as u64,
                ..Default::default()
            };
            let deadline = if let Some(c) = cadence.as_mut() {
                let tick = c.next(Instant::now());
                t.missed = tick.missed_ticks;
                t.late = ns(waiter.wait(tick.target, spin));
                tick.target + budget
            } else {
                Instant::now() + budget
            };
            if late_us != 0 {
                let wait = r.delay_before_swap(Duration::from_micros(late_us)).unwrap();
                t.late_swap_wait = wait.wait_ns;
                t.late_swap_waited = wait.waited;
            }
            let sampled = Instant::now();
            workload::scene(&mut sprites, epoch.elapsed().as_secs_f32());
            let start = Instant::now();
            t.draw_start_ns = ns(start.saturating_duration_since(epoch));
            let outcome = r.draw(&sprites, deadline, false).unwrap();
            let end = Instant::now();
            t.draw = ns(end - start);
            t.sample_to_swap = ns(end - sampled);
            match outcome {
                FrameOutcome::Presented(p) => {
                    t.accepted = true;
                    t.wait = p.wait_ns;
                    t.upload = p.upload_ns;
                    t.record = p.record_ns;
                    t.present = p.present_ns;
                    t.gpu = p.retired_gpu_ns;
                    if let Some(last) = prev {
                        t.interval = ns(end - last);
                    }
                    prev = Some(end);
                }
                FrameOutcome::Deferred { wait_ns, .. } => t.wait = wait_ns,
            }
            trace.push(t);
        }
        let elapsed = epoch.elapsed();
        let allocs = ALLOCS.load(Relaxed) - a;
        let reallocs = REALLOCS.load(Relaxed) - re;
        r.wait_idle().unwrap();
        let accepted = trace.iter().filter(|t| t.accepted).count();
        let missed: u64 = trace.iter().map(|t| t.missed).sum();
        let over = trace
            .iter()
            .filter(|t| rate != 0 && t.draw > 1_000_000_000_000 / rate)
            .count();
        println!(
            "attempted={} accepted={accepted} deferred={} requests/s={:.2} missed_ticks={missed} draws_over_period={over} resizes={resizes} Rust_allocs={allocs} reallocs={reallocs}",
            trace.len(),
            trace.len() - accepted,
            accepted as f64 / elapsed.as_secs_f64()
        );
        for (name, f) in [
            ("draw", (|t: &Trace| t.draw) as fn(&Trace) -> u64),
            ("wait", |t: &Trace| t.wait),
            ("upload", |t: &Trace| t.upload),
            ("record", |t: &Trace| t.record),
            ("swap", |t: &Trace| t.present),
            ("wake lateness", |t: &Trace| t.late),
        ] {
            stats(name, trace.iter().map(f).collect());
        }
        stats(
            "accepted interval",
            trace
                .iter()
                .filter_map(|t| (t.interval != 0).then_some(t.interval))
                .collect(),
        );
        stats("retired GPU", trace.iter().filter_map(|t| t.gpu).collect());
        println!("host wait failures={}", waiter.failures());
        if let (Some(us), Some(c)) = (phase_us, cadence.as_ref()) {
            let end = unsafe { CompositionClock::sample(w.hwnd()) };
            println!(
                "DWM phase updates applied={phase_applied} deferred={phase_deferred} rejected={phase_rejected} slew_total_ns={phase_slew_total} query_max_ns={phase_query_max} final_correction={:?}",
                end.and_then(|s| s.correction_ns(c.next_target(), Duration::from_micros(us)))
            );
        }
        stats(
            "scene sample to swap return",
            trace
                .iter()
                .filter(|t| t.accepted)
                .map(|t| t.sample_to_swap)
                .collect(),
        );
        if late_us != 0 {
            stats(
                "late swap wait",
                trace.iter().map(|t| t.late_swap_wait).collect(),
            );
            println!(
                "late wait reported waiting {} / {}",
                trace.iter().filter(|t| t.late_swap_waited).count(),
                trace.len()
            );
        }
        let path = get("--trace", "");
        if !path.is_empty() {
            let mut out = BufWriter::new(std::fs::File::create(path).unwrap());
            writeln!(out,"tick,missed,late_ns,draw_ns,wait_ns,upload_ns,record_ns,present_ns,gpu_ns,accepted,interval_ns,late_swap_wait_ns,late_swap_waited,sample_to_swap_ns,draw_start_ns").unwrap();
            for t in trace {
                writeln!(
                    out,
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                    t.tick,
                    t.missed,
                    t.late,
                    t.draw,
                    t.wait,
                    t.upload,
                    t.record,
                    t.present,
                    t.gpu.unwrap_or(0),
                    u8::from(t.accepted),
                    t.interval,
                    t.late_swap_wait,
                    u8::from(t.late_swap_waited),
                    t.sample_to_swap,
                    t.draw_start_ns
                )
                .unwrap();
            }
        }
    }
}
#[cfg(windows)]
fn main() {
    demo::run();
}
