//! Standalone WSI, correctness, throughput and CPU-side pacing probe.
use deadlib_render_backend_vulkan_preview::{
    Atlas, Config, DeferredReason, FrameOutcome, PresentMode, PresentationFeedback, Renderer,
    Sprite, SurfaceTarget, cadence::Cadence, host_clock::AudioClockSample,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

#[path = "support/clock_experiment.rs"]
mod clock_experiment;
use clock_experiment::{CorrelatedFeedback, Experiment};

struct CountAlloc;
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for CountAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: CountAlloc = CountAlloc;

#[cfg(windows)]
mod window {
    use super::*;
    use std::{ffi::c_void, ptr};
    type Handle = *mut c_void;
    #[repr(C)]
    struct WndClass {
        style: u32,
        proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
        cls_extra: i32,
        wnd_extra: i32,
        instance: Handle,
        icon: Handle,
        cursor: Handle,
        background: Handle,
        menu: *const u16,
        name: *const u16,
    }
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        x: i32,
        y: i32,
        private: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const WndClass) -> u16;
        fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
        fn AdjustWindowRect(rect: *mut Rect, style: u32, menu: i32) -> i32;
        fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
        fn DestroyWindow(hwnd: Handle) -> i32;
        fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
        fn SetWindowPos(
            hwnd: Handle,
            after: Handle,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
    }
    unsafe extern "system" fn proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
        // Keep HWND alive until the renderer is dropped.
        if msg == 0x0010 {
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    pub struct Window {
        hwnd: Handle,
        instance: Handle,
        name: Vec<u16>,
    }
    impl Window {
        pub fn new(w: u32, h: u32, visible: bool) -> Self {
            let instance = unsafe { GetModuleHandleW(ptr::null()) };
            let name: Vec<u16> = "DeadlibVulkanDeadlinePreview\0".encode_utf16().collect();
            let class = WndClass {
                style: 0,
                proc,
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: ptr::null_mut(),
                cursor: ptr::null_mut(),
                background: ptr::null_mut(),
                menu: ptr::null(),
                name: name.as_ptr(),
            };
            assert_ne!(unsafe { RegisterClassW(&class) }, 0);
            let style = 0x00cf0000;
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            assert_ne!(unsafe { AdjustWindowRect(&mut rect, style, 0) }, 0);
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    name.as_ptr(),
                    name.as_ptr(),
                    style,
                    100,
                    100,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null_mut(),
                )
            };
            assert!(!hwnd.is_null());
            if visible {
                unsafe {
                    ShowWindow(hwnd, 4);
                }
            }
            Self {
                hwnd,
                instance,
                name,
            }
        }
        pub fn topmost(&self) {
            // Diagnostic only, explicit CLI option. Keep keyboard focus on
            // the existing application while guaranteeing an unobscured window.
            assert_ne!(
                unsafe { SetWindowPos(self.hwnd, (-1isize) as Handle, 0, 0, 0, 0, 0x13) },
                0
            );
        }
        pub fn target(&self) -> SurfaceTarget {
            SurfaceTarget::Win32 {
                hwnd: self.hwnd,
                hinstance: self.instance,
            }
        }
        pub fn size(&self) -> (u32, u32) {
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            assert_ne!(unsafe { GetClientRect(self.hwnd, &mut rect) }, 0);
            (
                (rect.right - rect.left) as u32,
                (rect.bottom - rect.top) as u32,
            )
        }
        pub fn pump(&self) -> bool {
            let mut msg: Msg = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) } != 0 {
                if msg.message == 0x0012 {
                    return false;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            true
        }
    }
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.hwnd);
                UnregisterClassW(self.name.as_ptr(), self.instance);
            }
        }
    }
}
#[cfg(target_os = "linux")]
mod window {
    use super::*;
    use std::{
        cell::Cell,
        ffi::{c_char, c_long, c_ulong, c_void},
        ptr,
    };
    // XEvent is the public Xlib tagged union with long pad[24]. Only its
    // configure and client-message arms are needed by this example.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ConfigureEvent {
        kind: i32,
        serial: c_ulong,
        send_event: i32,
        display: *mut c_void,
        event: c_ulong,
        window: c_ulong,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        border_width: i32,
        above: c_ulong,
        override_redirect: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ClientEvent {
        kind: i32,
        serial: c_ulong,
        send_event: i32,
        display: *mut c_void,
        window: c_ulong,
        message_type: c_ulong,
        format: i32,
        data: [c_long; 5],
    }
    #[repr(C)]
    union Event {
        kind: i32,
        configure: ConfigureEvent,
        client: ClientEvent,
        pad: [c_long; 24],
    }
    #[link(name = "X11")]
    unsafe extern "C" {
        fn XOpenDisplay(name: *const c_char) -> *mut c_void;
        fn XDefaultScreen(d: *mut c_void) -> i32;
        fn XRootWindow(d: *mut c_void, s: i32) -> c_ulong;
        fn XCreateSimpleWindow(
            d: *mut c_void,
            parent: c_ulong,
            x: i32,
            y: i32,
            w: u32,
            h: u32,
            border: u32,
            b: c_ulong,
            bg: c_ulong,
        ) -> c_ulong;
        fn XMapWindow(d: *mut c_void, w: c_ulong) -> i32;
        fn XInternAtom(d: *mut c_void, name: *const c_char, only_if_exists: i32) -> c_ulong;
        fn XSetWMProtocols(d: *mut c_void, w: c_ulong, atoms: *mut c_ulong, count: i32) -> i32;
        fn XSelectInput(d: *mut c_void, w: c_ulong, mask: c_long) -> i32;
        fn XPending(d: *mut c_void) -> i32;
        fn XNextEvent(d: *mut c_void, event: *mut Event) -> i32;
        fn XStoreName(d: *mut c_void, w: c_ulong, name: *const c_char) -> i32;
        fn XFlush(d: *mut c_void) -> i32;
        fn XDestroyWindow(d: *mut c_void, w: c_ulong) -> i32;
        fn XCloseDisplay(d: *mut c_void) -> i32;
    }
    pub struct Window {
        display: *mut c_void,
        window: c_ulong,
        extent: Cell<(u32, u32)>,
        delete_atom: c_ulong,
    }
    impl Window {
        pub fn new(width: u32, height: u32, visible: bool) -> Self {
            let display = unsafe { XOpenDisplay(ptr::null()) };
            assert!(!display.is_null(), "X11 display unavailable");
            let (window, delete_atom) = unsafe {
                let root = XRootWindow(display, XDefaultScreen(display));
                let w = XCreateSimpleWindow(display, root, 100, 100, width, height, 0, 0, 0);
                XStoreName(display, w, c"Deadlib Vulkan Deadline Preview".as_ptr());
                let mut delete_atom = XInternAtom(display, c"WM_DELETE_WINDOW".as_ptr(), 0);
                XSetWMProtocols(display, w, &mut delete_atom, 1);
                XSelectInput(display, w, 1 << 17);
                if visible {
                    XMapWindow(display, w);
                }
                XFlush(display);
                (w, delete_atom)
            };
            Self {
                display,
                window,
                extent: Cell::new((width, height)),
                delete_atom,
            }
        }
        pub fn target(&self) -> SurfaceTarget {
            SurfaceTarget::Xlib {
                display: self.display,
                window: self.window,
            }
        }
        pub fn pump(&self) -> bool {
            unsafe {
                while XPending(self.display) > 0 {
                    let mut event = Event { pad: [0; 24] };
                    XNextEvent(self.display, &mut event);
                    match event.kind {
                        // ConfigureNotify
                        22 => {
                            let e = event.configure;
                            self.extent
                                .set((e.width.max(0) as u32, e.height.max(0) as u32));
                        }
                        // WM_DELETE_WINDOW: keep handle alive until renderer drop.
                        33 if event.client.format == 32
                            && event.client.data[0] as c_ulong == self.delete_atom =>
                        {
                            return false;
                        }
                        _ => {}
                    }
                }
            }
            true
        }
        pub fn size(&self) -> (u32, u32) {
            self.extent.get()
        }
    }
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                XDestroyWindow(self.display, self.window);
                XCloseDisplay(self.display);
            }
        }
    }
}

struct Options {
    poll_every: usize,
    calibrate_display: bool,
    scanout_aware: bool,
    calibration_ms: u64,
    max_error_us: u64,
    lead_us: u64,
    slew_us: u64,
    poll_slack_us: u64,
    trace: Option<std::path::PathBuf>,
    config: Config,
    frames: usize,
    warmup: usize,
    fps: u64,
    sprites: usize,
    visible: bool,
    topmost: bool,
    budget_us: u64,
    spin_us: u64,
}
fn options() -> Options {
    let mut out = Options {
        config: Config::default(),
        poll_every: 8,
        calibrate_display: false,
        scanout_aware: false,
        calibration_ms: 100,
        max_error_us: 250,
        lead_us: 2000,
        slew_us: 100,
        poll_slack_us: 1200,
        trace: None,
        frames: 2400,
        warmup: 120,
        fps: 240,
        sprites: 1000,
        visible: false,
        topmost: false,
        budget_us: 800,
        spin_us: 800,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut next = || args.next().expect("missing option value");
        match a.as_str() {
            "--frames" => out.frames = next().parse().unwrap(),
            "--warmup" => out.warmup = next().parse().unwrap(),
            "--fps" => out.fps = next().parse().unwrap(),
            "--sprites" => out.sprites = next().parse().unwrap(),
            "--width" => out.config.width = next().parse().unwrap(),
            "--height" => out.config.height = next().parse().unwrap(),
            "--slots" => out.config.frames_in_flight = next().parse().unwrap(),
            "--images" => out.config.requested_images = next().parse().unwrap(),
            "--budget-us" => out.budget_us = next().parse().unwrap(),
            "--spin-us" => out.spin_us = next().parse().unwrap(),
            "--mode" => {
                out.config.present_mode = match next().as_str() {
                    "fifo" => PresentMode::Fifo,
                    "mailbox" => PresentMode::Mailbox,
                    "immediate" => PresentMode::Immediate,
                    _ => panic!("unknown mode"),
                }
            }
            "--visible" => out.visible = true,
            "--topmost" => {
                out.visible = true;
                out.topmost = true;
            }
            "--validation" => out.config.validation = true,
            "--capture" => out.config.capture = true,
            "--gpu-timing" => out.config.gpu_timing = true,
            "--display-timing" => out.config.display_timing = true,
            "--calibrate-display" => {
                out.config.display_timing = true;
                out.calibrate_display = true;
            }
            "--scanout-aware" => {
                out.config.display_timing = true;
                out.calibrate_display = true;
                out.scanout_aware = true;
            }
            "--calibration-ms" => out.calibration_ms = next().parse().unwrap(),
            "--max-calibration-error-us" => out.max_error_us = next().parse().unwrap(),
            "--phase-lead-us" => out.lead_us = next().parse().unwrap(),
            "--phase-slew-us" => out.slew_us = next().parse().unwrap(),
            "--modern-present" => out.config.prefer_present_timing = true,
            "--legacy-present" => out.config.prefer_present_timing = false,
            "--display-duration-us" => {
                out.config.relative_present_ns =
                    next().parse::<u64>().unwrap().checked_mul(1000).unwrap()
            }
            "--separate-present-queue" => out.config.separate_present_queue = true,
            "--trace" => out.trace = Some(next().into()),
            "--poll-slack-us" => out.poll_slack_us = next().parse().unwrap(),
            "--poll-every" => out.poll_every = next().parse::<usize>().unwrap().max(1),
            "--hidden" => out.visible = false,
            _ => panic!("unknown option {a}"),
        }
    }
    assert!(out.frames > 0 && out.fps <= 1000 && out.sprites > 0 && out.sprites <= 1_000_000);
    assert!(
        (10..=500).contains(&out.calibration_ms)
            && (10..=1000).contains(&out.max_error_us)
            && (100..=10_000).contains(&out.lead_us)
            && (1..=250).contains(&out.slew_us)
    );
    assert!(
        !out.scanout_aware || out.config.present_mode != PresentMode::Immediate,
        "scanout-aware mode requires a non-tearing present mode"
    );
    assert!(
        !out.scanout_aware || out.fps != 0,
        "scanout-aware mode requires a paced frame rate"
    );
    out.config.max_sprites = out.config.max_sprites.max(out.sprites);
    out
}
#[path = "../tools/workload.rs"]
mod workload;
use workload::{atlas, scene};
#[cfg(any(windows, target_os = "linux"))]
fn correctness(renderer: &mut Renderer) {
    let width = renderer.extent().0 as usize;
    let height = renderer.extent().1 as usize;
    let sprites = [
        Sprite {
            center: [-0.5, 0.],
            size: [0.8, 0.8],
            uv: [0.6, 0.1, 0.9, 0.4],
            tint: [1.; 4],
        },
        Sprite {
            center: [0.5, 0.],
            size: [0.8, 0.8],
            uv: [0.1, 0.6, 0.4, 0.9],
            tint: [1.; 4],
        },
        Sprite {
            center: [-0.5, 0.],
            size: [0.4, 0.4],
            uv: [0.1, 0.6, 0.4, 0.9],
            tint: [1., 1., 1., 0.5],
        },
    ];
    let FrameOutcome::Presented(report) = renderer
        .draw(&sprites, Instant::now() + Duration::from_secs(2), true)
        .unwrap()
    else {
        panic!("correctness draw deferred")
    };
    let pixels = renderer
        .capture_last(report, Duration::from_secs(2))
        .unwrap();
    let pixel = |x: usize, y: usize| -> &[u8] { &pixels[(y * width + x) * 4..][..4] };
    assert_eq!(pixel(1, 1), [0, 0, 0, 255], "clear");
    assert_eq!(
        pixel(width / 4, height * 2 / 5),
        pixel(width / 4, height / 2),
        "overlap"
    );
    assert_eq!(
        pixel(width / 4, height * 3 / 10 + 2),
        [255, 0, 0, 255],
        "red atlas sample"
    );
    assert_eq!(
        pixel(width * 3 / 4, height / 2),
        [0, 255, 0, 255],
        "green atlas sample"
    );
    let mixed = pixel(width / 4, height / 2);
    // sRGB attachments encode a linear 0.5 differently; nearest sampling
    // and alpha ordering should still match in both supported formats.
    assert!(
        (126..=129).contains(&mixed[0]) || (186..=189).contains(&mixed[0]),
        "alpha blend {mixed:?}"
    );
    assert_eq!(mixed[2..], [0, 255]);
    assert!(mixed[0].abs_diff(mixed[1]) <= 1);
    let hash = pixels.iter().fold(0xcbf29ce484222325u64, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    println!("capture: passed clear, atlas UVs, ordered alpha blend; RGBA FNV-1a={hash:016x}");
}
fn stats(label: &str, samples: &mut [u64]) {
    if samples.is_empty() {
        println!("{label}: no samples");
        return;
    }
    samples.sort_unstable();
    let q = |p: usize| {
        samples[(samples.len() * p)
            .div_ceil(1000)
            .saturating_sub(1)
            .min(samples.len() - 1)] as f64
            / 1000.
    };
    println!(
        "{label} us: p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
        q(500),
        q(950),
        q(990),
        q(999),
        q(1000)
    );
}
fn ns(d: Duration) -> u64 {
    d.as_nanos().min(u64::MAX as u128) as u64
}
#[derive(Clone, Copy, Default)]
struct HostTrace {
    attempt: usize,
    id: u64,
    target_ns: u64,
    missed: u64,
    wake_ns: u64,
    window_ns: u64,
    scene_ns: u64,
    draw_ns: u64,
    present_ns: u64,
    poll_ns: u64,
    end_ns: u64,
    outcome: u8,
    target_host_ns: u64,
    predicted_display_host_ns: u64,
    base_display_host_ns: u64,
    prediction_uncertainty_ns: u64,
    phase_slew_ns: i64,
    scene_music_ns: i64,
    calibration_ns: u64,
}
fn write_trace(
    path: &std::path::Path,
    host: &[HostTrace],
    feedback: &[PresentationFeedback],
    correlations: &[CorrelatedFeedback],
) -> std::io::Result<()> {
    use std::io::{BufWriter, Write};
    let mut writer = BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        writer,
        "attempt,present_id,target_ns,missed_ticks,wake_ns,window_ns,scene_ns,draw_ns,present_ns,poll_ns,end_ns,outcome,target_host_ns,base_display_host_ns,predicted_display_host_ns,prediction_uncertainty_ns,phase_slew_ns,scene_music_ns,calibration_ns"
    )?;
    for r in host {
        writeln!(
            writer,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            r.attempt,
            r.id,
            r.target_ns,
            r.missed,
            r.wake_ns,
            r.window_ns,
            r.scene_ns,
            r.draw_ns,
            r.present_ns,
            r.poll_ns,
            r.end_ns,
            r.outcome,
            r.target_host_ns,
            r.base_display_host_ns,
            r.predicted_display_host_ns,
            r.prediction_uncertainty_ns,
            r.phase_slew_ns,
            r.scene_music_ns,
            r.calibration_ns
        )?;
    }
    writer.flush()?;
    let display_path = path.with_extension("display.csv");
    let mut writer = BufWriter::new(std::fs::File::create(&display_path)?);
    writeln!(
        writer,
        "present_id,swapchain_generation,time_domain,domain_id,target_ns,queue_end_ns,request_dequeued_ns,first_pixel_out_ns,first_pixel_visible_ns,google_actual_ns,mapped_display_stage,display_host_ns,display_uncertainty_ns,queue_host_ns,queue_uncertainty_ns"
    )?;
    for (index, r) in feedback.iter().enumerate() {
        let correlation = correlations.get(index).copied().unwrap_or_default();
        writeln!(
            writer,
            "{},{},{:?},{},{},{},{},{},{},{},{:?},{},{},{},{}",
            r.id,
            r.swapchain_generation,
            r.domain,
            r.domain_id,
            r.target_ns,
            r.queue_end_ns,
            r.request_dequeued_ns,
            r.first_pixel_out_ns,
            r.first_pixel_visible_ns,
            r.google_actual_ns,
            correlation.stage,
            correlation.display_host_ns,
            correlation.display_uncertainty_ns,
            correlation.queue_host_ns,
            correlation.queue_uncertainty_ns
        )?;
    }
    writer.flush()?;
    println!(
        "Host trace: {} / display trace: {}",
        path.display(),
        display_path.display()
    );
    Ok(())
}
fn clock_stats(
    host: &[HostTrace],
    feedback: &[PresentationFeedback],
    correlations: &[CorrelatedFeedback],
) {
    let mut queue_to_display = Vec::with_capacity(correlations.len());
    let mut uncertainty = Vec::with_capacity(correlations.len());
    let mut prediction = Vec::with_capacity(correlations.len());
    let mut predicted_early = 0usize;
    let mut predicted_late = 0usize;
    let mut by_id: Vec<&HostTrace> = host.iter().filter(|r| r.id != 0).collect();
    by_id.sort_unstable_by_key(|r| r.id);
    for (r, c) in feedback.iter().zip(correlations) {
        if c.display_host_ns == 0 {
            continue;
        }
        uncertainty.push(c.display_uncertainty_ns);
        if c.queue_host_ns != 0
            && let Some(delta) = c.display_host_ns.checked_sub(c.queue_host_ns)
        {
            queue_to_display.push(delta);
        }
        if let Ok(i) = by_id.binary_search_by_key(&r.id, |row| row.id) {
            let row = by_id[i];
            if row.predicted_display_host_ns != 0 {
                let error = c.display_host_ns.abs_diff(row.predicted_display_host_ns);
                prediction.push(error);
                let tolerance = c
                    .display_uncertainty_ns
                    .saturating_add(row.prediction_uncertainty_ns);
                if error > tolerance {
                    if c.display_host_ns < row.predicted_display_host_ns {
                        predicted_early += 1;
                    } else {
                        predicted_late += 1;
                    }
                }
            }
        }
    }
    println!(
        "calibrated matched predictions={} earlier={} later={}",
        prediction.len(),
        predicted_early,
        predicted_late
    );
    stats("mapped display uncertainty", &mut uncertainty);
    stats("calibrated queue-end to display", &mut queue_to_display);
    stats("absolute display prediction error", &mut prediction);
}
fn feedback_stats(records: &[PresentationFeedback]) {
    let queue = records.iter().filter(|r| r.queue_end_ns != 0).count();
    let out = records.iter().filter(|r| r.first_pixel_out_ns != 0).count();
    let visible = records
        .iter()
        .filter(|r| r.first_pixel_visible_ns != 0)
        .count();
    let legacy = records.iter().filter(|r| r.google_actual_ns != 0).count();
    println!(
        "feedback records={} queue-end={} first-pixel-out={} first-pixel-visible={} GOOGLE-actual={}",
        records.len(),
        queue,
        out,
        visible,
        legacy
    );
    if let Some(last) = records.last() {
        println!(
            "last timing clock={:?}, clock ID={}, present ID={}",
            last.domain, last.domain_id, last.id
        );
    }
    for (label, stage) in [
        ("queue-end interval", 0),
        ("first-pixel-out interval", 1),
        ("first-pixel-visible interval", 2),
        ("GOOGLE actual interval", 3),
    ] {
        let mut intervals = Vec::with_capacity(records.len());
        let mut prior = None::<(
            deadlib_render_backend_vulkan_preview::TimeDomain,
            u64,
            u64,
            u64,
            u64,
        )>;
        let mut reset = 0;
        for r in records {
            let t = match stage {
                0 => r.queue_end_ns,
                1 => r.first_pixel_out_ns,
                2 => r.first_pixel_visible_ns,
                _ => r.google_actual_ns,
            };
            if t == 0 {
                continue;
            }
            if let Some((domain, generation, domain_id, t0, id0)) = prior {
                if domain == r.domain
                    && generation == r.swapchain_generation
                    && domain_id == r.domain_id
                    && r.id > id0
                    && t >= t0
                {
                    intervals.push(t - t0);
                } else {
                    reset += 1;
                }
            }
            prior = Some((r.domain, r.swapchain_generation, r.domain_id, t, r.id));
        }
        if !intervals.is_empty() {
            println!("{label} clock/order discontinuities={reset}");
        }
        stats(label, &mut intervals);
    }
    let mut latency = Vec::with_capacity(records.len());
    for r in records {
        if r.domain.shared_stage_clock()
            && r.queue_end_ns != 0
            && r.first_pixel_out_ns != 0
            && let Some(ns) = r.first_pixel_out_ns.checked_sub(r.queue_end_ns)
        {
            latency.push(ns);
        }
    }
    stats("queue-end to first-pixel-out (shared clock)", &mut latency);
}
#[cfg(any(windows, target_os = "linux"))]
fn main() {
    let opt = options();
    let window = window::Window::new(opt.config.width, opt.config.height, opt.visible);
    #[cfg(windows)]
    if opt.topmost {
        window.topmost();
    }
    #[cfg(not(windows))]
    assert!(!opt.topmost, "topmost diagnostic is Win32-only");
    let pixels = atlas();
    let mut renderer = unsafe {
        Renderer::new(
            window.target(),
            opt.config,
            Atlas {
                width: 64,
                height: 64,
                pixels: &pixels,
            },
        )
    }
    .expect("renderer initialization");
    println!(
        "device: {} mode={:?} images={} slots={} extent={:?} sprites={} validation={} visible={}",
        renderer.device_name(),
        renderer.selected_mode(),
        renderer.image_count(),
        opt.config.frames_in_flight,
        renderer.extent(),
        opt.sprites,
        opt.config.validation,
        opt.visible
    );
    if opt.config.capture {
        correctness(&mut renderer);
        let (w, h) = renderer.extent();
        renderer.resize(0, 0).unwrap();
        assert!(matches!(
            renderer.draw(&[], Instant::now(), false).unwrap(),
            FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                ..
            }
        ));
        renderer.resize(w, h).unwrap();
        correctness(&mut renderer);
        let FrameOutcome::Presented(empty) = renderer
            .draw(&[], Instant::now() + Duration::from_secs(2), true)
            .unwrap()
        else {
            panic!("empty draw deferred")
        };
        assert!(
            renderer
                .capture_last(empty, Duration::from_secs(2))
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 0, 255])
        );
        for _ in 0..opt.config.frames_in_flight {
            assert!(matches!(
                renderer
                    .draw(&[], Instant::now() + Duration::from_secs(2), false)
                    .unwrap(),
                FrameOutcome::Presented(_)
            ));
        }
        assert!(
            renderer
                .capture_last(empty, Duration::from_secs(1))
                .is_err()
        );
        println!("lifecycle: passed suspend/recreate, empty draw, capture expiry");
    }
    println!("GPU timestamps enabled={}", renderer.gpu_timing_available());
    let timing_enabled = renderer.display_feedback_status().collecting;
    let mut experiment = if opt.calibrate_display {
        Experiment::new(
            &renderer,
            opt.max_error_us * 1000,
            Duration::from_millis(opt.calibration_ms),
        )
    } else {
        None
    };
    if let Some(x) = experiment.as_mut() {
        x.calibrate(&renderer);
        println!(
            "initial display clock sample={:?}, issue={:?}",
            x.predictor.calibration(),
            x.last_issue
        );
    } else if opt.calibrate_display {
        println!("native clock calibration unavailable; fixed cadence retained");
    }
    if opt.config.display_timing && !timing_enabled {
        println!(
            "requested display timing is unavailable on this device/surface/layer configuration"
        );
    }
    println!(
        "separate present queue={} feedback={:?}",
        renderer.separate_present_queue(),
        renderer.display_feedback_status()
    );
    let mut feedback = [PresentationFeedback::default(); 32];
    let mut feedback_records = Vec::with_capacity(if timing_enabled { opt.frames } else { 0 });
    let mut correlations = Vec::with_capacity(if experiment.is_some() { opt.frames } else { 0 });
    let mut correlated = [CorrelatedFeedback::default(); 32];
    let mut feedback_cost = Vec::with_capacity(if timing_enabled {
        opt.frames.div_ceil(opt.poll_every) + 1
    } else {
        0
    });
    let mut warmup_id = 0u64;
    let mut sprites = vec![Sprite::default(); opt.sprites];
    let budget = Duration::from_micros(opt.budget_us);
    let spin = Duration::from_micros(opt.spin_us);
    // Buffers and statistics are reserved before entering the measured loop.
    let mut total = Vec::with_capacity(opt.frames);
    let mut fence = Vec::with_capacity(opt.frames);
    let mut upload = Vec::with_capacity(opt.frames);
    let mut acquire = Vec::with_capacity(opt.frames);
    let mut submit = Vec::with_capacity(opt.frames);
    let mut present = Vec::with_capacity(opt.frames);
    let mut interval = Vec::with_capacity(opt.frames);
    let mut gpu = Vec::with_capacity(opt.frames);
    let mut lateness = Vec::with_capacity(opt.frames);
    let mut accepted = 0usize;
    let mut missed = 0u64;
    let mut deferred = [0usize; 3];
    let mut suboptimal = 0usize;
    let mut rebuilds = 0usize;
    let mut last_present = None::<Instant>;
    let mut previous_size = window.size();
    let mut epoch = Instant::now();
    let mut cadence = Cadence::new(epoch, opt.fps * 1000);
    let mut alloc_start = 0;
    let mut next_poll = 0usize;
    let mut deferred_polls = 0usize;
    let poll_guard = Duration::from_micros(opt.poll_slack_us).saturating_add(spin);
    let tracing = opt.trace.is_some() || opt.scanout_aware;
    let mut projected_frames = 0usize;
    let mut calibration_deferred = 0usize;
    let mut audio = experiment
        .as_ref()
        .and_then(|x| x.clock.now_ns())
        .map(|t| AudioClockSample {
            valid_at_host_ns: t,
            music_ns: 0,
            music_seconds_per_second: 1.0,
        });
    let mut host_trace = Vec::with_capacity(if tracing { opt.frames } else { 0 });
    for i in 0..opt.frames + opt.warmup {
        if i == opt.warmup {
            renderer.wait_idle().unwrap();
            warmup_id = renderer.last_submission_id();
            if let Some(x) = experiment.as_mut() {
                x.calibrate(&renderer);
                x.reset_measurements();
                audio = x.clock.now_ns().map(|t| AudioClockSample {
                    valid_at_host_ns: t,
                    music_ns: 0,
                    music_seconds_per_second: 1.0,
                });
            }
            epoch = Instant::now();
            cadence = Cadence::new(epoch, opt.fps * 1000);
            alloc_start = ALLOCATIONS.load(Ordering::Relaxed);
        }
        let measured = i >= opt.warmup;
        let track = tracing && measured;
        let mut row = HostTrace {
            attempt: i.saturating_sub(opt.warmup),
            ..HostTrace::default()
        };
        let window_start = track.then(Instant::now);
        if !window.pump() {
            break;
        }
        let size = window.size();
        if size != previous_size {
            renderer.resize(size.0, size.1).unwrap();
            previous_size = size;
            if measured {
                rebuilds += 1;
            }
        }
        if let Some(x) = experiment.as_mut() {
            x.synchronize_generation(&renderer);
        }
        if let Some(t) = window_start {
            row.window_ns = ns(t.elapsed());
        }
        let mut deadline = None;
        let mut prediction = None;
        if let Some(c) = cadence.as_mut() {
            if opt.scanout_aware
                && let Some(x) = experiment.as_mut()
                && let Some(correction) =
                    x.slew(c, opt.fps * 1000, opt.lead_us * 1000, opt.slew_us * 1000)
                && track
            {
                row.phase_slew_ns = correction;
            }
            let due = c.next(Instant::now());
            let late = Cadence::wait(due.target, spin);
            deadline = Some(due.target + budget);
            if opt.scanout_aware
                && let Some(x) = experiment.as_ref()
            {
                prediction = x.prediction(due.target, opt.fps * 1000, opt.lead_us * 1000);
                if let Some(plan) = prediction {
                    // Leave time for submission/present and calibration
                    // uncertainty. Never extend the caller's wait budget.
                    let guard =
                        Duration::from_nanos(plan.base.uncertainty_ns.saturating_add(100_000));
                    if let Some(last) = plan.instant.checked_sub(guard) {
                        deadline = deadline.map(|d| d.min(last));
                    }
                    if track {
                        row.base_display_host_ns = plan.base.host_ns;
                        if let Some(estimate) = plan.estimate {
                            row.predicted_display_host_ns = estimate.host_ns;
                            row.prediction_uncertainty_ns = estimate.uncertainty_ns;
                        }
                    }
                }
            }
            if track
                && let Some(x) = experiment.as_ref()
                && let Some(bridge) = x.clock.instant_bridge()
                && let Some(t) = bridge.host_at(due.target)
            {
                row.target_host_ns = t;
            }
            if track {
                row.target_ns = ns(due.target.saturating_duration_since(epoch));
                row.missed = due.missed_ticks;
                row.wake_ns = ns(late);
            }
            if measured {
                missed += due.missed_ticks;
                lateness.push(ns(late));
            }
        }
        let scene_start = track.then(Instant::now);
        let projected = prediction
            .and_then(|plan| plan.estimate)
            .and_then(|estimate| audio.and_then(|sample| sample.music_at(estimate.host_ns)));
        if measured && projected.is_some() {
            projected_frames += 1;
        }
        if let Some(music_ns) = projected {
            if track {
                row.scene_music_ns = music_ns;
            }
            scene(&mut sprites, music_ns as f32 * 1e-9);
        } else {
            let elapsed = epoch.elapsed();
            if track {
                row.scene_music_ns = ns(elapsed).min(i64::MAX as u64) as i64;
            }
            scene(&mut sprites, elapsed.as_secs_f32());
        }
        let start = Instant::now();
        if let Some(t) = scene_start {
            row.scene_ns = ns(start - t);
        }
        let result = renderer
            .draw(&sprites, deadline.unwrap_or(start + budget), false)
            .unwrap();
        let end = Instant::now();
        if track {
            row.draw_ns = ns(end - start);
        }
        if measured {
            total.push(ns(end - start));
        }
        match result {
            FrameOutcome::Presented(r) => {
                if let Some(plan) = prediction
                    && let Some(x) = experiment.as_mut()
                {
                    x.register(r.id, plan);
                }
                if track {
                    row.id = r.id;
                    row.present_ns = r.present_ns;
                    row.outcome = 1;
                }
                if measured {
                    accepted += 1;
                    suboptimal += usize::from(r.suboptimal);
                    if let Some(last) = last_present {
                        interval.push(ns(end - last));
                    }
                    last_present = Some(end);
                    if let Some(ns) = r.previous_gpu_ns {
                        gpu.push(ns);
                    }
                    fence.push(r.fence_wait_ns);
                    upload.push(r.upload_ns);
                    acquire.push(r.acquire_ns);
                    submit.push(r.submit_ns);
                    present.push(r.present_ns);
                }
            }
            FrameOutcome::Deferred { reason, .. } => {
                if track {
                    row.outcome = match reason {
                        DeferredReason::FrameSlotInUse => 2,
                        DeferredReason::SwapchainBusy => 3,
                        DeferredReason::Suspended => 4,
                    };
                }
                if measured {
                    deferred[match reason {
                        DeferredReason::FrameSlotInUse => 0,
                        DeferredReason::SwapchainBusy => 1,
                        DeferredReason::Suspended => 2,
                    }] += 1;
                }
                if opt.fps == 0 {
                    std::thread::yield_now();
                }
            }
            FrameOutcome::RebuildRequired { surface_lost, .. } => {
                if track {
                    row.outcome = 5;
                }
                assert!(!surface_lost, "surface lost");
                let (w, h) = window.size();
                renderer.resize(w, h).unwrap();
                if measured {
                    rebuilds += 1;
                }
            }
        }
        let poll_due = timing_enabled && i >= next_poll;
        let poll_has_slack = poll_due
            && cadence.as_ref().is_none_or(|c| {
                c.next_target().saturating_duration_since(Instant::now()) >= poll_guard
            });
        if poll_has_slack {
            next_poll = i.saturating_add(opt.poll_every);
            let start = Instant::now();
            let n = renderer.poll_display_feedback(&mut feedback).unwrap();
            if let Some(x) = experiment.as_mut() {
                x.consume(&renderer, &feedback[..n], &mut correlated[..n]);
            }
            if measured {
                let cost = ns(start.elapsed());
                feedback_cost.push(cost);
                if track {
                    row.poll_ns = cost;
                }
                for (index, r) in feedback[..n].iter().enumerate() {
                    if r.id > warmup_id && feedback_records.len() < opt.frames {
                        feedback_records.push(*r);
                        if experiment.is_some() {
                            correlations.push(correlated[index]);
                        }
                    }
                }
            }
        }
        if poll_due && !poll_has_slack && measured {
            deferred_polls += 1;
        }
        if let Some(x) = experiment.as_mut()
            && x.calibration_due(Instant::now())
        {
            if cadence.as_ref().is_none_or(|c| {
                c.next_target().saturating_duration_since(Instant::now()) >= poll_guard
            }) {
                let cost = x.calibrate(&renderer);
                if track {
                    row.calibration_ns = cost;
                }
            } else if measured {
                calibration_deferred += 1;
            }
        }
        if track {
            row.end_ns = ns(epoch.elapsed());
            host_trace.push(row);
        }
    }
    let elapsed = epoch.elapsed();
    let allocations = ALLOCATIONS
        .load(Ordering::Relaxed)
        .saturating_sub(alloc_start);
    renderer.wait_idle().unwrap();
    println!(
        "accepted={accepted}/{} requests/s={:.2} missed_ticks={missed} deferred(slot/acquire/suspended)={deferred:?} suboptimal={suboptimal} rebuilds={rebuilds} Rust allocations/reallocations={allocations}",
        total.len(),
        accepted as f64 / elapsed.as_secs_f64()
    );
    stats("whole draw", &mut total);
    stats("slot fence", &mut fence);
    stats("upload", &mut upload);
    stats("acquire", &mut acquire);
    stats("GPU command span", &mut gpu);
    stats("submit", &mut submit);
    stats("present", &mut present);
    stats("accepted interval", &mut interval);
    stats("wake lateness", &mut lateness);
    if timing_enabled {
        // Bounded post-run collection. GPU idle is not display idle; let
        // asynchronously delivered feedback arrive without timing this drain.
        for _ in 0..20 {
            if !window.pump() {
                break;
            }
            let n = renderer.poll_display_feedback(&mut feedback).unwrap();
            if let Some(x) = experiment.as_mut() {
                x.consume(&renderer, &feedback[..n], &mut correlated[..n]);
            }
            for (index, r) in feedback[..n].iter().enumerate() {
                if r.id > warmup_id && feedback_records.len() < opt.frames {
                    feedback_records.push(*r);
                    if experiment.is_some() {
                        correlations.push(correlated[index]);
                    }
                }
            }
            if renderer.display_feedback_status().unreported == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        println!(
            "final presentation feedback={:?}",
            renderer.display_feedback_status()
        );
        println!("feedback polls deferred for deadline slack={deferred_polls}");
        stats("feedback poll", &mut feedback_cost);
        feedback_stats(&feedback_records);
    }
    if let Some(x) = experiment.as_ref() {
        x.summary();
        println!(
            "calibration deferrals for deadline slack={calibration_deferred}, projected frames={projected_frames}/{}",
            total.len()
        );
        clock_stats(&host_trace, &feedback_records, &correlations);
    }
    if let Some(path) = opt.trace.as_ref() {
        write_trace(path, &host_trace, &feedback_records, &correlations).unwrap();
    }
    let errors = renderer.validation_error_count();
    drop(renderer);
    assert_eq!(errors, 0, "Vulkan validation errors");
}
#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("Standalone example currently supports Win32 and Linux Xlib.");
}
