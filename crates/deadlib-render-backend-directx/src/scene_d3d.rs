//! Full ordered Direct3D scene path. Device, surface and retirement are shared
//! with the original compact renderer; no game or external wrapper dependency.
use super::*;
use crate::scene::{
    self as sc, Blend, CameraMode, Depth, DrawOp, Filter, GeometryId, Matrix, MeshSampler,
    OffscreenPass, Sampler, SceneConfig, SceneFrame, TextureData, TextureId, TextureRef, Wrap,
};
#[cfg(test)]
#[path = "scene_d3d/mailbox_tests.rs"]
mod mailbox_tests;
#[path = "scene_d3d/record.rs"]
mod record;
#[path = "scene_d3d/resources.rs"]
mod resources;
use record::{Bindings, Recorder};
use resources::*;

const R8: u32 = 61;
const RGBA16F: u32 = 10;
const D16: u32 = 55;
const D24S8: u32 = 45;
const BIND_DEPTH: u32 = 64;
// Allow a short GPU completion wait after recording, even when the caller
// has a much longer deadline for reusing an in-flight upload slot.
const MAILBOX_WAIT: Duration = Duration::from_millis(1);
const BIND_CONSTANT: u32 = 4;
const GEN_MIPS: u32 = 1;

fn bytes<T>(n: usize) -> Result<u32> {
    n.checked_mul(size_of::<T>())
        .and_then(|b| u32::try_from(b.max(4)).ok())
        .filter(|&b| b as usize <= isize::MAX as usize)
        .ok_or(Error::Invalid("scene buffer capacity"))
}
fn stream(device: &Com, ctx: &Com, n: u32, mode: UploadMode) -> Result<Com> {
    if mode == UploadMode::Update {
        return buffer(device, n, USAGE_DEFAULT, BIND_VERTEX, 0, None);
    }
    let b = buffer(device, n, USAGE_DYNAMIC, BIND_VERTEX, CPU_WRITE, None)?;
    let m = map(ctx, &b, MAP_DISCARD)?;
    unsafe { ptr::write_bytes(m.data.cast::<u8>(), 0, n as usize) }
    unmap(ctx, &b);
    Ok(b)
}
struct Retained {
    first: u32,
    count: u32,
}

// One 256B alignment slot per 64B matrix. Each physical constant buffer
// stays within 64 KiB; the original D3D11 path uses small individual buffers.
const CAMERA_PAGE: usize = 256;
fn camera_context(device: &Com, ctx: &Com, mode: CameraMode) -> Result<(Option<Com>, bool)> {
    if mode == CameraMode::Small {
        return Ok((None, false));
    }
    let mut opts = [0i32; 14];
    let hr =
        call!(device,33,(u32,Raw,u32)->Hr,5,opts.as_mut_ptr().cast(),size_of_val(&opts) as u32);
    if hr >= 0
        && opts[7] != 0
        && let Ok(c) = ctx.query(&CONTEXT1)
    {
        return Ok((Some(c), opts[8] != 0));
    }
    if mode == CameraMode::Offset {
        return Err(Error::Unavailable("D3D11 constant-buffer offsetting"));
    }
    Ok((None, false))
}
struct Cameras {
    buffers: Vec<Com>,
    last: Vec<Matrix>,
    offset: bool,
    map_mode: u32,
    max: usize,
}
impl Cameras {
    fn new(device: &Com, ctx: &Com, max: usize, offset: bool, no_overwrite: bool) -> Result<Self> {
        let mut buffers = Vec::with_capacity(if offset {
            max.div_ceil(CAMERA_PAGE)
        } else {
            max
        });
        if offset {
            for n in (0..max).step_by(CAMERA_PAGE) {
                let bytes = ((max - n).min(CAMERA_PAGE) * 256) as u32;
                let b = buffer(device, bytes, USAGE_DYNAMIC, BIND_CONSTANT, CPU_WRITE, None)?;
                if no_overwrite {
                    // Establish the backing store before the first retired-slot write.
                    let m = map(ctx, &b, MAP_DISCARD)?;
                    unsafe { ptr::write_bytes(m.data.cast::<u8>(), 0, bytes as usize) };
                    unmap(ctx, &b);
                }
                buffers.push(b);
            }
        }
        Ok(Self {
            buffers,
            last: Vec::with_capacity(max.min(64)),
            offset,
            map_mode: if no_overwrite {
                MAP_NO_OVERWRITE
            } else {
                MAP_DISCARD
            },
            max,
        })
    }
    fn upload(&mut self, device: &Com, ctx: &Com, matrices: &[Matrix]) -> Result<()> {
        assert!(matrices.len() <= self.max);
        if self.last.as_slice() == matrices {
            return Ok(());
        }
        if self.offset {
            for (mats, b) in matrices.chunks(CAMERA_PAGE).zip(&self.buffers) {
                let m = map(ctx, b, self.map_mode)?;
                for (i, mat) in mats.iter().enumerate() {
                    unsafe {
                        ptr::copy_nonoverlapping(
                            mat.as_ptr().cast::<u8>(),
                            m.data.cast::<u8>().add(i * 256),
                            64,
                        );
                    }
                }
                unmap(ctx, b);
            }
        } else {
            while self.buffers.len() < matrices.len() {
                self.buffers
                    .push(buffer(device, 64, USAGE_DEFAULT, BIND_CONSTANT, 0, None)?);
            }
            for (mat, b) in matrices.iter().zip(&self.buffers) {
                call!(ctx,48,(Raw,u32,*const Box3D,*const c_void,u32,u32)->(),b.raw(),0,ptr::null(),mat.as_ptr().cast(),0,0);
            }
        }
        self.last.clear();
        self.last.extend_from_slice(matrices);
        Ok(())
    }
    #[inline]
    fn key(&self, matrix: usize) -> (Raw, usize) {
        if self.offset {
            (self.buffers[matrix / CAMERA_PAGE].raw(), matrix % CAMERA_PAGE)
        } else {
            (self.buffers[matrix].raw(), 0)
        }
    }
    fn bind(&self, ctx: &Com, context1: Option<&Com>, matrix: usize) {
        if let Some(c) = context1 {
            let b = self.buffers[matrix / CAMERA_PAGE].raw();
            let first = (matrix % CAMERA_PAGE * 16) as u32;
            call!(c,119,(u32,u32,*const Raw,*const u32,*const u32)->(),0,1,&b,&first,&16);
        } else {
            call!(ctx,7,(u32,u32,*const Raw)->(),0,1,&self.buffers[matrix].raw());
        }
    }
}
struct SceneSlot {
    sprite: Slot,
    mesh: Com,
    vertices: Com,
    instances: Com,
    cameras: Cameras,
}
impl SceneSlot {
    fn new(
        device: &Com,
        ctx: &Com,
        c: SceneConfig,
        sizes: [u32; 4],
        fence: bool,
        offset: bool,
        camera_no_overwrite: bool,
    ) -> Result<Self> {
        Ok(Self {
            sprite: Slot::new(device, ctx, c.surface, sizes[0], fence)?,
            mesh: stream(device, ctx, sizes[1], c.surface.upload)?,
            vertices: stream(device, ctx, sizes[2], c.surface.upload)?,
            instances: stream(device, ctx, sizes[3], c.surface.upload)?,
            cameras: Cameras::new(
                device,
                ctx,
                c.max_camera_matrices,
                offset,
                camera_no_overwrite,
            )?,
        })
    }
    fn upload(
        &mut self,
        device: &Com,
        ctx: &Com,
        mode: UploadMode,
        f: &SceneFrame<'_>,
        mats: &[Matrix],
    ) -> Result<()> {
        self.sprite.upload(ctx, mode, f.sprites)?;
        upload_stream(ctx, &self.mesh, mode, f.mesh)?;
        upload_stream(ctx, &self.vertices, mode, f.textured_vertices)?;
        upload_stream(ctx, &self.instances, mode, f.textured_instances)?;
        self.cameras.upload(device, ctx, mats)
    }
}

/// Single-owner full scene renderer. All scene and texture references are
/// validated before admission. The immediate context owns GPU work in order.
pub struct SceneRenderer {
    surface: Surface,
    target: Option<Target>,
    mailbox_target: Option<Target>,
    main_depth: Option<Com>,
    staging: Option<Com>,
    programs: Programs,
    slots: Vec<SceneSlot>,
    fence: Option<Fence>,
    context1: Option<Com>,
    camera_no_overwrite: bool,
    ctx: Com,
    device: Com,
    config: SceneConfig,
    capabilities: Capabilities,
    name: String,
    textures: Textures,
    targets: Vec<OffscreenTarget>,
    retained: Vec<Retained>,
    retained_buffer: Com,
    retained_pending: Vec<sc::TexturedVertex>,
    retained_bytes: usize,
    matrices: Vec<Matrix>,
    cache: Bindings,
    prepared_report: Option<FrameReport>,
    next: usize,
    serial: u64,
    captured: Option<Vec<u8>>,
    poisoned: bool,
    _thread: PhantomData<Rc<()>>,
}
impl SceneRenderer {
    pub fn new_offscreen(c: SceneConfig) -> Result<Self> {
        Self::new(c, None)
    }
    /// # Safety
    /// The HWND must be a live dedicated window on this thread. It must
    /// outlive the renderer and continue pumping Win32 messages.
    pub unsafe fn new_win32(hwnd: *mut c_void, c: SceneConfig) -> Result<Self> {
        if hwnd.is_null() {
            return Err(Error::Invalid("HWND"));
        }
        Self::new(c, Some(hwnd))
    }
    fn new(c: SceneConfig, hwnd: Option<Raw>) -> Result<Self> {
        validate(
            c.surface,
            &Atlas {
                width: 1,
                height: 1,
                pixels: &[255; 4],
            },
        )?;
        if c.max_camera_matrices == 0
            || c.max_camera_matrices > u32::MAX as usize
            || [c.max_targets, c.max_textures, c.max_retained_geometries]
                .into_iter()
                .any(|n| n > u32::MAX as usize)
        {
            return Err(Error::Invalid("scene capacity"));
        }
        let sizes = [
            bytes::<sc::FullSprite>(c.surface.max_sprites)?,
            bytes::<sc::MeshVertex>(c.max_mesh_vertices)?,
            bytes::<sc::TexturedVertex>(c.max_textured_vertices)?,
            bytes::<sc::TexturedInstance>(c.max_textured_instances)?,
        ];
        let (device, ctx, level) = create_device(c.surface)?;
        let (dx, factory, name) = adapter(&device)?;
        let (surface, mut capabilities) = if let Some(hwnd) = hwnd {
            let w = WindowSurface::new(&device, &dx, &factory, hwnd, c.surface, level)?;
            let caps = w.capabilities;
            (Surface::Window(w), caps)
        } else {
            (
                Surface::Offscreen,
                Capabilities {
                    feature_level: level,
                    fence: FenceMode::EventQuery,
                    swap_effect: SwapEffect::Auto,
                    waitable: false,
                    tearing: false,
                    nonblocking: false,
                    max_frame_latency: None,
                },
            )
        };
        let fence = Fence::new(&device, &ctx, c.surface.fence)?;
        capabilities.fence = if fence.is_some() {
            FenceMode::Native
        } else {
            FenceMode::EventQuery
        };
        let (context1, camera_no_overwrite) = camera_context(&device, &ctx, c.cameras)?;
        let camera_no_overwrite =
            camera_no_overwrite && c.surface.upload == UploadMode::NoOverwrite;
        let retained_capacity = u32::try_from(c.max_retained_bytes.max(4))
            .ok()
            .filter(|&n| n as usize <= isize::MAX as usize)
            .ok_or(Error::Invalid("retained geometry capacity"))?;
        // Append-only arena. Each new region is disjoint from all previously
        // submitted GPU reads and can be written without renaming the store.
        let retained_buffer = stream(&device, &ctx, retained_capacity, UploadMode::NoOverwrite)?;
        let programs = Programs::new(&device, &ctx, c.surface)?;
        let target = Some(Target::new(
            &device,
            &surface,
            c.surface.width,
            c.surface.height,
        )?);
        let main_depth = Some(depth_view(
            &device,
            c.surface.width,
            c.surface.height,
            D24S8,
        )?);
        let slots = (0..c.surface.slots)
            .map(|_| {
                SceneSlot::new(
                    &device,
                    &ctx,
                    c,
                    sizes,
                    fence.is_some(),
                    context1.is_some(),
                    camera_no_overwrite,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            surface,
            target,
            mailbox_target: None,
            main_depth,
            staging: None,
            programs,
            slots,
            fence,
            context1,
            camera_no_overwrite,
            ctx,
            device,
            config: c,
            capabilities,
            name,
            textures: Textures::new(c.max_textures),
            targets: Vec::with_capacity(c.max_targets),
            retained: Vec::with_capacity(c.max_retained_geometries),
            retained_buffer,
            retained_pending: Vec::with_capacity(
                1024.min(c.max_retained_bytes / size_of::<sc::TexturedVertex>()),
            ),
            retained_bytes: 0,
            matrices: Vec::with_capacity(c.max_camera_matrices),
            cache: Bindings::default(),
            prepared_report: None,
            next: 0,
            serial: 0,
            captured: None,
            poisoned: false,
            _thread: PhantomData,
        })
    }
    pub fn extent(&self) -> (u32, u32) {
        (self.config.surface.width, self.config.surface.height)
    }
    pub fn device(&self) -> &str {
        &self.name
    }
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }
    pub fn camera_mode(&self) -> CameraMode {
        if self.context1.is_some() {
            CameraMode::Offset
        } else {
            CameraMode::Small
        }
    }
    pub fn take_capture(&mut self) -> Option<Vec<u8>> {
        self.captured.take()
    }
    /// Select the immediate tearing request independently of the swap-chain
    /// capability. A synchronized present always uses interval one.
    pub fn set_tearing_enabled(&mut self, enabled: bool) {
        if let Surface::Window(w) = &mut self.surface {
            w.allow_tearing = enabled;
        }
    }
    pub fn set_vsync(&mut self, enabled: bool) {
        self.config.surface.vsync = enabled;
    }
    pub fn presentation_stats(&self) -> Option<PresentationStats> {
        if let Surface::Window(w) = &self.surface {
            w.stats()
        } else {
            None
        }
    }
    fn unbind_views(&mut self) {
        if self.cache.views != [ptr::null_mut(); 3] {
            call!(self.ctx,8,(u32,u32,*const Raw)->(),0,3,[ptr::null_mut::<c_void>();3].as_ptr());
            self.cache.views = [ptr::null_mut(); 3];
        }
    }
    fn unbind_target(&self) {
        call!(self.ctx,33,(u32,*const Raw,Raw)->(),0,ptr::null(),ptr::null_mut());
    }
    /// Grow only the stream that exceeded its previous high-water mark.
    /// D3D retains resources used by outstanding commands; the slot's
    /// retirement query remains alive. Frame data is never written before
    /// slot admission. No global GPU idle is needed for this cold operation.
    pub fn reserve_frame(
        &mut self,
        sprites: usize,
        mesh: usize,
        vertices: usize,
        instances: usize,
        targets: usize,
        cameras: usize,
    ) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        fn grow(old: usize, want: usize, limit: usize) -> Result<usize> {
            if want > limit {
                return Err(Error::Invalid("scene capacity"));
            }
            Ok(if want <= old {
                old
            } else {
                old.saturating_mul(2).max(want).min(limit)
            })
        }
        fn capacity<T>(old: usize, want: usize) -> Result<usize> {
            grow(
                old,
                want,
                (isize::MAX as usize).min(u32::MAX as usize) / size_of::<T>(),
            )
        }
        let c = self.config;
        if sprites <= c.surface.max_sprites
            && mesh <= c.max_mesh_vertices
            && vertices <= c.max_textured_vertices
            && instances <= c.max_textured_instances
            && targets <= c.max_targets
            && cameras <= c.max_camera_matrices
        {
            return Ok(());
        }
        let mut next = c;
        next.surface.max_sprites = capacity::<sc::FullSprite>(c.surface.max_sprites, sprites)?;
        next.max_mesh_vertices = capacity::<sc::MeshVertex>(c.max_mesh_vertices, mesh)?;
        next.max_textured_vertices =
            capacity::<sc::TexturedVertex>(c.max_textured_vertices, vertices)?;
        next.max_textured_instances =
            capacity::<sc::TexturedInstance>(c.max_textured_instances, instances)?;
        next.max_targets = grow(c.max_targets, targets, u32::MAX as usize)?;
        next.max_camera_matrices = grow(c.max_camera_matrices, cameras, u32::MAX as usize)?;
        if next.max_targets > c.max_targets {
            self.targets
                .try_reserve_exact(next.max_targets - self.targets.len())
                .map_err(|_| Error::Unavailable("target slot allocation"))?;
        }
        if next.max_camera_matrices > c.max_camera_matrices {
            self.matrices
                .try_reserve_exact(next.max_camera_matrices - self.matrices.len())
                .map_err(|_| Error::Unavailable("camera allocation"))?;
        }
        if next.surface.max_sprites != c.surface.max_sprites
            || next.max_mesh_vertices != c.max_mesh_vertices
            || next.max_textured_vertices != c.max_textured_vertices
            || next.max_textured_instances != c.max_textured_instances
            || next.max_camera_matrices != c.max_camera_matrices
        {
            let mode = c.surface.upload;
            for slot in &mut self.slots {
                if next.surface.max_sprites != c.surface.max_sprites {
                    slot.sprite.buffer = stream(
                        &self.device,
                        &self.ctx,
                        bytes::<sc::FullSprite>(next.surface.max_sprites)?,
                        mode,
                    )?;
                }
                if next.max_mesh_vertices != c.max_mesh_vertices {
                    slot.mesh = stream(
                        &self.device,
                        &self.ctx,
                        bytes::<sc::MeshVertex>(next.max_mesh_vertices)?,
                        mode,
                    )?;
                }
                if next.max_textured_vertices != c.max_textured_vertices {
                    slot.vertices = stream(
                        &self.device,
                        &self.ctx,
                        bytes::<sc::TexturedVertex>(next.max_textured_vertices)?,
                        mode,
                    )?;
                }
                if next.max_textured_instances != c.max_textured_instances {
                    slot.instances = stream(
                        &self.device,
                        &self.ctx,
                        bytes::<sc::TexturedInstance>(next.max_textured_instances)?,
                        mode,
                    )?;
                }
                if next.max_camera_matrices != c.max_camera_matrices {
                    slot.cameras = Cameras::new(
                        &self.device,
                        &self.ctx,
                        next.max_camera_matrices,
                        self.context1.is_some(),
                        self.camera_no_overwrite,
                    )?;
                }
            }
        }
        self.config = next;
        Ok(())
    }
    /// Expand the logical image arena at a cold upload boundary.
    pub fn reserve_texture_slots(&mut self, additional: usize) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.config.max_textures = self.textures.reserve_slots(additional)?;
        Ok(())
    }
    pub fn create_texture(&mut self, data: TextureData<'_>, sampler: Sampler) -> Result<TextureId> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let shape = data.shape()?;
        if !self.textures.has_capacity() {
            return Err(Error::Invalid("texture capacity"));
        }
        let image = Image::new(&self.device, shape, sampler)?;
        image.upload(&self.ctx, data);
        self.textures.insert(image)
    }
    pub fn update_texture_now(&mut self, u: sc::TextureUpdate<'_>) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        {
            let i = self
                .textures
                .get(u.texture)
                .ok_or(Error::Invalid("stale update texture"))?;
            if i.shape != u.data.shape()? {
                return Err(Error::Invalid("update shape mismatch"));
            }
        }
        self.unbind_views();
        self.textures
            .get(u.texture)
            .unwrap()
            .upload(&self.ctx, u.data);
        Ok(())
    }
    pub fn delete_texture(&mut self, id: TextureId) -> Result<()> {
        self.textures.delete(id)
    }
    pub fn retain_geometry(&mut self, vertices: &[sc::TexturedVertex]) -> Result<GeometryId> {
        let n = bytes::<sc::TexturedVertex>(vertices.len())?;
        if self.retained.len() >= self.config.max_retained_geometries
            || vertices.is_empty()
            || self
                .retained_bytes
                .checked_add(n as usize)
                .is_none_or(|b| b > self.config.max_retained_bytes)
        {
            return Err(Error::Invalid("retained geometry capacity"));
        }
        let first = (self.retained_bytes / size_of::<sc::TexturedVertex>()) as u32;
        self.retained_pending
            .try_reserve(vertices.len())
            .map_err(|_| Error::Unavailable("retained geometry staging"))?;
        self.retained_pending.extend_from_slice(vertices);
        let id = GeometryId(self.retained.len() as u32);
        self.retained.push(Retained {
            first,
            count: vertices.len() as u32,
        });
        self.retained_bytes += n as usize;
        Ok(id)
    }
    fn upload_retained(&mut self) -> Result<()> {
        if self.retained_pending.is_empty() {
            return Ok(());
        }
        let n = size_of_val(self.retained_pending.as_slice());
        let first = self.retained_bytes - n;
        let m = map(&self.ctx, &self.retained_buffer, MAP_NO_OVERWRITE)?;
        // Append-only ranges are never reused or overwritten, so no GPU
        // command can reference these bytes before this upload. All pending
        // additions share one map/unmap instead of creating a resource each.
        unsafe {
            ptr::copy_nonoverlapping(
                self.retained_pending.as_ptr().cast::<u8>(),
                m.data.cast::<u8>().add(first),
                n,
            );
        }
        unmap(&self.ctx, &self.retained_buffer);
        self.retained_pending.clear();
        Ok(())
    }
    fn validate(&self, f: &SceneFrame<'_>) -> Result<(usize, bool)> {
        let c = self.config;
        if f.sprites.len() > c.surface.max_sprites
            || f.mesh.len() > c.max_mesh_vertices
            || f.textured_vertices.len() > c.max_textured_vertices
            || f.textured_instances.len() > c.max_textured_instances
            || f.targets.len() > c.max_targets
        {
            return Err(Error::Invalid("scene stream capacity"));
        }
        let mut cameras = 1 + f.cameras.len().min(256);
        for (j, t) in f.targets.iter().enumerate() {
            if t.handle == 0
                || !valid_extent(t.width.max(1), t.height.max(1))
                || f.targets[..j].iter().any(|p| p.handle == t.handle)
            {
                return Err(Error::Invalid("target extent or handle"));
            }
            cameras = cameras
                .checked_add(t.cameras.len().min(256))
                .ok_or(Error::Invalid("camera capacity"))?;
        }
        if cameras > c.max_camera_matrices {
            return Err(Error::Invalid("camera capacity"));
        }
        for u in f.updates {
            let i = self
                .textures
                .get(u.texture)
                .ok_or(Error::Invalid("stale update texture"))?;
            if i.shape != u.data.shape()? {
                return Err(Error::Invalid("update shape mismatch"));
            }
        }
        let ref_check = |r: TextureRef, target: u64| -> Result<()> {
            match r {
                TextureRef::Image(id) if self.textures.get(id).is_none() => {
                    Err(Error::Invalid("stale draw texture"))
                }
                TextureRef::Target { handle, .. } if handle == target => {
                    Err(Error::Invalid("target self sampling"))
                }
                _ => Ok(()),
            }
        };
        let mut sprites = 0usize;
        let mut needs_main_depth = false;
        for (ops, target) in f
            .targets
            .iter()
            .map(|p| (p.ops, p.handle))
            .chain(std::iter::once((f.ops, 0)))
        {
            for op in ops {
                match *op {
                    DrawOp::Sprite(r) => {
                        if !sc::valid_range(r.first, r.count, f.sprites.len()) {
                            return Err(Error::Invalid("sprite range"));
                        }
                        ref_check(r.texture, target)?;
                        sprites = sprites.saturating_add(r.count as usize);
                    }
                    DrawOp::Mesh(r) => {
                        if !sc::valid_range(r.first, r.count, f.mesh.len()) {
                            return Err(Error::Invalid("mesh range"));
                        }
                    }
                    DrawOp::Textured(r) => {
                        if !sc::valid_range(r.first, r.count, f.textured_instances.len()) {
                            return Err(Error::Invalid("instance range"));
                        }
                        match r.geometry {
                            sc::Geometry::Transient { first, count }
                                if !sc::valid_range(first, count, f.textured_vertices.len()) =>
                            {
                                return Err(Error::Invalid("geometry range"));
                            }
                            sc::Geometry::Retained(id) if id.0 as usize >= self.retained.len() => {
                                return Err(Error::Invalid("retained geometry ID"));
                            }
                            _ => {}
                        }
                        ref_check(r.texture, target)?;
                        ref_check(r.additive, target)?;
                        if target == 0 && (r.depth != Depth::Off || r.clear_depth) {
                            needs_main_depth = true;
                        }
                    }
                }
            }
        }
        Ok((sprites, needs_main_depth))
    }
    fn ensure_targets(&mut self, passes: &[OffscreenPass<'_>]) -> Result<()> {
        for (j, p) in passes.iter().enumerate() {
            if self.targets.get(j).is_some_and(|t| t.matches(p)) {
                continue;
            }
            if let Some(pos) = self.targets[j.min(self.targets.len())..]
                .iter()
                .position(|t| t.matches(p))
            {
                self.targets.swap(j, j + pos);
                continue;
            }
            let t = OffscreenTarget::new(&self.device, &self.ctx, p)?;
            if let Some(old) = self.targets.get_mut(j) {
                *old = t
            } else {
                self.targets.push(t)
            }
        }
        Ok(())
    }
    fn prepare(
        &mut self,
        deadline: Instant,
        r: &mut FrameReport,
        poll_queue: bool,
    ) -> Result<Option<DeferredReason>> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if self.config.surface.width == 0 || self.config.surface.height == 0 {
            return Ok(Some(DeferredReason::Suspended));
        }
        if !self.slots[self.next]
            .sprite
            .retire(&self.ctx, self.fence.as_ref(), deadline, r)?
        {
            return Ok(Some(DeferredReason::GpuBusy));
        }
        if let Surface::Window(s) = &mut self.surface {
            let start = Instant::now();
            let status = s.prepare(if poll_queue { start } else { deadline })?;
            r.queue_wait_ns = r.queue_wait_ns.saturating_add(ns(start.elapsed()));
            return Ok(status);
        }
        Ok(None)
    }
    pub fn prepare_frame(&mut self, deadline: Instant) -> Result<Option<DeferredReason>> {
        let mut report = FrameReport::default();
        let r = self.prepare(deadline, &mut report, false);
        if r.is_err() {
            self.poisoned = true;
        }
        if matches!(r, Ok(None)) {
            if let Some(prev) = &mut self.prepared_report {
                prev.wait_ns = prev.wait_ns.saturating_add(report.wait_ns);
                prev.queue_wait_ns = prev.queue_wait_ns.saturating_add(report.queue_wait_ns);
                if report.retired_serial.is_some() {
                    prev.retired_serial = report.retired_serial;
                }
                if report.retired_gpu_ns.is_some() {
                    prev.retired_gpu_ns = report.retired_gpu_ns;
                }
            } else {
                self.prepared_report = Some(report);
            }
        }
        r
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        self.prepared_report = None;
        call!(self.ctx,111,()->());
        let deadline = Instant::now() + Duration::from_secs(5);
        for s in &mut self.slots {
            if !s.sprite.retire(
                &self.ctx,
                self.fence.as_ref(),
                deadline,
                &mut FrameReport::default(),
            )? {
                return Err(Error::Timeout);
            }
        }
        // Include any resource upload made outside a frame.
        let q = query(&self.device, 0)?;
        call!(self.ctx,28,(Raw)->(),q.raw());
        call!(self.ctx,111,()->());
        loop {
            let mut complete = 0i32;
            if read_query(&self.ctx, &q, &mut complete)? && complete != 0 {
                return Ok(());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            pause(left);
        }
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if !valid_extent(w, h) {
            return Err(Error::Invalid("resize extent"));
        }
        if (w, h) == (self.config.surface.width, self.config.surface.height) {
            return Ok(());
        }
        if w == 0 || h == 0 {
            self.config.surface.width = w;
            self.config.surface.height = h;
            return Ok(());
        }
        self.wait_idle()?;
        self.unbind_views();
        self.unbind_target();
        self.target = None;
        self.mailbox_target = None;
        self.main_depth = None;
        self.staging = None;
        self.captured = None;
        self.poisoned = true;
        if let Surface::Window(s) = &mut self.surface {
            call!(self.ctx,111,()->());
            check(
                "ResizeBuffers",
                call!(s.chain,13,(u32,u32,u32,u32,u32)->Hr,0,w,h,0,s.flags),
            )?;
            // ResizeBuffers does not re-signal the waitable semaphore; retain
            // any already-acquired permit so the next draw cannot deadlock.
            s.occluded = false;
        }
        self.target = Some(Target::new(&self.device, &self.surface, w, h)?);
        self.main_depth = Some(depth_view(&self.device, w, h, D24S8)?);
        self.config.surface.width = w;
        self.config.surface.height = h;
        self.cache = Bindings::default();
        self.prepared_report = None;
        self.poisoned = false;
        Ok(())
    }
    fn capture_texture(&mut self) -> Result<()> {
        if self.staging.is_none() {
            self.staging = Some(texture(
                &self.device,
                &TextureDesc::rgba(
                    self.config.surface.width,
                    self.config.surface.height,
                    USAGE_STAGING,
                    0,
                    CPU_READ,
                ),
                None,
            )?);
        }
        let src = &self.target.as_ref().ok_or(Error::Poisoned)?.texture;
        call!(self.ctx,47,(Raw,Raw)->(),self.staging.as_ref().unwrap().raw(),src.raw());
        Ok(())
    }
    fn read_capture(&mut self) -> Result<()> {
        let row = self.config.surface.width as usize * 4;
        let h = self.config.surface.height as usize;
        let dst = self.staging.as_ref().ok_or(Error::Poisoned)?;
        let m = map(&self.ctx, dst, MAP_READ)?;
        if (m.row_pitch as usize) < row
            || (m.row_pitch as usize)
                .checked_mul(h.saturating_sub(1))
                .and_then(|n| n.checked_add(row))
                .is_none_or(|n| n > isize::MAX as usize)
        {
            unmap(&self.ctx, dst);
            return Err(Error::Unavailable("capture pitch"));
        }
        let mut data = vec![0u8; row * h];
        for y in 0..h {
            unsafe {
                ptr::copy_nonoverlapping(
                    m.data.cast::<u8>().add(y * m.row_pitch as usize),
                    data.as_mut_ptr().add(y * row),
                    row,
                );
            }
        }
        unmap(&self.ctx, dst);
        self.captured = Some(data);
        Ok(())
    }

    // Present(0) without tearing can leave the DXGI latency handle unsignaled
    // until vblank. Render into one reusable texture while the queue is full.
    // The immediate context orders each copy before the next overwrite.
    fn publish_mailbox(
        &mut self,
        deadline: Instant,
        report: &mut FrameReport,
    ) -> Result<Option<DeferredReason>> {
        let Surface::Window(window) = &mut self.surface else {
            unreachable!("only a window can defer queue admission");
        };
        let start = Instant::now();
        let status = window.prepare(deadline.min(start + MAILBOX_WAIT))?;
        report.queue_wait_ns = report.queue_wait_ns.saturating_add(ns(start.elapsed()));
        if status.is_none() {
            let src = &self.mailbox_target.as_ref().ok_or(Error::Poisoned)?.texture;
            let dst = &self.target.as_ref().ok_or(Error::Poisoned)?.texture;
            self.unbind_target();
            call!(self.ctx,47,(Raw,Raw)->(),dst.raw(),src.raw());
        }
        Ok(status)
    }

    pub fn draw(
        &mut self,
        f: &SceneFrame<'_>,
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        let (sprites, needs_main_depth) = self.validate(f)?;
        let i = self.next;
        let mut r = self.prepared_report.take().unwrap_or_default();
        r.slot = i;
        r.sprites = sprites;
        let mailbox = !self.config.surface.vsync
            && matches!(&self.surface, Surface::Window(w)
                if !w.allow_tearing && w.capabilities.nonblocking && w.capabilities.waitable);
        let ready = self.prepare(deadline, &mut r, mailbox);
        if ready.is_err() {
            self.poisoned = true;
        }
        let use_mailbox_target = match ready? {
            Some(DeferredReason::QueueBusy) if mailbox => true,
            Some(reason) => return Ok(FrameOutcome::Deferred { reason, report: r }),
            None => false,
        };
        if use_mailbox_target && self.mailbox_target.is_none() {
            let (w, h) = self.extent();
            self.mailbox_target = Some(Target::new(&self.device, &Surface::Offscreen, w, h)?);
        }
        self.poisoned = true;
        let upload_start = Instant::now();
        self.matrices.clear();
        self.matrices.push(f.projection);
        self.matrices.extend(f.cameras.iter().take(256).copied());
        for p in f.targets {
            self.matrices.extend(p.cameras.iter().take(256).copied());
        }
        self.slots[i].upload(
            &self.device,
            &self.ctx,
            self.config.surface.upload,
            f,
            &self.matrices,
        )?;
        self.upload_retained()?;
        if !f.updates.is_empty() {
            self.unbind_views();
            for u in f.updates {
                self.textures
                    .get(u.texture)
                    .unwrap()
                    .upload(&self.ctx, u.data);
            }
        }
        let record_start = Instant::now();
        r.upload_ns = ns(record_start.duration_since(upload_start));
        self.ensure_targets(f.targets)?;
        let slot = &self.slots[i];
        if let Some(t) = &slot.sprite.timing {
            t.begin(&self.ctx);
        }
        let mut recorder = Recorder::new(
            &self.ctx,
            self.context1.as_ref(),
            &self.programs,
            slot,
            &self.textures,
            &self.targets,
            &self.retained,
            self.retained_buffer.raw(),
            &mut self.cache,
            self.config.surface.geometry,
        );
        let mut base = 1 + f.cameras.len().min(256);
        for (j, p) in f.targets.iter().enumerate() {
            let t = &self.targets[j];
            let dsv = t.dsv.as_ref().map_or(ptr::null_mut(), Com::raw);
            let clear = !p.preserve || !t.initialized;
            recorder.begin(
                t.rtv.raw(),
                dsv,
                [p.viewport[0].clamp(1, t.w), p.viewport[1].clamp(1, t.h)],
                clear.then_some([0., 0., 0., f32::from(!p.alpha)]),
                clear,
                true,
            );
            r.vertices = r.vertices.saturating_add(recorder.record(
                p.ops,
                base,
                p.cameras.len().min(256),
                p.alpha,
                dsv,
            ));
            base += p.cameras.len().min(256);
        }
        let dsv = if needs_main_depth {
            self.main_depth.as_ref().ok_or(Error::Poisoned)?.raw()
        } else {
            ptr::null_mut()
        };
        let target = if use_mailbox_target {
            &self.mailbox_target
        } else {
            &self.target
        };
        recorder.begin(
            target.as_ref().ok_or(Error::Poisoned)?.view.raw(),
            dsv,
            [self.config.surface.width, self.config.surface.height],
            Some([f.clear_color[0], f.clear_color[1], f.clear_color[2], 1.0]),
            needs_main_depth,
            false,
        );
        r.vertices = r.vertices.saturating_add(recorder.record(
            f.ops,
            1,
            f.cameras.len().min(256),
            false,
            dsv,
        ));
        for t in self.targets.iter_mut().take(f.targets.len()) {
            t.initialized = true;
        }
        if let Some(t) = &slot.sprite.timing {
            t.end(&self.ctx);
        }
        let queue_wait_before = r.queue_wait_ns;
        let pending = if use_mailbox_target {
            self.publish_mailbox(deadline, &mut r)?
        } else {
            None
        };
        if capture && pending.is_none() {
            self.capture_texture()?;
        }
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("serial overflow"))?;
        if let Some(f) = &self.fence {
            f.signal(serial)?;
        } else {
            call!(self.ctx,28,(Raw)->(),self.slots[i].sprite.event.as_ref().expect("query slot").raw());
        }
        self.slots[i].sprite.pending = true;
        self.slots[i].sprite.serial = serial;
        self.serial = serial;
        self.next = (i + 1) % self.slots.len();
        r.serial = serial;
        let present_start = Instant::now();
        r.record_ns = ns(present_start.duration_since(record_start))
            .saturating_sub(r.queue_wait_ns - queue_wait_before);
        let deferred = match (&mut self.surface, pending) {
            (Surface::Window(s), None) => {
                let result = s.present(self.config.surface.vsync)?;
                if result.is_some() {
                    call!(self.ctx,111,()->());
                }
                result
            }
            // Without a Present, flush the recorded commands and slot fence.
            (_, status) => {
                call!(self.ctx,111,()->());
                status
            }
        };
        let returned = Instant::now();
        r.present_ns = ns(returned.duration_since(present_start));
        if deferred.is_none() && matches!(self.surface, Surface::Window(_)) {
            r.present_returned_at = Some(returned);
        }
        if deferred.is_none() && capture {
            self.read_capture()?;
        }
        self.poisoned = false;
        Ok(if let Some(reason) = deferred {
            FrameOutcome::Deferred { reason, report: r }
        } else {
            FrameOutcome::Submitted(r)
        })
    }
}
impl Drop for SceneRenderer {
    fn drop(&mut self) {
        call!(self.ctx,110,()->());
        drop(self.target.take());
        drop(self.mailbox_target.take());
        drop(self.main_depth.take());
        drop(self.staging.take());
        drop(std::mem::replace(&mut self.surface, Surface::Offscreen));
        call!(self.ctx,111,()->());
    }
}
