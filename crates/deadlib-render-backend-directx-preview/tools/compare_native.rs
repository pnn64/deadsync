//! Optional developer comparison. Not a dependency of the preview crate.
use deadlib_render_backend_directx_preview as dx;
use deadlib_render_backend_gl_preview as gl;
use deadlib_render_core::*;
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use dx::{
    Sprite,
    cadence::Cadence,
    waiter::{FrameWaiter, WaitMode},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "workload.rs"]
mod workload;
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
#[path = "benchmark.rs"]
mod benchmark;
use benchmark::*;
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
    use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let get = |i: usize, d: &str| args.get(i).map_or_else(|| d.to_owned(), Clone::clone);
    let backend = get(0, "dx");
    let frames: usize = get(1, "2400").parse().unwrap();
    let fps: u64 = get(2, "240").parse().unwrap();
    let count: usize = get(3, "1000").parse().unwrap();
    let slots: usize = get(4, "2").parse().unwrap();
    let flags = get(5, "auto");
    let sync = get(6, "immediate") == "vsync";
    let capture = args.get(7).filter(|s| s.as_str() != "-");
    let visible = std::env::var_os("DEADLIB_DX_VISIBLE").is_some();
    let el = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        el.create_window(
            Window::default_attributes()
                .with_title("DirectX preview A/B")
                .with_visible(visible)
                .with_inner_size(PhysicalSize::new(960, 540)),
        )
        .unwrap(),
    );
    let size = window.inner_size();
    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
        panic!("HWND")
    };
    let hwnd = raw.hwnd.get() as _;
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
    enum Backend {
        Native(
            deadlib_render::Backend,
            TextureHandleMap<deadlib_render::Texture>,
        ),
        Gl(gl::Renderer),
        DirectX(dx::Renderer),
    }
    let mut state = match backend.as_str() {
        "native" => {
            let mut state = deadlib_render::create_backend(
                BackendType::OpenGL,
                window.clone(),
                ProjectionMatrix::IDENTITY,
                sync,
                PresentModePolicy::Immediate,
                false,
                false,
            )
            .unwrap();
            let tex = state
                .create_texture(
                    &deadlib_image::RgbaImage::from_raw(64, 64, pixels.clone()).unwrap(),
                    SamplerDesc {
                        filter: SamplerFilter::Nearest,
                        wrap: SamplerWrap::Clamp,
                        mipmaps: false,
                    },
                )
                .unwrap();
            let mut textures = TextureHandleMap::default();
            textures.insert(7, tex);
            Backend::Native(state, textures)
        }
        "gl" => {
            let upload = if flags.contains("subdata") {
                gl::UploadMode::SubData
            } else {
                gl::UploadMode::Auto
            };
            let r = unsafe {
                gl::Renderer::new_win32(
                    hwnd,
                    gl::Config {
                        width: size.width,
                        height: size.height,
                        max_sprites: count,
                        slots,
                        vsync: sync,
                        upload,
                        gpu_timing: false,
                    },
                    gl::Atlas {
                        width: 64,
                        height: 64,
                        pixels: &pixels,
                    },
                )
            }
            .unwrap();
            println!(
                "GL preview {} {} {:?}",
                r.version(),
                r.device(),
                r.upload_mode()
            );
            Backend::Gl(r)
        }
        "dx" => {
            let cfg = dx::Config {
                width: size.width,
                height: size.height,
                max_sprites: count,
                slots,
                vsync: sync,
                waitable: !flags.contains("no-waitable"),
                nonblocking: !flags.contains("blocking"),
                tearing: !flags.contains("no-tear"),
                swap_effect: if flags.contains("blit") {
                    dx::SwapEffect::Discard
                } else if flags.contains("sequential") {
                    dx::SwapEffect::FlipSequential
                } else {
                    dx::SwapEffect::Auto
                },
                max_frame_latency: if flags.contains("latency2") { 2 } else { 1 },
                buffers: if flags.contains("buffers3") { 3 } else { 2 },
                geometry: if flags.contains("strip") {
                    dx::Geometry::Strip
                } else {
                    dx::Geometry::Indexed
                },
                upload: if flags.contains("update") {
                    dx::UploadMode::Update
                } else if flags.contains("no-overwrite") {
                    dx::UploadMode::NoOverwrite
                } else {
                    dx::UploadMode::Discard
                },
                fence: if flags.contains("native-fence") {
                    dx::FenceMode::Native
                } else if flags.contains("auto-fence") {
                    dx::FenceMode::Auto
                } else {
                    dx::FenceMode::EventQuery
                },
                max_feature_level: if flags.contains("fl10") {
                    0xa000
                } else {
                    0xb100
                },
                ..Default::default()
            };
            let r = unsafe {
                dx::Renderer::new_win32(
                    hwnd,
                    cfg,
                    &dx::Atlas {
                        width: 64,
                        height: 64,
                        pixels: &pixels,
                    },
                )
            }
            .unwrap();
            println!("DX {} {:?} config={:?}", r.device(), r.capabilities(), cfg);
            Backend::DirectX(r)
        }
        _ => panic!("backend"),
    };
    fn gl_sprites(s: &[Sprite]) -> &[gl::Sprite] {
        const _: () = {
            assert!(
                size_of::<Sprite>() == size_of::<gl::Sprite>()
                    && align_of::<Sprite>() == align_of::<gl::Sprite>()
            );
            assert!(
                std::mem::offset_of!(Sprite, center) == std::mem::offset_of!(gl::Sprite, center)
            );
            assert!(std::mem::offset_of!(Sprite, size) == std::mem::offset_of!(gl::Sprite, size));
            assert!(std::mem::offset_of!(Sprite, uv) == std::mem::offset_of!(gl::Sprite, uv));
            assert!(std::mem::offset_of!(Sprite, tint) == std::mem::offset_of!(gl::Sprite, tint));
        };
        // Both repr(C) initialized float-only records have the checked layout.
        unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
    }
    let mut render =
        |elapsed: f32, deadline: Instant, capture: bool| -> (Sample, Option<Vec<u8>>) {
            workload::scene(&mut sprites, elapsed);
            match &mut state {
                Backend::Native(r, tex) => {
                    for (dst, src) in frame.sprite_instances.iter_mut().zip(&sprites) {
                        *dst = convert(src);
                    }
                    if capture {
                        r.request_screenshot();
                    }
                    let start = Instant::now();
                    let d = r.draw(&frame, tex, false).unwrap();
                    (
                        Sample {
                            accepted: !d.present_deferred,
                            draw: ns(start.elapsed()),
                            wait: u64::from(d.gpu_wait_us) * 1000,
                            upload: u64::from(d.backend_upload_us) * 1000,
                            record: u64::from(d.backend_record_us) * 1000,
                            present: u64::from(d.present_us) * 1000,
                            ..Default::default()
                        },
                        capture.then(|| r.capture_frame().unwrap().into_raw()),
                    )
                }
                Backend::Gl(r) => {
                    let start = Instant::now();
                    let out = r.draw(gl_sprites(&sprites), deadline, capture).unwrap();
                    let draw = ns(start.elapsed());
                    match out {
                        gl::FrameOutcome::Presented(v) => (
                            Sample {
                                accepted: true,
                                draw,
                                wait: v.wait_ns,
                                upload: v.upload_ns,
                                record: v.record_ns,
                                present: v.present_ns,
                                gpu: v.retired_gpu_ns,
                                ..Default::default()
                            },
                            capture.then(|| r.take_capture().unwrap()),
                        ),
                        gl::FrameOutcome::Deferred { wait_ns, .. } => (
                            Sample {
                                draw,
                                wait: wait_ns,
                                reason: 2,
                                ..Default::default()
                            },
                            None,
                        ),
                    }
                }
                Backend::DirectX(r) => {
                    let start = Instant::now();
                    let out = r.draw(&sprites, deadline, capture).unwrap();
                    let s = dx_sample(out, ns(start.elapsed()));
                    let image = (s.accepted && capture).then(|| r.take_capture().unwrap());
                    (s, image)
                }
            }
        };
    if let Some(path) = capture {
        let end = Instant::now() + Duration::from_secs(3);
        // Pump the same event loop so the window can become presentable.
        el.run_app(&mut Runner(|| {
            let (s, image) = render(0.125, end, true);
            if s.accepted {
                std::fs::write(path, image.unwrap()).unwrap();
                false
            } else {
                assert!(Instant::now() < end, "capture never accepted");
                true
            }
        }))
        .unwrap();
        return;
    }
    let mut waiter = FrameWaiter::new(WaitMode::Reusable);
    let spin = Duration::from_micros(500);
    let budget = Duration::from_micros(2000);
    let mut warm = Cadence::new(Instant::now(), 240_000).unwrap();
    let mut done = 0usize;
    let mut epoch = None;
    let mut cadence = None;
    let mut metrics = Metrics::new(frames);
    el.run_app(&mut Runner(|| {
        if done == frames + 240 {
            return false;
        }
        if done < 240 {
            let t = warm.next(Instant::now());
            waiter.wait(t.target, spin);
            let _ = render(0.125, Instant::now() + budget, false);
        } else {
            if done == 240 {
                let now = Instant::now();
                epoch = Some(now);
                cadence = Cadence::new(now, fps * 1000);
            }
            let deadline = if let Some(c) = &mut cadence {
                let t = c.next(Instant::now());
                metrics.missed += t.missed_ticks;
                metrics.wakes.push(ns(waiter.wait(t.target, spin)));
                t.target + budget
            } else {
                Instant::now() + budget
            };
            let s = metrics
                .measure(|| render(epoch.unwrap().elapsed().as_secs_f32(), deadline, false).0);
            metrics.push(s, Instant::now());
        }
        done += 1;
        true
    }))
    .unwrap();
    let elapsed = epoch.unwrap().elapsed();
    println!(
        "backend={backend} flags={flags} fps={fps} vsync={sync} visible={visible} sprites={count} slots={slots} extent={}x{}",
        size.width, size.height
    );
    metrics.report(elapsed);
    match &mut state {
        Backend::Native(s, textures) => {
            s.dispose_textures(textures);
            s.cleanup();
        }
        Backend::Gl(s) => s.wait_idle().unwrap(),
        Backend::DirectX(s) => {
            println!("DXGI counters {:?}", s.presentation_stats());
            s.wait_idle().unwrap();
        }
    }
}
