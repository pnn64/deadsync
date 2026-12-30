//! Thin developer bridge from actual DS RenderFrame records into the independent
//! API. No legacy backend is linked into the preview library itself.
use super::*;
use deadlib_render_backend_gl::{FrameOutcome, UploadMode, WglOptions, WglProfile, scene};
use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
fn sampler(i: usize) -> scene::Sampler {
    let s = super::sampler(i);
    scene::Sampler {
        filter: if s.filter == SamplerFilter::Nearest {
            scene::Filter::Nearest
        } else {
            scene::Filter::Linear
        },
        wrap: if s.wrap == SamplerWrap::Repeat {
            scene::Wrap::Repeat
        } else {
            scene::Wrap::Clamp
        },
    }
}
fn rgba(image: &RgbaImage) -> scene::TextureData<'_> {
    scene::TextureData::Rgba {
        width: image.width(),
        height: image.height(),
        pixels: image.as_raw(),
    }
}
fn yuv(v: Yuv420Upload<'_>) -> scene::TextureData<'_> {
    scene::TextureData::Yuv420 {
        width: v.width,
        height: v.height,
        y: v.y,
        u: v.u,
        v: v.v,
        levels: v.levels,
        coeffs: v.coeffs,
    }
}
fn blend(b: BlendMode) -> scene::Blend {
    match b {
        BlendMode::Alpha => scene::Blend::Alpha,
        BlendMode::Add => scene::Blend::Add,
        BlendMode::Multiply => scene::Blend::Multiply,
        BlendMode::Subtract => scene::Blend::Subtract,
        BlendMode::NoEffect => scene::Blend::NoEffect,
    }
}
// The two records have exactly the same repr(C), plain-float fields. Borrow
// their bytes directly; this checks all offsets and alignment at compile time.
const _: () = {
    assert!(
        size_of::<SpriteInstanceRaw>() == size_of::<scene::FullSprite>()
            && align_of::<SpriteInstanceRaw>() == align_of::<scene::FullSprite>()
    );
    assert!(
        size_of::<MeshVertex>() == size_of::<scene::MeshVertex>()
            && align_of::<MeshVertex>() == align_of::<scene::MeshVertex>()
    );
};
macro_rules! offsets {($a:ty,$b:ty,$($f:ident),*)=>{const _:()={$(assert!(std::mem::offset_of!($a,$f)==std::mem::offset_of!($b,$f));)*};};}
offsets!(
    SpriteInstanceRaw,
    scene::FullSprite,
    center,
    size,
    rot_sin_cos,
    tint,
    uv_scale,
    uv_offset,
    local_offset,
    local_offset_rot_sin_cos,
    edge_fade,
    texture_mask
);
offsets!(MeshVertex, scene::MeshVertex, pos, color);
offsets!(
    TexturedMeshVertex,
    scene::TexturedVertex,
    normal,
    pos,
    uv,
    color,
    tex_matrix_scale
);
offsets!(
    TexturedMeshInstanceRaw,
    scene::TexturedInstance,
    model_col0,
    model_col1,
    model_col2,
    model_col3,
    tint,
    uv_scale,
    uv_offset,
    uv_tex_shift,
    texture_mask,
    cull_mode,
    sphere_rows,
    additive_uv,
    additive_texture
);
const _: () = {
    assert!(
        size_of::<TexturedMeshVertex>() == size_of::<scene::TexturedVertex>()
            && align_of::<TexturedMeshVertex>() == align_of::<scene::TexturedVertex>()
    );
    assert!(
        size_of::<TexturedMeshInstanceRaw>() == size_of::<scene::TexturedInstance>()
            && align_of::<TexturedMeshInstanceRaw>() == align_of::<scene::TexturedInstance>()
    );
};
fn sprites(s: &[SpriteInstanceRaw]) -> &[scene::FullSprite] {
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
}
fn meshes(s: &[MeshVertex]) -> &[scene::MeshVertex] {
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
}
fn vertices(s: &[TexturedMeshVertex]) -> &[scene::TexturedVertex] {
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
}
fn instances(s: &[TexturedMeshInstanceRaw]) -> &[scene::TexturedInstance] {
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
}
fn mesh_sampler(s: Option<MeshSampler>) -> scene::MeshSampler {
    match s {
        None => scene::MeshSampler::DefaultRepeat,
        Some(MeshSampler::Texture) => scene::MeshSampler::Texture,
        Some(MeshSampler::Override { filter, wrap }) => {
            scene::MeshSampler::Override(scene::Sampler {
                filter: if filter == SamplerFilter::Nearest {
                    scene::Filter::Nearest
                } else {
                    scene::Filter::Linear
                },
                wrap: if wrap == SamplerWrap::Repeat {
                    scene::Wrap::Repeat
                } else {
                    scene::Wrap::Clamp
                },
            })
        }
    }
}
#[derive(Clone, Copy)]
struct PassRange {
    camera_start: usize,
    camera_end: usize,
    op_start: usize,
    op_end: usize,
}
const MAX_PASSES: usize = 16;
pub(super) struct Host {
    renderer: scene::SceneRenderer,
    pub(super) wait_ns: u64,
    textures: [scene::TextureId; 3],
    projection: scene::Matrix,
    cameras: Vec<scene::Matrix>,
    ops: Vec<scene::DrawOp>,
    sprite_stream: Vec<scene::FullSprite>,
    mesh_stream: Vec<scene::MeshVertex>,
    vertex_stream: Vec<scene::TexturedVertex>,
    instance_stream: Vec<scene::TexturedInstance>,
    geometry_sources: Vec<scene::Geometry>,
    retained: std::collections::HashMap<u64, (scene::GeometryId, usize)>,
    passes: Vec<PassRange>,
}
impl Host {
    pub(super) fn has_swap_control(&self) -> bool {
        self.renderer.has_swap_control()
    }

    pub fn new(
        window: &Arc<Window>,
        w: u32,
        h: u32,
        projection: ProjectionMatrix,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
        fixed: &RgbaImage,
        strategy: &str,
        upload: &str,
    ) -> Self {
        let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
            panic!("Win32 window")
        };
        let mode = match upload {
            "auto" => UploadMode::Auto,
            "persistent" => UploadMode::Persistent,
            "subdata" => UploadMode::SubData,
            "mapped" => UploadMode::Mapped,
            "orphan" => UploadMode::Orphan,
            _ => panic!("upload"),
        };
        let slots: usize = std::env::var("DEADLIB_GL_SCENE_SLOTS")
            .ok()
            .map_or(2, |v| v.parse().unwrap());
        let force = std::env::var_os("DEADLIB_GL_SCENE_LEGACY_BASE").is_some();
        let core = std::env::var_os("DEADLIB_GL_SCENE_CORE").is_some();
        let mut renderer = unsafe {
            scene::SceneRenderer::new_win32(
                raw.hwnd.get() as _,
                scene::SceneConfig {
                    width: w,
                    height: h,
                    max_sprites: 8192,
                    max_mesh_vertices: 2048,
                    max_textures: 16,
                    slots,
                    vsync: false,
                    upload: mode,
                    texture_versions: match strategy {
                        "ring" => scene::TextureVersions::Ring,
                        "single" => scene::TextureVersions::Single,
                        _ => panic!("texture versions"),
                    },
                    force_legacy_base: force,
                    gpu_timing: false,
                    max_targets: MAX_PASSES,
                    max_textured_vertices: 8192,
                    max_textured_instances: 2048,
                    ..Default::default()
                },
                WglOptions {
                    profile: if core {
                        WglProfile::Core
                    } else {
                        WglProfile::Compatibility
                    },
                    ..Default::default()
                },
            )
        }
        .unwrap();
        println!(
            "preview {} device={} upload={:?} base_instance={} slots={slots}",
            renderer.version(),
            renderer.device(),
            renderer.upload_mode(),
            renderer.base_instance()
        );
        let textures = [
            renderer
                .create_texture(rgba(image), sampler(0), true)
                .unwrap(),
            renderer
                .create_texture(yuv(video), sampler(1), true)
                .unwrap(),
            renderer
                .create_texture(rgba(fixed), sampler(2), false)
                .unwrap(),
        ];
        let stale = renderer
            .create_texture(rgba(fixed), sampler(2), false)
            .unwrap();
        renderer.delete_texture(stale).unwrap();
        let fresh = renderer
            .create_texture(rgba(fixed), sampler(2), false)
            .unwrap();
        assert_ne!(stale, fresh);
        assert!(renderer.delete_texture(stale).is_err());
        renderer.delete_texture(fresh).unwrap();
        Self {
            renderer,
            wait_ns: 0,
            textures,
            projection: projection.to_cols_array(),
            cameras: Vec::with_capacity(128),
            ops: Vec::with_capacity(1024),
            sprite_stream: Vec::with_capacity(8192),
            mesh_stream: Vec::with_capacity(2048),
            vertex_stream: Vec::with_capacity(8192),
            instance_stream: Vec::with_capacity(2048),
            geometry_sources: Vec::with_capacity(256),
            retained: std::collections::HashMap::with_capacity(4096),
            passes: Vec::with_capacity(MAX_PASSES),
        }
    }
    pub fn check_lifecycle(
        &mut self,
        window: &Window,
        frame: &RenderFrame,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
        width: u32,
        height: u32,
    ) {
        let deadline = || Instant::now() + Duration::from_secs(2);
        let before = self
            .draw(frame, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        let update = scene::TextureUpdate {
            texture: self.textures[0],
            data: rgba(image),
        };
        let invalid = scene::TextureUpdate {
            texture: self.textures[2],
            data: rgba(image),
        };
        // Even a valid update preceding an invalid one must not alter the scene.
        let updates = [update, invalid];
        let empty = scene::SceneFrame {
            clear_color: [0.; 4],
            projection: self.projection,
            cameras: &[],
            sprites: &[],
            mesh: &[],
            textured_vertices: &[],
            textured_instances: &[],
            targets: &[],
            ops: &[],
            updates: &updates,
        };
        assert!(self.renderer.draw(&empty, deadline(), false).is_err());
        self.renderer.resize(0, 0).unwrap();
        let suspended = scene::SceneFrame {
            updates: &updates[..1],
            ..empty
        };
        assert!(matches!(
            self.renderer.draw(&suspended, deadline(), false).unwrap(),
            FrameOutcome::Deferred {
                reason: deadlib_render_backend_gl::DeferredReason::Suspended,
                ..
            }
        ));
        self.renderer.resize(width, height).unwrap();
        let after = self
            .draw(frame, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        assert_eq!(
            before, after,
            "rejected and suspended updates must not change image"
        );
        // Resize the real drawable, then restore and compare every pixel.
        let _ = window.request_inner_size(PhysicalSize::new(101, 79));
        let size = window.inner_size();
        assert_eq!((size.width, size.height), (101, 79));
        self.renderer.resize(size.width, size.height).unwrap();
        let resized = self
            .draw(frame, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        assert_eq!(resized.len(), 101 * 79 * 4);
        let _ = window.request_inner_size(PhysicalSize::new(width, height));
        self.renderer.resize(width, height).unwrap();
        let restored = self
            .draw(frame, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        assert_eq!(before, restored);
        self.renderer.wait_idle().unwrap();
        println!("lifecycle: invalid updates, suspension, actual resize, restore, idle passed");
    }
    pub fn graph_lifecycle(
        &mut self,
        frame: &RenderFrame,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
        width: u32,
        height: u32,
    ) {
        let deadline = || Instant::now() + Duration::from_secs(2);
        let specs: Vec<_> = frame
            .render_targets
            .iter()
            .map(|t| scene::OffscreenPass {
                handle: t.texture_handle,
                width: t.width,
                height: t.height,
                viewport: t.viewport,
                float_color: t.float_color,
                alpha: t.alpha,
                depth: t.depth,
                preserve: t.preserve,
                cameras: &[],
                ops: &[],
            })
            .collect();
        self.renderer.prepare_targets(&specs).unwrap();
        let before = self
            .draw(frame, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        let t = &specs[0];
        let bad_ops = [scene::DrawOp::Sprite(scene::SpriteRun {
            first: 0,
            count: 1,
            texture: scene::TextureRef::Target {
                handle: t.handle,
                nearest: false,
            },
            blend: scene::Blend::Alpha,
            camera: 0,
        })];
        let bad_pass = [scene::OffscreenPass {
            handle: t.handle,
            width: t.width,
            height: t.height,
            viewport: t.viewport,
            float_color: t.float_color,
            alpha: t.alpha,
            depth: t.depth,
            preserve: true,
            cameras: &[],
            ops: &bad_ops,
        }];
        let sprites = [scene::FullSprite::default()];
        let bad = scene::SceneFrame {
            clear_color: [0.; 4],
            projection: self.projection,
            cameras: &[],
            sprites: &sprites,
            mesh: &[],
            textured_vertices: &[],
            textured_instances: &[],
            targets: &bad_pass,
            ops: &[],
            updates: &[],
        };
        assert!(self.renderer.draw(&bad, deadline(), false).is_err());
        let changed = [scene::OffscreenPass {
            handle: t.handle,
            width: t.width + 1,
            height: t.height,
            viewport: t.viewport,
            float_color: t.float_color,
            alpha: t.alpha,
            depth: t.depth,
            preserve: false,
            cameras: &[],
            ops: &[],
        }];
        let suspended = scene::SceneFrame {
            targets: &changed,
            ..bad
        };
        self.renderer.resize(0, 0).unwrap();
        assert!(matches!(
            self.renderer.draw(&suspended, deadline(), false).unwrap(),
            FrameOutcome::Deferred {
                reason: deadlib_render_backend_gl::DeferredReason::Suspended,
                ..
            }
        ));
        self.renderer.resize(width, height).unwrap();
        let mut preserved = frame.clone();
        for p in &mut preserved.render_targets {
            p.preserve = true;
            p.ops.clear();
        }
        let after = self
            .draw(&preserved, 0, false, true, deadline(), image, video)
            .3
            .unwrap();
        assert_eq!(
            before, after,
            "rejected self-sampling or suspended resize changed preserved AFT"
        );
        println!(
            "AFT lifecycle: prewarm, reject same-attachment feedback, suspended resize and preserved color passed"
        );
    }
    fn texture_ref(&self, handle: TextureHandle) -> scene::TextureRef {
        if is_render_target_texture(handle) {
            scene::TextureRef::Target {
                handle: render_target_base_handle(handle),
                nearest: render_target_uses_nearest(handle),
            }
        } else {
            handle
                .checked_sub(7)
                .and_then(|i| self.textures.get(i as usize))
                .map_or(scene::TextureRef::Missing, |&id| id.into())
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn append_pass(
        &mut self,
        cameras: &[ProjectionMatrix],
        sprites_in: &[SpriteInstanceRaw],
        mesh_in: &[MeshVertex],
        instances_in: &[TexturedMeshInstanceRaw],
        geometries: &[TexturedMeshGeometry],
        ops: &[DrawOp],
        flatten: bool,
    ) -> PassRange {
        let range = PassRange {
            camera_start: self.cameras.len(),
            camera_end: self.cameras.len() + cameras.len(),
            op_start: self.ops.len(),
            op_end: self.ops.len() + ops.len(),
        };
        self.cameras
            .extend(cameras.iter().map(|m| m.to_cols_array()));
        let (sbase, mbase, ibase) = (
            self.sprite_stream.len() as u32,
            self.mesh_stream.len() as u32,
            self.instance_stream.len() as u32,
        );
        if flatten {
            self.sprite_stream.extend_from_slice(sprites(sprites_in));
            self.mesh_stream.extend_from_slice(meshes(mesh_in));
            self.instance_stream
                .extend_from_slice(instances(instances_in));
        }
        self.geometry_sources.clear();
        for geometry in geometries {
            let vs = vertices(&geometry.vertices);
            let retained = if geometry.cache_key == INVALID_TMESH_CACHE_KEY {
                None
            } else if let Some(&(id, n)) = self.retained.get(&geometry.cache_key) {
                (n == vs.len()).then_some(id)
            } else {
                self.renderer.retain_geometry(vs).ok().inspect(|&id| {
                    self.retained.insert(geometry.cache_key, (id, vs.len()));
                })
            };
            let source = if let Some(id) = retained {
                scene::Geometry::Retained(id)
            } else {
                let first = self.vertex_stream.len() as u32;
                self.vertex_stream.extend_from_slice(vs);
                scene::Geometry::Transient {
                    first,
                    count: vs.len() as u32,
                }
            };
            self.geometry_sources.push(source);
        }
        for op in ops {
            let op = match *op {
                DrawOp::Sprite(r) => scene::DrawOp::Sprite(scene::SpriteRun {
                    first: sbase + r.instance_start,
                    count: r.instance_count,
                    texture: self.texture_ref(r.texture_handle),
                    blend: blend(r.blend),
                    camera: r.camera,
                }),
                DrawOp::Mesh(r) => scene::DrawOp::Mesh(scene::MeshRun {
                    first: mbase + r.vertex_start,
                    count: r.vertex_count,
                    blend: blend(r.blend),
                    camera: r.camera,
                }),
                DrawOp::TexturedMesh(r) => scene::DrawOp::Textured(scene::TexturedRun {
                    first: ibase + r.instance_start,
                    count: r.instance_count,
                    geometry: self.geometry_sources[r.geometry as usize],
                    texture: self.texture_ref(r.texture_handle),
                    additive: self.texture_ref(r.additive_texture),
                    blend: blend(r.blend),
                    camera: r.camera,
                    sampler: mesh_sampler(r.sampler),
                    depth: scene::Depth::from_flags(
                        r.depth_test,
                        r.depth_write,
                        r.depth_test_on_fail,
                    ),
                    clear_depth: r.clear_depth,
                }),
            };
            self.ops.push(op);
        }
        range
    }
    pub fn draw(
        &mut self,
        frame: &RenderFrame,
        _phase: usize,
        update: bool,
        capture: bool,
        deadline: Instant,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
    ) -> (bool, u64, u64, Option<Vec<u8>>) {
        self.cameras.clear();
        self.ops.clear();
        self.sprite_stream.clear();
        self.mesh_stream.clear();
        self.vertex_stream.clear();
        self.instance_stream.clear();
        self.passes.clear();
        let flatten = !frame.render_targets.is_empty();
        for t in &frame.render_targets {
            let range = self.append_pass(
                &t.cameras,
                &t.sprite_instances,
                &t.mesh_vertices,
                &t.tmesh_instances,
                &t.tmesh_geometries,
                &t.ops,
                true,
            );
            self.passes.push(range);
        }
        let main = self.append_pass(
            &frame.cameras,
            &frame.sprite_instances,
            &frame.mesh_vertices,
            &frame.tmesh_instances,
            &frame.tmesh_geometries,
            &frame.ops,
            flatten,
        );
        assert!(self.passes.len() <= MAX_PASSES);
        let passes: [scene::OffscreenPass<'_>; MAX_PASSES] = std::array::from_fn(|i| {
            if let Some(t) = frame.render_targets.get(i) {
                let p = self.passes[i];
                scene::OffscreenPass {
                    handle: t.texture_handle,
                    width: t.width,
                    height: t.height,
                    viewport: t.viewport,
                    float_color: t.float_color,
                    alpha: t.alpha,
                    depth: t.depth,
                    preserve: t.preserve,
                    cameras: &self.cameras[p.camera_start..p.camera_end],
                    ops: &self.ops[p.op_start..p.op_end],
                }
            } else {
                scene::OffscreenPass {
                    handle: 0,
                    width: 0,
                    height: 0,
                    viewport: [0; 2],
                    float_color: false,
                    alpha: false,
                    depth: false,
                    preserve: false,
                    cameras: &[],
                    ops: &[],
                }
            }
        });
        let (sprites, mesh, textured_instances) = if flatten {
            (
                &self.sprite_stream[..],
                &self.mesh_stream[..],
                &self.instance_stream[..],
            )
        } else {
            (
                sprites(&frame.sprite_instances),
                meshes(&frame.mesh_vertices),
                instances(&frame.tmesh_instances),
            )
        };
        let updates = [
            scene::TextureUpdate {
                texture: self.textures[0],
                data: rgba(image),
            },
            scene::TextureUpdate {
                texture: self.textures[1],
                data: yuv(video),
            },
        ];
        let view = scene::SceneFrame {
            clear_color: frame.clear_color,
            projection: self.projection,
            cameras: &self.cameras[main.camera_start..main.camera_end],
            sprites,
            mesh,
            textured_vertices: &self.vertex_stream,
            textured_instances,
            targets: &passes[..self.passes.len()],
            ops: &self.ops[main.op_start..main.op_end],
            updates: if update { &updates } else { &[] },
        };
        let start = Instant::now();
        let outcome = self.renderer.draw(&view, deadline, capture).unwrap();
        let elapsed = ns(start.elapsed());
        self.wait_ns = match &outcome {
            FrameOutcome::Presented(r) => r.wait_ns,
            FrameOutcome::Deferred { wait_ns, .. } => *wait_ns,
        };
        match outcome {
            FrameOutcome::Presented(r) => (
                true,
                elapsed,
                r.present_ns,
                capture.then(|| self.renderer.take_capture().unwrap()),
            ),
            FrameOutcome::Deferred { .. } => (false, elapsed, 0, None),
        }
    }
}
