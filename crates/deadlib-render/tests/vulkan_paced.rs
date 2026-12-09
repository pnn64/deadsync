#![cfg(all(
    any(target_os = "windows", target_os = "linux"),
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]

//! Application facade parity against preserved pre-removal reference test executables.
use deadlib_image::RgbaImage;
use deadlib_render::{Backend, Texture, create_backend};
use deadlib_render_core::*;
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use std::{sync::Arc, time::Instant};

#[path = "../../../tests/support/vulkan_scene.rs"]
#[allow(dead_code)]
mod fixture;

fn selected_backend() -> BackendType {
    if std::env::var_os("DEADLIB_VULKAN_PREVIEW").is_some() {
        BackendType::VulkanPreview
    } else {
        BackendType::Vulkan
    }
}
fn selected_validation() -> bool {
    selected_backend() == BackendType::Vulkan
        || std::env::var_os("DEADLIB_VULKAN_PREVIEW_VALIDATE").is_some()
}
type Assets = TextureHandleMap<Texture>;
fn video_rgba(frame: &fixture::VideoFrame) -> RgbaImage {
    let [w, h] = frame.rgba_extent();
    RgbaImage::from_raw(w, h, frame.rgba_pixels().to_vec()).unwrap()
}
fn install(backend: &mut Backend, assets: &mut Assets, handle: TextureHandle, texture: Texture) {
    if let Some(old) = assets.insert(handle, texture) {
        backend.retire_texture(old);
    }
}
fn create_assets(
    backend: &mut Backend,
    assets: &mut Assets,
    rgba: &RgbaImage,
    yuv: Yuv420Upload<'_>,
) {
    let texture = backend
        .create_texture(rgba, SamplerDesc::default())
        .unwrap();
    assert!(!Backend::texture_is_yuv420(&texture));
    install(backend, assets, 7, texture);
    let texture = backend
        .create_yuv420_texture(yuv, SamplerDesc::default())
        .unwrap();
    assert!(Backend::texture_is_yuv420(&texture));
    install(backend, assets, 8, texture);
}
fn update(backend: &mut Backend, assets: &mut Assets, rgba: &RgbaImage, yuv: Yuv420Upload<'_>) {
    backend
        .update_texture(assets.get_mut(&7).unwrap(), rgba)
        .unwrap();
    backend
        .update_yuv420_texture(assets.get_mut(&8).unwrap(), yuv)
        .unwrap();
}
fn capture(backend: &mut Backend, frame: &RenderFrame, assets: &Assets) -> RgbaImage {
    backend.request_screenshot();
    let stats = backend.draw(frame, assets, false).unwrap();
    assert_ne!(stats.present_stats.submitted_present_id, 0);
    assert_eq!(
        stats.present_stats.completed_present_id,
        stats.present_stats.submitted_present_id
    );
    #[cfg(target_os = "windows")]
    assert_eq!(stats.present_stats.host_clock, ClockDomainTrace::Qpc);
    #[cfg(target_os = "linux")]
    {
        assert_eq!(stats.present_stats.host_clock, ClockDomainTrace::Unknown);
        assert_eq!(stats.present_stats.host_present_ns, 0);
        assert_eq!(stats.present_stats.actual_interval_ns, 0);
        assert_eq!(stats.present_stats.refresh_ns, 0);
    }
    backend.capture_frame().unwrap()
}
fn report_pixel(index: usize, image: &RgbaImage) {
    let hash = fixture::pixel_hash(image.as_raw());
    if let Some(path) = std::env::var_os("DEADLIB_NATIVE_SCENE_CAPTURE_DIR") {
        std::fs::write(
            std::path::PathBuf::from(path).join(format!("{index:04}.rgba")),
            image.as_raw(),
        )
        .unwrap();
    }
    println!(
        "app-pixels {index} {hash:016x} {}x{}",
        image.width(),
        image.height()
    );
}

#[test]
fn retired_config_aliases_select_native_renderers() {
    assert_eq!("Vulkan".parse(), Ok(BackendType::Vulkan));
    assert_eq!("Vulkan (wgpu)".parse(), Ok(BackendType::Vulkan));
    assert_eq!("Vulkan (paced)".parse(), Ok(BackendType::Vulkan));
    assert_eq!(BackendType::Vulkan.to_string(), "Vulkan");
    assert_eq!("Vulkan (Preview)".parse(), Ok(BackendType::VulkanPreview));
    assert_eq!(BackendType::VulkanPreview.to_string(), "Vulkan (Preview)");
    assert_eq!("OpenGL (wgpu)".parse(), Ok(BackendType::OpenGL));
    assert_eq!(
        "DirectX".parse(),
        Ok(BackendType::preferred_directx_preview())
    );
}

#[test]
#[ignore = "requires native Vulkan; measures cold facade adapter/device initialization"]
fn preview_adapter_initialization() {
    let events = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let start = Instant::now();
    let mut backend = create_backend(
        selected_backend(),
        window,
        ProjectionMatrix::IDENTITY,
        false,
        PresentModePolicy::Mailbox,
        false,
        true,
    )
    .unwrap();
    let init_us = start.elapsed().as_micros();
    let mut assets = Assets::default();
    let rgba = RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap();
    create_assets(&mut backend, &mut assets, &rgba, fixture::yuv_upload());
    let frame = fixture::interleaved_frame(BlendMode::Alpha, true, false, false);
    let image = capture(&mut backend, &frame, &assets);
    let digest = fixture::pixel_hash(image.as_raw());
    backend.dispose_textures(&mut assets);
    backend.cleanup();
    println!("adapter-init init_us={init_us} pixels={digest:016x}");
}

#[test]
#[ignore = "requires a native Vulkan graphics device and window"]
fn preview_application_pixels() {
    let loop_ = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        loop_
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let projection = ProjectionMatrix::from_translation([0.09, -0.07, 0.0].into());
    let mut backend = create_backend(
        selected_backend(),
        Arc::clone(&window),
        projection,
        false,
        PresentModePolicy::Immediate,
        selected_validation(),
        true,
    )
    .unwrap();
    let mut assets = Assets::default();
    let rgba = RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap();
    // Exercise real create/update/retire calls before any surface submission.
    backend.resize(0, 0);
    create_assets(&mut backend, &mut assets, &rgba, fixture::yuv_upload());
    let replaced = backend
        .create_texture(&rgba, SamplerDesc::default())
        .unwrap();
    install(&mut backend, &mut assets, 7, replaced);
    let main = fixture::interleaved_frame(BlendMode::Alpha, true, false, false);
    assert_eq!(
        backend
            .draw(&main, &assets, false)
            .unwrap()
            .present_stats
            .submitted_present_id,
        0
    );
    backend.resize(96, 96);
    let mut index = 0;
    for frame in fixture::pixel_matrix()
        .into_iter()
        .chain(fixture::aft_matrix())
    {
        report_pixel(index, &capture(&mut backend, &frame, &assets));
        index += 1;
    }
    // Replace the asset allocation, not merely its contents. Old assets may
    // still be referenced by pending writes or earlier submissions.
    let [v0, v1] = fixture::video_frames();
    let videos = [v0, v1, fixture::VideoFrame::new(6, 2, 2)];
    let rgba = videos.each_ref().map(video_rgba);
    create_assets(&mut backend, &mut assets, &rgba[0], videos[0].upload());
    let frames = [main.clone(), fixture::offscreen(main)];
    for (aft, stream) in fixture::VIDEO_CASES.into_iter().cycle().take(24) {
        for &i in stream {
            update(&mut backend, &mut assets, &rgba[i], videos[i].upload());
        }
        report_pixel(
            index,
            &capture(&mut backend, &frames[aft as usize], &assets),
        );
        index += 1;
    }
    // Stage writes while minimized; a screenshot request survives a skipped
    // drawable and captures the first resumed frame.
    backend.resize(0, 0);
    update(&mut backend, &mut assets, &rgba[1], videos[1].upload());
    let replacement = backend
        .create_texture(&rgba[0], SamplerDesc::default())
        .unwrap();
    install(&mut backend, &mut assets, 7, replacement);
    backend.request_screenshot();
    assert_eq!(
        backend
            .draw(&frames[0], &assets, false)
            .unwrap()
            .present_stats
            .submitted_present_id,
        0
    );
    backend.resize(96, 96);
    let stats = backend.draw(&frames[0], &assets, false).unwrap();
    assert_ne!(stats.present_stats.submitted_present_id, 0);
    report_pixel(index, &backend.capture_frame().unwrap());
    index += 1;
    // Fallback projection and live surface resizing must preserve assets.
    backend.set_default_projection(ProjectionMatrix::from_translation([-0.1, 0.15, 0.0].into()));
    let _ = window.request_inner_size(PhysicalSize::new(101, 79));
    let size = window.inner_size();
    backend.resize(size.width, size.height);
    backend.set_present_config(true, PresentModePolicy::Mailbox);
    report_pixel(index, &capture(&mut backend, &frames[1], &assets));
    index += 1;
    // Multiple in-flight asset replacements followed by actual readback.
    backend.set_present_config(false, PresentModePolicy::Mailbox);
    for i in 0..128 {
        let replacement = backend
            .create_texture(&rgba[i % 2], SamplerDesc::default())
            .unwrap();
        install(&mut backend, &mut assets, 7, replacement);
        backend
            .update_yuv420_texture(assets.get_mut(&8).unwrap(), videos[i % 2].upload())
            .unwrap();
        assert_ne!(
            backend
                .draw(&frames[i % 2], &assets, false)
                .unwrap()
                .present_stats
                .submitted_present_id,
            0
        );
    }
    report_pixel(index, &capture(&mut backend, &frames[1], &assets));
    assert_eq!(index + 1, 627);
    backend.dispose_textures(&mut assets);
    backend.cleanup();
}

#[test]
#[ignore = "requires native Vulkan and a visible window; release timing only"]
fn preview_application_pacing() {
    const CASES: [(bool, PresentModePolicy, bool); 4] = [
        (false, PresentModePolicy::Mailbox, false),
        (false, PresentModePolicy::Mailbox, true),
        (false, PresentModePolicy::Immediate, false),
        (true, PresentModePolicy::Mailbox, false),
    ];
    const WARMUP: usize = 48;
    struct Sample {
        interval: u64,
        draw: u64,
        stats: DrawStats,
    }
    struct App {
        backend: Option<Backend>,
        assets: Assets,
        frame: RenderFrame,
        video: Option<[(fixture::VideoFrame, RgbaImage); 2]>,
        count: usize,
        case: usize,
        warmup: usize,
        frame_index: usize,
        previous: Option<Instant>,
        samples: Vec<Sample>,
        ran: bool,
    }
    fn report(label: &str, samples: &[Sample], f: impl Fn(&Sample) -> u64) {
        let mut values: Vec<_> = samples.iter().map(f).collect();
        values.sort_unstable();
        let percentile = |p: usize| values[(values.len() * p).div_ceil(100) - 1];
        println!(
            "app-pacing {label} p50={} p95={} p99={} max={}",
            percentile(50),
            percentile(95),
            percentile(99),
            values[values.len() - 1]
        );
    }
    impl ApplicationHandler for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.backend.is_some() {
                return;
            }
            let window = Arc::new(
                event_loop
                    .create_window(
                        Window::default_attributes()
                            .with_visible(true)
                            .with_title("DeadSync Vulkan application reference")
                            .with_inner_size(PhysicalSize::new(960, 540)),
                    )
                    .unwrap(),
            );
            let (vsync, policy, _) = CASES[0];
            let mut backend = create_backend(
                selected_backend(),
                window,
                ProjectionMatrix::IDENTITY,
                vsync,
                policy,
                false,
                true,
            )
            .unwrap();
            let rgba = RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap();
            let (rgba, yuv) = match &self.video {
                Some(video) => (&video[0].1, video[0].0.upload()),
                None => (&rgba, fixture::yuv_upload()),
            };
            create_assets(&mut backend, &mut self.assets, rgba, yuv);
            self.backend = Some(backend);
            event_loop.set_control_flow(ControlFlow::Poll);
        }
        fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
            if matches!(event, WindowEvent::CloseRequested) {
                event_loop.exit();
            }
        }
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            let Some(backend) = self.backend.as_mut() else {
                return;
            };
            let (vsync, policy, pressure) = CASES[self.case];
            let started = Instant::now();
            let interval = self
                .previous
                .replace(started)
                .map_or(0, |last| started.duration_since(last).as_nanos() as u64);
            if let Some(video) = &self.video {
                let (frame, rgba) = &video[self.frame_index % 2];
                update(backend, &mut self.assets, rgba, frame.upload());
            }
            let stats = backend.draw(&self.frame, &self.assets, pressure).unwrap();
            let draw = started.elapsed().as_nanos() as u64;
            self.frame_index += 1;
            assert_ne!(
                stats.present_stats.submitted_present_id, 0,
                "benchmark must submit every attempted frame"
            );
            if self.warmup != 0 {
                self.warmup -= 1;
                return;
            }
            self.samples.push(Sample {
                interval,
                draw,
                stats,
            });
            if self.samples.len() < self.count {
                return;
            }
            let image = capture(backend, &self.frame, &self.assets);
            let vertices = self
                .samples
                .iter()
                .map(|s| u64::from(s.stats.vertices))
                .sum::<u64>();
            let hash = fixture::pixel_hash(image.as_raw());
            assert_eq!((image.width(), image.height()), (960, 540));
            println!(
                "app-pacing case vsync={vsync} policy={policy:?} pressure={pressure} samples={} presented={} vertices={vertices} pixels={hash:016x}",
                self.count, self.count
            );
            report("interval_ns", &self.samples, |s| s.interval);
            report("draw_ns", &self.samples, |s| s.draw);
            report("acquire_us", &self.samples, |s| {
                u64::from(s.stats.acquire_us)
            });
            report("submit_us", &self.samples, |s| u64::from(s.stats.submit_us));
            report("present_us", &self.samples, |s| {
                u64::from(s.stats.present_us)
            });
            report("wait_us", &self.samples, |s| u64::from(s.stats.gpu_wait_us));
            self.case += 1;
            if self.case == CASES.len() {
                assert_eq!(self.frame_index, CASES.len() * (WARMUP + self.count));
                backend.dispose_textures(&mut self.assets);
                backend.cleanup();
                self.ran = true;
                event_loop.exit();
            } else {
                let (vsync, policy, _) = CASES[self.case];
                backend.set_present_config(vsync, policy);
                self.samples.clear();
                self.previous = None;
                self.warmup = WARMUP;
            }
        }
    }
    let count = std::env::var("DEADLIB_WGPU_PACING_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024usize)
        .max(100);
    let mut app = App {
        backend: None,
        assets: Assets::default(),
        frame: fixture::offscreen(fixture::interleaved_frame(
            BlendMode::Alpha,
            true,
            false,
            true,
        )),
        video: std::env::var_os("DEADLIB_WGPU_PACING_VIDEO")
            .is_some()
            .then(|| {
                fixture::video_frames().map(|frame| {
                    let rgba = video_rgba(&frame);
                    (frame, rgba)
                })
            }),
        count,
        case: 0,
        warmup: WARMUP,
        frame_index: 0,
        previous: None,
        samples: Vec::with_capacity(count),
        ran: false,
    };
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    event_loop.run_app(&mut app).unwrap();
    assert!(app.ran);
}

// Load a realistic burst of small note/UI/animation assets, keep them all
// resident, then replace subsets while the preceding frame is in flight.
// The pressure workload measures the real facade, including upload and
// completion; screenshot comparison is outside the timing boundary.
#[test]
#[ignore = "requires native Vulkan; measures asset loading and replacement"]
fn preview_asset_pressure() {
    const RGBA: usize = 1536;
    const YUV: usize = 64;
    const TOTAL: usize = RGBA + YUV;
    const REPLACE: usize = 128;
    const ROUNDS: usize = 8;
    let events = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(640, 360)),
            )
            .unwrap(),
    );
    let mut backend = create_backend(
        selected_backend(),
        window,
        ProjectionMatrix::IDENTITY,
        false,
        PresentModePolicy::Immediate,
        false,
        true,
    )
    .unwrap();
    let mut assets = Assets::default();
    assets.reserve(TOTAL + 1);
    let images = [(32, 32), (64, 64), (128, 64), (256, 256)].map(|(w, h)| {
        RgbaImage::from_fn(w, h, |x, y| {
            deadlib_image::Rgba([
                (x * 13 + y * 7) as u8,
                (x * 3 + y * 17) as u8,
                (x * 5 + y * 11) as u8,
                255,
            ])
        })
    });
    let video = fixture::VideoFrame::new(64, 48, 0);
    let mut frame = fixture::interleaved_frame(BlendMode::Alpha, false, false, false);
    frame.cameras.clear();
    frame.sprite_instances.clear();
    frame.mesh_vertices.clear();
    frame.tmesh_instances.clear();
    frame.tmesh_geometries.clear();
    frame.ops.clear();
    frame.sprite_instances.reserve(TOTAL);
    frame.ops.reserve(TOTAL);
    for i in 0..TOTAL {
        let columns = 50;
        let rows = TOTAL.div_ceil(columns);
        frame.sprite_instances.push(SpriteInstanceRaw {
            center: [
                -1.0 + (i % columns) as f32 * 2.0 / columns as f32 + 1.0 / columns as f32,
                -1.0 + (i / columns) as f32 * 2.0 / rows as f32 + 1.0 / rows as f32,
                0.0,
                1.0,
            ],
            size: [2.0 / columns as f32, 2.0 / rows as f32],
            rot_sin_cos: [0.0, 1.0],
            tint: [1.0; 4],
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            local_offset: [0.0; 2],
            local_offset_rot_sin_cos: [0.0, 1.0],
            edge_fade: [0.0; 4],
            texture_mask: 0.0,
        });
        frame.ops.push(DrawOp::Sprite(SpriteRun {
            instance_start: i as u32,
            instance_count: 1,
            texture_handle: (i + 1) as u64,
            blend: BlendMode::Alpha,
            camera: 0,
        }));
    }
    let started = Instant::now();
    for i in 0..RGBA {
        let tex = backend
            .create_texture(&images[i % images.len()], SamplerDesc::default())
            .unwrap();
        assets.insert((i + 1) as u64, tex);
    }
    for i in 0..YUV {
        let tex = backend
            .create_yuv420_texture(video.upload(), SamplerDesc::default())
            .unwrap();
        assets.insert((RGBA + i + 1) as u64, tex);
    }
    let create_us = started.elapsed().as_micros();
    let stats = backend.draw(&frame, &assets, false).unwrap();
    assert_eq!(stats.vertices, TOTAL as u32 * 4);
    backend.wait_for_idle();
    let load_us = started.elapsed().as_micros();
    let started = Instant::now();
    for round in 0..ROUNDS {
        for i in 0..REPLACE {
            let index = (round * REPLACE + i) % RGBA;
            let tex = backend
                .create_texture(
                    &images[(index + round + 1) % images.len()],
                    SamplerDesc::default(),
                )
                .unwrap();
            install(&mut backend, &mut assets, (index + 1) as u64, tex);
        }
        assert_eq!(
            backend.draw(&frame, &assets, false).unwrap().vertices,
            TOTAL as u32 * 4
        );
    }
    backend.wait_for_idle();
    let replace_us = started.elapsed().as_micros();
    let image = capture(&mut backend, &frame, &assets);
    let digest = fixture::pixel_hash(image.as_raw());
    let started = Instant::now();
    backend.dispose_textures(&mut assets);
    backend.cleanup();
    let dispose_us = started.elapsed().as_micros();
    println!(
        "asset-pressure assets={TOTAL} replacements={} create_us={create_us} load_us={load_us} replace_us={replace_us} dispose_us={dispose_us} pixels={digest:016x}",
        REPLACE * ROUNDS
    );
}
