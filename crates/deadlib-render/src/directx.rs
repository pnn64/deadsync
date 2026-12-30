//! Win32 adapter into the native DirectX renderer. The window outlives
//! its swap chain. Stream storage is reused at its high-water mark.
use crate::{BackendOptions, Texture as FacadeTexture};
use deadlib_image::RgbaImage;
use deadlib_log::{info, warn};
use deadlib_render_backend_directx::{Config, FrameOutcome, UploadMode, scene};
use deadlib_render_core::*;
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
// Mailbox bounds DXGI admission separately from GPU slot retirement.
const FENCE_BUDGET: Duration = Duration::from_millis(16);
const VSYNC_BUDGET: Duration = Duration::from_millis(250);

fn admission_budget(vsync: bool, policy: PresentModePolicy, tearing_supported: bool) -> Duration {
    match (vsync, policy, tearing_supported) {
        (true, _, _) => VSYNC_BUDGET,
        (false, PresentModePolicy::Mailbox, _) => FENCE_BUDGET,
        (false, PresentModePolicy::Immediate, true) => FENCE_BUDGET,
        (false, PresentModePolicy::Immediate, false) => VSYNC_BUDGET,
    }
}

pub struct Texture {
    id: scene::TextureId,
    yuv: bool,
}
impl Texture {
    pub const fn is_yuv420(&self) -> bool {
        self.yuv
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
fn filter(f: SamplerFilter) -> scene::Filter {
    match f {
        SamplerFilter::Linear => scene::Filter::Linear,
        SamplerFilter::Nearest => scene::Filter::Nearest,
    }
}
fn wrap(w: SamplerWrap) -> scene::Wrap {
    match w {
        SamplerWrap::Clamp => scene::Wrap::Clamp,
        SamplerWrap::Repeat => scene::Wrap::Repeat,
    }
}
fn sampler(s: SamplerDesc) -> scene::Sampler {
    scene::Sampler {
        filter: filter(s.filter),
        wrap: wrap(s.wrap),
        mipmaps: s.mipmaps,
    }
}
fn mesh_sampler(s: Option<MeshSampler>) -> scene::MeshSampler {
    match s {
        None => scene::MeshSampler::DefaultRepeat,
        Some(MeshSampler::Texture) => scene::MeshSampler::Texture,
        Some(MeshSampler::Override { filter: f, wrap: w }) => {
            scene::MeshSampler::Override(scene::Sampler {
                filter: filter(f),
                wrap: wrap(w),
                mipmaps: false,
            })
        }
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
fn texture_ref(
    textures: &TextureHandleMap<FacadeTexture>,
    handle: TextureHandle,
) -> scene::TextureRef {
    if is_render_target_texture(handle) {
        return scene::TextureRef::Target {
            handle: render_target_base_handle(handle),
            nearest: render_target_uses_nearest(handle),
        };
    }
    match textures.get(&handle) {
        Some(FacadeTexture::DirectX(t)) => t.id.into(),
        _ => scene::TextureRef::Missing,
    }
}
// All records are repr(C), initialized float lanes (plus the u64 metadata
// lane in textured instances). Check every offset and alignment before
// borrowing the producer's arrays without layout conversion or copying.
macro_rules! layout {($a:ty,$b:ty,$($field:ident),*)=>{const _:()={
    assert!(size_of::<$a>()==size_of::<$b>());assert!(align_of::<$a>()>=align_of::<$b>());
    $(assert!(std::mem::offset_of!($a,$field)==std::mem::offset_of!($b,$field));)*
};};}
layout!(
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
layout!(MeshVertex, scene::MeshVertex, pos, color);
layout!(
    TexturedMeshVertex,
    scene::TexturedVertex,
    normal,
    pos,
    uv,
    color,
    tex_matrix_scale
);
layout!(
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
    assert!(size_of::<ProjectionMatrix>() == size_of::<scene::Matrix>());
    assert!(align_of::<ProjectionMatrix>() >= align_of::<scene::Matrix>());
    assert!(std::mem::offset_of!(ProjectionMatrix, x_axis) == 0);
    assert!(std::mem::offset_of!(ProjectionMatrix, y_axis) == 16);
    assert!(std::mem::offset_of!(ProjectionMatrix, z_axis) == 32);
    assert!(std::mem::offset_of!(ProjectionMatrix, w_axis) == 48);
};
macro_rules! view {
    ($name:ident,$a:ty,$b:ty) => {
        #[inline]
        fn $name(s: &[$a]) -> &[$b] {
            // SAFETY: the checked records above have identical size, initialized
            // representation and sufficient alignment. The borrow cannot escape s.
            unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) }
        }
    };
}
view!(sprites, SpriteInstanceRaw, scene::FullSprite);
view!(meshes, MeshVertex, scene::MeshVertex);
view!(vertices, TexturedMeshVertex, scene::TexturedVertex);
view!(instances, TexturedMeshInstanceRaw, scene::TexturedInstance);
view!(matrices, ProjectionMatrix, scene::Matrix);

struct Retained {
    id: scene::GeometryId,
    count: usize,
}
struct Scratch {
    sprites: Vec<scene::FullSprite>,
    mesh: Vec<scene::MeshVertex>,
    instances: Vec<scene::TexturedInstance>,
    ops: Vec<scene::DrawOp>,
    target_ranges: Vec<std::ops::Range<usize>>,
    uploads: TexturedMeshUploads,
    retained: DenseSlotMap<Retained>,
    geometry_base: usize,
}
impl Scratch {
    fn new() -> Self {
        Self {
            sprites: Vec::with_capacity(4096),
            mesh: Vec::with_capacity(2048),
            instances: Vec::with_capacity(512),
            ops: Vec::with_capacity(1024),
            target_ranges: Vec::with_capacity(16),
            uploads: TexturedMeshUploads::with_capacity(1024, 64),
            retained: DenseSlotMap::with_capacity(256),
            geometry_base: 0,
        }
    }
    fn prepare(
        &mut self,
        renderer: &mut scene::SceneRenderer,
        frame: &RenderFrame,
        textures: &TextureHandleMap<FacadeTexture>,
    ) -> Result<std::ops::Range<usize>> {
        self.sprites.clear();
        self.mesh.clear();
        self.instances.clear();
        self.ops.clear();
        self.target_ranges.clear();
        self.geometry_base = 0;
        // Retained identities and source signatures persist across graph and
        // main passes, using the same resolution contract as the native backends.
        let cached = &mut self.retained;
        resolve_all_textured_mesh_geometries(
            &frame.render_targets,
            &frame.tmesh_geometries,
            &mut self.uploads,
            |key, v| {
                if let Some((slot, entry)) = cached.get(key) {
                    return (entry.count == v.len()).then_some(slot);
                }
                let id = renderer.retain_geometry(vertices(v)).ok()?;
                Some(cached.insert(key, Retained { id, count: v.len() }))
            },
        );
        let flat = !frame.render_targets.is_empty();
        for p in &frame.render_targets {
            let range = self.append(
                &p.sprite_instances,
                &p.mesh_vertices,
                &p.tmesh_instances,
                p.tmesh_geometries.len(),
                &p.ops,
                textures,
                true,
            )?;
            self.target_ranges.push(range);
        }
        self.append(
            &frame.sprite_instances,
            &frame.mesh_vertices,
            &frame.tmesh_instances,
            frame.tmesh_geometries.len(),
            &frame.ops,
            textures,
            flat,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn append(
        &mut self,
        s: &[SpriteInstanceRaw],
        m: &[MeshVertex],
        i: &[TexturedMeshInstanceRaw],
        geometry_count: usize,
        commands: &[DrawOp],
        textures: &TextureHandleMap<FacadeTexture>,
        flat: bool,
    ) -> Result<std::ops::Range<usize>> {
        let start = self.ops.len();
        let (sb, mb, ib) = (
            u32::try_from(self.sprites.len())?,
            u32::try_from(self.mesh.len())?,
            u32::try_from(self.instances.len())?,
        );
        if flat {
            self.sprites.extend_from_slice(sprites(s));
            self.mesh.extend_from_slice(meshes(m));
            self.instances.extend_from_slice(instances(i));
        }
        let source = &self.uploads.sources[self.geometry_base..self.geometry_base + geometry_count];
        // Commands remain in final painter order; no sorting/rebatching.
        for op in commands {
            let converted = match *op {
                DrawOp::Sprite(r) => scene::DrawOp::Sprite(scene::SpriteRun {
                    first: sb.checked_add(r.instance_start).ok_or(
                        deadlib_render_backend_directx::Error::Invalid("sprite offset"),
                    )?,
                    count: r.instance_count,
                    texture: texture_ref(textures, r.texture_handle),
                    blend: blend(r.blend),
                    camera: r.camera,
                }),
                DrawOp::Mesh(r) => scene::DrawOp::Mesh(scene::MeshRun {
                    first: mb.checked_add(r.vertex_start).ok_or(
                        deadlib_render_backend_directx::Error::Invalid("mesh offset"),
                    )?,
                    count: r.vertex_count,
                    blend: blend(r.blend),
                    camera: r.camera,
                }),
                DrawOp::TexturedMesh(r) => {
                    let Some(source) = source.get(r.geometry as usize) else {
                        continue;
                    };
                    let geometry = if let Some(key) = source.buffer_key() {
                        let Some(entry) = self.retained.get_slot(key) else {
                            continue;
                        };
                        scene::Geometry::Retained(entry.id)
                    } else {
                        scene::Geometry::Transient {
                            first: source.vertex_start(),
                            count: source.vertex_count(),
                        }
                    };
                    scene::DrawOp::Textured(scene::TexturedRun {
                        first: ib.checked_add(r.instance_start).ok_or(
                            deadlib_render_backend_directx::Error::Invalid(
                                "textured instance offset",
                            ),
                        )?,
                        count: r.instance_count,
                        geometry,
                        texture: texture_ref(textures, r.texture_handle),
                        additive: texture_ref(textures, r.additive_texture),
                        blend: blend(r.blend),
                        camera: r.camera,
                        sampler: mesh_sampler(r.sampler),
                        depth: scene::Depth::from_flags(
                            r.depth_test,
                            r.depth_write,
                            r.depth_test_on_fail,
                        ),
                        clear_depth: r.clear_depth,
                    })
                }
            };
            self.ops.push(converted);
        }
        self.geometry_base += geometry_count;
        Ok(start..self.ops.len())
    }
}

pub(super) struct State {
    // Release swap-chain and device state before the retained HWND.
    renderer: scene::SceneRenderer,
    _window: Arc<Window>,
    projection: scene::Matrix,
    scratch: Scratch,
    size: (u32, u32),
    vsync: bool,
    policy: PresentModePolicy,
    requested: bool,
    capture_size: Option<(u32, u32)>,
    configuration_error: Option<deadlib_render_backend_directx::Error>,
}
impl State {
    pub(super) fn new(
        window: Arc<Window>,
        projection: ProjectionMatrix,
        options: BackendOptions<'_>,
    ) -> Result<Self> {
        let raw = window.window_handle()?.as_raw();
        let RawWindowHandle::Win32(raw) = raw else {
            return Err(
                deadlib_render_backend_directx::Error::Unavailable("Win32 HWND").into(),
            );
        };
        let size = window.inner_size();
        let defaults = scene::SceneConfig::default();
        let config = scene::SceneConfig {
            surface: Config {
                width: size.width,
                height: size.height,
                vsync: options.vsync_enabled,
                // Retired-slot writes avoid the driver renaming large
                // dynamic stores on each small gameplay frame.
                upload: UploadMode::NoOverwrite,
                gpu_timing: options.gfx_debug_enabled,
                ..defaults.surface
            },
            ..defaults
        };
        // SAFETY: the HWND belongs to the retained, main-thread window.
        // On backend switches the application drops this backend before
        // recreating the native window.
        let mut renderer = unsafe { scene::SceneRenderer::new_win32(raw.hwnd.get() as _, config)? };
        renderer.set_tearing_enabled(options.present_mode_policy == PresentModePolicy::Immediate);
        info!(
            "DirectX: {} | {:?} | cameras={:?} slots=2 vsync={} policy={}",
            renderer.device(),
            renderer.capabilities(),
            renderer.camera_mode(),
            options.vsync_enabled,
            options.present_mode_policy,
        );
        Ok(Self {
            renderer,
            _window: window,
            projection: projection.to_cols_array(),
            scratch: Scratch::new(),
            size: (size.width, size.height),
            vsync: options.vsync_enabled,
            policy: options.present_mode_policy,
            requested: false,
            capture_size: None,
            configuration_error: None,
        })
    }
    #[inline]
    fn budget(&self) -> Duration {
        admission_budget(
            self.vsync,
            self.policy,
            self.renderer.capabilities().tearing,
        )
    }
    pub(super) fn prepare_frame(&mut self) {
        if self.configuration_error.is_some() || self.size.0 == 0 || self.size.1 == 0 {
            return;
        }
        if let Err(e) = self
            .renderer
            .prepare_frame(Instant::now() + self.budget())
        {
            self.configuration_error = Some(e);
        }
    }
    pub(super) fn draw(
        &mut self,
        frame: &RenderFrame,
        textures: &TextureHandleMap<FacadeTexture>,
    ) -> Result<DrawStats> {
        if let Some(e) = &self.configuration_error {
            return Err(std::io::Error::other(e.to_string()).into());
        }
        if self.size.0 == 0 || self.size.1 == 0 {
            return Ok(DrawStats {
                present_deferred: true,
                ..Default::default()
            });
        }
        let started = Instant::now();
        let range = self.scratch.prepare(&mut self.renderer, frame, textures)?;
        let s = &self.scratch;
        let (sprites, mesh, instances) = if frame.render_targets.is_empty() {
            (
                sprites(&frame.sprite_instances),
                meshes(&frame.mesh_vertices),
                instances(&frame.tmesh_instances),
            )
        } else {
            (&s.sprites[..], &s.mesh[..], &s.instances[..])
        };
        self.renderer.reserve_frame(
            sprites.len(),
            mesh.len(),
            s.uploads.vertices.len(),
            instances.len(),
            frame.render_targets.len(),
            1 + frame.cameras.len().min(256)
                + frame
                    .render_targets
                    .iter()
                    .map(|p| p.cameras.len().min(256))
                    .sum::<usize>(),
        )?;
        let mut view = scene::SceneFrame {
            clear_color: frame.clear_color,
            projection: self.projection,
            cameras: matrices(&frame.cameras),
            sprites,
            mesh,
            textured_vertices: vertices(&s.uploads.vertices),
            textured_instances: instances,
            targets: &[],
            ops: &s.ops[range],
            updates: &[],
        };
        let prepare_us = elapsed_us(started);
        let deadline = Instant::now() + self.budget();
        let outcome = if frame.render_targets.is_empty() {
            self.renderer.draw(&view, deadline, self.requested)?
        } else {
            let passes = frame
                .render_targets
                .iter()
                .zip(&s.target_ranges)
                .map(|(p, r)| scene::OffscreenPass {
                    handle: p.texture_handle,
                    width: p.width,
                    height: p.height,
                    viewport: p.viewport,
                    float_color: p.float_color,
                    alpha: p.alpha,
                    depth: p.depth,
                    preserve: p.preserve,
                    cameras: matrices(&p.cameras),
                    ops: &s.ops[r.clone()],
                });
            // No heap allocation for ordinary target graphs. Larger user-authored
            // graphs remain supported without imposing a hard limit.
            const EMPTY: scene::OffscreenPass<'static> = scene::OffscreenPass {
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
            };
            if frame.render_targets.len() <= 64 {
                let mut small = [EMPTY; 64];
                for (dst, pass) in small.iter_mut().zip(passes) {
                    *dst = pass;
                }
                view.targets = &small[..frame.render_targets.len()];
                self.renderer.draw(&view, deadline, self.requested)?
            } else {
                let large = passes.collect::<Vec<_>>();
                view.targets = &large;
                self.renderer.draw(&view, deadline, self.requested)?
            }
        };
        let mut stats = DrawStats {
            backend_prepare_us: prepare_us,
            storage: draw_storage_stats(frame, Some(&s.uploads)),
            ..Default::default()
        };
        let caps = self.renderer.capabilities();
        stats.present_stats.mode = if self.vsync {
            PresentModeTrace::Fifo
        } else if self.policy == PresentModePolicy::Immediate && caps.tearing {
            PresentModeTrace::Immediate
        } else {
            // DXGI interval-zero presentation without a tearing request is
            // not an explicit Vulkan mailbox, nor proof of scanout.
            PresentModeTrace::Unknown
        };
        let r = match outcome {
            FrameOutcome::Submitted(r) => {
                stats.present_returned_at = r.present_returned_at;
                stats.present_stats.submitted_present_id = serial_id(r.serial);
                if self.requested {
                    self.requested = false;
                    self.capture_size = Some(self.size);
                }
                r
            }
            FrameOutcome::Deferred { report, .. } => {
                stats.present_deferred = true;
                report
            }
        };
        // A Mailbox frame can be rendered even if DXGI is still busy.
        stats.vertices = r.vertices.min(u64::from(u32::MAX)) as u32;
        stats.gpu_wait_us = ns_us(r.wait_ns);
        stats.acquire_us = ns_us(r.queue_wait_ns);
        stats.backend_upload_us = ns_us(r.upload_ns);
        stats.backend_record_us = ns_us(r.record_ns);
        stats.present_us = ns_us(r.present_ns);
        // Retirement and queue admission do not establish a scanout time.
        // Do not fabricate a presentation completion or clock correlation.
        Ok(stats)
    }
    pub(super) fn request_screenshot(&mut self) {
        self.requested = true;
    }
    pub(super) fn capture_frame(&mut self) -> Result<RgbaImage> {
        let (w, h) = self
            .capture_size
            .take()
            .ok_or_else(|| std::io::Error::other("No captured DirectX frame available"))?;
        let bytes = self
            .renderer
            .take_capture()
            .ok_or_else(|| std::io::Error::other("No captured DirectX pixels"))?;
        RgbaImage::from_raw(w, h, bytes)
            .ok_or_else(|| std::io::Error::other("DirectX screenshot dimensions").into())
    }
    pub(super) fn resize(&mut self, width: u32, height: u32) {
        match self.renderer.resize(width, height) {
            Ok(()) => {
                if self.size != (width, height) {
                    self.capture_size = None;
                }
                self.size = (width, height);
                self.configuration_error = None;
            }
            Err(e) => self.configuration_error = Some(e),
        }
    }
    pub(super) fn set_default_projection(&mut self, projection: ProjectionMatrix) {
        self.projection = projection.to_cols_array();
    }
    pub(super) fn set_present_config(&mut self, enabled: bool, policy: PresentModePolicy) {
        self.renderer.set_vsync(enabled);
        self.renderer
            .set_tearing_enabled(policy == PresentModePolicy::Immediate);
        self.vsync = enabled;
        self.policy = policy;
    }
    pub(super) fn wait_for_idle(&mut self) {
        if let Err(e) = self.renderer.wait_idle() {
            warn!("DirectX idle: {e}");
        }
    }
    pub(super) fn cleanup(&mut self) {
        self.wait_for_idle();
    }
    fn create(&mut self, data: scene::TextureData<'_>, desc: SamplerDesc) -> Result<Texture> {
        self.renderer.reserve_texture_slots(1)?;
        let yuv = matches!(data, scene::TextureData::Yuv420 { .. });
        let id = self.renderer.create_texture(data, sampler(desc))?;
        Ok(Texture { id, yuv })
    }
    pub(super) fn create_texture(
        &mut self,
        image: &RgbaImage,
        desc: SamplerDesc,
    ) -> Result<Texture> {
        self.create(rgba(image), desc)
    }
    pub(super) fn create_yuv420_texture(
        &mut self,
        upload: Yuv420Upload<'_>,
        desc: SamplerDesc,
    ) -> Result<Texture> {
        self.create(yuv(upload), desc)
    }
    pub(super) fn update_texture(&mut self, texture: &Texture, image: &RgbaImage) -> Result<()> {
        self.renderer.update_texture_now(scene::TextureUpdate {
            texture: texture.id,
            data: rgba(image),
        })?;
        Ok(())
    }
    pub(super) fn update_yuv420_texture(
        &mut self,
        texture: &Texture,
        upload: Yuv420Upload<'_>,
    ) -> Result<()> {
        self.renderer.update_texture_now(scene::TextureUpdate {
            texture: texture.id,
            data: yuv(upload),
        })?;
        Ok(())
    }
    pub(super) fn delete_texture(&mut self, texture: Texture) {
        if let Err(e) = self.renderer.delete_texture(texture.id) {
            warn!("DirectX retire failed: {e}");
        }
    }
}
fn ns_us(ns: u64) -> u32 {
    (ns / 1000).min(u64::from(u32::MAX)) as u32
}
fn elapsed_us(start: Instant) -> u32 {
    start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32
}

fn serial_id(serial: u64) -> u32 {
    if serial == 0 {
        0
    } else {
        ((serial - 1) % u64::from(u32::MAX) + 1) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailbox_uses_the_gpu_budget_independent_of_tearing_support() {
        for tearing in [false, true] {
            let budget = admission_budget(false, PresentModePolicy::Mailbox, tearing);
            assert_eq!(budget, FENCE_BUDGET);
            for policy in [PresentModePolicy::Mailbox, PresentModePolicy::Immediate] {
                assert_eq!(admission_budget(true, policy, tearing), VSYNC_BUDGET);
            }
        }
        assert_eq!(
            admission_budget(false, PresentModePolicy::Immediate, true),
            FENCE_BUDGET
        );
        assert_eq!(
            admission_budget(false, PresentModePolicy::Immediate, false),
            VSYNC_BUDGET
        );
    }
}
