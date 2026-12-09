//! Optional developer comparison. Not a dependency of the preview crate.
use deadlib_render_backend_gl as native;
#[cfg(feature = "preview")]
use deadlib_render_backend_gl_preview as preview;
use deadlib_render_backend_gl_preview::{Sprite, cadence::Cadence};
use deadlib_render_core::*;
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "workload.rs"]
mod workload;
struct Texture(native::Texture);
impl native::TextureLookup for Texture {
    fn opengl_texture(&self, handle: TextureHandle) -> Option<&native::Texture> {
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
struct Runner<F>(F);
impl<F: FnMut() -> bool> ApplicationHandler for Runner<F> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        el.set_control_flow(ControlFlow::Poll);
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            el.exit();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if !(self.0)() {
            el.exit();
        }
    }
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |i: usize, d| args.get(i).map_or(d, String::as_str);
    let backend = get(0, "native");
    let frames: usize = get(1, "3000").parse().unwrap();
    let fps: u64 = get(2, "240").parse().unwrap();
    let slots: usize = get(3, "2").parse().unwrap();
    let count: usize = get(4, "1000").parse().unwrap();
    let upload = get(5, "auto");
    let pressure = get(6, "pressure") == "pressure";
    let vsync = get(7, "immediate") == "vsync";
    let capture = args.get(8).filter(|s| s.as_str() != "-");
    let visible = std::env::var_os("DEADLIB_GL_VISIBLE").is_some();
    let size = PhysicalSize::new(960, 540);
    let el = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        el.create_window(
            Window::default_attributes()
                .with_title("OpenGL preview A/B")
                .with_visible(visible)
                .with_inner_size(size),
        )
        .unwrap(),
    );
    let size = window.inner_size();
    let pixels = workload::atlas();
    let mut sprites = vec![Sprite::default(); count];
    let mut frame = RenderFrame {
        clear_color: [0., 0., 0., 1.],
        render_targets: vec![],
        cameras: vec![],
        sprite_instances: vec![convert(&Sprite::default()); count],
        mesh_vertices: vec![],
        tmesh_instances: vec![],
        tmesh_geometries: vec![],
        ops: vec![DrawOp::Sprite(SpriteRun {
            instance_start: 0,
            instance_count: count as u32,
            blend: BlendMode::Alpha,
            texture_handle: 7,
            camera: 0,
        })],
    };
    #[allow(unused_assignments)]
    let mut baseline = None;
    #[cfg(feature = "preview")]
    let mut candidate = None;
    if backend == "native" {
        let state = native::init(
            Arc::clone(&window),
            ProjectionMatrix::IDENTITY,
            vsync,
            false,
            false,
        )
        .unwrap();
        let texture = native::create_texture(
            &state,
            &deadlib_image::RgbaImage::from_raw(64, 64, pixels.clone()).unwrap(),
            SamplerDesc {
                filter: SamplerFilter::Nearest,
                wrap: SamplerWrap::Clamp,
                mipmaps: false,
            },
        )
        .unwrap();
        baseline = Some((state, Texture(texture)));
    } else {
        #[cfg(not(feature = "preview"))]
        {
            panic!("build with --features preview");
        }
        #[cfg(feature = "preview")]
        {
            use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
                panic!("Win32 window required")
            };
            let mode = match upload {
                "auto" => preview::UploadMode::Auto,
                "persistent" => preview::UploadMode::Persistent,
                "subdata" => preview::UploadMode::SubData,
                "orphan" => preview::UploadMode::Orphan,
                "mapped" => preview::UploadMode::Mapped,
                _ => panic!("upload mode"),
            };
            let renderer = unsafe {
                preview::Renderer::new_win32(
                    raw.hwnd.get() as _,
                    preview::Config {
                        width: size.width,
                        height: size.height,
                        max_sprites: count,
                        slots,
                        vsync,
                        upload: mode,
                        gpu_timing: false,
                    },
                    preview::Atlas {
                        width: 64,
                        height: 64,
                        pixels: &pixels,
                    },
                )
            }
            .unwrap();
            println!(
                "preview GL={} device={} upload={:?}",
                renderer.version(),
                renderer.device(),
                renderer.upload_mode()
            );
            candidate = Some(renderer);
        }
    }
    let mut render = |elapsed: f32,
                      deadline: Instant,
                      capture: bool|
     -> (bool, u64, u64, u64, Option<Vec<u8>>) {
        workload::scene(&mut sprites, elapsed);
        if let Some((state, texture)) = &mut baseline {
            for (dst, src) in frame.sprite_instances.iter_mut().zip(&sprites) {
                *dst = convert(src);
            }
            if capture {
                native::request_screenshot(state);
            }
            let start = Instant::now();
            let r = native::draw(state, &frame, texture, pressure).unwrap();
            let draw = ns(start.elapsed());
            let image = capture.then(|| native::capture_frame(state).unwrap().into_raw());
            (
                true,
                draw,
                r.gpu_wait_us as u64 * 1000,
                r.present_us as u64 * 1000,
                image,
            )
        } else {
            #[cfg(feature = "preview")]
            {
                let state = candidate.as_mut().unwrap();
                let start = Instant::now();
                let r = state.draw(&sprites, deadline, capture).unwrap();
                let draw = ns(start.elapsed());
                match r {
                    preview::FrameOutcome::Presented(report) => (
                        true,
                        draw,
                        report.wait_ns,
                        report.present_ns,
                        capture.then(|| state.take_capture().unwrap()),
                    ),
                    preview::FrameOutcome::Deferred { wait_ns, .. } => {
                        (false, draw, wait_ns, 0, None)
                    }
                }
            }
            #[cfg(not(feature = "preview"))]
            {
                let _ = deadline;
                unreachable!()
            }
        }
    };
    if let Some(path) = capture {
        let (_, _, _, _, image) = render(0.125, Instant::now() + Duration::from_secs(2), true);
        std::fs::write(path, image.unwrap()).unwrap();
        return;
    }
    for _ in 0..120 {
        let _ = render(0.125, Instant::now() + Duration::from_secs(2), false);
    }
    let epoch = Instant::now();
    let mut cadence = Cadence::new(epoch, fps * 1000);
    let (mut draws, mut intervals, mut wakes, mut waits, mut presents) = (
        Vec::with_capacity(frames),
        Vec::with_capacity(frames),
        Vec::with_capacity(frames),
        Vec::with_capacity(frames),
        Vec::with_capacity(frames),
    );
    let (mut missed, mut over, mut accepted) = (0u64, 0usize, 0usize);
    let mut last = None::<Instant>;
    let mut done = 0usize;
    let mut step = || {
        if done >= frames {
            return false;
        }
        let deadline = if let Some(c) = cadence.as_mut() {
            let tick = c.next(Instant::now());
            missed += tick.missed_ticks;
            wakes.push(ns(Cadence::wait(tick.target, Duration::from_micros(800))));
            tick.target + Duration::from_micros(1200)
        } else {
            Instant::now() + Duration::from_millis(250)
        };
        let (ok, d, w, p, _) = render(epoch.elapsed().as_secs_f32(), deadline, false);
        let now = Instant::now();
        draws.push(d);
        waits.push(w);
        over += usize::from(fps != 0 && d > 1_000_000_000 / fps);
        if ok {
            accepted += 1;
            presents.push(p);
            if let Some(prev) = last {
                intervals.push(ns(now - prev));
            }
            last = Some(now);
        }
        done += 1;
        done < frames
    };
    if visible {
        el.run_app(&mut Runner(step)).unwrap();
    } else {
        while step() {}
    }

    println!(
        "backend={backend} upload={upload} pressure={pressure} vsync={vsync} visible={visible} slots={slots} extent={}x{} sprites={count} accepted={accepted}/{frames} requests/s={:.2} missed={missed} draws_over_period={over}",
        size.width,
        size.height,
        accepted as f64 / epoch.elapsed().as_secs_f64()
    );
    stats("draw", &mut draws);
    stats("accepted interval", &mut intervals);
    stats("wake lateness", &mut wakes);
    stats("wait", &mut waits);
    stats("present", &mut presents);
    if let Some((mut state, texture)) = baseline {
        native::delete_texture(&state, &texture.0);
        native::cleanup(&mut state);
    }
}
