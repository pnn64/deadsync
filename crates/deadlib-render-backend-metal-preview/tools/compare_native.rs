//! A/B workload through the actual native Metal renderer. The optional
//! preview implementation is built outside the dependency-free crate.
use deadlib_image::RgbaImage;
use deadlib_render_backend_metal as native;
use deadlib_render_core::*;
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
#[cfg(feature = "preview")]
#[path = "preview_host.rs"]
mod preview_host;

struct Allocator;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
fn counts() -> (u64, u64) {
    (
        ALLOCS.load(Ordering::Relaxed),
        REALLOCS.load(Ordering::Relaxed),
    )
}
fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}
fn stats(label: &str, mut data: Vec<u64>) {
    if data.is_empty() {
        return;
    }
    data.sort_unstable();
    let p = |q: usize| data[(data.len() * q).div_ceil(1000usize) - 1] as f64 / 1000.;
    println!(
        "{label}_us p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
        p(500),
        p(950),
        p(990),
        p(999),
        p(1000)
    );
}
fn atlas() -> RgbaImage {
    RgbaImage::from_raw(
        64,
        64,
        (0..64 * 64)
            .flat_map(|i| {
                let x = i % 64;
                let y = i / 64;
                let v = ((x * 7 + y * 13) % 128) as u8;
                [v + 80, 200 - v / 2, 60 + v, 100 + (v % 156)]
            })
            .collect(),
    )
    .unwrap()
}
struct Textures(native::Texture);
impl native::TextureLookup for Textures {
    fn metal_texture(&self, h: TextureHandle) -> Option<&native::Texture> {
        (h == 7).then_some(&self.0)
    }
}
fn sampler() -> SamplerDesc {
    SamplerDesc {
        filter: SamplerFilter::Linear,
        wrap: SamplerWrap::Clamp,
        mipmaps: false,
    }
}
fn sprite(i: usize, phase: f32) -> SpriteInstanceRaw {
    let lane = (i % 8) as f32;
    let (sin, cos) = ((i % 7) as f32 * 0.035).sin_cos();
    SpriteInstanceRaw {
        center: [
            -0.87 + lane * 0.245,
            ((i / 8) as f32 * 0.073 - phase * 0.6).rem_euclid(2.2) - 1.1,
            0.,
            1.,
        ],
        size: [0.12, 0.035],
        rot_sin_cos: [sin, cos],
        tint: [0.8, 0.65 + (i % 3) as f32 * 0.1, 0.9, 0.75],
        uv_scale: [0.44, 0.44],
        uv_offset: [
            (i % 2) as f32 * 0.5 + 0.02,
            ((i / 2) % 2) as f32 * 0.5 + 0.02,
        ],
        local_offset: [0., 0.],
        local_offset_rot_sin_cos: [0., 1.],
        edge_fade: if i % 5 == 0 {
            [0.1, 0.2, 0.15, 0.05]
        } else {
            [0.; 4]
        },
        texture_mask: f32::from(i % 9 == 0),
    }
}
fn frame(count: usize, batches: usize) -> RenderFrame {
    let mut f = RenderFrame {
        clear_color: [0.04, 0.07, 0.11, 1.],
        render_targets: vec![],
        cameras: vec![
            ProjectionMatrix::IDENTITY,
            ProjectionMatrix::from_translation([0.02, -0.04, 0.].into()),
        ],
        sprite_instances: (0..count).map(|i| sprite(i, 0.)).collect(),
        mesh_vertices: vec![],
        tmesh_instances: vec![],
        tmesh_geometries: vec![],
        ops: vec![],
    };
    let blends = [
        BlendMode::Alpha,
        BlendMode::Add,
        BlendMode::Multiply,
        BlendMode::Subtract,
        BlendMode::NoEffect,
    ];
    for b in 0..batches {
        let first = b * count / batches;
        let end = (b + 1) * count / batches;
        f.ops.push(DrawOp::Sprite(SpriteRun {
            instance_start: first as u32,
            instance_count: (end - first) as u32,
            texture_handle: 7,
            blend: if batches == 1 {
                BlendMode::Alpha
            } else {
                blends[b % 5]
            },
            camera: if b % 3 == 0 { 255 } else { (b % 2) as u8 },
        }));
    }
    f
}
fn pixel_frames() -> Vec<RenderFrame> {
    let mut out = Vec::new();
    for n in [0, 1, 7, 37, 128] {
        for batches in [1, 5, 11] {
            for phase in [0., 0.33] {
                let mut f = frame(n, batches);
                for (i, s) in f.sprite_instances.iter_mut().enumerate() {
                    *s = sprite(i, phase);
                    s.center[0] = (i % 5) as f32 * 0.25 - 0.5;
                    s.center[1] = (i % 7) as f32 * 0.15 - 0.4;
                    s.size = [0.43, 0.4];
                    s.local_offset = [0.04, -0.03];
                    s.local_offset_rot_sin_cos = [0.3, 0.9539392];
                    s.uv_scale = [1.2, 0.85];
                    s.uv_offset = [-0.12, 0.08];
                }
                out.push(f);
            }
        }
    }
    out
}
struct Runner<F>(F);
impl<F: FnMut() -> bool> ApplicationHandler for Runner<F> {
    fn resumed(&mut self, e: &ActiveEventLoop) {
        e.set_control_flow(ControlFlow::Poll);
    }
    fn window_event(&mut self, e: &ActiveEventLoop, _: WindowId, v: WindowEvent) {
        if matches!(v, WindowEvent::CloseRequested) {
            e.exit();
        }
    }
    fn about_to_wait(&mut self, e: &ActiveEventLoop) {
        if !(self.0)() {
            e.exit();
        }
    }
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |i, d| args.get(i).map_or(d, String::as_str);
    let kind = get(0, "native");
    let task = get(1, "pixels");
    let n: usize = get(2, "2400").parse().unwrap();
    let fps: u64 = get(3, "60").parse().unwrap();
    let count: usize = get(4, "1000").parse().unwrap();
    let batches: usize = get(5, "1").parse().unwrap();
    let pressure = get(6, "no-pressure") == "pressure";
    assert!(
        kind != "preview" || !pressure,
        "the preview uses its own bounded slot policy; compare native no-pressure"
    );
    let vsync = get(7, "immediate") == "vsync";
    let output = std::path::PathBuf::from(get(8, "pixels"));
    let slots: usize = get(9, "2").parse().unwrap();
    let indexed = get(10, "indexed") == "indexed";
    #[cfg(feature = "preview")]
    let staged_pace = std::env::var_os("DEADLIB_METAL_STAGED_PACE").is_some();
    let pixel = task == "pixels";
    let (w, h) = if pixel { (96, 96) } else { (960, 540) };
    let events = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_inner_size(PhysicalSize::new(w, h))
                    .with_visible(true)
                    .with_title("Metal preview A/B"),
            )
            .unwrap(),
    );
    let projection = ProjectionMatrix::from_translation([0.015, -0.02, 0.].into());
    let atlas = atlas();
    let mut base = if kind == "native" {
        let mut s = native::init(
            window.clone(),
            projection,
            vsync,
            PresentModePolicy::Immediate,
            false,
        )
        .unwrap();
        let tex = native::create_texture(&mut s, &atlas, sampler()).unwrap();
        Some((s, Textures(tex)))
    } else {
        None
    };
    #[cfg(feature = "preview")]
    let mut candidate = if kind == "preview" {
        Some(preview_host::Host::new(
            &window, &atlas, projection, w, h, slots, indexed, vsync, pixel,
        ))
    } else {
        None
    };
    #[cfg(not(feature = "preview"))]
    {
        assert_eq!(kind, "native");
        let _ = (slots, indexed);
    }
    let mut allocation = (0u64, 0u64);
    let mut draw = |f: &RenderFrame,
                    capture: bool,
                    deadline: Instant|
     -> (bool, u64, u64, u64, Option<Vec<u8>>) {
        let before = counts();
        let t = Instant::now();
        let r = if let Some((s, tex)) = &mut base {
            if capture {
                native::request_screenshot(s);
            }
            let r = native::draw(s, f, tex, pressure).unwrap();
            let d = ns(t.elapsed());
            (
                r.present_stats.submitted_present_id != 0,
                d,
                u64::from(r.acquire_us) * 1000,
                u64::from(r.gpu_wait_us) * 1000,
                capture.then(|| native::capture_frame(s).unwrap().into_raw()),
            )
        } else {
            #[cfg(feature = "preview")]
            {
                candidate.as_mut().unwrap().draw(f, capture, deadline)
            }
            #[cfg(not(feature = "preview"))]
            {
                let _ = deadline;
                unreachable!()
            }
        };
        if !capture {
            let after = counts();
            allocation.0 += after.0 - before.0;
            allocation.1 += after.1 - before.1;
        }
        r
    };
    if pixel {
        std::fs::create_dir_all(&output).unwrap();
        let frames = pixel_frames();
        let mut i = 0;
        events
            .run_app(&mut Runner(|| {
                if i == frames.len() {
                    return false;
                }
                let r = draw(&frames[i], true, Instant::now() + Duration::from_secs(2));
                assert!(r.0);
                std::fs::write(output.join(format!("{i:03}.rgba")), r.4.unwrap()).unwrap();
                i += 1;
                true
            }))
            .unwrap();
        println!("captures={i}");
    } else {
        let mut f = frame(count, batches);
        let mut d = Vec::with_capacity(n);
        let mut acq = Vec::with_capacity(n);
        let mut waits = Vec::with_capacity(n);
        let mut intervals = Vec::with_capacity(n);
        let mut accepted = 0;
        let mut missed = 0u64;
        let mut over = 0;
        let mut i = 0;
        let mut last = None;
        let mut epoch = None;
        let mut tick = 0u64;
        let mut init_alloc = None;
        #[cfg(feature = "preview")]
        let mut warm_cadence = (staged_pace && fps > 0).then(|| {
            deadlib_render_backend_metal_preview::cadence::Cadence::from_rate(
                Instant::now(),
                fps,
                1,
            )
            .unwrap()
        });
        events
            .run_app(&mut Runner(|| {
                if i == n + 120 {
                    return false;
                }
                if i == 120 {
                    epoch = Some(Instant::now());
                    init_alloc = Some(counts());
                }
                let deadline = if let Some(e) = epoch {
                    if fps > 0 {
                        let floor =
                            (e.elapsed().as_nanos() * u128::from(fps) / 1_000_000_000) as u64;
                        let next = (tick + 1).max(floor + 1);
                        missed += next - tick - 1;
                        tick = next;
                        let t = e + Duration::from_nanos(
                            (u128::from(tick) * 1_000_000_000 / u128::from(fps)) as u64,
                        );
                        #[cfg(feature = "preview")]
                        if staged_pace {
                            deadlib_render_backend_metal_preview::cadence::Cadence::wait(
                                t,
                                Duration::from_micros(600),
                            );
                        }
                        let rem = t.saturating_duration_since(Instant::now());
                        if rem > Duration::from_micros(600) {
                            std::thread::sleep(rem - Duration::from_micros(600));
                        }
                        while Instant::now() < t {
                            std::hint::spin_loop();
                        }
                        t + Duration::from_micros(2000)
                    } else {
                        Instant::now() + Duration::from_millis(250)
                    }
                } else {
                    #[cfg(feature = "preview")]
                    if let Some(warm) = &mut warm_cadence {
                        let target = warm.next(Instant::now()).target;
                        deadlib_render_backend_metal_preview::cadence::Cadence::wait(
                            target,
                            Duration::from_micros(600),
                        );
                    }
                    Instant::now() + Duration::from_secs(2)
                };
                let time = epoch.map_or(0., |e| e.elapsed().as_secs_f32());
                for (j, s) in f.sprite_instances.iter_mut().enumerate() {
                    s.center[1] = ((j / 8) as f32 * 0.073 - time * 0.6).rem_euclid(2.2) - 1.1;
                }
                let r = draw(&f, false, deadline);
                if i >= 120 {
                    d.push(r.1);
                    acq.push(r.2);
                    waits.push(r.3);
                    if fps > 0 && r.1 > 1_000_000_000 / fps {
                        over += 1;
                    }
                    if r.0 {
                        accepted += 1;
                        let now = Instant::now();
                        if let Some(t) = last {
                            intervals.push(ns(now - t));
                        }
                        last = Some(now);
                    }
                }
                i += 1;
                true
            }))
            .unwrap();
        let elapsed = epoch.unwrap().elapsed().as_secs_f64();
        println!(
            "backend={kind} frames={n} accepted={accepted} fps={fps} sprites={count} batches={batches} slots={slots} indexed={indexed} pressure={pressure} vsync={vsync} requests/s={:.2} missed={missed} over={over}",
            accepted as f64 / elapsed
        );
        println!(
            "render allocations including warmup={:?} whole_app_delta={:?}",
            allocation,
            init_alloc.map(|(a, b)| {
                let q = counts();
                (q.0 - a, q.1 - b)
            })
        );
        stats("draw", d);
        stats("acquire", acq);
        stats("wait", waits);
        stats("accepted_interval", intervals);
    }
    if let Some((mut s, tex)) = base {
        native::wait_for_idle(&mut s);
        drop(tex);
        native::cleanup(&mut s);
    }
}
