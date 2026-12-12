//! Optional developer A/B: build via tools/compare_native.py, not a Cargo
//! dependency of the WSI library. The same HWND, atlas, sprite scene and timing
//! loop are passed through each backend's own application-facing API.
use deadlib_render_backend_vulkan as native;
use deadlib_vulkan_wsi as standalone;
use deadlib_render_core::*;
use deadlib_window::{
    dpi::PhysicalSize,
    event_loop::EventLoop,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use standalone::{Atlas, Config, FrameOutcome, Renderer, Sprite, SurfaceTarget, cadence::Cadence};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "workload.rs"]
mod workload;
struct Texture(native::Texture);
impl native::TextureLookup for Texture {
    fn native_texture(&self, handle: TextureHandle) -> Option<&native::Texture> {
        (handle == 7).then_some(&self.0)
    }
}
fn convert(s: &Sprite) -> SpriteInstanceRaw {
    SpriteInstanceRaw {
        center: [s.center[0], -s.center[1], 0., 1.],
        size: s.size,
        rot_sin_cos: [0., 1.],
        tint: s.tint,
        uv_scale: [s.uv[2] - s.uv[0], s.uv[3] - s.uv[1]],
        uv_offset: [s.uv[0], s.uv[1]],
        local_offset: [0., 0.],
        local_offset_rot_sin_cos: [0., 1.],
        edge_fade: [0.; 4],
        texture_mask: 0.,
    }
}
fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}
fn stats(label: &str, s: &mut [u64]) {
    if s.is_empty() {
        return;
    }
    s.sort_unstable();
    let q = |p: usize| s[(s.len() * p).div_ceil(1000) - 1] as f64 / 1000.;
    println!(
        "{label} us: p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
        q(500),
        q(950),
        q(990),
        q(999),
        q(1000)
    );
}
fn verify_audio_host_clock() {
    let clock = standalone::host_clock::HostClock::new().expect("native clock");
    let mut max_span = 0u64;
    let mut mismatches = 0;
    for _ in 0..100_000 {
        let before = deadlib_os::host_time::now_nanos();
        let sample = clock.now_ns().unwrap();
        let after = deadlib_os::host_time::now_nanos();
        max_span = max_span.max(after.saturating_sub(before));
        mismatches += usize::from(sample < before || sample > after);
    }
    println!(
        "native audio host epoch: 100000 bracket samples, mismatches={mismatches}, max bracket ns={max_span}, host clock resolution ns={}",
        clock.resolution_ns()
    );
    assert_eq!(mismatches, 0);
}
fn main() {
    let mut args = std::env::args().skip(1);
    let backend = args.next().expect("native, standalone, or clock-check");
    if backend == "clock-check" {
        verify_audio_host_clock();
        return;
    }
    let frames: usize = args.next().unwrap_or("3000".into()).parse().unwrap();
    let fps: u64 = args.next().unwrap_or("240".into()).parse().unwrap();
    let slots: u32 = args.next().unwrap_or("2".into()).parse().unwrap();
    let count: usize = args.next().unwrap_or("1000".into()).parse().unwrap();
    let capture = args.next();
    let el = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        el.create_window(
            Window::default_attributes()
                .with_title("Vulkan A/B")
                .with_visible(false)
                .with_inner_size(PhysicalSize::new(960, 540)),
        )
        .unwrap(),
    );
    let size = window.inner_size();
    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
        panic!("Win32 window required")
    };
    let target = SurfaceTarget::Win32 {
        hwnd: raw.hwnd.get() as _,
        hinstance: raw.hinstance.unwrap().get() as _,
    };
    let pixels = workload::atlas();
    let mut sprites = vec![Sprite::default(); count];
    let mut frame = RenderFrame {
        clear_color: [0., 0., 0., 1.],
        render_targets: Vec::new(),
        cameras: Vec::new(),
        sprite_instances: vec![convert(&Sprite::default()); count],
        mesh_vertices: Vec::new(),
        tmesh_instances: Vec::new(),
        tmesh_geometries: Vec::new(),
        ops: vec![DrawOp::Sprite(SpriteRun {
            instance_start: 0,
            instance_count: count as u32,
            blend: BlendMode::Alpha,
            texture_handle: 7,
            camera: 0,
        })],
    };
    let mut baseline = None;
    let mut candidate = None;
    if backend == "native" {
        let mut state = native::State::new(
            Arc::clone(&window),
            ProjectionMatrix::IDENTITY,
            false,
            PresentModePolicy::Mailbox,
            false,
        )
        .unwrap();
        let texture = state
            .create_texture(
                &deadlib_image::RgbaImage::from_raw(64, 64, pixels.clone()).unwrap(),
                SamplerDesc {
                    filter: SamplerFilter::Nearest,
                    wrap: SamplerWrap::Clamp,
                    mipmaps: false,
                },
            )
            .unwrap();
        baseline = Some((state, Texture(texture)));
    } else if matches!(backend.as_str(), "standalone" | "preview") {
        let images = std::env::var("DEADLIB_PREVIEW_IMAGES")
            .ok()
            .map(|s| s.parse().unwrap())
            .unwrap_or(0);
        let cfg = Config {
            width: size.width,
            height: size.height,
            max_sprites: count,
            frames_in_flight: slots,
            requested_images: images,
            capture: capture.is_some(),
            ..Config::default()
        };
        let renderer = unsafe {
            Renderer::new(
                target,
                cfg,
                Atlas {
                    width: 64,
                    height: 64,
                    pixels: &pixels,
                },
            )
        }
        .unwrap();
        println!(
            "standalone device={} actual images={} mode={:?}",
            renderer.device_name(),
            renderer.image_count(),
            renderer.selected_mode()
        );
        candidate = Some(renderer);
    } else {
        panic!("unknown backend");
    }
    if let Some(path) = capture {
        // Fixed deterministic input, same geometry, texture and painter order.
        workload::scene(&mut sprites, 0.125);
        for (dst, src) in frame.sprite_instances.iter_mut().zip(&sprites) {
            *dst = convert(src);
        }
        let image = if let Some((state, texture)) = &mut baseline {
            state.request_screenshot();
            state.draw(&frame, texture, false).unwrap();
            state.capture_frame().unwrap().as_raw().to_vec()
        } else {
            let state = candidate.as_mut().unwrap();
            let FrameOutcome::Presented(r) = state
                .draw(&sprites, Instant::now() + Duration::from_secs(2), true)
                .unwrap()
            else {
                panic!("capture deferred")
            };
            state.capture_last(r, Duration::from_secs(2)).unwrap()
        };
        std::fs::write(path, image).unwrap();
        return;
    }
    let mut draw = Vec::with_capacity(frames);
    let mut intervals = Vec::with_capacity(frames);
    let mut late = Vec::with_capacity(frames);
    let mut acquires = Vec::with_capacity(frames);
    let mut submits = Vec::with_capacity(frames);
    let mut presents = Vec::with_capacity(frames);
    let mut missed = 0;
    let mut accepted = 0usize;
    let mut over_budget = 0usize;
    let mut mode = String::new();
    let mut last = None::<Instant>;
    let mut epoch = Instant::now();
    let mut cadence = Cadence::new(epoch, fps * 1000);
    for i in 0..frames + 120 {
        if i == 120 {
            if let Some((state, _)) = &mut baseline {
                state.wait_for_idle();
            }
            if let Some(state) = &candidate {
                state.wait_idle().unwrap();
            }
            epoch = Instant::now();
            cadence = Cadence::new(epoch, fps * 1000);
        }
        let measured = i >= 120;
        let deadline = if let Some(c) = cadence.as_mut() {
            let tick = c.next(Instant::now());
            let delay = Cadence::wait(tick.target, Duration::from_micros(300));
            if measured {
                missed += tick.missed_ticks;
                late.push(ns(delay));
            }
            tick.target + Duration::from_micros(800)
        } else {
            Instant::now() + Duration::from_micros(800)
        };
        workload::scene(&mut sprites, epoch.elapsed().as_secs_f32());
        // Native frame conversion is outside draw timing. This is an API-level
        // comparison, not a complete application or identical shader feature set.
        if baseline.is_some() {
            for (dst, src) in frame.sprite_instances.iter_mut().zip(&sprites) {
                *dst = convert(src);
            }
        }
        let start = Instant::now();
        let (ok, acq, sub, pre) = if let Some((state, texture)) = &mut baseline {
            let r = state.draw(&frame, texture, false).unwrap();
            if mode.is_empty() {
                mode = r.present_stats.mode.as_str().to_owned();
            }
            (
                r.present_stats.submitted_present_id != 0,
                r.acquire_us as u64 * 1000,
                r.submit_us as u64 * 1000,
                r.present_us as u64 * 1000,
            )
        } else {
            let state = candidate.as_mut().unwrap();
            if mode.is_empty() {
                mode = format!("{:?}", state.selected_mode());
            }
            match state.draw(&sprites, deadline, false).unwrap() {
                FrameOutcome::Presented(r) => (true, r.acquire_ns, r.submit_ns, r.present_ns),
                FrameOutcome::Deferred { .. } => (false, 0, 0, 0),
                FrameOutcome::RebuildRequired { .. } => panic!("unexpected rebuild"),
            }
        };
        let end = Instant::now();
        if measured {
            let d = ns(end - start);
            draw.push(d);
            over_budget += usize::from(fps != 0 && d > 1_000_000_000 / fps);
            if ok {
                accepted += 1;
                acquires.push(acq);
                submits.push(sub);
                presents.push(pre);
                if let Some(prev) = last {
                    intervals.push(ns(end - prev));
                }
                last = Some(end);
            }
        }
    }
    let elapsed = epoch.elapsed();
    println!(
        "backend={backend} mode={mode} slots(standalone)={slots} extent={}x{} sprites={count} accepted={accepted}/{frames} requests/s={:.2} missed={missed} draws_over_period={over_budget}",
        size.width,
        size.height,
        accepted as f64 / elapsed.as_secs_f64()
    );
    stats("draw", &mut draw);
    stats("accepted interval", &mut intervals);
    stats("wake lateness", &mut late);
    stats("acquire", &mut acquires);
    stats("submit", &mut submits);
    stats("present", &mut presents);
    if let Some((state, _)) = &mut baseline {
        state.wait_for_idle();
    }
}
