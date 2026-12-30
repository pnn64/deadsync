//! Windows policy experiment for compare_scene. Keep the GL context, renderer
//! and inputs fixed. Only slot reuse and the post-swap wait vary.
use super::*;
use deadlib_render_backend_gl::waiter::{FrameWaiter, WaitMode};
use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::io::{BufWriter, Write};

#[link(name = "opengl32")]
unsafe extern "system" {
    fn glFinish();
}
#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
}

struct Sample {
    start: u64,
    returned: u64,
    end: u64,
    wait: u64,
    swap: u64,
    accepted: bool,
    missed: u64,
}

pub(super) fn run(args: &[String]) {
    let [policy, seconds, output] = args else {
        panic!("mailbox <fence|finish> <seconds per case> <csv>");
    };
    let finish = match policy.as_str() {
        "finish" => true,
        "fence" => false,
        _ => panic!("unknown policy"),
    };
    let duration = Duration::from_secs(seconds.parse().unwrap());
    assert!(!duration.is_zero());
    let size = PhysicalSize::new(1600, 900);
    let events = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_title("OpenGL Mailbox benchmark")
                    .with_inner_size(size)
                    .with_resizable(false)
                    .with_visible(false),
            )
            .unwrap(),
    );
    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
        unreachable!()
    };
    // SAFETY: the window outlives the benchmark. Avoid repeatedly taking focus.
    unsafe {
        ShowWindow(raw.hwnd.get(), 4 /* SW_SHOWNOACTIVATE */)
    };
    let videos = fixture::video_frames();
    let images = [rgba(&videos[0]), rgba(&videos[1])];
    let fixed = RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap();
    let mut host = preview_host::Host::new(
        &window,
        size.width,
        size.height,
        ProjectionMatrix::from_translation([0.09, -0.07, 0.].into()),
        &images[0],
        videos[0].upload(),
        &fixed,
        "single",
        "auto",
    );
    assert!(
        host.has_swap_control(),
        "Cannot disable the WGL swap interval"
    );
    let mut waiter = FrameWaiter::new(WaitMode::Reusable);
    let scenes = [("static", workload()), ("mixed", full_workload())];
    let mut out = BufWriter::new(std::fs::File::create(output).unwrap());
    writeln!(
        out,
        "scene,case,start_ns,return_ns,end_ns,wait_ns,swap_ns,accepted,missed"
    )
    .unwrap();
    let mut samples = Vec::with_capacity(100_000);
    // Probe the outstanding work in separate bursts. Forcing completion in
    // the throughput cases would disturb the very queue we want to measure.
    let cases = [("uncapped", 0), ("480", 480), ("240", 240), ("probe", 0)];
    let mut case = 0;
    let mut index = 0;
    let mut epoch = Instant::now();
    let mut cadence = None;
    const WARMUP: usize = 256;
    const BURST: usize = 32;
    events
        .run_app(&mut Runner(|| {
            let (name, frame) = &scenes[case / cases.len()];
            let (label, fps) = cases[case % cases.len()];
            let probe = label == "probe";
            if index == 0 {
                assert_eq!(window.inner_size(), size);
                assert_ne!(window.is_minimized(), Some(true));
                if case % cases.len() == 0 {
                    let (_, _, _, pixels) = host.draw(
                        frame,
                        0,
                        true,
                        true,
                        Instant::now() + Duration::from_secs(2),
                        &images[0],
                        videos[0].upload(),
                    );
                    println!(
                        "capture {name} {:016x}",
                        fixture::pixel_hash(&pixels.unwrap())
                    );
                }
                cadence = Cadence::new(Instant::now(), fps * 1000);
            }
            let missed = cadence.as_mut().map_or(0, |c| {
                let tick = c.next(Instant::now());
                waiter.wait(tick.target, Duration::from_micros(800));
                tick.missed_ticks
            });
            let phase = index % 2;
            let update = *name == "mixed" && index % 4 != 1;
            let start = Instant::now();
            let (accepted, _, swap, _) = host.draw(
                frame,
                phase,
                update,
                false,
                start + Duration::from_millis(16),
                &images[phase],
                videos[phase].upload(),
            );
            let returned = Instant::now();
            index += 1;
            let drain = probe && index % BURST == 0;
            let end = if accepted && (finish || drain) {
                // SAFETY: Host keeps its WGL context current on this thread.
                unsafe { glFinish() };
                Instant::now()
            } else {
                returned
            };
            if index <= WARMUP {
                epoch = end;
                return true;
            }
            if !probe || drain {
                samples.push(Sample {
                    start: ns(start - epoch),
                    returned: ns(returned - epoch),
                    end: ns(end - epoch),
                    wait: host.wait_ns,
                    swap,
                    accepted,
                    missed,
                });
            }
            let more = if probe {
                samples.len() < 128
            } else {
                end - epoch < duration
            };
            if more {
                return true;
            }
            assert_eq!(window.inner_size(), size);
            assert_ne!(window.is_minimized(), Some(true));
            println!("{name} {label} samples={}", samples.len());
            for s in samples.drain(..) {
                writeln!(
                    out,
                    "{name},{label},{},{},{},{},{},{},{}",
                    s.start,
                    s.returned,
                    s.end,
                    s.wait,
                    s.swap,
                    u8::from(s.accepted),
                    s.missed
                )
                .unwrap();
            }
            index = 0;
            case += 1;
            case < scenes.len() * cases.len()
        }))
        .unwrap();
    assert_eq!(case, scenes.len() * cases.len(), "benchmark interrupted");
    assert_eq!(waiter.failures(), 0);
    out.flush().unwrap();
}
