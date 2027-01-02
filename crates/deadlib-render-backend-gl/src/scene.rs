//! Ordered sprite, triangle, textured model and offscreen composition renderer.
//! The compact atlas renderer remains a separate specialized path.
mod compat;
mod targets;
mod textures;
mod video;
#[cfg(windows)]
use crate::WglOptions;
use crate::{
    BorrowedSurface, DeferredReason, Error, FrameOutcome, FrameReport, Result, UploadMode,
    gl::{self, Gl},
    nanos,
    renderer::{
        Surface, fence_ready, gl_check, gl_integer, gl_string, program_sources, select_mode,
        supports_storage, valid_extent,
    },
};
use std::{
    ffi::{CStr, c_void},
    marker::PhantomData,
    ptr,
    rc::Rc,
    time::Instant,
};
use textures::{BoundTexture, Kind, TextureArena};
pub type Matrix = [f32; 16];
pub const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
/// Full native sprite data contract; world coordinates use Y up, and the
/// projection is a column-major OpenGL matrix. No per-sprite trigonometry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FullSprite {
    pub center: [f32; 4],
    pub size: [f32; 2],
    pub rot_sin_cos: [f32; 2],
    pub tint: [f32; 4],
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub local_offset: [f32; 2],
    pub local_offset_rot_sin_cos: [f32; 2],
    pub edge_fade: [f32; 4],
    pub texture_mask: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}
const _: () = assert!(size_of::<FullSprite>() == 100 && size_of::<MeshVertex>() == 24);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Alpha,
    Add,
    Multiply,
    Subtract,
    NoEffect,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    #[default]
    Linear,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    #[default]
    Clamp,
    Repeat,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sampler {
    pub filter: Filter,
    pub wrap: Wrap,
}
/// Renderer-local, generation-checked logical texture ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureId {
    index: u32,
    generation: u32,
}
/// Renderer-local image, or a logical AFT reference carrying its sprite filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureRef {
    Image(TextureId),
    Target {
        handle: u64,
        nearest: bool,
    },
    /// No image: skip a primary draw; for an additive material use the primary.
    Missing,
}
impl From<TextureId> for TextureRef {
    fn from(id: TextureId) -> Self {
        Self::Image(id)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshSampler {
    #[default]
    DefaultRepeat,
    Texture,
    Override(Sampler),
}
impl TextureRef {
    fn sampler(self, mut authored: Sampler, mesh: bool, policy: MeshSampler) -> Sampler {
        if let MeshSampler::Override(s) = policy {
            return s;
        }
        if mesh && policy == MeshSampler::DefaultRepeat {
            authored.wrap = Wrap::Repeat;
        }
        if matches!(self, Self::Target { nearest: true, .. }) {
            authored.filter = Filter::Nearest;
        }
        authored
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TexturedVertex {
    pub normal: [f32; 4],
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub tex_matrix_scale: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TexturedInstance {
    pub model_col0: [f32; 4],
    pub model_col1: [f32; 4],
    pub model_col2: [f32; 4],
    pub model_col3: [f32; 4],
    pub tint: [f32; 4],
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub uv_tex_shift: [f32; 2],
    pub texture_mask: f32,
    pub cull_mode: f32,
    pub sphere_rows: [[f32; 4]; 3],
    pub additive_uv: [f32; 4],
    /// Producer metadata, not read by the GPU; additive image is on the run.
    pub additive_texture: u64,
}
const _: () = assert!(size_of::<TexturedVertex>() == 60 && size_of::<TexturedInstance>() == 184);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometryId(u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geometry {
    Transient { first: u32, count: u32 },
    Retained(GeometryId),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Depth {
    #[default]
    Off,
    Write,
    Test,
    TestWrite,
    TestFail,
    TestFailWrite,
}
impl Depth {
    pub const fn from_flags(test: bool, write: bool, fail: bool) -> Self {
        match (test, write, fail) {
            (false, false, _) => Self::Off,
            (false, true, _) => Self::Write,
            (true, false, false) => Self::Test,
            (true, true, false) => Self::TestWrite,
            (true, false, true) => Self::TestFail,
            (true, true, true) => Self::TestFailWrite,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexturedRun {
    pub first: u32,
    pub count: u32,
    pub geometry: Geometry,
    pub texture: TextureRef,
    pub additive: TextureRef,
    pub blend: Blend,
    pub camera: u8,
    pub sampler: MeshSampler,
    pub depth: Depth,
    pub clear_depth: bool,
}
/// Each pass draws ranges in the frame's shared streams; cameras are local.
/// Retained attachment slots follow producer order, matching native GL.
/// Handles are unique among active passes. Direct self-sampling is invalid;
/// earlier/later and inactive targets may be sampled in producer order.
#[derive(Clone, Copy)]
pub struct OffscreenPass<'a> {
    pub handle: u64,
    pub width: u32,
    pub height: u32,
    pub viewport: [u32; 2],
    pub float_color: bool,
    pub alpha: bool,
    pub depth: bool,
    pub preserve: bool,
    pub cameras: &'a [Matrix],
    pub ops: &'a [DrawOp],
}
#[derive(Clone, Copy, Debug)]
pub enum TextureData<'a> {
    Rgba {
        width: u32,
        height: u32,
        pixels: &'a [u8],
    },
    Yuv420 {
        width: u32,
        height: u32,
        y: &'a [u8],
        u: &'a [u8],
        v: &'a [u8],
        levels: [f32; 4],
        coeffs: [f32; 4],
    },
}
#[derive(Clone, Copy, Debug)]
pub struct TextureUpdate<'a> {
    pub texture: TextureId,
    pub data: TextureData<'a>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextureVersions {
    Ring,
    #[default]
    Single,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteRun {
    pub first: u32,
    pub count: u32,
    pub texture: TextureRef,
    pub blend: Blend,
    pub camera: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshRun {
    pub first: u32,
    pub count: u32,
    pub blend: Blend,
    pub camera: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawOp {
    Sprite(SpriteRun),
    Mesh(MeshRun),
    Textured(TexturedRun),
}
/// All operations are in final painter order. Texture updates are applied
/// before any of the draws, only after a frame slot retires. All inputs are
/// checked before updating; invalid or deferred frames leave textures intact.
/// Passing no update reuses the latest logical texture contents. All run
/// ranges address these shared streams, including offscreen runs, and the
/// capacity limits apply to their sums. Offscreen passes execute before ops.
pub struct SceneFrame<'a> {
    pub clear_color: [f32; 4],
    pub projection: Matrix,
    pub cameras: &'a [Matrix],
    pub sprites: &'a [FullSprite],
    pub mesh: &'a [MeshVertex],
    pub textured_vertices: &'a [TexturedVertex],
    pub textured_instances: &'a [TexturedInstance],
    pub targets: &'a [OffscreenPass<'a>],
    pub ops: &'a [DrawOp],
    pub updates: &'a [TextureUpdate<'a>],
}
#[derive(Clone, Copy, Debug)]
pub struct SceneConfig {
    pub width: u32,
    pub height: u32,
    pub max_sprites: usize,
    pub max_mesh_vertices: usize,
    pub max_textured_vertices: usize,
    pub max_textured_instances: usize,
    pub max_retained_geometries: usize,
    pub max_retained_bytes: usize,
    pub max_targets: usize,
    pub max_textures: usize,
    pub slots: usize,
    pub vsync: bool,
    pub upload: UploadMode,
    pub texture_versions: TextureVersions,
    /// Disable optional ARB_base_instance to exercise the GL 3.3 path.
    pub force_legacy_base: bool,
    pub gpu_timing: bool,
}
impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            max_sprites: 16384,
            max_mesh_vertices: 8192,
            max_textured_vertices: 32768,
            max_textured_instances: 4096,
            max_retained_geometries: 4096,
            max_retained_bytes: 16 * 1024 * 1024,
            max_targets: 64,
            max_textures: 1024,
            slots: 2,
            vsync: false,
            upload: UploadMode::Auto,
            texture_versions: TextureVersions::Single,
            force_legacy_base: false,
            gpu_timing: false,
        }
    }
}
const INDEXES: [u16; 6] = [0, 1, 2, 2, 3, 0];
const MAP_FLAGS: u32 = gl::MAP_WRITE | gl::MAP_PERSISTENT | gl::MAP_COHERENT;
#[derive(Clone, Copy)]
struct Store {
    buffer: u32,
    vao: u32,
    mapped: *mut u8,
}
impl Store {
    const EMPTY: Self = Self {
        buffer: 0,
        vao: 0,
        mapped: ptr::null_mut(),
    };
    fn create(&mut self, g: &Gl, bytes: isize, mode: UploadMode, pre_touch: bool) -> Result<()> {
        unsafe {
            if let Some(api) = &g.modern {
                (api.gen_vaos)(1, &mut self.vao);
                (api.bind_vao)(self.vao);
            }
            (g.gen_buffers)(1, &mut self.buffer);
            (g.bind_buffer)(gl::ARRAY_BUFFER, self.buffer);
            if (g.modern.is_some() && self.vao == 0) || self.buffer == 0 {
                return Err(Error::Unavailable("scene vertex store"));
            }
            if mode == UploadMode::Persistent {
                g.modern().buffer_storage.unwrap()(gl::ARRAY_BUFFER, bytes, ptr::null(), MAP_FLAGS);
                self.mapped =
                    (g.modern().map_buffer_range)(gl::ARRAY_BUFFER, 0, bytes, MAP_FLAGS).cast();
                if self.mapped.is_null() {
                    return Err(Error::Unavailable("scene persistent mapping"));
                }
                if pre_touch {
                    for offset in (0..bytes as usize).step_by(4096) {
                        self.mapped.add(offset).write(0);
                    }
                }
            } else {
                (g.buffer_data)(gl::ARRAY_BUFFER, bytes, ptr::null(), gl::STREAM_DRAW);
            }
            Ok(())
        }
    }
    fn write<T>(&self, g: &Gl, mode: UploadMode, data: &[T]) -> Result<()> {
        let bytes = size_of_val(data);
        if bytes == 0 {
            return Ok(());
        }
        let src = data.as_ptr().cast::<u8>();
        unsafe {
            if mode == UploadMode::Persistent {
                ptr::copy_nonoverlapping(src, self.mapped, bytes);
            } else {
                (g.bind_buffer)(gl::ARRAY_BUFFER, self.buffer);
                match mode {
                    UploadMode::SubData => {
                        (g.buffer_subdata)(gl::ARRAY_BUFFER, 0, bytes as isize, src.cast())
                    }
                    UploadMode::Orphan => (g.buffer_data)(
                        gl::ARRAY_BUFFER,
                        bytes as isize,
                        src.cast(),
                        gl::STREAM_DRAW,
                    ),
                    UploadMode::Mapped => {
                        let mapped = (g.modern().map_buffer_range)(
                            gl::ARRAY_BUFFER,
                            0,
                            bytes as isize,
                            gl::MAP_WRITE | gl::MAP_INVALIDATE_RANGE | gl::MAP_UNSYNCHRONIZED,
                        );
                        if mapped.is_null() {
                            return Err(Error::Unavailable("scene transient mapping"));
                        }
                        ptr::copy_nonoverlapping(src, mapped.cast(), bytes);
                        if (g.modern().unmap_buffer)(gl::ARRAY_BUFFER) == 0 {
                            return Err(Error::Unavailable("scene mapped data corrupted"));
                        }
                    }
                    _ => unreachable!(),
                }
            }
            Ok(())
        }
    }
    fn destroy(&mut self, g: &Gl) {
        unsafe {
            if self.vao != 0 {
                (g.modern().delete_vaos)(1, &self.vao);
            }
            if self.buffer != 0 {
                if !self.mapped.is_null() {
                    (g.bind_buffer)(gl::ARRAY_BUFFER, self.buffer);
                    (g.modern().unmap_buffer)(gl::ARRAY_BUFFER);
                }
                (g.delete_buffers)(1, &self.buffer);
            }
        }
        *self = Self::EMPTY;
    }
}
#[derive(Clone, Copy)]
struct Slot {
    sprites: Store,
    mesh: Store,
    textured: Store,
    textured_instances: Store,
    textured_base: u32,
    textured_bound: u32,
    base: u32,
    fence: gl::Sync,
    serial: u64,
    query: u32,
    query_pending: bool,
}
impl Slot {
    const EMPTY: Self = Self {
        sprites: Store::EMPTY,
        mesh: Store::EMPTY,
        textured: Store::EMPTY,
        textured_instances: Store::EMPTY,
        textured_base: 0,
        textured_bound: 0,
        base: 0,
        fence: ptr::null_mut(),
        serial: 0,
        query: 0,
        query_pending: false,
    };
    fn create_stores(
        &mut self,
        g: &Gl,
        indices: u32,
        bytes: [isize; 4],
        mode: UploadMode,
        init_indices: bool,
    ) -> Result<()> {
        let slot = self;
        if g.modern.is_none() {
            if init_indices {
                compat::upload_quad(g, indices);
            }
            slot.mesh.create(g, bytes[1], mode, true)?;
            slot.textured.create(g, bytes[2], mode, true)?;
            return gl_check(g, "compatibility vertex stores");
        }
        slot.sprites.create(g, bytes[0], mode, true)?;
        unsafe {
            (g.bind_buffer)(gl::ELEMENT_ARRAY_BUFFER, indices);
            if init_indices {
                (g.buffer_data)(
                    gl::ELEMENT_ARRAY_BUFFER,
                    size_of_val(&INDEXES) as isize,
                    INDEXES.as_ptr().cast(),
                    gl::STATIC_DRAW,
                );
            }
            sprite_attrs(g, 0, true);
        }
        slot.mesh.create(g, bytes[1], mode, true)?;
        unsafe {
            (g.enable_attrib)(0);
            (g.attrib_pointer)(0, 2, gl::FLOAT, 0, 24, ptr::null());
            (g.enable_attrib)(1);
            (g.attrib_pointer)(1, 4, gl::FLOAT, 0, 24, 8usize as *const c_void);
        }
        slot.textured.create(g, bytes[2], mode, true)?;
        textured_vertex_attrs(g, true);
        slot.textured_bound = slot.textured.buffer;
        // The instance store's VAO owns the combined vertex/instance layout.
        slot.textured_instances.create(g, bytes[3], mode, true)?;
        textured_instance_attrs(g, 0, true);
        unsafe {
            (g.bind_buffer)(gl::ARRAY_BUFFER, slot.textured.buffer);
        }
        textured_vertex_attrs(g, true);
        slot.base = 0;
        slot.textured_base = 0;
        gl_check(g, "scene slot stores")
    }
    fn grow_stores(
        &mut self,
        g: &Gl,
        indices: u32,
        bytes: [isize; 4],
        mode: UploadMode,
        grew: [bool; 4],
    ) -> Result<()> {
        if g.modern.is_none() {
            if grew[1] {
                self.mesh.destroy(g);
                self.mesh.create(g, bytes[1], mode, false)?;
            }
            if grew[2] {
                self.textured.destroy(g);
                self.textured.create(g, bytes[2], mode, false)?;
            }
            return gl_check(g, "grow compatibility vertex stores");
        }
        if grew[0] {
            self.sprites.destroy(g);
            self.sprites.create(g, bytes[0], mode, false)?;
            unsafe {
                (g.bind_buffer)(gl::ELEMENT_ARRAY_BUFFER, indices);
                sprite_attrs(g, 0, true);
            }
            self.base = 0;
        }
        if grew[1] {
            self.mesh.destroy(g);
            self.mesh.create(g, bytes[1], mode, false)?;
            unsafe {
                (g.enable_attrib)(0);
                (g.attrib_pointer)(0, 2, gl::FLOAT, 0, 24, ptr::null());
                (g.enable_attrib)(1);
                (g.attrib_pointer)(1, 4, gl::FLOAT, 0, 24, 8usize as *const c_void);
            }
        }
        if grew[2] {
            self.textured.destroy(g);
            self.textured.create(g, bytes[2], mode, false)?;
            textured_vertex_attrs(g, true);
        }
        if grew[3] {
            self.textured_instances.destroy(g);
            self.textured_instances.create(g, bytes[3], mode, false)?;
            textured_instance_attrs(g, 0, true);
            unsafe {
                (g.bind_buffer)(gl::ARRAY_BUFFER, self.textured.buffer);
            }
            textured_vertex_attrs(g, true);
            self.textured_base = 0;
            self.textured_bound = self.textured.buffer;
        } else if grew[2] {
            unsafe {
                (g.modern().bind_vao)(self.textured_instances.vao);
                (g.bind_buffer)(gl::ARRAY_BUFFER, self.textured.buffer);
            }
            textured_vertex_attrs(g, false);
            self.textured_bound = self.textured.buffer;
        }
        gl_check(g, "grow scene slot stores")
    }
    fn destroy_stores(&mut self, g: &Gl) {
        self.sprites.destroy(g);
        self.mesh.destroy(g);
        self.textured.destroy(g);
        self.textured_instances.destroy(g);
    }
}
#[derive(Clone, Copy, Default)]
struct SpriteUniforms {
    mvp: i32,
    yuv: i32,
    levels: i32,
    coeffs: i32,
}
type ArraysBaseInstance = unsafe extern "system" fn(u32, i32, i32, i32, u32);
#[derive(Clone, Copy)]
struct Retained {
    buffer: u32,
    count: u32,
}
type BaseInstance = unsafe extern "system" fn(u32, i32, u32, *const c_void, i32, u32);
struct GlStateCache {
    program: u32,
    vao: u32,
    blend: Option<Blend>,
    depth: Option<Depth>,
    yuv: Option<bool>,
    yuv_levels: [f32; 4],
    yuv_coeffs: [f32; 4],
    tex0: u32,
    tex1: u32,
    tex2: u32,
    cameras: [Option<Matrix>; 3],
}
impl Default for GlStateCache {
    fn default() -> Self {
        Self {
            program: 0,
            vao: 0,
            blend: None,
            depth: None,
            yuv: None,
            yuv_levels: [f32::NAN; 4],
            yuv_coeffs: [f32::NAN; 4],
            tex0: 0,
            tex1: 0,
            tex2: 0,
            cameras: [None; 3],
        }
    }
}
impl GlStateCache {
    fn invalidate_textures(&mut self) {
        self.tex0 = 0;
        self.tex1 = 0;
        self.tex2 = 0;
    }
}
/// Single render-thread owner. Allocate resources on loading boundaries; no
/// Rust allocation in a validated ordinary draw. A separate renderer type
/// keeps the original compact demo's hot path and contracts untouched.
pub struct SceneRenderer {
    gl: Gl,
    surface: Surface,
    cfg: SceneConfig,
    mode: UploadMode,
    limits: [u32; 2],
    version: String,
    device: String,
    base_instance: Option<BaseInstance>,
    arrays_base_instance: Option<ArraysBaseInstance>,
    sprite_program: u32,
    mesh_program: u32,
    textured_program: u32,
    textured_mvp: i32,
    sprite_uniforms: SpriteUniforms,
    mesh_mvp: i32,
    compatibility: Option<compat::Uniforms>,
    indices: u32,
    slots: [Slot; 3],
    textures: TextureArena,
    video: Option<video::VideoBuffer>,
    targets: Vec<targets::Target>,
    target_limit: u32,
    depth_enabled: bool,
    state: GlStateCache,
    slot_ready: bool,
    prepared_wait_ns: u64,
    prepared_gpu_ns: Option<u64>,
    retained: Vec<Retained>,
    retained_bytes: usize,
    next: usize,
    serial: u64,
    completed: u64,
    poisoned: bool,
    captured: Option<Vec<u8>>,
    _thread: PhantomData<Rc<()>>,
}
fn config_bytes(c: SceneConfig) -> Result<[isize; 4]> {
    if !valid_extent(c.width, c.height)
        || !(1..=3).contains(&c.slots)
        || c.max_sprites == 0
        || c.max_mesh_vertices == 0
        || c.max_textures == 0
        || c.max_textures > u32::MAX as usize
        || c.max_sprites > i32::MAX as usize
        || c.max_mesh_vertices > i32::MAX as usize
        || c.max_textured_vertices == 0
        || c.max_textured_vertices > i32::MAX as usize
        || c.max_textured_instances == 0
        || c.max_textured_instances > i32::MAX as usize
        || c.max_retained_geometries > u32::MAX as usize
    {
        return Err(Error::Invalid("scene capacity or extent"));
    }
    let size = |n: usize, stride: usize| {
        n.checked_mul(stride)
            .and_then(|x| isize::try_from(x).ok())
            .ok_or(Error::Invalid("scene byte capacity"))
    };
    Ok([
        size(c.max_sprites, size_of::<FullSprite>())?,
        size(c.max_mesh_vertices, size_of::<MeshVertex>())?,
        size(c.max_textured_vertices, size_of::<TexturedVertex>())?,
        size(c.max_textured_instances, size_of::<TexturedInstance>())?,
    ])
}
fn extension(g: &Gl, want: &CStr) -> bool {
    (0..gl_integer(g, gl::NUM_EXTENSIONS).max(0) as u32).any(|i| {
        let p = unsafe { (g.modern().get_string_i)(gl::EXTENSIONS, i) };
        !p.is_null() && unsafe { CStr::from_ptr(p) } == want
    })
}
fn uniform(g: &Gl, program: u32, name: &CStr) -> Result<i32> {
    let l = unsafe { (g.get_uniform)(program, name.as_ptr()) };
    if l < 0 {
        Err(Error::Unavailable("scene shader uniform"))
    } else {
        Ok(l)
    }
}
fn sprite_attrs(g: &Gl, base: u32, enable: bool) {
    let offset = base as usize * size_of::<FullSprite>();
    unsafe {
        for i in 0..7 {
            if enable {
                (g.enable_attrib)(i);
                (g.modern().attrib_divisor)(i, 1);
            }
            let components = if i == 6 { 1 } else { 4 };
            (g.attrib_pointer)(
                i,
                components,
                gl::FLOAT,
                0,
                100,
                (offset + i as usize * 16) as *const c_void,
            );
        }
    }
}
fn textured_vertex_attrs(g: &Gl, enable: bool) {
    unsafe {
        for (index, count, offset) in [(0, 3, 16), (1, 2, 28), (2, 4, 36), (3, 2, 52), (4, 4, 0)] {
            if enable {
                (g.enable_attrib)(index);
            }
            (g.attrib_pointer)(index, count, gl::FLOAT, 0, 60, offset as *const c_void);
        }
    }
}
fn textured_instance_attrs(g: &Gl, base: u32, enable: bool) {
    let offset = base as usize * size_of::<TexturedInstance>();
    unsafe {
        for i in 5..16 {
            if enable {
                (g.enable_attrib)(i);
                (g.modern().attrib_divisor)(i, 1);
            }
            (g.attrib_pointer)(
                i,
                4,
                gl::FLOAT,
                0,
                184,
                (offset + (i as usize - 5) * 16) as *const c_void,
            );
        }
    }
}
fn apply_sampler(g: &Gl, previous: &mut Sampler, wanted: Sampler) {
    unsafe {
        if previous.filter != wanted.filter {
            let f = if wanted.filter == Filter::Nearest {
                gl::NEAREST
            } else {
                gl::LINEAR
            };
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, f);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, f);
        }
        if previous.wrap != wanted.wrap {
            let w = if wanted.wrap == Wrap::Repeat {
                gl::REPEAT
            } else {
                gl::CLAMP_TO_EDGE
            };
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, w);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, w);
        }
    }
    *previous = wanted;
}
fn apply_depth(g: &Gl, want: Depth, last: &mut Option<Depth>, enabled: &mut bool) {
    if *last == Some(want) {
        return;
    }
    let use_depth = want != Depth::Off;
    unsafe {
        if use_depth {
            let writes = |v| matches!(v, Depth::Write | Depth::TestWrite | Depth::TestFailWrite);
            let compare = |v| match v {
                Depth::Write => gl::ALWAYS,
                Depth::Test | Depth::TestWrite => gl::LEQUAL,
                _ => gl::GREATER,
            };
            let previous = last.filter(|v| *v != Depth::Off);
            if previous.map(writes) != Some(writes(want)) {
                (g.depth_mask)(u8::from(writes(want)));
            }
            if previous.map(compare) != Some(compare(want)) {
                (g.depth_func)(compare(want));
            }
        }
        if *enabled != use_depth {
            if use_depth {
                (g.enable)(gl::DEPTH_TEST);
            } else {
                (g.disable)(gl::DEPTH_TEST);
            }
            *enabled = use_depth;
        }
    }
    *last = Some(want);
}
fn apply_blend(g: &Gl, want: Blend, last: &mut Option<Blend>) {
    if *last == Some(want) {
        return;
    }
    let subtract = want == Blend::Subtract;
    unsafe {
        if last.map(|v| v == Blend::Subtract) != Some(subtract) {
            (g.blend_equation)(if subtract {
                gl::FUNC_REVERSE_SUBTRACT
            } else {
                gl::FUNC_ADD
            });
        }
        let (src, dst) = match want {
            Blend::Alpha | Blend::Subtract => (gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA),
            Blend::Add => (gl::SRC_ALPHA, 1),
            Blend::Multiply => (gl::DST_COLOR, 0),
            Blend::NoEffect => (0, 1),
        };
        let (sa, da) = if want == Blend::NoEffect {
            (0, 1)
        } else {
            (1, gl::ONE_MINUS_SRC_ALPHA)
        };
        (g.blend_func_separate)(src, dst, sa, da);
    }
    *last = Some(want);
}
fn bind_texture(g: &Gl, u: SpriteUniforms, t: BoundTexture, state: &mut GlStateCache) {
    unsafe {
        if state.tex0 != t.names[0] {
            (g.bind_texture)(gl::TEXTURE_2D, t.names[0]);
            state.tex0 = t.names[0];
        }
        let yuv = t.kind == Kind::Yuv;
        if state.yuv != Some(yuv) {
            (g.uniform_1i)(u.yuv, i32::from(yuv));
            state.yuv = Some(yuv);
        }
        if yuv {
            if state.tex1 != t.names[1] || state.tex2 != t.names[2] {
                if state.tex1 != t.names[1] {
                    (g.active_texture)(gl::TEXTURE0 + 1);
                    (g.bind_texture)(gl::TEXTURE_2D, t.names[1]);
                    state.tex1 = t.names[1];
                }
                if state.tex2 != t.names[2] {
                    (g.active_texture)(gl::TEXTURE0 + 2);
                    (g.bind_texture)(gl::TEXTURE_2D, t.names[2]);
                    state.tex2 = t.names[2];
                }
                (g.active_texture)(gl::TEXTURE0);
            }
            if state.yuv_levels != t.levels {
                (g.uniform_4fv)(u.levels, 1, t.levels.as_ptr());
                state.yuv_levels = t.levels;
            }
            if state.yuv_coeffs != t.coeffs {
                (g.uniform_4fv)(u.coeffs, 1, t.coeffs.as_ptr());
                state.yuv_coeffs = t.coeffs;
            }
        }
    }
}
fn apply_camera(
    g: &Gl,
    projection: &Matrix,
    cameras: &[Matrix],
    camera: u8,
    location: i32,
    last_key: &mut Option<usize>,
    cached: &mut Option<Matrix>,
    flip: bool,
) {
    let i = camera as usize;
    let key = if i < cameras.len() { i } else { usize::MAX };
    if *last_key == Some(key) {
        return;
    }
    *last_key = Some(key);
    let m = cameras.get(i).unwrap_or(projection);
    let mut matrix = *m;
    if flip {
        for row in [1, 5, 9, 13] {
            matrix[row] = -matrix[row];
        }
    }
    if *cached != Some(matrix) {
        unsafe {
            (g.uniform_matrix4fv)(location, 1, 0, matrix.as_ptr());
        }
        *cached = Some(matrix);
    }
}
fn valid_range(first: u32, count: u32, len: usize) -> bool {
    count <= i32::MAX as u32 && u64::from(first) + u64::from(count) <= len as u64
}
impl SceneRenderer {
    /// Own an independent WGL context on a live caller-owned HWND.
    /// # Safety
    /// The window and owning thread must outlive this renderer, which must
    /// retain its private current context until drop.
    #[cfg(windows)]
    pub unsafe fn new_win32(
        hwnd: *mut c_void,
        cfg: SceneConfig,
        options: WglOptions,
    ) -> Result<Self> {
        let bytes = config_bytes(cfg)?;
        let surface = unsafe { crate::wgl::Wgl::new(hwnd, cfg.vsync, options)? };
        let g = unsafe { Gl::load(|n| surface.resolve(n))? };
        // WGL_EXT_swap_control is optional on older ICDs. A fixed swap
        // interval should not prevent the compatibility renderer starting.
        if g.profile != gl::Profile::Compatibility || options.adaptive || surface.has_swap_control()
        {
            surface.set_vsync(cfg.vsync)?;
        }
        Self::init(g, Surface::Win32(surface), cfg, bytes)
    }
    /// Use a fresh, private, current desktop GL 2.1+ or GLES 3.0+ context. The caller owns
    /// the native surface and loader and must preserve all GL state until drop.
    /// # Safety
    /// Same fresh-context/callback requirements as `Renderer::new_current`.
    /// The default framebuffer must have depth storage for depth-tested main
    /// pass parity; the renderer owns its offscreen depth attachments.
    pub unsafe fn new_current(
        surface: BorrowedSurface,
        resolve: impl FnMut(&CStr) -> *const c_void,
        cfg: SceneConfig,
    ) -> Result<Self> {
        let bytes = config_bytes(cfg)?;
        let surface = Surface::Borrowed(surface);
        surface.set_vsync(cfg.vsync)?;
        let g = unsafe { Gl::load(resolve)? };
        Self::init(g, surface, cfg, bytes)
    }
    fn init(g: Gl, surface: Surface, cfg: SceneConfig, bytes: [isize; 4]) -> Result<Self> {
        let version = gl_string(&g, gl::VERSION)?;
        let desktop = g.profile == gl::Profile::Desktop;
        let compatibility = g.profile == gl::Profile::Compatibility;
        let (major, minor) = if desktop {
            (
                gl_integer(&g, gl::MAJOR_VERSION),
                gl_integer(&g, gl::MINOR_VERSION),
            )
        } else {
            (0, 0)
        };
        let device = gl_string(&g, gl::RENDERER)?;
        let mut limits = [0i32; 2];
        unsafe {
            (g.get_integer)(gl::MAX_VIEWPORT_DIMS, limits.as_mut_ptr());
        }
        let limits = limits.map(|v| v.max(0) as u32);
        if cfg.width > limits[0] || cfg.height > limits[1] {
            return Err(Error::Invalid("scene viewport exceeds driver limit"));
        }
        let storage = desktop && supports_storage(&g, major, minor);
        let mode = match (compatibility, cfg.upload) {
            (true, UploadMode::Mapped) => return Err(Error::Unavailable("GL 3.0 mapped buffers")),
            (true, UploadMode::Auto) => UploadMode::Orphan,
            _ => select_mode(cfg.upload, storage)?,
        };
        let base_instance = if desktop
            && !cfg.force_legacy_base
            && ((major, minor) >= (4, 2) || extension(&g, c"GL_ARB_base_instance"))
        {
            g.modern().draw_base_instance
        } else {
            None
        };
        if cfg.gpu_timing {
            if g.timers.is_none() {
                return Err(Error::Unavailable("desktop GPU elapsed-time queries"));
            }
            let mut bits = 0;
            unsafe {
                (g.timers().get_query)(gl::TIME_ELAPSED, gl::QUERY_COUNTER_BITS, &mut bits);
            }
            if bits == 0 {
                return Err(Error::Unavailable("GPU elapsed-time queries"));
            }
        }
        let max = gl_integer(&g, gl::MAX_TEXTURE_SIZE).max(0) as u32;
        let textures = TextureArena::new(cfg.max_textures, max, cfg.texture_versions, cfg.slots);
        let target_limit = if g.fb.is_some() {
            max.min(gl_integer(&g, gl::MAX_RENDERBUFFER_SIZE).max(0) as u32)
        } else {
            0
        };
        let arrays_base_instance = if base_instance.is_some() {
            g.modern().draw_arrays_base_instance
        } else {
            None
        };
        let mut s = Self {
            gl: g,
            surface,
            cfg,
            mode,
            limits,
            version,
            device,
            base_instance,
            arrays_base_instance,
            sprite_program: 0,
            mesh_program: 0,
            textured_program: 0,
            textured_mvp: 0,
            sprite_uniforms: SpriteUniforms::default(),
            mesh_mvp: 0,
            compatibility: None,
            indices: 0,
            slots: [Slot::EMPTY; 3],
            textures,
            video: None,
            targets: Vec::with_capacity(cfg.max_targets),
            target_limit,
            depth_enabled: false,
            state: GlStateCache::default(),
            slot_ready: false,
            prepared_wait_ns: 0,
            prepared_gpu_ns: None,
            retained: Vec::with_capacity(cfg.max_retained_geometries),
            retained_bytes: 0,
            next: 0,
            serial: 0,
            completed: 0,
            poisoned: false,
            captured: None,
            _thread: PhantomData,
        };
        let g = &s.gl;
        // Only the version directive and precision differ on ES. GLSL 1.20
        // selects the uniform variants in the same shader sources.
        let compile = |g: &Gl, vert: &str, frag: &str, attributes: &[&CStr]| {
            let header = match g.profile {
                gl::Profile::Desktop => return program_sources(g, vert, frag, &[]),
                gl::Profile::Es => {
                    "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;"
                }
                gl::Profile::Compatibility => "#version 120",
            };
            let source = |s: &str| s.replacen("#version 330 core", header, 1);
            program_sources(
                g,
                &source(vert),
                &source(frag),
                if compatibility { attributes } else { &[] },
            )
        };
        s.sprite_program = compile(
            g,
            include_str!("../shaders/scene_sprite.vert"),
            include_str!("../shaders/scene_sprite.frag"),
            &[c"a_corner"],
        )?;
        s.mesh_program = compile(
            g,
            include_str!("../shaders/scene_mesh.vert"),
            include_str!("../shaders/scene_mesh.frag"),
            &[c"a_pos", c"a_color"],
        )?;
        s.textured_program = compile(
            g,
            include_str!("../shaders/scene_tmesh.vert"),
            include_str!("../shaders/scene_tmesh.frag"),
            &[
                c"a_pos",
                c"a_uv",
                c"a_color",
                c"a_tex_matrix_scale",
                c"a_normal",
            ],
        )?;
        if compatibility {
            s.compatibility = Some(compat::Uniforms {
                sprites: uniform(g, s.sprite_program, c"u_instance[0]")?,
                models: uniform(g, s.textured_program, c"u_instance[0]")?,
            });
        }
        s.textured_mvp = uniform(g, s.textured_program, c"u_model_view_proj")?;
        unsafe {
            (g.use_program)(s.textured_program);
            (g.uniform_1i)(uniform(g, s.textured_program, c"u_texture")?, 0);
            (g.uniform_1i)(uniform(g, s.textured_program, c"u_additive")?, 1);
        }
        s.sprite_uniforms = SpriteUniforms {
            mvp: uniform(g, s.sprite_program, c"u_model_view_proj")?,
            yuv: uniform(g, s.sprite_program, c"u_yuv420")?,
            levels: uniform(g, s.sprite_program, c"u_yuv_levels")?,
            coeffs: uniform(g, s.sprite_program, c"u_yuv_coeffs")?,
        };
        s.mesh_mvp = uniform(g, s.mesh_program, c"u_model_view_proj")?;
        unsafe {
            (g.use_program)(s.sprite_program);
            for (unit, name) in [c"u_texture", c"u_texture_u", c"u_texture_v"]
                .into_iter()
                .enumerate()
            {
                (g.uniform_1i)(uniform(g, s.sprite_program, name)?, unit as i32);
            }
            (g.disable)(gl::DEPTH_TEST);
            (g.disable)(gl::CULL_FACE);
            (g.disable)(gl::SCISSOR_TEST);
            (g.disable)(gl::STENCIL_TEST);
            if desktop {
                (g.disable)(gl::FRAMEBUFFER_SRGB);
            }
            (g.enable)(gl::BLEND);
            (g.pixel_store)(gl::UNPACK_ALIGNMENT, 1);
            (g.pixel_store)(gl::PACK_ALIGNMENT, 1);
            (g.active_texture)(gl::TEXTURE0);
            (g.viewport)(0, 0, cfg.width as i32, cfg.height as i32);
            (g.gen_buffers)(1, &mut s.indices);
        }
        for (i, slot) in s.slots[..cfg.slots].iter_mut().enumerate() {
            slot.create_stores(g, s.indices, bytes, mode, i == 0)?;
            if cfg.gpu_timing {
                unsafe {
                    (g.timers().gen_queries)(1, &mut slot.query);
                }
            }
            gl_check(g, "scene slot init")?;
        }
        Ok(s)
    }
    #[cfg(windows)]
    pub fn has_swap_control(&self) -> bool {
        match &self.surface {
            Surface::Win32(surface) => surface.has_swap_control(),
            Surface::Borrowed(_) => true,
        }
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn device(&self) -> &str {
        &self.device
    }
    pub const fn upload_mode(&self) -> UploadMode {
        self.mode
    }
    pub const fn base_instance(&self) -> bool {
        self.base_instance.is_some()
    }
    fn retire_slot_fences(&mut self) -> Result<()> {
        let Some(api) = &self.gl.modern else {
            return Ok(());
        };
        for slot in &mut self.slots[..self.cfg.slots] {
            if slot.fence.is_null() {
                continue;
            }
            let status = unsafe {
                (api.client_wait)(slot.fence, gl::SYNC_FLUSH_COMMANDS_BIT, u64::MAX)
            };
            match status {
                gl::ALREADY_SIGNALED | gl::CONDITION_SATISFIED => {
                    unsafe { (api.delete_sync)(slot.fence) };
                    slot.fence = ptr::null_mut();
                    self.completed = self.completed.max(slot.serial);
                }
                code => {
                    self.poisoned = true;
                    return Err(Error::Gl {
                        operation: "glClientWaitSync",
                        code,
                    });
                }
            }
        }
        Ok(())
    }
    /// Warm an adaptive resource budget for real frame streams. The normal
    /// draw path stays fixed-capacity. Growth retires only live slot fences
    /// and replaces only the overflowing stream(s); no old ranges are copied.
    pub fn reserve_frame(
        &mut self,
        sprites: usize,
        mesh: usize,
        textured_vertices: usize,
        textured_instances: usize,
        targets: usize,
    ) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let mut cfg = self.cfg;
        fn grow(old: usize, want: usize) -> Result<usize> {
            if want <= old {
                return Ok(old);
            }
            if want > i32::MAX as usize {
                return Err(Error::Invalid("scene vertex capacity"));
            }
            Ok(old.saturating_mul(2).max(want).min(i32::MAX as usize))
        }
        cfg.max_sprites = grow(cfg.max_sprites, sprites)?;
        cfg.max_mesh_vertices = grow(cfg.max_mesh_vertices, mesh)?;
        cfg.max_textured_vertices = grow(cfg.max_textured_vertices, textured_vertices)?;
        cfg.max_textured_instances = grow(cfg.max_textured_instances, textured_instances)?;
        cfg.max_targets = grow(cfg.max_targets, targets)?;
        if cfg.max_targets > self.cfg.max_targets {
            self.targets
                .try_reserve_exact(cfg.max_targets - self.targets.len())
                .map_err(|_| Error::Unavailable("AFT slot allocation"))?;
        }
        let grew = [
            cfg.max_sprites != self.cfg.max_sprites,
            cfg.max_mesh_vertices != self.cfg.max_mesh_vertices,
            cfg.max_textured_vertices != self.cfg.max_textured_vertices,
            cfg.max_textured_instances != self.cfg.max_textured_instances,
        ];
        if grew.into_iter().any(|g| g) {
            let bytes = config_bytes(cfg)?;
            self.retire_slot_fences()?;
            let g = &self.gl;
            for slot in &mut self.slots[..cfg.slots] {
                if let Err(e) = slot.grow_stores(g, self.indices, bytes, self.mode, grew) {
                    self.poisoned = true;
                    return Err(e);
                }
            }
            self.state.vao = 0;
        }
        self.cfg = cfg;
        Ok(())
    }
    pub fn reserve_texture_slots(&mut self, additional: usize) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.cfg.max_textures = self.textures.reserve_slots(additional)?;
        Ok(())
    }
    /// Consume a borrowed client-pixel upload immediately on the same GL
    /// stream. Single images rely on normal GL read/write command ordering;
    /// no borrowed bytes escape. A busy video buffer falls back to a direct upload.
    /// Frame-coupled version rings should use `SceneFrame::updates` instead.
    pub fn update_texture_now(&mut self, update: TextureUpdate<'_>) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.textures.validate_immediate_update(update)?;
        self.state.invalidate_textures();
        let unpack = self
            .video
            .as_mut()
            .and_then(|video| video.stage(&self.gl, update.data, self.serial, self.completed));
        self.textures
            .update(&self.gl, update, self.completed, unpack)
    }
    pub fn create_texture(
        &mut self,
        data: TextureData<'_>,
        sampler: Sampler,
        dynamic: bool,
    ) -> Result<TextureId> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.state.invalidate_textures();
        let id = self.textures.create(&self.gl, data, sampler, dynamic)?;
        // Share a resizable 2-slot persistent PBO ring across dynamic YUV
        // videos whenever `GL_ARB_buffer_storage` is available so video uploads
        // do not block the gameplay thread after sampling audio time.
        if dynamic
            && matches!(data, TextureData::Yuv420 { .. })
            && self.video.is_none()
            && self.mode == UploadMode::Persistent
        {
            self.video = video::VideoBuffer::try_create(&self.gl, data);
        }
        Ok(id)
    }
    pub fn delete_texture(&mut self, id: TextureId) -> Result<()> {
        self.textures.remove(&self.gl, id)
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if !valid_extent(width, height) || width > self.limits[0] || height > self.limits[1] {
            return Err(Error::Invalid("scene extent"));
        }
        self.cfg.width = width;
        self.cfg.height = height;
        self.slot_ready = false;
        self.prepared_wait_ns = 0;
        self.prepared_gpu_ns = None;
        if width != 0 && height != 0 {
            unsafe {
                (self.gl.viewport)(0, 0, width as i32, height as i32);
            }
            gl_check(&self.gl, "scene resize")?;
        }
        Ok(())
    }
    pub fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        if enabled != self.cfg.vsync {
            self.surface.set_vsync(enabled)?;
            self.cfg.vsync = enabled;
        }
        Ok(())
    }
    pub fn take_capture(&mut self) -> Option<Vec<u8>> {
        self.captured.take()
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        unsafe { (self.gl.finish)() };
        gl_check(&self.gl, "scene idle")?;
        self.completed = self.serial;
        self.slot_ready = false;
        self.prepared_wait_ns = 0;
        self.prepared_gpu_ns = None;
        Ok(())
    }
    /// Retain immutable geometry at a loading boundary, or fall back to the
    /// bounded transient stream when the cache is full. IDs live until drop.
    pub fn retain_geometry(&mut self, vertices: &[TexturedVertex]) -> Result<GeometryId> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let bytes = size_of_val(vertices);
        if vertices.len() > i32::MAX as usize
            || bytes > isize::MAX as usize
            || self.retained.len() == self.cfg.max_retained_geometries
            || bytes
                > self
                    .cfg
                    .max_retained_bytes
                    .saturating_sub(self.retained_bytes)
        {
            return Err(Error::Invalid("retained geometry capacity"));
        }
        let g = &self.gl;
        let mut buffer = 0;
        unsafe {
            (g.gen_buffers)(1, &mut buffer);
            (g.bind_buffer)(gl::ARRAY_BUFFER, buffer);
            (g.buffer_data)(
                gl::ARRAY_BUFFER,
                bytes as isize,
                vertices.as_ptr().cast(),
                gl::STATIC_DRAW,
            );
        }
        if buffer == 0 {
            return Err(Error::Unavailable("retained geometry buffer"));
        }
        if let Err(e) = gl_check(g, "retain geometry") {
            unsafe {
                (g.delete_buffers)(1, &buffer);
            }
            return Err(e);
        }
        let id = GeometryId(self.retained.len() as u32);
        self.retained.push(Retained {
            buffer,
            count: vertices.len() as u32,
        });
        self.retained_bytes += bytes;
        Ok(id)
    }
    fn validate_ref(&self, reference: TextureRef, current_target: Option<u64>) -> Result<()> {
        match reference {
            TextureRef::Image(id) => {
                self.textures.get(id)?;
            }
            TextureRef::Target { handle, .. } if Some(handle) == current_target => {
                return Err(Error::Invalid("AFT cannot sample its own bound attachment"));
            }
            _ => {}
        }
        Ok(())
    }
    fn validate_ops(
        &self,
        frame: &SceneFrame<'_>,
        ops: &[DrawOp],
        current_target: Option<u64>,
    ) -> Result<bool> {
        let mut needs_depth = false;
        for op in ops {
            match *op {
                DrawOp::Sprite(r) => {
                    if !valid_range(r.first, r.count, frame.sprites.len()) {
                        return Err(Error::Invalid("sprite range"));
                    }
                    if r.count != 0 {
                        self.validate_ref(r.texture, current_target)?;
                    }
                }
                DrawOp::Mesh(r) => {
                    if !valid_range(r.first, r.count, frame.mesh.len()) {
                        return Err(Error::Invalid("mesh triangle range"));
                    }
                }
                DrawOp::Textured(r) => {
                    needs_depth |= r.count != 0 && r.depth != Depth::Off;
                    if !valid_range(r.first, r.count, frame.textured_instances.len()) {
                        return Err(Error::Invalid("textured instance range"));
                    }
                    match r.geometry {
                        Geometry::Transient { first, count } => {
                            if !valid_range(first, count, frame.textured_vertices.len()) {
                                return Err(Error::Invalid("textured triangle range"));
                            }
                        }
                        Geometry::Retained(id) => {
                            if self.retained.get(id.0 as usize).is_none() {
                                return Err(Error::Invalid("retained geometry ID"));
                            }
                        }
                    }
                    if r.count != 0 {
                        self.validate_ref(r.texture, current_target)?;
                        self.validate_ref(r.additive, current_target)?;
                    }
                }
            }
        }
        Ok(needs_depth)
    }
    fn validate<'a>(
        &self,
        frame: &SceneFrame<'_>,
        passes: impl ExactSizeIterator<Item = OffscreenPass<'a>> + Clone,
    ) -> Result<bool> {
        if frame.sprites.len() > self.cfg.max_sprites
            || frame.mesh.len() > self.cfg.max_mesh_vertices
            || frame.textured_vertices.len() > self.cfg.max_textured_vertices
            || frame.textured_instances.len() > self.cfg.max_textured_instances
            || passes.len() > self.cfg.max_targets
        {
            return Err(Error::Invalid("scene capacity exceeded"));
        }
        for u in frame.updates {
            self.textures.validate_update(*u)?;
        }
        self.validate_targets(passes.clone())?;
        for p in passes {
            self.validate_ops(frame, p.ops, Some(p.handle))?;
        }
        self.validate_ops(frame, frame.ops, None)
    }
    fn validate_targets<'a>(
        &self,
        passes: impl ExactSizeIterator<Item = OffscreenPass<'a>> + Clone,
    ) -> Result<()> {
        if passes.len() != 0 && self.gl.fb.is_none() {
            return Err(Error::Unavailable("OpenGL framebuffer objects"));
        }
        if passes.len() > self.cfg.max_targets {
            return Err(Error::Invalid("AFT capacity"));
        }
        // Steady-state fast path: targets already validated and matched in order.
        if passes.len() <= self.targets.len()
            && passes
                .clone()
                .zip(&self.targets)
                .all(|(p, t)| t.matches(&p))
        {
            return Ok(());
        }
        for (i, p) in passes.clone().enumerate() {
            if p.handle == 0
                || p.width.max(1) > self.target_limit
                || p.height.max(1) > self.target_limit
                || !valid_extent(p.width.max(1), p.height.max(1))
                || passes.clone().take(i).any(|q| q.handle == p.handle)
            {
                return Err(Error::Invalid("AFT extent or handle"));
            }
        }
        Ok(())
    }
    /// Prewarm attachments before gameplay; ordinary frames reuse them.
    /// This is a resource-lifecycle operation, not a draw or a pass clear.
    pub fn prepare_targets(&mut self, passes: &[OffscreenPass<'_>]) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.validate_targets(passes.iter().copied())?;
        if targets::ensure(&self.gl, &mut self.targets, passes.iter().copied())? {
            self.state.invalidate_textures();
            self.state.depth = None;
        }
        Ok(())
    }
    /// Retire the next slot's GPU fence before scene composition so waiting does
    /// not hold stale gameplay state.
    pub fn prepare_frame(&mut self, deadline: Instant) -> Result<Option<DeferredReason>> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if self.cfg.width == 0 || self.cfg.height == 0 {
            return Ok(Some(DeferredReason::Suspended));
        }
        if self.slot_ready {
            return Ok(None);
        }
        let g = &self.gl;
        let slot_index = self.next;
        let slot = &mut self.slots[slot_index];
        let start = Instant::now();
        if !slot.fence.is_null() {
            match fence_ready(deadline, |flags, timeout| unsafe {
                (g.modern().client_wait)(slot.fence, flags, timeout)
            }) {
                Ok(true) => {}
                Ok(false) => {
                    self.prepared_wait_ns = nanos(start.elapsed());
                    return Ok(Some(DeferredReason::GpuBusy));
                }
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
            unsafe {
                (g.modern().delete_sync)(slot.fence);
            }
            slot.fence = ptr::null_mut();
            self.completed = self.completed.max(slot.serial);
        }
        self.prepared_gpu_ns = if slot.query_pending {
            let mut available = 0;
            unsafe {
                (g.timers().query_available)(
                    slot.query,
                    gl::QUERY_RESULT_AVAILABLE,
                    &mut available,
                );
            }
            slot.query_pending = false;
            if available != 0 {
                let mut ns = 0;
                unsafe {
                    (g.timers().query_result)(slot.query, gl::QUERY_RESULT, &mut ns);
                }
                Some(ns)
            } else {
                None
            }
        } else {
            None
        };
        self.prepared_wait_ns = nanos(start.elapsed());
        self.slot_ready = true;
        Ok(None)
    }
    pub fn draw(
        &mut self,
        frame: &SceneFrame<'_>,
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        // A borrowed slice is a repeatable, immutable target list.
        unsafe { self.draw_with_targets(frame, frame.targets.iter().copied(), deadline, capture) }
    }
    /// Same frame contract, with a borrowed, repeatable view of the target
    /// graph instead of a temporary descriptor vector. The supplied iterator
    /// is the complete target list; `frame.targets` is not used here.
    /// # Safety
    /// All iterator clones must produce the same descriptors in the same
    /// order, with identical lengths and borrowed slices, through completion
    /// of the call. The renderer validates the graph before recording it.
    pub unsafe fn draw_with_targets<'a>(
        &mut self,
        frame: &SceneFrame<'_>,
        passes: impl ExactSizeIterator<Item = OffscreenPass<'a>> + Clone,
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let needs_depth = self.validate(frame, passes.clone())?;
        let target_count = passes.len();
        if self.cfg.width == 0 || self.cfg.height == 0 {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                wait_ns: 0,
            });
        }
        if let Some(reason) = self.prepare_frame(deadline)? {
            let wait_ns = self.prepared_wait_ns;
            self.prepared_wait_ns = 0;
            return Ok(FrameOutcome::Deferred { reason, wait_ns });
        }
        self.slot_ready = false;
        let wait_ns = self.prepared_wait_ns;
        self.prepared_wait_ns = 0;
        let gpu = self.prepared_gpu_ns.take();
        let g = &self.gl;
        let slot_index = self.next;
        let slot = &mut self.slots[slot_index];
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("frame serial exhausted"))?;
        let upload_start = Instant::now();
        if !frame.updates.is_empty() {
            self.state.invalidate_textures();
            for u in frame.updates {
                if let Err(e) = self.textures.update(g, *u, self.completed, None) {
                    self.poisoned = true;
                    return Err(e);
                }
            }
        }
        let upload = || -> Result<()> {
            if g.modern.is_some() {
                slot.sprites.write(g, self.mode, frame.sprites)?;
                slot.textured_instances
                    .write(g, self.mode, frame.textured_instances)?;
            }
            slot.mesh.write(g, self.mode, frame.mesh)?;
            slot.textured.write(g, self.mode, frame.textured_vertices)
        };
        let target_allocated = match upload()
            .and_then(|_| targets::ensure(g, &mut self.targets, passes.clone()))
        {
            Ok(allocated) => allocated,
            Err(e) => {
                self.poisoned = true;
                return Err(e);
            }
        };
        if target_allocated {
            self.state.invalidate_textures();
            self.state.depth = None;
        }
        let record_start = Instant::now();
        let upload_ns = nanos(record_start.duration_since(upload_start));
        if self.cfg.gpu_timing {
            unsafe {
                (g.timers().begin_query)(gl::TIME_ELAPSED, slot.query);
            }
        }
        let mut recorder = Recorder {
            compatibility: self.compatibility.map(|uniforms| compat::Draws {
                uniforms,
                frame,
                quad: self.indices,
            }),
            g,
            slot,
            textures: &mut self.textures,
            targets: &mut self.targets,
            retained: &self.retained,
            sprite_program: self.sprite_program,
            mesh_program: self.mesh_program,
            textured_program: self.textured_program,
            sprite_uniforms: self.sprite_uniforms,
            mesh_mvp: self.mesh_mvp,
            textured_mvp: self.textured_mvp,
            base_instance: self.base_instance,
            arrays_base_instance: self.arrays_base_instance,
            serial,
            depth_enabled: &mut self.depth_enabled,
            state: &mut self.state,
            vertices: 0,
        };
        for (i, p) in passes.enumerate() {
            recorder.targets[i].begin(g, &p);
            recorder.state.depth = None;
            recorder.record(&frame.projection, p.cameras, p.ops, true, p.depth);
            recorder.targets[i].initialized = true;
        }
        unsafe {
            if target_count != 0 {
                (g.fb().bind_framebuffer)(gl::FRAMEBUFFER, 0);
                (g.front_face)(gl::CCW);
                (g.viewport)(0, 0, self.cfg.width as i32, self.cfg.height as i32);
            }
            (g.color_mask)(1, 1, 1, 1);
            let c = frame.clear_color;
            (g.clear_color)(c[0], c[1], c[2], 1.);
            if needs_depth {
                (g.depth_mask)(1);
                recorder.state.depth = None;
            }
            (g.clear)(gl::COLOR_BUFFER_BIT | if needs_depth { gl::DEPTH_BUFFER_BIT } else { 0 });
            (g.color_mask)(1, 1, 1, 0);
        }
        recorder.record(
            &frame.projection,
            frame.cameras,
            frame.ops,
            false,
            needs_depth,
        );
        let vertices = recorder.vertices;
        unsafe {
            if self.cfg.gpu_timing {
                (g.timers().end_query)(gl::TIME_ELAPSED);
                slot.query_pending = true;
            }
        }
        if let Some(api) = &g.modern {
            slot.fence = unsafe { (api.fence)(gl::SYNC_GPU_COMMANDS_COMPLETE, 0) };
            if slot.fence.is_null() {
                self.poisoned = true;
                return Err(Error::Unavailable("scene GPU fence"));
            }
        } else {
            // GL 2.1 always uses driver-synchronized buffer and texture
            // uploads. No unsynchronized writes or explicit fences are used.
            self.completed = serial;
        }
        slot.serial = serial;
        let present_start = Instant::now();
        let record_ns = nanos(present_start.duration_since(record_start));
        if capture {
            match capture_rgba(g, self.cfg.width, self.cfg.height) {
                Ok(p) => self.captured = Some(p),
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
        }
        let swap_start = if capture { Instant::now() } else { present_start };
        if let Err(e) = self.surface.swap() {
            self.poisoned = true;
            return Err(e);
        }
        let swap_returned_at = Instant::now();
        let present_ns = nanos(swap_returned_at.duration_since(swap_start));
        self.serial = serial;
        self.next = (slot_index + 1) % self.cfg.slots;
        Ok(FrameOutcome::Presented(FrameReport {
            serial,
            slot: slot_index,
            sprites: frame.sprites.len(),
            vertices,
            wait_ns,
            upload_ns,
            record_ns,
            present_ns,
            swap_returned_at,
            retired_gpu_ns: gpu,
        }))
    }
}
// A single slot holds every pass's disjoint stream ranges. The GL command
// stream orders attachment writes and subsequent reads without CPU finishes.
struct Recorder<'a> {
    compatibility: Option<compat::Draws<'a>>,
    g: &'a Gl,
    slot: &'a mut Slot,
    textures: &'a mut TextureArena,
    targets: &'a mut [targets::Target],
    retained: &'a [Retained],
    sprite_program: u32,
    mesh_program: u32,
    textured_program: u32,
    sprite_uniforms: SpriteUniforms,
    mesh_mvp: i32,
    textured_mvp: i32,
    base_instance: Option<BaseInstance>,
    arrays_base_instance: Option<ArraysBaseInstance>,
    serial: u64,
    depth_enabled: &'a mut bool,
    state: &'a mut GlStateCache,
    vertices: u64,
}
impl Recorder<'_> {
    fn primary(
        &mut self,
        reference: TextureRef,
        policy: MeshSampler,
        mesh: bool,
    ) -> Option<u32> {
        let g = self.g;
        match reference {
            TextureRef::Image(id) => {
                let asset = self.textures.get_mut(id).expect("prevalidated image");
                let t = asset.mark_and_get(self.serial);
                if mesh {
                    if self.state.tex0 != t.names[0] {
                        unsafe {
                            (g.bind_texture)(gl::TEXTURE_2D, t.names[0]);
                        }
                        self.state.tex0 = t.names[0];
                    }
                } else {
                    bind_texture(g, self.sprite_uniforms, t, self.state);
                }
                asset.change_sampler(g, reference.sampler(asset.authored_sampler(), mesh, policy));
                Some(t.names[0])
            }
            TextureRef::Target { handle, .. } => {
                let t = self.targets.iter_mut().find(|t| t.handle == handle)?;
                if self.state.tex0 != t.texture {
                    t.bind(g, reference, mesh, policy);
                    self.state.tex0 = t.texture;
                } else {
                    t.bind_sampler(g, reference, mesh, policy);
                }
                if !mesh && self.state.yuv != Some(false) {
                    unsafe {
                        (g.uniform_1i)(self.sprite_uniforms.yuv, 0);
                    }
                    self.state.yuv = Some(false);
                }
                Some(t.texture)
            }
            TextureRef::Missing => None,
        }
    }
    fn additive(&mut self, reference: TextureRef) -> Option<u32> {
        match reference {
            TextureRef::Image(id) => Some(
                self.textures
                    .get_mut(id)
                    .expect("prevalidated additive")
                    .mark_and_get(self.serial)
                    .names[0],
            ),
            TextureRef::Target { handle, .. } => self
                .targets
                .iter()
                .find(|t| t.handle == handle)
                .map(|t| t.texture),
            TextureRef::Missing => None,
        }
    }
    fn record(
        &mut self,
        projection: &Matrix,
        matrices: &[Matrix],
        ops: &[DrawOp],
        flip: bool,
        depth: bool,
    ) {
        let g = self.g;
        let mut cam_keys: [Option<usize>; 3] = [None; 3];
        let mut last_primary: Option<(TextureRef, MeshSampler, bool)> = None;
        let mut primary_name = 0;
        for op in ops {
            if depth && matches!(op,DrawOp::Textured(r) if r.clear_depth) {
                unsafe {
                    (g.depth_mask)(1);
                    (g.clear)(gl::DEPTH_BUFFER_BIT);
                }
                self.state.depth = None;
            }
            match *op {
                DrawOp::Sprite(r) if r.count != 0 => {
                    if self.state.program != self.sprite_program {
                        unsafe {
                            (g.use_program)(self.sprite_program);
                        }
                        self.state.program = self.sprite_program;
                    }
                    if let Some(draws) = &self.compatibility {
                        compat::bind_vertices(g, draws.quad, false);
                    } else if self.state.vao != self.slot.sprites.vao {
                        unsafe {
                            (g.modern().bind_vao)(self.slot.sprites.vao);
                        }
                        self.state.vao = self.slot.sprites.vao;
                    }
                    apply_depth(g, Depth::Off, &mut self.state.depth, self.depth_enabled);
                    apply_blend(g, r.blend, &mut self.state.blend);
                    apply_camera(
                        g,
                        projection,
                        matrices,
                        r.camera,
                        self.sprite_uniforms.mvp,
                        &mut cam_keys[0],
                        &mut self.state.cameras[0],
                        flip,
                    );
                    let key = (r.texture, MeshSampler::Texture, false);
                    if last_primary != Some(key) {
                        let Some(name) = self.primary(r.texture, MeshSampler::Texture, false) else {
                            continue;
                        };
                        primary_name = name;
                        last_primary = Some(key);
                    }
                    unsafe {
                        if let Some(draws) = &self.compatibility {
                            draws.sprites(g, r);
                        } else if let Some(base) = self.base_instance {
                            base(
                                gl::TRIANGLES,
                                6,
                                gl::UNSIGNED_SHORT,
                                ptr::null(),
                                r.count as i32,
                                r.first,
                            );
                        } else {
                            if self.slot.base != r.first {
                                (g.bind_buffer)(gl::ARRAY_BUFFER, self.slot.sprites.buffer);
                                sprite_attrs(g, r.first, false);
                                self.slot.base = r.first;
                            }
                            (g.modern().draw_elements_instanced)(
                                gl::TRIANGLES,
                                6,
                                gl::UNSIGNED_SHORT,
                                ptr::null(),
                                r.count as i32,
                            );
                        }
                    }
                    self.vertices += 4 * u64::from(r.count);
                }
                DrawOp::Mesh(r) if r.count != 0 => {
                    if self.state.program != self.mesh_program {
                        unsafe {
                            (g.use_program)(self.mesh_program);
                        }
                        self.state.program = self.mesh_program;
                    }
                    if self.compatibility.is_some() {
                        compat::bind_vertices(g, self.slot.mesh.buffer, true);
                    } else if self.state.vao != self.slot.mesh.vao {
                        unsafe {
                            (g.modern().bind_vao)(self.slot.mesh.vao);
                        }
                        self.state.vao = self.slot.mesh.vao;
                    }
                    apply_depth(g, Depth::Off, &mut self.state.depth, self.depth_enabled);
                    apply_blend(g, r.blend, &mut self.state.blend);
                    apply_camera(
                        g,
                        projection,
                        matrices,
                        r.camera,
                        self.mesh_mvp,
                        &mut cam_keys[1],
                        &mut self.state.cameras[1],
                        flip,
                    );
                    unsafe {
                        (g.draw_arrays)(gl::TRIANGLES, r.first as i32, r.count as i32);
                    }
                    self.vertices += u64::from(r.count);
                }
                DrawOp::Textured(r) if r.count != 0 => {
                    if self.state.program != self.textured_program {
                        unsafe {
                            (g.use_program)(self.textured_program);
                        }
                        self.state.program = self.textured_program;
                    }
                    if let Some(api) = &g.modern {
                        if self.state.vao != self.slot.textured_instances.vao {
                            unsafe {
                                (api.bind_vao)(self.slot.textured_instances.vao);
                            }
                            self.state.vao = self.slot.textured_instances.vao;
                        }
                    } else {
                        self.slot.textured_bound = 0;
                    }
                    apply_depth(
                        g,
                        if depth { r.depth } else { Depth::Off },
                        &mut self.state.depth,
                        self.depth_enabled,
                    );
                    apply_blend(g, r.blend, &mut self.state.blend);
                    apply_camera(
                        g,
                        projection,
                        matrices,
                        r.camera,
                        self.textured_mvp,
                        &mut cam_keys[2],
                        &mut self.state.cameras[2],
                        flip,
                    );
                    let key = (r.texture, r.sampler, true);
                    if last_primary != Some(key) {
                        let Some(name) = self.primary(r.texture, r.sampler, true) else {
                            continue;
                        };
                        primary_name = name;
                        last_primary = Some(key);
                    }
                    let additive = self.additive(r.additive).unwrap_or(primary_name);
                    if self.state.tex1 != additive {
                        unsafe {
                            (g.active_texture)(gl::TEXTURE0 + 1);
                            (g.bind_texture)(gl::TEXTURE_2D, additive);
                            (g.active_texture)(gl::TEXTURE0);
                        }
                        self.state.tex1 = additive;
                    }
                    let (buffer, first, count) = match r.geometry {
                        Geometry::Transient { first, count } => {
                            (self.slot.textured.buffer, first, count)
                        }
                        Geometry::Retained(id) => {
                            let geom = self.retained[id.0 as usize];
                            (geom.buffer, 0, geom.count)
                        }
                    };
                    unsafe {
                        if self.slot.textured_bound != buffer {
                            (g.bind_buffer)(gl::ARRAY_BUFFER, buffer);
                            textured_vertex_attrs(g, self.compatibility.is_some());
                            self.slot.textured_bound = buffer;
                        }
                        if let Some(draws) = &self.compatibility {
                            draws.models(g, r, first, count);
                        } else if let Some(base) = self.arrays_base_instance {
                            base(
                                gl::TRIANGLES,
                                first as i32,
                                count as i32,
                                r.count as i32,
                                r.first,
                            );
                        } else {
                            if self.slot.textured_base != r.first {
                                (g.bind_buffer)(
                                    gl::ARRAY_BUFFER,
                                    self.slot.textured_instances.buffer,
                                );
                                textured_instance_attrs(g, r.first, false);
                                self.slot.textured_base = r.first;
                            }
                            (g.modern().draw_arrays_instanced)(
                                gl::TRIANGLES,
                                first as i32,
                                count as i32,
                                r.count as i32,
                            );
                        }
                    }
                    self.vertices += u64::from(count / 3) * u64::from(r.count);
                }
                _ => {}
            }
        }
    }
}
fn capture_rgba(g: &Gl, w: u32, h: u32) -> Result<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    let row = w * 4;
    let mut pixels = vec![0u8; row * h];
    unsafe {
        (g.read_buffer)(gl::BACK);
        (g.read_pixels)(
            0,
            0,
            w as i32,
            h as i32,
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            pixels.as_mut_ptr().cast(),
        );
    }
    gl_check(g, "scene capture")?;
    for y in 0..h / 2 {
        let (a, b) = pixels.split_at_mut((h - 1 - y) * row);
        a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
    }
    Ok(pixels)
}
impl Drop for SceneRenderer {
    fn drop(&mut self) {
        let g = &self.gl;
        unsafe {
            (g.finish)();
            (g.use_program)(0);
            if let Some(api) = &g.modern {
                (api.bind_vao)(0);
            }
            for slot in &mut self.slots {
                if !slot.fence.is_null() {
                    (g.modern().delete_sync)(slot.fence);
                }
                if slot.query != 0 {
                    (g.timers().delete_queries)(1, &slot.query);
                }
                slot.destroy_stores(g);
            }
            if self.indices != 0 {
                (g.delete_buffers)(1, &self.indices);
            }
            if self.sprite_program != 0 {
                (g.delete_program)(self.sprite_program);
            }
            for geom in &self.retained {
                (g.delete_buffers)(1, &geom.buffer);
            }
            if self.textured_program != 0 {
                (g.delete_program)(self.textured_program);
            }
            if self.mesh_program != 0 {
                (g.delete_program)(self.mesh_program);
            }
        }
        targets::destroy(g, &mut self.targets);
        if let Some(video) = self.video.take() {
            video.destroy(g);
        }
        self.textures.destroy(g);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_attribute_offsets() {
        assert_eq!(std::mem::offset_of!(FullSprite, tint), 32);
        assert_eq!(std::mem::offset_of!(FullSprite, uv_scale), 48);
        assert_eq!(std::mem::offset_of!(FullSprite, local_offset), 64);
        assert_eq!(std::mem::offset_of!(FullSprite, edge_fade), 80);
        assert_eq!(std::mem::offset_of!(FullSprite, texture_mask), 96);
    }
    #[test]
    fn native_textured_layout() {
        assert_eq!(std::mem::offset_of!(TexturedVertex, pos), 16);
        assert_eq!(std::mem::offset_of!(TexturedVertex, tex_matrix_scale), 52);
        assert_eq!(std::mem::offset_of!(TexturedInstance, sphere_rows), 112);
        assert_eq!(std::mem::offset_of!(TexturedInstance, additive_uv), 160);
        assert_eq!(
            std::mem::offset_of!(TexturedInstance, additive_texture),
            176
        );
    }
    #[test]
    fn sampler_policy_matches_native() {
        let target = TextureRef::Target {
            handle: 5,
            nearest: true,
        };
        let authored = Sampler::default();
        assert_eq!(
            target.sampler(authored, false, MeshSampler::Texture),
            Sampler {
                filter: Filter::Nearest,
                wrap: Wrap::Clamp
            }
        );
        assert_eq!(
            target.sampler(authored, true, MeshSampler::DefaultRepeat),
            Sampler {
                filter: Filter::Nearest,
                wrap: Wrap::Repeat
            }
        );
        assert_eq!(
            target.sampler(authored, true, MeshSampler::Override(authored)),
            authored
        );
    }
    #[test]
    fn six_independent_depth_modes() {
        for (test, write, fail, want) in [
            (false, false, false, Depth::Off),
            (false, true, false, Depth::Write),
            (true, false, false, Depth::Test),
            (true, true, false, Depth::TestWrite),
            (true, false, true, Depth::TestFail),
            (true, true, true, Depth::TestFailWrite),
        ] {
            assert_eq!(Depth::from_flags(test, write, fail), want);
        }
    }
    #[test]
    fn ranges_do_not_wrap() {
        assert!(valid_range(2, 3, 5));
        assert!(!valid_range(u32::MAX, 1, 5));
        assert!(!valid_range(4, 2, 5));
    }
}
