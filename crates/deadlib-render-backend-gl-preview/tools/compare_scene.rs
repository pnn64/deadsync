//! Application-shaped GL sprite/mesh + RGBA/YUV update A/B. Optional scratch
//! tool; the preview library depends on neither the window nor DS crates.
use deadlib_image::RgbaImage;
use deadlib_render_backend_gl as native;
use deadlib_render_backend_gl_preview::cadence::Cadence;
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
    fn opengl_texture(&self, h: TextureHandle) -> Option<&native::Texture> {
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
        mipmaps: false,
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
    let frames: usize = get(2, "2400").parse().unwrap();
    let fps: u64 = get(3, "240").parse().unwrap();
    let pressure = get(4, "pressure") == "pressure";
    let path = PathBuf::from(get(5, "target/gl-preview-scene-ab/pixels"));
    let strategy = get(6, "single");
    let upload = get(7, "auto");
    let pixels = task.ends_with("pixels");
    let [w, h] = if pixels { [96, 96] } else { [960, 540] };
    let events = EventLoop::builder().build().unwrap();
    let window = Arc::new(
        events
            .create_window(
                Window::default_attributes()
                    .with_title("GL preview mixed scene A/B")
                    .with_visible(!pixels)
                    .with_inner_size(PhysicalSize::new(w, h)),
            )
            .unwrap(),
    );
    let projection = ProjectionMatrix::from_translation([0.09, -0.07, 0.].into());
    let videos = fixture::video_frames();
    let images = [rgba(&videos[0]), rgba(&videos[1])];
    let fixed = RgbaImage::from_raw(4, 4, fixture::rgba_pixels().to_vec()).unwrap();
    let mut base = None;
    #[cfg(feature = "preview")]
    let mut candidate;
    #[cfg(feature = "facade")]
    let mut integrated = if kind.starts_with("facade-") {
        Some(facade_host::Host::new(
            Arc::clone(&window),
            projection,
            kind,
            &images[0],
            videos[0].upload(),
            &fixed,
        ))
    } else {
        None
    };
    if kind.starts_with("facade-") {
        #[cfg(feature = "preview")]
        {
            candidate = None;
        }
        #[cfg(not(feature = "facade"))]
        panic!("build facade feature");
    } else if kind == "native" {
        let s = native::init(Arc::clone(&window), projection, false, false, false).unwrap();
        let textures = Textures([
            Some(native::create_texture(&s, &images[0], sampler(0)).unwrap()),
            Some(native::create_yuv420_texture(&s, videos[0].upload(), sampler(1)).unwrap()),
            Some(native::create_texture(&s, &fixed, sampler(2)).unwrap()),
        ]);
        base = Some((s, textures));
        #[cfg(feature = "preview")]
        {
            candidate = None;
        }
    } else {
        #[cfg(not(feature = "preview"))]
        panic!("build preview feature");
        #[cfg(feature = "preview")]
        {
            candidate = Some(preview_host::Host::new(
                &window,
                w,
                h,
                projection,
                &images[0],
                videos[0].upload(),
                &fixed,
                strategy,
                upload,
            ));
        }
    }
    #[cfg(not(feature = "preview"))]
    let _ = (strategy, upload);
    let allocations = Cell::new((0u64, 0u64));
    let mut render = |frame: &RenderFrame,
                      phase: usize,
                      update: bool,
                      capture: bool,
                      deadline: Instant|
     -> (bool, u64, u64, Option<Vec<u8>>) {
        let before = counts();
        #[cfg(feature = "facade")]
        let facade_result = integrated.as_mut().map(|host| {
            host.draw(
                frame,
                update,
                capture,
                pressure,
                &images[phase],
                videos[phase].upload(),
            )
        });
        #[cfg(not(feature = "facade"))]
        let facade_result = None;
        let result = if let Some(result) = facade_result {
            result
        } else if let Some((s, textures)) = &mut base {
            if capture {
                native::request_screenshot(s);
            }
            let start = Instant::now();
            if update {
                native::update_texture(s, textures.0[0].as_ref().unwrap(), &images[phase]).unwrap();
                native::update_yuv420_texture(
                    s,
                    textures.0[1].as_mut().unwrap(),
                    videos[phase].upload(),
                )
                .unwrap();
            }
            let result = native::draw(s, frame, textures, pressure).unwrap();
            let elapsed = ns(start.elapsed());
            (
                true,
                elapsed,
                result.present_us as u64 * 1000,
                capture.then(|| native::capture_frame(s).unwrap().into_raw()),
            )
        } else {
            #[cfg(feature = "preview")]
            {
                candidate.as_mut().unwrap().draw(
                    frame,
                    phase,
                    update,
                    capture,
                    deadline,
                    &images[phase],
                    videos[phase].upload(),
                )
            }
            #[cfg(not(feature = "preview"))]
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
    if pixels {
        std::fs::create_dir_all(&path).unwrap();
        let frames = match task {
            "full-pixels" => material_frames(),
            "aft-pixels" => fixture::aft_matrix(),
            _ => pixel_frames(),
        };
        let mut index = 0;
        for (i, f) in frames.iter().enumerate() {
            for phase in 0..if task == "aft-pixels" { 1 } else { 2 } {
                let (_, _, _, img) = render(
                    f,
                    phase,
                    i % 3 != 1,
                    true,
                    Instant::now() + Duration::from_secs(2),
                );
                let image = img.unwrap();
                std::fs::write(path.join(format!("{index:04}.rgba")), &image).unwrap();
                println!("{index:04} {:016x}", fixture::pixel_hash(&image));
                index += 1;
            }
        }
        // A long sequence alternates updates with reuse of the latest image;
        // nonconsecutive use of a version exercises slot retirement.
        let f = workload();
        for i in 0..if task == "pixels" { 48 } else { 0 } {
            let (_, _, _, img) = render(
                &f,
                i % 2,
                i % 4 != 1,
                true,
                Instant::now() + Duration::from_secs(2),
            );
            let image = img.unwrap();
            std::fs::write(path.join(format!("{index:04}.rgba")), &image).unwrap();
            println!("{index:04} {:016x}", fixture::pixel_hash(&image));
            index += 1;
        }
        println!("captures={index}");
        #[cfg(feature = "preview")]
        if let Some(host) = candidate.as_mut() {
            host.check_lifecycle(&window, &f, &images[0], videos[0].upload(), w, h);
            if task == "aft-pixels" {
                host.graph_lifecycle(
                    &fixture::chained_aft(),
                    &images[0],
                    videos[0].upload(),
                    w,
                    h,
                );
            }
        }
        #[cfg(feature = "facade")]
        if kind == "facade-preview" && task == "pixels" {
            integrated.as_mut().unwrap().lifecycle(
                &full_workload(),
                &images[0],
                videos[0].upload(),
                w,
                h,
            );
        }
    } else {
        let f = if task == "full-bench" {
            full_workload()
        } else {
            workload()
        };
        for i in 0..120 {
            let _ = render(
                &f,
                i % 2,
                true,
                false,
                Instant::now() + Duration::from_secs(2),
            );
        }
        allocations.set((0, 0));
        let epoch = Instant::now();
        let mut cadence = Cadence::new(epoch, fps * 1000);
        let mut draws = Vec::with_capacity(frames);
        let mut presents = Vec::with_capacity(frames);
        let mut intervals = Vec::with_capacity(frames);
        let (mut done, mut accepted, mut missed, mut over) = (0, 0, 0, 0);
        let mut last = None;
        events
            .run_app(&mut Runner(|| {
                if done == frames {
                    return false;
                }
                let deadline = if let Some(c) = cadence.as_mut() {
                    let d = c.next(Instant::now());
                    missed += d.missed_ticks;
                    Cadence::wait(d.target, Duration::from_micros(800));
                    d.target + Duration::from_micros(1500)
                } else {
                    Instant::now() + Duration::from_millis(250)
                };
                let (ok, d, p, _) = render(&f, done % 2, done % 4 != 1, false, deadline);
                draws.push(d);
                if fps != 0 && d > 1_000_000_000 / fps {
                    over += 1;
                }
                if ok {
                    accepted += 1;
                    presents.push(p);
                    let now = Instant::now();
                    if let Some(t) = last {
                        intervals.push(ns(now - t));
                    }
                    last = Some(now);
                }
                done += 1;
                done < frames
            }))
            .unwrap();
        println!(
            "backend={kind} strategy={strategy} upload={upload} sprites={} ops={} updates=75% frames={done} accepted={accepted} fps={fps} pressure={pressure} requests/s={:.2} missed={missed} over={over}",
            f.sprite_instances.len(),
            f.ops.len(),
            accepted as f64 / epoch.elapsed().as_secs_f64()
        );
        println!(
            "targets={} textured_instances={} target_ops={}",
            f.render_targets.len(),
            f.tmesh_instances.len(),
            f.render_targets.iter().map(|t| t.ops.len()).sum::<usize>()
        );
        let (a, r) = allocations.get();
        println!("render_allocs={a} render_reallocs={r}");
        report("draw_with_updates", draws);
        report("present", presents);
        report("accepted_interval", intervals);
    }
    if let Some((mut s, textures)) = base {
        for t in textures.0.iter().flatten() {
            native::delete_texture(&s, t);
        }
        native::cleanup(&mut s);
    }
}
#[cfg(feature = "preview")]
#[path = "scene_host.rs"]
mod preview_host;

#[cfg(feature = "facade")]
#[path = "facade_host.rs"]
mod facade_host;
