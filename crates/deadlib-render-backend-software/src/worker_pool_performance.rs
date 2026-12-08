//! Worker scheduling benchmark. It executes the real prepare/bin/stripe
//! raster path, without requiring a window or timing presentation.
use super::*;
use deadlib_render_core::{
    INVALID_TMESH_CACHE_KEY, MeshRun, MeshVertex, TexturedMeshRun, TexturedMeshVertex,
    TexturedMeshVertices,
};
use std::{hint::black_box, time::Duration};

#[derive(Clone, Copy, Debug)]
enum Workload {
    Sparse,
    Notes,
    Uneven,
    Mixed,
}

struct Textures(Texture);
impl TextureLookup for Textures {
    fn software_texture(&self, handle: TextureHandle) -> Option<&Texture> {
        (handle == 7).then_some(&self.0)
    }
}
fn textures() -> Textures {
    Textures(Texture {
        image: RgbaImage::from_fn(32, 32, |x, y| {
            deadlib_image::Rgba([
                (x * 7 + y * 3) as u8,
                (x * 3 + y * 7) as u8,
                (x * 5 + y * 11) as u8,
                if (x + y) % 5 == 0 { 0 } else { 255 },
            ])
        }),
        sampler: SamplerDesc {
            filter: SamplerFilter::Nearest,
            wrap: SamplerWrap::Clamp,
            mipmaps: false,
        },
        opaque: false,
        yuv420: false,
        half_pixels: Vec::new(),
    })
}
fn sprite(x: f32, y: f32, w: f32, h: f32, alpha: f32) -> SpriteInstanceRaw {
    SpriteInstanceRaw {
        center: [x, y, 0.0, 1.0],
        size: [w, h],
        rot_sin_cos: [0.0, 1.0],
        tint: [0.8, 0.7, 0.9, alpha],
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        local_offset: [0.0, 0.0],
        local_offset_rot_sin_cos: [0.0, 1.0],
        edge_fade: [0.0; 4],
        texture_mask: 0.0,
    }
}
fn fixture(kind: Workload) -> RenderFrame {
    let mut frame = RenderFrame {
        clear_color: [0.025, 0.05, 0.075, 1.0],
        render_targets: Vec::new(),
        cameras: vec![Matrix4::IDENTITY],
        sprite_instances: Vec::new(),
        mesh_vertices: Vec::new(),
        tmesh_instances: Vec::new(),
        tmesh_geometries: Vec::new(),
        ops: Vec::new(),
    };
    match kind {
        Workload::Sparse => frame
            .sprite_instances
            .push(sprite(-0.7, 0.75, 0.1, 0.08, 1.0)),
        Workload::Notes | Workload::Uneven | Workload::Mixed => {
            for i in 0..96 {
                let x = (i % 8) as f32 * 0.21 - 0.75;
                let y = if matches!(kind, Workload::Uneven) {
                    0.2 + (i / 8) as f32 * 0.055
                } else {
                    -0.9 + (i / 8) as f32 * 0.15
                };
                frame.sprite_instances.push(sprite(
                    x,
                    y,
                    0.11,
                    0.14,
                    if i % 7 == 0 { 0.65 } else { 1.0 },
                ));
            }
        }
    }
    frame.ops.push(DrawOp::Sprite(SpriteRun {
        instance_start: 0,
        instance_count: frame.sprite_instances.len() as u32,
        blend: BlendMode::Alpha,
        texture_handle: 7,
        camera: 0,
    }));
    if matches!(kind, Workload::Mixed) {
        frame.mesh_vertices.extend([
            MeshVertex {
                pos: [-0.9, -0.75],
                color: [0.8, 0.1, 0.4, 0.7],
            },
            MeshVertex {
                pos: [0.8, -0.65],
                color: [0.1, 0.9, 0.5, 0.6],
            },
            MeshVertex {
                pos: [-0.1, 0.9],
                color: [0.3, 0.7, 1.0, 0.9],
            },
        ]);
        frame.ops.push(DrawOp::Mesh(MeshRun {
            vertex_start: 0,
            vertex_count: 3,
            blend: BlendMode::Alpha,
            camera: 0,
        }));
        let vertices: Arc<[TexturedMeshVertex]> = [
            ([-0.95, -0.9, 0.1], [0.0, 1.0]),
            ([0.95, -0.9, 0.1], [1.0, 1.0]),
            ([0.0, 0.9, 0.1], [0.5, 0.0]),
        ]
        .into_iter()
        .map(|(pos, uv)| TexturedMeshVertex {
            normal: [0.0, 0.0, 1.0, 0.0],
            pos,
            uv,
            color: [0.8, 0.9, 0.7, 0.7],
            tex_matrix_scale: [1.0, 1.0],
        })
        .collect::<Vec<_>>()
        .into();
        frame.tmesh_geometries.push(TexturedMeshGeometry {
            vertices: TexturedMeshVertices::Shared(vertices),
            cache_key: INVALID_TMESH_CACHE_KEY,
        });
        frame.tmesh_instances.push(TexturedMeshInstanceRaw::new(
            Matrix4::IDENTITY,
            [1.0, 1.0, 1.0, 0.7],
            [1.0, 1.0],
            [0.0, 0.0],
            [0.0, 0.0],
            false,
        ));
        frame.ops.push(DrawOp::TexturedMesh(TexturedMeshRun {
            sampler: None,
            additive_texture: 0,
            geometry: 0,
            instance_start: 0,
            instance_count: 1,
            blend: BlendMode::Alpha,
            texture_handle: 7,
            camera: 0,
            depth_test: true,
            depth_write: true,
            depth_test_on_fail: false,
            clear_depth: true,
        }));
    }
    frame
}

struct Scratch {
    pixels: Vec<u32>,
    depth: Vec<f32>,
    objects: Vec<PreparedObject>,
    mesh: Vec<PreparedTriangle<ScreenVertexColor>>,
    tmesh: Vec<PreparedTriangle<ScreenVertexTexColor>>,
    bins: StripeBins,
}
impl Scratch {
    fn new(w: usize, h: usize) -> Self {
        Self {
            pixels: vec![0; w * h],
            depth: vec![1.0; w * h],
            objects: Vec::with_capacity(1024),
            mesh: Vec::with_capacity(MESH_STAGE_VERTEX_CAP / 3),
            tmesh: Vec::with_capacity(MESH_STAGE_VERTEX_CAP / 3),
            bins: StripeBins::warmed(),
        }
    }
    fn pass(
        &mut self,
        pool: Option<&mut WorkerPool>,
        frame: &RenderFrame,
        textures: &Textures,
        w: usize,
        h: usize,
    ) -> u32 {
        let pass = SoftwarePass::from(frame);
        let fixed = prepare_objects(
            pass,
            Matrix4::IDENTITY,
            textures,
            w,
            h,
            &mut self.objects,
            &mut self.mesh,
            &mut self.tmesh,
            h.div_ceil(SOFTWARE_ROW_CHUNK) >= MIN_STAGE_MESH_STRIPES,
        );
        self.bins.build(&self.objects, &self.mesh, &self.tmesh, h);
        let clear = pack_rgba(frame.clear_color);
        let draw = |index: usize, pixels: &mut [u32], depth: &mut [f32]| {
            pixels.fill(clear);
            let y = index * SOFTWARE_ROW_CHUNK;
            draw_rows(
                pass,
                &self.objects,
                Some(self.bins.stripe(index)),
                &self.mesh,
                &self.tmesh,
                textures,
                w,
                h,
                y,
                y + pixels.len() / w,
                &mut byte_writer(pixels),
                fixed,
                depth,
            )
        };
        let chunk = w * SOFTWARE_ROW_CHUNK;
        if let Some(pool) = pool {
            pool.run(&mut self.pixels, &mut self.depth, chunk, draw)
        } else {
            self.pixels
                .chunks_mut(chunk)
                .zip(self.depth.chunks_mut(chunk))
                .enumerate()
                .map(|(i, (p, d))| draw(i, p, d))
                .fold(0, u32::saturating_add)
        }
    }
}

#[test]
fn worker_pool_raster_matches_serial_stripes() {
    let textures = textures();
    for (w, h) in [(77, 65), (160, 111), (160, 401)] {
        for kind in [
            Workload::Sparse,
            Workload::Notes,
            Workload::Uneven,
            Workload::Mixed,
        ] {
            let frame = fixture(kind);
            let mut serial = Scratch::new(w, h);
            let expected = serial.pass(None, &frame, &textures, w, h);
            for n in [2, 3, 4, 8] {
                let mut pool = WorkerPool::new(n).unwrap();
                let mut parallel = Scratch::new(w, h);
                // Vary existing depth and repeat to cover consecutive dispatches.
                for _ in 0..3 {
                    let actual = parallel.pass(Some(&mut pool), &frame, &textures, w, h);
                    assert_eq!(actual, expected, "{kind:?} {w}x{h} {n} workers");
                    assert_eq!(parallel.pixels, serial.pixels);
                    assert_eq!(parallel.depth, serial.depth);
                }
            }
        }
    }
}

#[test]
#[ignore = "release-only raster worker benchmark"]
fn worker_pool_raster_benchmark() {
    let textures = textures();
    let cap = std::thread::available_parallelism().map_or(1, usize::from);
    let samples = std::env::var("DEADSYNC_WORKER_SAMPLES")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(7)
        .max(1);
    let cases = [
        (320, 65, 2, Workload::Sparse),
        (640, 480, 4, Workload::Sparse),
        (1280, 720, 8, Workload::Sparse),
        (1920, 1080, 16, Workload::Sparse),
        (1920, 1080, 44, Workload::Sparse),
        (1280, 720, 4, Workload::Notes),
        (1920, 1080, 8, Workload::Notes),
        (1920, 1080, 22, Workload::Notes),
        (1920, 1080, 44, Workload::Notes),
        (1920, 1080, 8, Workload::Uneven),
        (1920, 1080, 44, Workload::Uneven),
        (1920, 1080, 4, Workload::Mixed),
        (1920, 1080, 16, Workload::Mixed),
        (3840, 2160, 22, Workload::Mixed),
        (3840, 2160, 44, Workload::Mixed),
    ];
    for (w, h, n, kind) in cases {
        if n > cap {
            continue;
        }
        let frame = fixture(kind);
        let mut scratch = Scratch::new(w, h);
        let started = Instant::now();
        let mut pool = WorkerPool::new(n).unwrap();
        let init = started.elapsed().as_micros();
        for _ in 0..8 {
            black_box(scratch.pass(Some(&mut pool), &frame, &textures, w, h));
        }
        let mut times = Vec::new();
        let mut counts = Vec::new();
        let mut checksum = 0u64;
        for _ in 0..samples {
            let start = Instant::now();
            let mut count = 0;
            let mut vertices = 0;
            while start.elapsed() < Duration::from_millis(60) || count < 4 {
                vertices = black_box(scratch.pass(Some(&mut pool), &frame, &textures, w, h));
                black_box(&scratch.pixels);
                black_box(&scratch.depth);
                count += 1;
            }
            times.push(start.elapsed().as_secs_f64() * 1e6 / f64::from(count));
            counts.push(count);
            checksum = scratch.pixels.iter().fold(u64::from(vertices), |a, &p| {
                a.wrapping_mul(31).wrapping_add(u64::from(p))
            });
        }
        times.sort_by(f64::total_cmp);
        println!(
            "worker {kind:?} {w}x{h} n={n} init_us={init} median_us={:.2} best={:.2} worst={:.2} frames={counts:?} checksum={checksum:016x}",
            times[times.len() / 2],
            times[0],
            times[times.len() - 1]
        );
    }
}
