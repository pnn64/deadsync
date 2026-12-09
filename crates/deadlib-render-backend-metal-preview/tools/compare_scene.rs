//! Application-shaped Metal sprite/mesh + RGBA/YUV update A/B. Optional scratch
//! tool; the preview library depends on neither the window nor DS crates.
use deadlib_image::RgbaImage;
use deadlib_render_backend_metal as native;
use deadlib_render_backend_metal_preview::cadence::Cadence;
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
    cell::Cell,
    path::PathBuf,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
#[path = "../../../tests/support/vulkan_scene.rs"]
#[allow(dead_code)]
mod fixture;
// Count Rust allocations in backend calls and the preview bridge, not the
// event loop, frame fixtures, capture, or reporting. No driver allocations
// are visible through this allocator.
struct CountingAllocator;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
fn counts() -> (u64, u64) {
    (
        ALLOCS.load(Ordering::Relaxed),
        REALLOCS.load(Ordering::Relaxed),
    )
}
struct Textures([Option<native::Texture>; 3]);
impl native::TextureLookup for Textures {
    fn metal_texture(&self, h: TextureHandle) -> Option<&native::Texture> {
        self.0.get(h.checked_sub(7)? as usize)?.as_ref()
    }
}
fn sampler(i: usize) -> SamplerDesc {
    SamplerDesc {
        filter: if i == 2 {
            SamplerFilter::Nearest
        } else {
            SamplerFilter::Linear
        },
        wrap: if i == 2 {
            SamplerWrap::Repeat
        } else {
            SamplerWrap::Clamp
        },
        mipmaps: i == 2,
    }
}
fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}
fn report(key: &str, mut samples: Vec<u64>) {
    samples.sort_unstable();
    let p = |q: usize| samples[(samples.len() * q).div_ceil(1000) - 1] as f64 / 1e6;
    println!(
        "{key}_ms p50={:.4} p95={:.4} p99={:.4} p99.9={:.4} max={:.4}",
        p(500),
        p(950),
        p(990),
        p(999),
        p(1000)
    );
}
fn rgba(f: &fixture::VideoFrame) -> RgbaImage {
    let [w, h] = f.rgba_extent();
    RgbaImage::from_raw(w, h, f.rgba_pixels().to_vec()).unwrap()
}
fn transform(f: &mut RenderFrame, phase: usize) {
    f.ops.retain(|op| !matches!(op, DrawOp::TexturedMesh(_)));
    f.tmesh_instances.clear();
    f.tmesh_geometries.clear();
    for (i, s) in f.sprite_instances.iter_mut().enumerate() {
        let angle = (i as f32 + 1.) * 0.21;
        let (sin, cos) = angle.sin_cos();
        s.rot_sin_cos = [sin, cos];
        s.local_offset = [0.07, -0.05];
        s.local_offset_rot_sin_cos = [-sin, cos];
        s.edge_fade = if i % 2 == 0 {
            [0.15, 0.2, 0.05, 0.13]
        } else {
            [0.; 4]
        };
        s.texture_mask = f32::from((i + phase) % 4 == 0);
        s.uv_scale = [1.25, 0.8];
        s.uv_offset = [-0.1, 0.15];
    }
    let mut ct = 0;
    for op in &mut f.ops {
        if let DrawOp::Sprite(r) = op {
            if ct % 5 == 0 {
                r.texture_handle = 9;
            }
            ct += 1;
        }
    }
}
fn pixel_frames() -> Vec<RenderFrame> {
    let mut frames = fixture::pixel_matrix();
    for (i, f) in frames.iter_mut().enumerate() {
        transform(f, i);
    }
    frames
}
fn workload() -> RenderFrame {
    let mut f = fixture::interleaved_frame(BlendMode::Alpha, false, false, false);
    transform(&mut f, 0);
    f.sprite_instances.clear();
    f.ops.clear();
    // Video background, 960 scrolling notes, overlapping glyph/UI batches,
    // and geometry interleaved in painter order; actual engine records.
    let mut src =
        fixture::interleaved_frame(BlendMode::Alpha, false, false, false).sprite_instances[0];
    src.center = [0., 0., 0., 1.];
    src.size = [2.0, 2.0];
    src.tint = [0.5, 0.5, 0.5, 1.];
    src.edge_fade = [0.; 4];
    f.sprite_instances.push(src);
    f.ops.push(DrawOp::Sprite(SpriteRun {
        instance_start: 0,
        instance_count: 1,
        blend: BlendMode::Alpha,
        texture_handle: 8,
        camera: u8::MAX,
    }));
    for batch in 0..64u32 {
        let first = f.sprite_instances.len() as u32;
        for k in 0..16 {
            let i = batch * 16 + k;
            let mut s = src;
            s.center = [
                -0.83 + (i % 8) as f32 * 0.22,
                ((i / 8) as f32 * 0.073).rem_euclid(2.2) - 1.1,
                0.,
                1.,
            ];
            s.size = [0.12, 0.038];
            s.tint = [0.8, 0.6 + (i % 3) as f32 * 0.1, 0.7, 0.8];
            s.rot_sin_cos = [0., 1.];
            s.uv_offset = [0.1, 0.2];
            s.uv_scale = [0.8, 0.7];
            s.texture_mask = f32::from(batch % 7 == 0);
            s.edge_fade = if batch % 9 == 0 {
                [0.1, 0.1, 0., 0.]
            } else {
                [0.; 4]
            };
            f.sprite_instances.push(s);
        }
        f.ops.push(DrawOp::Sprite(SpriteRun {
            instance_start: first,
            instance_count: 16,
            blend: if batch % 7 == 0 {
                BlendMode::Add
            } else {
                BlendMode::Alpha
            },
            texture_handle: if batch % 3 == 0 { 7 } else { 9 },
            camera: if batch % 9 == 0 { 1 } else { u8::MAX },
        }));
        if batch % 8 == 0 {
            f.ops.push(DrawOp::Mesh(MeshRun {
                vertex_start: 0,
                vertex_count: 6,
                blend: BlendMode::Alpha,
                camera: 0,
            }));
        }
    }
    f
}
// Additional native shader features: sphere coordinates, winding, both
// material stages, distinct retained/transient ranges and multi-instance runs.
fn material_frames() -> Vec<RenderFrame> {
    let mut frames = fixture::pixel_matrix();
    for i in 0..24 {
        let mut f = fixture::interleaved_frame(BlendMode::Alpha, true, i % 4 == 3, false);
        let mut vertices = f.tmesh_geometries[0].vertices.to_vec();
        for v in &mut vertices {
            v.normal = [0.2, 0.4, 1.0, (4 | (i % 4)) as f32];
            v.tex_matrix_scale = [0.5, 1.5];
        }
        f.tmesh_geometries[0].vertices = TexturedMeshVertices::Shared(Arc::from(vertices.clone()));
        for v in &mut vertices {
            v.pos[0] += 0.13;
            v.uv[1] += 0.19;
        }
        f.tmesh_geometries.push(TexturedMeshGeometry {
            vertices: TexturedMeshVertices::Shared(Arc::from(vertices)),
            cache_key: 0,
        });
        for (j, x) in f.tmesh_instances.iter_mut().enumerate() {
            x.cull_mode = ((i + j) % 3) as f32;
            x.uv_tex_shift = [0.27, -0.1];
            x.uv_scale = [1.3, 0.9];
            x.uv_offset = [0.1, -0.2];
            x.sphere_rows = [
                [0.9, 0.2, 0.1, 0.0],
                [0.1, 1.1, 0.3, 0.0],
                [0.0, 0.0, 0.8, -2.0],
            ];
            x.additive_uv = [0.8, 1.4, -0.15, 0.13];
        }
        let mut k = 0;
        for op in &mut f.ops {
            if let DrawOp::TexturedMesh(r) = op {
                r.additive_texture = if k % 3 == 0 { 9 } else { 7 };
                r.geometry = (k % 2) as u32;
                r.instance_start = (k % 3) as u32;
                r.instance_count = 2;
                r.sampler = if k % 3 == 0 {
                    Some(MeshSampler::Texture)
                } else if k % 3 == 1 {
                    Some(MeshSampler::Override {
                        filter: SamplerFilter::Nearest,
                        wrap: SamplerWrap::Repeat,
                    })
                } else {
                    None
                };
                k += 1;
            }
        }
        frames.push(f);
    }
    frames
}
fn full_workload() -> RenderFrame {
    let mut f = workload();
    let meshes = material_frames().pop().unwrap();
    f.tmesh_geometries = meshes.tmesh_geometries;
    f.tmesh_geometries[0].cache_key = 321;
    f.tmesh_instances = meshes.tmesh_instances;
    for op in meshes.ops {
        if let DrawOp::TexturedMesh(_) = op {
            f.ops.push(op);
        }
    }
    let mut graph = fixture::chained_aft();
    // Realistic Lua layers: reuse three fixed-sized targets with interleaved
    // sprite/mesh streams and a final full-screen composite.
    for (i, t) in graph.render_targets.iter_mut().enumerate() {
        t.width = [320, 512, 640][i];
        t.height = [180, 288, 360][i];
        t.viewport = [t.width, t.height];
    }
    f.render_targets = graph.render_targets;
    let start = f.sprite_instances.len() as u32;
    f.sprite_instances.append(&mut graph.sprite_instances);
    for op in graph.ops {
        if let DrawOp::Sprite(mut r) = op {
            r.instance_start += start;
            f.ops.push(DrawOp::Sprite(r));
        }
    }
    f
}
fn mip_frames() -> Vec<RenderFrame> {
    (0..12)
        .map(|i| {
            let mut f = fixture::interleaved_frame(BlendMode::Alpha, true, false, false);
            for (j, s) in f.sprite_instances.iter_mut().enumerate() {
                s.size = [0.025 * (i + 1) as f32, 0.035 * (j + 1) as f32];
                s.center = [j as f32 * 0.35 - 0.5, 0.15, 0., 1.];
                s.uv_scale = [1.2, 1.3];
            }
            for op in &mut f.ops {
                match op {
                    DrawOp::Sprite(r) => r.texture_handle = 9,
                    DrawOp::TexturedMesh(r) => {
                        r.texture_handle = 9;
                        r.sampler = Some(MeshSampler::Override {
                            filter: if i % 2 == 0 {
                                SamplerFilter::Linear
                            } else {
                                SamplerFilter::Nearest
                            },
                            wrap: SamplerWrap::Repeat,
                        });
                    }
                    _ => {}
                }
            }
            f
        })
        .collect()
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
#[cfg(feature = "facade")]
mod facade_host;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |i, d| args.get(i).map_or(d, String::as_str);
    let kind = get(0, "native");
    let task = get(1, "full-pixels");
    let frames: usize = get(2, "2400").parse().unwrap();
    let fps: u64 = get(3, "240").parse().unwrap();
    let budget_us = std::env::var("DEADLIB_METAL_SCENE_BUDGET_US")
        .ok()
        .map_or(1800, |s| s.parse::<u64>().unwrap());
    let lead_us = std::env::var("DEADLIB_METAL_SCENE_LEAD_US")
        .ok()
        .map_or(0, |s| s.parse::<u64>().unwrap());
    assert!(
        lead_us == 0 || (fps > 0 && lead_us <= 500_000 / fps),
        "lead must be at most half a cadence tick"
    );
    // Preserve the approximate original 600us final spin budget across
    // both waits rather than adding another full spin window.
    let lead_spin = Duration::from_micros(600u64.saturating_sub(lead_us));
    let path = PathBuf::from(get(4, "pixels"));
    let pixel = task.ends_with("pixels");
    let [w, h] = if pixel { [96, 96] } else { [960, 540] };
    let events = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_title("Metal mixed scene A/B")
                    .with_visible(true)
                    .with_inner_size(PhysicalSize::new(w, h)),
            )
            .unwrap(),
    );
    let projection = ProjectionMatrix::from_translation([0.09, -0.07, 0.].into());
    let videos = fixture::video_frames();
    let images = [rgba(&videos[0]), rgba(&videos[1])];
    let fixed = if task == "mip-pixels" {
        RgbaImage::from_raw(
            128,
            128,
            (0..128 * 128)
                .flat_map(|i| {
                    let x = i % 128;
                    let y = i / 128;
                    [
                        ((x * 73 + y * 89) % 256) as u8,
                        ((x * 13 + y * 107) % 256) as u8,
                        ((x ^ y) * 2) as u8,
                        255,
                    ]
                })
                .collect(),
        )
        .unwrap()
    } else {
        RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap()
    };
    let mut base = if kind == "native" {
        let mut s = native::init(
            window.clone(),
            projection,
            false,
            PresentModePolicy::Immediate,
            false,
        )
        .unwrap();
        let textures = Textures([
            Some(native::create_texture(&mut s, &images[0], sampler(0)).unwrap()),
            Some(native::create_yuv420_texture(&mut s, videos[0].upload(), sampler(1)).unwrap()),
            Some(native::create_texture(&mut s, &fixed, sampler(2)).unwrap()),
        ]);
        Some((s, textures))
    } else {
        None
    };
    #[cfg(feature = "scene")]
    let mut candidate = if kind == "preview" {
        Some(preview_host::Host::new(
            &window,
            w,
            h,
            projection,
            &images[0],
            videos[0].upload(),
            &fixed,
            pixel,
        ))
    } else {
        None
    };
    #[cfg(feature = "facade")]
    let mut facade = if matches!(kind, "facade-native" | "facade-preview") {
        Some(facade_host::Host::new(
            window.clone(),
            projection,
            kind,
            &images[0],
            videos[0].upload(),
            &fixed,
        ))
    } else {
        None
    };
    #[cfg(not(feature = "scene"))]
    assert_eq!(kind, "native");
    #[cfg(feature = "facade")]
    if task == "lifecycle" {
        let host = facade.as_mut().expect("facade-preview lifecycle");
        let test = full_workload();
        events
            .run_app(&mut Runner(|| {
                host.lifecycle(&test, &images[0], videos[0].upload(), w, h);
                false
            }))
            .unwrap();
        return;
    }
    let allocations = Cell::new((0u64, 0u64));
    let mut render = |frame: &RenderFrame,
                      phase: usize,
                      update: bool,
                      capture: bool,
                      deadline: Instant,
                      start_at: Option<Instant>|
     -> (bool, u64, u64, Option<Vec<u8>>) {
        if let Some(target) = start_at {
            #[cfg(feature = "scene")]
            if let Some(host) = candidate.as_ref() {
                host.prepare_drawable();
            }
            #[cfg(feature = "facade")]
            if let Some(host) = facade.as_ref() {
                host.prepare_drawable();
            }
            Cadence::wait(target, Duration::from_micros(600));
        }
        let before = counts();
        #[cfg(feature = "facade")]
        if let Some(host) = facade.as_mut() {
            let result = host.draw(
                frame,
                update,
                capture,
                false,
                &images[phase],
                videos[phase].upload(),
            );
            if !capture {
                let after = counts();
                let (a, r) = allocations.get();
                allocations.set((a + after.0 - before.0, r + after.1 - before.1));
            }
            return result;
        }
        let result = if let Some((s, textures)) = &mut base {
            let start = Instant::now();
            if update {
                native::update_texture(s, textures.0[0].as_mut().unwrap(), &images[phase]).unwrap();
                native::update_yuv420_texture(
                    s,
                    textures.0[1].as_mut().unwrap(),
                    videos[phase].upload(),
                )
                .unwrap();
            }
            if capture {
                native::request_screenshot(s);
            }
            let r = native::draw(s, frame, textures, false).unwrap();
            (
                r.present_stats.submitted_present_id != 0,
                ns(start.elapsed()),
                u64::from(r.acquire_us) * 1000,
                capture.then(|| native::capture_frame(s).unwrap().into_raw()),
            )
        } else {
            #[cfg(feature = "scene")]
            {
                candidate.as_mut().unwrap().draw(
                    frame,
                    update,
                    capture,
                    deadline,
                    &images[phase],
                    videos[phase].upload(),
                )
            }
            #[cfg(not(feature = "scene"))]
            {
                let _ = deadline;
                unreachable!()
            }
        };
        if !capture {
            let after = counts();
            let (a, r) = allocations.get();
            allocations.set((a + after.0 - before.0, r + after.1 - before.1));
        }
        result
    };
    if pixel {
        std::fs::create_dir_all(&path).unwrap();
        let matrix = match task {
            "full-pixels" => material_frames(),
            "aft-pixels" => fixture::aft_matrix(),
            "mip-pixels" => mip_frames(),
            _ => pixel_frames(),
        };
        let mut queue = Vec::new();
        for (i, f) in matrix.iter().enumerate() {
            for phase in 0..if task == "aft-pixels" { 1 } else { 2 } {
                queue.push((f, phase, i % 3 != 1));
            }
        }
        let workload = workload();
        if task == "pixels" {
            for i in 0..48 {
                queue.push((&workload, i % 2, i % 4 != 1));
            }
        }
        let mut index = 0;
        events
            .run_app(&mut Runner(|| {
                if index == queue.len() {
                    return false;
                }
                let (f, phase, update) = queue[index];
                let (ok, _, _, img) = render(
                    f,
                    phase,
                    update,
                    true,
                    Instant::now() + Duration::from_secs(2),
                    None,
                );
                assert!(ok, "reference/candidate capture not submitted");
                let image = img.unwrap();
                assert_eq!(image.len(), 96 * 96 * 4);
                std::fs::write(path.join(format!("{index:04}.rgba")), &image).unwrap();
                println!("{index:04} {:016x}", fixture::pixel_hash(&image));
                index += 1;
                true
            }))
            .unwrap();
        println!("captures={index}");
    } else {
        let f = if task == "full-bench" {
            full_workload()
        } else {
            workload()
        };
        let mut warm =
            Cadence::from_rate(Instant::now(), if fps == 0 { 240 } else { fps }, 1).unwrap();
        let mut cadence = None;
        let mut epoch = None;
        let mut draws = Vec::with_capacity(frames);
        let mut acquires = Vec::with_capacity(frames);
        let mut intervals = Vec::with_capacity(frames);
        let (mut done, mut accepted, mut missed, mut over) = (0, 0, 0, 0);
        let mut last = None;
        events
            .run_app(&mut Runner(|| {
                if done == frames + 120 {
                    return false;
                }
                if done == 120 {
                    allocations.set((0, 0));
                    let e = Instant::now();
                    epoch = Some(e);
                    cadence = Cadence::from_rate(e, fps, 1);
                }
                let (deadline, start_at) = if done < 120 {
                    let t = warm.next(Instant::now()).target;
                    Cadence::wait(t - Duration::from_micros(lead_us), lead_spin);
                    (t + Duration::from_secs(2), (lead_us != 0).then_some(t))
                } else if let Some(c) = cadence.as_mut() {
                    let d = c.next(Instant::now());
                    missed += d.missed_ticks;
                    Cadence::wait(d.target - Duration::from_micros(lead_us), lead_spin);
                    (
                        d.target + Duration::from_micros(budget_us),
                        (lead_us != 0).then_some(d.target),
                    )
                } else {
                    (Instant::now() + Duration::from_millis(2), None)
                };
                let (ok, d, a, _) = render(&f, done % 2, done % 4 != 1, false, deadline, start_at);
                if done >= 120 {
                    draws.push(d);
                    acquires.push(a);
                    if fps != 0 && d > 1_000_000_000 / fps {
                        over += 1;
                    }
                    if ok {
                        accepted += 1;
                        let now = Instant::now();
                        if let Some(t) = last {
                            intervals.push(ns(now - t));
                        }
                        last = Some(now);
                    }
                }
                done += 1;
                true
            }))
            .unwrap();
        println!(
            "backend={kind} sprites={} ops={} targets={} textured_instances={} target_ops={} updates=75% frames={frames} accepted={accepted} fps={fps} requests/s={:.2} missed={missed} over={over}",
            f.sprite_instances.len(),
            f.ops.len(),
            f.render_targets.len(),
            f.tmesh_instances.len(),
            f.render_targets.iter().map(|t| t.ops.len()).sum::<usize>(),
            accepted as f64 / epoch.unwrap().elapsed().as_secs_f64()
        );
        let (a, r) = allocations.get();
        println!("render_allocs={a} render_reallocs={r}");
        report("draw_with_updates", draws);
        report("acquire", acquires);
        report("accepted_interval", intervals);
    }
    if let Some((mut s, textures)) = base {
        native::wait_for_idle(&mut s);
        drop(textures);
        native::cleanup(&mut s);
    }
}
#[cfg(feature = "scene")]
#[path = "scene_host.rs"]
mod preview_host;
