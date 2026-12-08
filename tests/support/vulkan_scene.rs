// Shared main-pass reference inputs. Both renderers consume these exact
// RenderFrame records rather than reconstructing per-backend test geometry.
use deadlib_render_core::*;

#[allow(dead_code)]
#[path = "draw_batching.rs"]
mod fixtures;

pub fn camera(op: &mut DrawOp) -> &mut u8 {
    match op {
        DrawOp::Sprite(run) => &mut run.camera,
        DrawOp::Mesh(run) => &mut run.camera,
        DrawOp::TexturedMesh(run) => &mut run.camera,
    }
}

pub fn interleaved_frame(blend: BlendMode, depth: bool, glow: bool, cached: bool) -> RenderFrame {
    let sprites = fixtures::fixture(0, blend, false, glow);
    let meshes = fixtures::fixture(1, blend, false, false);
    let mut frame = fixtures::fixture(2, blend, depth, glow);
    frame.sprite_instances = sprites.sprite_instances;
    frame.mesh_vertices = meshes.mesh_vertices;
    if !cached {
        frame.tmesh_geometries[0].cache_key = 0;
    }
    let mut matrix = ProjectionMatrix::IDENTITY.to_cols_array();
    matrix[12] = 0.15;
    matrix[13] = -0.2;
    frame.cameras[0] = ProjectionMatrix::from_cols_array(&matrix);
    let DrawOp::Sprite(mut yuv) = sprites.ops[0] else {
        unreachable!()
    };
    yuv.texture_handle = 8;
    let kinds = [
        sprites.ops[0],
        DrawOp::Sprite(yuv),
        frame.ops[0],
        meshes.ops[0],
    ];
    frame.ops.clear();
    for (first, first_op) in kinds.iter().enumerate() {
        for (second, second_op) in kinds.iter().enumerate() {
            let selected = [0, 1, u8::MAX][(first + second) % 3];
            for mut op in [*first_op, *second_op] {
                *camera(&mut op) = selected;
                frame.ops.push(op);
            }
        }
    }
    frame
}

pub fn rgba_pixels() -> [u8; 64] {
    std::array::from_fn(|i| {
        let pixel = i / 4;
        [
            180 + (pixel % 4) as u8 * 20,
            160 + (pixel / 4) as u8 * 20,
            230,
            100,
        ][i % 4]
    })
}

pub fn yuv_upload() -> Yuv420Upload<'static> {
    Yuv420Upload {
        width: 4,
        height: 4,
        y: &[
            80, 120, 160, 200, 160, 120, 80, 100, 140, 180, 220, 220, 180, 140, 100, 160,
        ],
        u: &[100; 4],
        v: &[160; 4],
        levels: [0.0, 1.0, 0.5, 1.0],
        coeffs: [1.402, -0.344136, -0.714136, 1.772],
    }
}

// Covers all blend and independent depth combinations, retained/transient
// geometry, camera fallback, masked textures and nearest/repeat overrides.
// Multiple overlapping depths and changing vertex ranges exercise uploads
// on successive frames (not just repeatedly rendering static GPU data).
pub fn pixel_matrix() -> Vec<RenderFrame> {
    let mut frames = Vec::new();
    for cached in [false, true] {
        for blend in [
            BlendMode::Alpha,
            BlendMode::Add,
            BlendMode::Multiply,
            BlendMode::Subtract,
            BlendMode::NoEffect,
        ] {
            for depth in DepthMode::ALL {
                let mut frame =
                    interleaved_frame(blend, depth.tests(), (frames.len() % 2) == 1, cached);
                let mut mesh_index = 0;
                for op in &mut frame.ops {
                    match op {
                        DrawOp::TexturedMesh(run) => {
                            run.instance_start = mesh_index % 4;
                            mesh_index += 1;
                            run.depth_test = depth.tests();
                            run.depth_write = depth.writes();
                            run.depth_test_on_fail = depth.on_fail();
                            run.clear_depth = mesh_index == 4 && depth != DepthMode::Off;
                            run.sampler = if mesh_index % 2 == 0 {
                                Some(MeshSampler::Override {
                                    filter: SamplerFilter::Nearest,
                                    wrap: SamplerWrap::Clamp,
                                })
                            } else {
                                None
                            };
                        }
                        DrawOp::Sprite(run) => {
                            run.instance_start = (mesh_index + u32::from(run.camera)) % 4;
                        }
                        DrawOp::Mesh(run) => {
                            run.vertex_start = (mesh_index % 4) * 6;
                        }
                    }
                }
                frames.push(frame);
            }
        }
    }
    frames
}

pub fn pixel_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, byte| {
        (h ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

pub fn offscreen(frame: RenderFrame) -> RenderFrame {
    fixtures::offscreen(frame)
}

fn rename_single_target(frame: &mut RenderFrame, handle: TextureHandle) {
    frame.render_targets[0].texture_handle = handle;
    let DrawOp::Sprite(run) = &mut frame.ops[0] else {
        unreachable!()
    };
    run.texture_handle = handle;
}

/// Three ordered target passes, each with its own vertex/geometry stream.
/// Later passes sample the previous target using different filtering.
pub fn chained_aft() -> RenderFrame {
    let mut frame = offscreen(interleaved_frame(BlendMode::Alpha, true, false, false));
    rename_single_target(&mut frame, render_target_texture_handle(100));
    for i in 1..=2 {
        let mut next = offscreen(interleaved_frame(BlendMode::Add, true, true, false));
        rename_single_target(&mut next, render_target_texture_handle(100 + i));
        let target = &mut next.render_targets[0];
        target.float_color = i == 1;
        target.depth = i == 2;
        target.alpha = i == 1;
        target.width = 71 - i as u32 * 4;
        target.height = 67 - i as u32 * 3;
        target.viewport = [target.width - 3, target.height - 5];
        let instance_start = target.sprite_instances.len() as u32;
        target
            .sprite_instances
            .extend_from_slice(&frame.sprite_instances);
        let DrawOp::Sprite(mut sample) = frame.ops[0] else {
            unreachable!()
        };
        sample.instance_start += instance_start;
        sample.texture_handle = render_target_sample_handle(sample.texture_handle, i == 1);
        target.ops.push(DrawOp::Sprite(sample));
        frame.render_targets.append(&mut next.render_targets);
        frame.sprite_instances = next.sprite_instances;
        frame.ops = next.ops;
    }
    frame
}

/// Every main-pass pixel fixture inside each AFT attachment/alpha family,
/// plus ordered graph, retained inactive target and preservation sequences.
pub fn aft_matrix() -> Vec<RenderFrame> {
    let mut frames = Vec::new();
    for float in [false, true] {
        for depth in [false, true] {
            for alpha in [false, true] {
                for mut frame in pixel_matrix().into_iter().map(offscreen) {
                    let target = &mut frame.render_targets[0];
                    target.float_color = float;
                    target.depth = depth;
                    target.alpha = alpha;
                    target.width = 67;
                    target.height = 69;
                    target.viewport = [59, 61];
                    frames.push(frame);
                }
                // New target requesting preserve must start with a clear.
                let mut first = offscreen(fixtures::fixture(2, BlendMode::Alpha, true, false));
                rename_single_target(
                    &mut first,
                    render_target_texture_handle(11 + frames.len() as u64),
                );
                let target = &mut first.render_targets[0];
                target.float_color = float;
                target.depth = depth;
                target.alpha = alpha;
                target.preserve = true;
                target.ops.truncate(1);
                frames.push(first.clone());
                let mut empty = first.clone();
                empty.render_targets[0].ops.clear();
                frames.push(empty.clone()); // preserved color/depth
                let mut behind = first.clone();
                behind.render_targets[0].tmesh_instances[0].model_col3[2] = 0.9;
                behind.render_targets[0].tmesh_instances[0].tint = [1.0, 0.0, 0.0, 0.9];
                frames.push(behind); // preserved depth matters
                empty.render_targets[0].preserve = false;
                frames.push(empty.clone()); // explicit clear
                frames.push(first.clone()); // draw again
                empty.render_targets[0].preserve = true;
                empty.render_targets[0].width /= 2;
                empty.render_targets[0].height /= 2;
                frames.push(empty.clone()); // resized target must clear
                empty.render_targets.clear();
                frames.push(empty); // inactive target remains sampleable
            }
        }
    }
    let graph = chained_aft();
    frames.push(graph.clone());
    let mut preserved = graph.clone();
    for target in &mut preserved.render_targets {
        target.preserve = true;
        target.ops.clear();
    }
    frames.push(preserved);
    let mut forward = graph.clone();
    forward.render_targets.rotate_left(1);
    // Existing targets are replaced by position; a forward reference to the
    // newly allocated final target must observe initialized zero, not garbage.
    frames.push(forward);
    frames.push(graph);
    frames
}

pub const AFT_CASE_COUNT: usize = 8 * (60 + 7) + 4;

/// Deterministic video frames with real-sized luma/chroma planes. The pixel
/// matrix also exercises partial updates with non-four-byte chroma rows.
pub struct VideoFrame {
    pub rgba: [u8; 64],
    width: u32,
    height: u32,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    levels: [f32; 4],
    coeffs: [f32; 4],
}
impl VideoFrame {
    pub fn rgba_extent(&self) -> [u32; 2] {
        if self.width == 6 { [2, 3] } else { [4, 4] }
    }
    pub fn rgba_pixels(&self) -> &[u8] {
        let [w, h] = self.rgba_extent();
        &self.rgba[..(w * h * 4) as usize]
    }
    pub fn new(width: u32, height: u32, phase: u32) -> Self {
        let pixels = width as usize * height as usize;
        let plane = |len: usize, salt: u32| {
            (0..len)
                .map(|i| {
                    (32 + ((i as u32).wrapping_mul(salt).wrapping_add(phase * 37) % 192)) as u8
                })
                .collect()
        };
        Self {
            rgba: std::array::from_fn(|i| {
                if i % 4 == 3 {
                    100 + phase as u8 * 15
                } else {
                    (i as u32 * 17 + phase * 53) as u8
                }
            }),
            width,
            height,
            y: plane(pixels, 7),
            u: plane(pixels / 4, 3),
            v: plane(pixels / 4, 11),
            levels: if phase % 2 == 0 {
                [1.0, 0.0, 1.0, -0.5]
            } else {
                [1.1, -0.05, 1.05, -0.52]
            },
            coeffs: if phase % 2 == 0 {
                [1.402, -0.344136, -0.714136, 1.772]
            } else {
                [1.5748, -0.187324, -0.468124, 1.8556]
            },
        }
    }
    pub fn upload(&self) -> Yuv420Upload<'_> {
        Yuv420Upload {
            width: self.width,
            height: self.height,
            y: &self.y,
            u: &self.u,
            v: &self.v,
            levels: self.levels,
            coeffs: self.coeffs,
        }
    }
}
pub fn video_frames() -> [VideoFrame; 2] {
    [VideoFrame::new(640, 360, 0), VideoFrame::new(640, 360, 1)]
}
pub const VIDEO_CASES: [(bool, &[usize]); 8] = [
    (false, &[]),
    (false, &[1]),
    (true, &[]),
    (true, &[2]),
    (false, &[0, 1]),
    (true, &[1]),
    (false, &[0]),
    (true, &[]),
];
