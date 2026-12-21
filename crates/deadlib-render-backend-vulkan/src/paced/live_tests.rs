use super::{
    clear::{NativeClear, Stats},
    context::{Context, reset_validation_errors, validation_errors},
    textures::{PixelData, TextureUpdate, TextureUpload},
};
use crate::vk;
use deadlib_render_core::{BlendMode, PresentModePolicy, RenderFrame, SamplerDesc};
use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use std::{sync::Arc, time::Instant};

#[path = "../../../../tests/support/vulkan_scene.rs"]
#[allow(dead_code)]
mod scene_fixture;

fn configure_scene(
    renderer: &mut NativeClear,
    size: vk::Extent2D,
    vsync: bool,
    policy: PresentModePolicy,
) {
    configure_scene_assets(renderer, size, vsync, policy, None);
}
fn configure_scene_assets(
    renderer: &mut NativeClear,
    size: vk::Extent2D,
    vsync: bool,
    policy: PresentModePolicy,
    video: Option<&scene_fixture::VideoFrame>,
) {
    let rgba = scene_fixture::rgba_pixels();
    let uploads = [
        TextureUpload {
            handle: 7,
            sampler: SamplerDesc::default(),
            data: PixelData::Rgba {
                extent: vk::Extent2D {
                    width: 4,
                    height: 4,
                },
                pixels: video.map_or(&rgba, |frame| &frame.rgba),
            },
        },
        TextureUpload {
            handle: 8,
            sampler: SamplerDesc::default(),
            data: PixelData::Yuv(match video {
                Some(frame) => frame.upload(),
                None => scene_fixture::yuv_upload(),
            }),
        },
    ];
    renderer
        .configure_scene(size, vsync, policy, &uploads)
        .unwrap();
}
fn video_updates(video: &scene_fixture::VideoFrame) -> [TextureUpdate<'_>; 2] {
    let [width, height] = video.rgba_extent();
    [
        TextureUpdate {
            handle: 7,
            data: PixelData::Rgba {
                extent: vk::Extent2D { width, height },
                pixels: video.rgba_pixels(),
            },
        },
        TextureUpdate {
            handle: 8,
            data: PixelData::Yuv(video.upload()),
        },
    ]
}

fn draw(
    renderer: &mut NativeClear,
    scene: Option<&RenderFrame>,
    pressure: bool,
    capture: bool,
    split: bool,
    offscreen: bool,
    video: Option<&scene_fixture::VideoFrame>,
) -> super::context::Result<(Stats, Option<(u64, [u8; 4])>)> {
    match scene {
        Some(frame) if video.is_some() => renderer.draw_scene_updates(
            frame,
            &video_updates(video.unwrap()),
            pressure,
            capture,
            split,
            offscreen,
        ),
        Some(frame) => renderer.draw_scene(frame, pressure, capture, split, offscreen),
        None => renderer.draw(pressure, capture, split, offscreen),
    }
}

const CASES: [(bool, PresentModePolicy, bool); 4] = [
    (false, PresentModePolicy::Mailbox, false),
    (false, PresentModePolicy::Mailbox, true),
    (false, PresentModePolicy::Immediate, false),
    (true, PresentModePolicy::Mailbox, false),
];
const WARMUP: usize = 48;
struct Sample {
    interval_ns: u64,
    draw_ns: u64,
    stats: Stats,
}
fn report(label: &str, values: &[Sample], f: impl Fn(&Sample) -> u64) {
    let mut values: Vec<_> = values.iter().map(f).collect();
    values.sort_unstable();
    let percentile = |p: usize| values[(values.len() * p).div_ceil(100).saturating_sub(1)];
    println!(
        "native-pacing {label} p50={} p95={} p99={} max={}",
        percentile(50),
        percentile(95),
        percentile(99),
        values[values.len() - 1]
    );
}
fn extent(window: &Window) -> vk::Extent2D {
    let size = window.inner_size();
    vk::Extent2D {
        width: size.width,
        height: size.height,
    }
}

struct App {
    window: Option<Arc<Window>>,
    renderer: Option<NativeClear>,
    case: usize,
    samples: Vec<Sample>,
    warmup: usize,
    count: usize,
    stress: bool,
    force_fences: bool,
    validation: bool,
    previous: Option<Instant>,
    frame: usize,
    last_submission: u64,
    recoveries: usize,
    ran: bool,
    scene: Option<RenderFrame>,
    video: Option<[scene_fixture::VideoFrame; 2]>,
}
impl App {
    fn configure(&mut self, size: vk::Extent2D) {
        let (vsync, policy, _) = CASES[self.case];
        let renderer = self.renderer.as_mut().unwrap();
        if self.scene.is_some() {
            configure_scene_assets(
                renderer,
                size,
                vsync,
                policy,
                self.video.as_ref().map(|frames| &frames[0]),
            );
        } else {
            renderer.configure(size, vsync, policy).unwrap();
        }
        self.warmup = WARMUP;
        self.previous = None;
        self.samples.clear();
    }
    fn switch_case(&mut self) {
        // The reference skips zero-sized drawables rather than acquiring
        // or resetting a slot. Resume and resize with real native extents.
        if self.stress {
            let (vsync, policy, _) = CASES[self.case];
            let renderer = self.renderer.as_mut().unwrap();
            renderer
                .configure(vk::Extent2D::default(), vsync, policy)
                .unwrap();
            let (skipped, _) = renderer.draw(false, false, false, false).unwrap();
            assert_eq!(skipped.submission, 0);
            assert!(!skipped.presented);
            let window = self.window.as_ref().unwrap();
            let size = if self.case % 2 == 1 {
                PhysicalSize::new(641, 359)
            } else {
                PhysicalSize::new(960, 540)
            };
            let _ = window.request_inner_size(size);
        }
        self.configure(extent(self.window.as_ref().unwrap()));
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let visible = std::env::var_os("DEADLIB_WGPU_PACING_VISIBLE").is_some();
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("DeadSync native Vulkan WSI prototype")
                        .with_visible(visible)
                        .with_inner_size(PhysicalSize::new(960, 540)),
                )
                .unwrap(),
        );
        let ctx = Context::new(Arc::clone(&window), self.force_fences, self.validation).unwrap();
        assert!(!self.validation || ctx.validation_enabled);
        println!(
            "native-pacing visible={visible} samples={} stress={} forced_fences={}",
            self.count, self.stress, self.force_fences
        );
        let mut renderer = NativeClear::new(ctx).unwrap();
        let (vsync, policy, _) = CASES[0];
        if self.scene.is_some() {
            configure_scene_assets(
                &mut renderer,
                extent(&window),
                vsync,
                policy,
                self.video.as_ref().map(|frames| &frames[0]),
            );
        } else {
            renderer.configure(extent(&window), vsync, policy).unwrap();
        }
        self.window = Some(window);
        self.renderer = Some(renderer);
        event_loop.set_control_flow(ControlFlow::Poll);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = self.renderer.as_ref() {
                    let size = vk::Extent2D {
                        width: size.width,
                        height: size.height,
                    };
                    if renderer.extent() != size {
                        self.configure(size);
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let (vsync, policy, pressure) = CASES[self.case];
        let started = Instant::now();
        let interval_ns = self
            .previous
            .replace(started)
            .map_or(0, |last| started.duration_since(last).as_nanos() as u64);
        let split = self.stress;
        let offscreen = self.stress && self.frame % 3 == 0;
        let video = self.video.as_ref().map(|frames| &frames[self.frame % 2]);
        self.frame += 1;
        // In stress runs, verify the warmed single-thread Rust path is
        // allocation-free separately from uninstrumented timing runs.
        let (stats, _) = if self.stress && self.warmup == 0 && self.samples.is_empty() {
            let (result, churn) = crate::perf::measure(|| {
                draw(
                    renderer,
                    self.scene.as_ref(),
                    pressure,
                    false,
                    split,
                    offscreen,
                    video,
                )
            });
            let result = result.unwrap();
            if !result.0.outdated && !result.0.lost {
                assert_eq!(
                    churn,
                    crate::perf::Churn::default(),
                    "warmed native WSI frame allocated"
                );
            }
            result
        } else {
            draw(
                renderer,
                self.scene.as_ref(),
                pressure,
                false,
                split,
                offscreen,
                video,
            )
            .unwrap()
        };
        let draw_ns = started.elapsed().as_nanos() as u64;
        assert!(
            !stats.lost,
            "surface lost: independent recovery not yet implemented"
        );
        if stats.outdated || stats.suboptimal {
            self.recoveries += 1;
            self.configure(extent(self.window.as_ref().unwrap()));
            return;
        }
        if !stats.presented {
            return;
        } // timeout/minimized surface, no submission
        assert!(stats.submission > self.last_submission);
        self.last_submission = stats.submission;
        if pressure {
            assert!(stats.completed >= stats.submission);
        }
        if self.warmup > 0 {
            self.warmup -= 1;
            return;
        }
        self.samples.push(Sample {
            interval_ns,
            draw_ns,
            stats,
        });
        if self.samples.len() < self.count {
            return;
        }
        let sc = renderer.swapchain();
        assert_eq!(sc.config.requested_images, sc.config.minimum_images);
        let count = sc.images.len();
        let first = self.samples[0].stats.slot;
        for (i, sample) in self.samples.iter().enumerate() {
            assert_eq!(sample.stats.slot, (first + i) % count);
        }
        let (captured, readback) = draw(
            renderer,
            self.scene.as_ref(),
            false,
            true,
            split,
            false,
            None,
        )
        .unwrap();
        assert!(captured.presented);
        assert!(captured.completed >= captured.submission);
        let (hash, rgba) = readback.expect("capture");
        let extent = renderer.extent();
        // Common UNORM surfaces must match the WGPU reference's clear.
        // GPU capture additionally compares the entire byte stream hash.
        if self.scene.is_none()
            && matches!(
                renderer.swapchain().config.format,
                vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM
            )
        {
            assert_eq!(rgba, [32, 96, 159, 255]);
        }
        assert_eq!(rgba[3], 255);
        println!(
            "native-pacing case vsync={vsync} policy={policy:?} pressure={pressure} samples={} extent={}x{} presented={} vertices={} pixels={hash:016x} rgba={rgba:?} recoveries={}",
            self.samples.len(),
            extent.width,
            extent.height,
            self.samples.len(),
            self.samples
                .iter()
                .map(|s| u64::from(s.stats.vertices))
                .sum::<u64>(),
            self.recoveries
        );
        report("interval_ns", &self.samples, |s| s.interval_ns);
        report("draw_ns", &self.samples, |s| s.draw_ns);
        report("acquire_ns", &self.samples, |s| s.stats.acquire_ns);
        report("submit_ns", &self.samples, |s| s.stats.submit_ns);
        report("present_ns", &self.samples, |s| s.stats.present_ns);
        report("wait_ns", &self.samples, |s| s.stats.wait_ns);
        println!(
            "native-pacing max_in_flight={} slots_used={} images_used={} slot_image_mismatch={}",
            self.samples
                .iter()
                .map(|s| s.stats.submission.saturating_sub(s.stats.completed))
                .max()
                .unwrap(),
            self.samples.iter().map(|s| s.stats.slot).max().unwrap() + 1,
            self.samples.iter().map(|s| s.stats.image).max().unwrap() + 1,
            self.samples
                .iter()
                .filter(|s| s.stats.slot != s.stats.image)
                .count()
        );
        self.case += 1;
        if self.case == CASES.len() {
            renderer.wait_idle().unwrap();
            // Drop resources while the window is still valid, then inspect
            // validation messages including destruction.
            self.renderer.take();
            self.ran = true;
            event_loop.exit();
        } else {
            self.switch_case();
        }
    }
}
fn run(stress: bool, scene: bool, aft: bool, video: bool) {
    reset_validation_errors();
    let count = std::env::var("DEADLIB_WGPU_PACING_FRAMES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(if stress { 256 } else { 512 })
        .max(100);
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let mut app = App {
        window: None,
        renderer: None,
        case: 0,
        samples: Vec::with_capacity(count),
        warmup: WARMUP,
        count,
        stress,
        force_fences: std::env::var_os("DEADLIB_NATIVE_WSI_FORCE_FENCES").is_some(),
        validation: stress || std::env::var_os("DEADLIB_NATIVE_WSI_VALIDATION").is_some(),
        previous: None,
        frame: 0,
        last_submission: 0,
        recoveries: 0,
        ran: false,
        scene: scene.then(|| {
            let frame = scene_fixture::interleaved_frame(BlendMode::Alpha, true, false, true);
            if aft {
                scene_fixture::offscreen(frame)
            } else {
                frame
            }
        }),
        video: video.then(scene_fixture::video_frames),
    };
    event_loop.run_app(&mut app).unwrap();
    assert!(app.ran, "native WSI benchmark interrupted");
    if !stress {
        // A timeout/reconfigure must not be hidden by collecting only
        // successful samples. All attempted visible frames count.
        assert_eq!(app.recoveries, 0);
        assert_eq!(
            app.frame,
            CASES.len() * (WARMUP + app.count),
            "unexpected skipped or restarted native WSI frames"
        );
    }
    println!(
        "native-pacing attempts={} recoveries={}",
        app.frame, app.recoveries
    );
    assert_eq!(
        validation_errors(),
        0,
        "native WSI Vulkan validation errors"
    );
}
#[test]
#[ignore = "requires a visible native Vulkan WSI-capable graphics device"]
fn native_wsi_pacing() {
    run(false, false, false, false);
}
#[test]
#[ignore = "requires a Vulkan graphics device and Khronos validation layers"]
fn native_wsi_validation_stress() {
    run(true, false, false, false);
}

#[test]
#[ignore = "requires a native Vulkan graphics device and window"]
fn native_scene_pacing() {
    run(false, true, false, false);
}
#[test]
#[ignore = "requires a native Vulkan graphics device and validation layers"]
fn native_scene_validation_stress() {
    run(true, true, false, false);
}
#[test]
#[ignore = "requires a native Vulkan graphics device and validation layers"]
fn native_scene_pixel_matrix() {
    pixel_matrix(false);
}

#[test]
#[ignore = "requires a native Vulkan graphics device and window"]
fn native_aft_pacing() {
    run(false, true, true, false);
}
#[test]
#[ignore = "requires a native Vulkan graphics device and validation layers"]
fn native_aft_validation_stress() {
    run(true, true, true, false);
}
#[test]
#[ignore = "requires a native Vulkan graphics device and window"]
fn native_video_pacing() {
    run(false, true, true, true);
}
#[test]
#[ignore = "requires a native Vulkan device and validation layers"]
fn native_video_validation_stress() {
    run(true, true, true, true);
}
#[test]
#[ignore = "requires a native Vulkan device and validation layers"]
fn native_video_pixel_matrix() {
    reset_validation_errors();
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let ctx = Context::new(Arc::clone(&window), false, true).unwrap();
    assert!(ctx.validation_enabled);
    let mut renderer = NativeClear::new(ctx).unwrap();
    let [v0, v1] = scene_fixture::video_frames();
    let videos = [v0, v1, scene_fixture::VideoFrame::new(6, 2, 2)];
    configure_scene_assets(
        &mut renderer,
        extent(&window),
        false,
        PresentModePolicy::Immediate,
        Some(&videos[0]),
    );
    let main = scene_fixture::interleaved_frame(BlendMode::Alpha, true, false, false);
    let frames = [main.clone(), scene_fixture::offscreen(main)];
    // Bad update inputs must fail before acquiring a swapchain image.
    let invalid = [TextureUpdate {
        handle: 7,
        data: PixelData::Yuv(videos[0].upload()),
    }];
    assert!(
        renderer
            .draw_scene_updates(&frames[0], &invalid, false, false, false, false)
            .is_err()
    );
    let oversize = scene_fixture::VideoFrame::new(642, 360, 0);
    let invalid = [TextureUpdate {
        handle: 8,
        data: PixelData::Yuv(oversize.upload()),
    }];
    assert!(
        renderer
            .draw_scene_updates(&frames[0], &invalid, false, false, false, false)
            .is_err()
    );
    for (index, (aft, stream)) in scene_fixture::VIDEO_CASES
        .into_iter()
        .cycle()
        .take(24)
        .enumerate()
    {
        let updates: Vec<_> = stream
            .iter()
            .flat_map(|&i| video_updates(&videos[i]))
            .collect();
        let (stats, snapshot) = renderer
            .draw_scene_updates(&frames[aft as usize], &updates, false, true, false, false)
            .unwrap();
        assert!(stats.presented);
        let (hash, _) = snapshot.unwrap();
        println!("video-pixels {index} {hash:016x}");
    }
    renderer.wait_idle().unwrap();
    drop(renderer);
    assert_eq!(validation_errors(), 0);
}
#[test]
#[ignore = "requires a native Vulkan graphics device and validation layers"]
fn native_aft_pixel_matrix() {
    pixel_matrix(true);
}
fn pixel_matrix(aft: bool) {
    reset_validation_errors();
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let ctx = Context::new(Arc::clone(&window), false, true).unwrap();
    assert!(ctx.validation_enabled);
    let mut renderer = NativeClear::new(ctx).unwrap();
    configure_scene(
        &mut renderer,
        extent(&window),
        false,
        PresentModePolicy::Immediate,
    );
    let frames = if aft {
        scene_fixture::aft_matrix()
    } else {
        scene_fixture::pixel_matrix()
    };
    if aft {
        assert_eq!(frames.len(), scene_fixture::AFT_CASE_COUNT);
    }
    for (index, frame) in frames.iter().enumerate() {
        let (stats, snapshot) = renderer
            .draw_scene(frame, false, true, false, false)
            .unwrap();
        assert!(stats.presented);
        assert!(stats.vertices > 0);
        let (hash, _) = snapshot.unwrap();
        let label = if aft { "aft-pixels" } else { "scene-pixels" };
        println!("{label} {index} {hash:016x}");
    }
    renderer.wait_idle().unwrap();
    drop(renderer);
    assert_eq!(validation_errors(), 0);
}

#[test]
#[ignore = "requires a native Vulkan device and validation layers"]
fn native_aft_retirement_stress() {
    reset_validation_errors();
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(320, 180)),
            )
            .unwrap(),
    );
    let force_fences = std::env::var_os("DEADLIB_NATIVE_WSI_FORCE_FENCES").is_some();
    let ctx = Context::new(Arc::clone(&window), force_fences, true).unwrap();
    assert!(ctx.validation_enabled);
    let mut renderer = NativeClear::new(ctx).unwrap();
    configure_scene(
        &mut renderer,
        extent(&window),
        false,
        PresentModePolicy::Mailbox,
    );
    let original = scene_fixture::chained_aft();
    let mut resized = original.clone();
    for target in &mut resized.render_targets {
        target.width += 5;
        target.height += 3;
        target.preserve = true;
        target.float_color = !target.float_color;
        target.depth = !target.depth;
    }
    let mut inactive = original.clone();
    inactive.render_targets.clear();
    let mut max_pending = 0;
    for i in 0..512 {
        let frame = match i % 4 {
            0 => &original,
            1 => &inactive,
            2 => &resized,
            _ => &inactive,
        };
        let (stats, _) = renderer
            .draw_scene(frame, false, false, false, false)
            .unwrap();
        assert!(stats.presented);
        max_pending = max_pending.max(renderer.retired_targets());
    }
    renderer.wait_idle().unwrap();
    assert_eq!(renderer.retired_targets(), 0);
    println!("aft retirement: 512 draws, max_pending={max_pending}");
    drop(renderer);
    assert_eq!(validation_errors(), 0);
}

#[test]
#[ignore = "requires a native Vulkan device, window and synchronization validation"]
fn native_application_texture_lifecycle() {
    use super::{State, Texture, TextureLookup};
    use deadlib_image::RgbaImage;
    use deadlib_render_core::{ProjectionMatrix, TextureHandle, TextureHandleMap};
    struct AppTextures(TextureHandleMap<Texture>);
    impl TextureLookup for AppTextures {
        fn native_texture(&self, handle: TextureHandle) -> Option<&Texture> {
            self.0.get(&handle)
        }
    }
    reset_validation_errors();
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
    let mut state = State::new(
        Arc::clone(&window),
        projection,
        false,
        PresentModePolicy::Immediate,
        true,
    )
    .unwrap();
    let mut textures = AppTextures(TextureHandleMap::default());
    let video = scene_fixture::video_frames();
    let rgba = video
        .each_ref()
        .map(|f| RgbaImage::from_raw(4, 4, f.rgba.to_vec()).unwrap());
    let frame = scene_fixture::offscreen(scene_fixture::interleaved_frame(
        BlendMode::Alpha,
        true,
        false,
        false,
    ));
    let capture = |state: &mut State, textures: &AppTextures| {
        state.request_screenshot();
        let stats = state.draw(&frame, textures, false).unwrap();
        assert_ne!(stats.present_stats.submitted_present_id, 0);
        assert_eq!(
            stats.present_stats.completed_present_id,
            stats.present_stats.submitted_present_id
        );
        state.capture_frame().unwrap()
    };
    // Create/update/drop before any submission, including a cross-thread
    // direct drop. Tokens need not keep device resources on that thread.
    state.resize(0, 0);
    let old = state
        .create_texture(&rgba[0], SamplerDesc::default())
        .unwrap();
    std::thread::spawn(move || drop(old)).join().unwrap();
    textures.0.insert(
        7,
        state
            .create_texture(&rgba[0], SamplerDesc::default())
            .unwrap(),
    );
    textures.0.insert(
        8,
        state
            .create_yuv420_texture(video[0].upload(), SamplerDesc::default())
            .unwrap(),
    );
    state
        .update_texture(textures.0.get_mut(&7).unwrap(), &rgba[1])
        .unwrap();
    state
        .update_yuv420_texture(textures.0.get_mut(&8).unwrap(), video[1].upload())
        .unwrap();
    assert_eq!(
        state
            .draw(&frame, &textures, false)
            .unwrap()
            .present_stats
            .submitted_present_id,
        0
    );
    let (live, retired, batches) = state.asset_counts();
    assert_eq!((live, retired, batches), (2, 1, 1));
    state.resize(96, 96);
    let before = capture(&mut state, &textures);
    #[cfg(feature = "offline-screenshot")]
    {
        // Wrap the capture queue while presenting different sprite data on the same backend.
        const CAPTURES: usize = 12;
        let mut other = frame.clone();
        other.sprite_instances[0].tint = [0.0; 4];
        for _ in 0..CAPTURES {
            state.draw_screenshot_offline(&frame, &textures).unwrap();
            state.draw(&other, &textures, false).unwrap();
        }
        for _ in 0..CAPTURES {
            assert_eq!(state.capture_screenshot_offline().unwrap(), before);
        }
    }
    // Recreate the actual platform VkSurfaceKHR on the same device. Existing
    // texture tokens, pending updates, AFT storage and fallback remain valid.
    state
        .update_texture(textures.0.get_mut(&7).unwrap(), &rgba[1])
        .unwrap();
    state
        .update_yuv420_texture(textures.0.get_mut(&8).unwrap(), video[1].upload())
        .unwrap();
    state.force_surface_recovery().unwrap();
    assert_eq!(capture(&mut state, &textures), before);
    for i in 0..64 {
        let texture = state
            .create_texture(&rgba[i % 2], SamplerDesc::default())
            .unwrap();
        state.retire_texture(textures.0.insert(7, texture).unwrap());
        state
            .update_yuv420_texture(textures.0.get_mut(&8).unwrap(), video[i % 2].upload())
            .unwrap();
        assert_ne!(
            state
                .draw(&frame, &textures, false)
                .unwrap()
                .present_stats
                .submitted_present_id,
            0
        );
    }
    state.wait_for_idle();
    let (live, retired, batches) = state.asset_counts();
    assert_eq!((live, retired), (2, 0));
    assert!(
        batches <= 4,
        "excessive retained pending upload batches: {batches}"
    );
    for _ in 0..48 {
        state
            .update_texture(textures.0.get_mut(&7).unwrap(), &rgba[1])
            .unwrap();
        state
            .update_yuv420_texture(textures.0.get_mut(&8).unwrap(), video[1].upload())
            .unwrap();
        state.draw(&frame, &textures, false).unwrap();
    }
    let (_, churn) = crate::perf::measure(|| {
        state
            .update_texture(textures.0.get_mut(&7).unwrap(), &rgba[0])
            .unwrap();
        state
            .update_yuv420_texture(textures.0.get_mut(&8).unwrap(), video[0].upload())
            .unwrap();
        state.draw(&frame, &textures, false).unwrap()
    });
    assert_eq!(
        churn,
        crate::perf::Churn::default(),
        "warmed application upload/draw allocated"
    );
    // An actual multi-page loading burst: none of these textures is drawn,
    // but its pending transfer must outlive the token. Once the queue
    // completes, excess pages and all retired assets must be reclaimed.
    state.wait_for_idle();
    let burst = RgbaImage::from_raw(1024, 256, vec![123; 1024 * 1024]).unwrap();
    for _ in 0..40 {
        drop(
            state
                .create_texture(&burst, SamplerDesc::default())
                .unwrap(),
        );
    }
    assert!(state.max_staging_bytes() >= 40 * 1024 * 1024);
    state.wait_for_idle();
    assert!(state.max_staging_bytes() <= 32 * 1024 * 1024);
    assert_eq!((state.asset_counts().0, state.asset_counts().1), (2, 0));
    drop(textures);
    state.wait_for_idle();
    assert_eq!(state.asset_counts().0, 0);
    assert_eq!(state.asset_counts().1, 0);
    drop(state);
    assert_eq!(validation_errors(), 0);
}

#[test]
#[ignore = "requires native Vulkan with synchronization validation"]
fn native_allocator_pressure_and_reuse() {
    use super::State;
    use deadlib_image::{Rgba, RgbaImage};
    use deadlib_render_core::ProjectionMatrix;
    reset_validation_errors();
    let loop_ = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        loop_
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(96, 96)),
            )
            .unwrap(),
    );
    let mut state = State::new(
        window,
        ProjectionMatrix::IDENTITY,
        false,
        PresentModePolicy::Immediate,
        true,
    )
    .unwrap();
    let (baseline, _) = state.allocator_stats();
    const COUNT: usize = 4608;
    let images = [(8, 8), (11, 17), (32, 16), (64, 32)]
        .map(|(w, h)| RgbaImage::from_pixel(w, h, Rgba([w as u8, h as u8, 33, 255])));
    let mut textures = Vec::with_capacity(COUNT);
    for i in 0..COUNT {
        textures.push(Some(
            state
                .create_texture(&images[i % 4], SamplerDesc::default())
                .unwrap(),
        ));
        if i == 255 {
            assert!(
                state.allocator_stats().0.live_blocks < 64,
                "small assets must actually suballocate"
            );
        }
    }
    state.wait_for_idle();
    let (resident, slabs) = state.allocator_stats();
    assert!(resident.live_allocations >= COUNT);
    assert!(
        resident.live_blocks < 128,
        "resource count must not become VkDeviceMemory count"
    );
    assert!(slabs < 128);
    println!("allocator resident assets={COUNT} memory={resident:?} slabs={slabs}");
    for i in (0..COUNT).step_by(2) {
        drop(textures[i].take());
    }
    state.wait_for_idle();
    let (half, _) = state.allocator_stats();
    assert_eq!(resident.live_allocations - half.live_allocations, COUNT / 2);
    for i in (0..COUNT).step_by(2) {
        textures[i] = Some(
            state
                .create_texture(&images[(i + 1) % 4], SamplerDesc::default())
                .unwrap(),
        );
    }
    state.wait_for_idle();
    let (reused, slabs) = state.allocator_stats();
    assert_eq!(reused.live_allocations, resident.live_allocations);
    assert!(reused.live_blocks < 128);
    println!("allocator reused memory={reused:?} slabs={slabs}");
    drop(textures);
    state.wait_for_idle();
    let (empty, slabs) = state.allocator_stats();
    assert!(
        empty.live_allocations <= baseline.live_allocations + 32,
        "only retained renderer and upload pages remain"
    );
    assert!(empty.live_blocks <= baseline.live_blocks + 8);
    assert!(slabs <= 1);
    println!("allocator released memory={empty:?} slabs={slabs}");
    drop(state);
    assert_eq!(validation_errors(), 0);
}
