pub mod color;
mod frame;
#[cfg(any(test, feature = "test-util"))]
pub mod frame_compare;
mod texture_backend;
pub mod upload;
pub mod vulkan_surface_policy;
mod yuv;

pub use frame::{
    CameraUploadCache, DRAW_STORAGE_NAMES, DRAW_STORAGE_SLOTS, DrawOp, DrawStorageStats, MeshRun,
    RenderFrame, RenderTargetFrame, SOFTWARE_MESH_STORAGE_SLOT, SOFTWARE_OBJECTS_STORAGE_SLOT,
    SOFTWARE_TMESH_STORAGE_SLOT, SpriteRun, TexturedMeshBufferCache, TexturedMeshGeometry,
    TexturedMeshRun, TexturedMeshSource, TexturedMeshUploads, draw_storage_stats,
    resolve_render_target_textured_mesh_geometries, resolve_textured_mesh_geometries,
    resolve_textured_meshes,
};
pub use texture_backend::TextureBackend;
pub use yuv::{Yuv420Image, Yuv420Upload, YuvConversion};

use deadlib_math::Mat4 as Matrix4;
use std::ffi::CStr;
use std::ops::Deref;
use std::{collections::HashMap, sync::Arc};

// --- Public Data Contract ---
pub type TextureHandle = u64;
/// Engine cameras output OpenGL clip coordinates (-w <= z <= w). Backends
/// whose clip depth is 0 <= z <= w must remap z to (z + w) / 2 before clipping.
pub type ProjectionMatrix = Matrix4;

/// Host names reported to Vulkan when creating a native instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanInstanceNames<'a> {
    pub application_name: &'a CStr,
    pub engine_name: &'a CStr,
}

impl Default for VulkanInstanceNames<'_> {
    fn default() -> Self {
        Self {
            application_name: c"Application",
            engine_name: c"DeadLib",
        }
    }
}

/// Independent depth comparison and writing, as selected by the drawing actor.
/// The six states index pipelines created before frame recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DepthMode {
    #[default]
    Off,
    Write,
    Test,
    TestWrite,
    TestFail,
    TestFailWrite,
}

impl DepthMode {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Write,
        Self::Test,
        Self::TestWrite,
        Self::TestFail,
        Self::TestFailWrite,
    ];

    pub const fn from_flags(test: bool, write: bool, on_fail: bool) -> Self {
        match (test, write, on_fail) {
            (false, false, _) => Self::Off,
            (false, true, _) => Self::Write,
            (true, false, false) => Self::Test,
            (true, true, false) => Self::TestWrite,
            (true, false, true) => Self::TestFail,
            (true, true, true) => Self::TestFailWrite,
        }
    }

    pub const fn tests(self) -> bool {
        !matches!(self, Self::Off | Self::Write)
    }

    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::TestWrite | Self::TestFailWrite)
    }

    pub const fn on_fail(self) -> bool {
        matches!(self, Self::TestFail | Self::TestFailWrite)
    }
}

/// Clamp a target's pixel viewport to its backing allocation.
pub fn render_target_viewport(frame: &RenderTargetFrame) -> [u32; 2] {
    [
        frame.viewport[0].clamp(1, frame.width.max(1)),
        frame.viewport[1].clamp(1, frame.height.max(1)),
    ]
}

pub const INVALID_TEXTURE_HANDLE: TextureHandle = 0;
/// Render-target handles occupy a namespace that can never overlap asset-store
/// handles. Backends resolve these from their render-thread-owned offscreen
/// target cache instead of the asset texture registry.
pub const RENDER_TARGET_TEXTURE_BIT: TextureHandle = 1 << 63;
/// Sampling state is carried by render-target references because, unlike asset
/// textures, one live AFT may be consumed by sprites with different filtering.
const RENDER_TARGET_NEAREST_BIT: TextureHandle = 1 << 62;
const RENDER_TARGET_CONTROL_BITS: TextureHandle =
    RENDER_TARGET_TEXTURE_BIT | RENDER_TARGET_NEAREST_BIT;

#[inline(always)]
#[must_use]
pub const fn render_target_texture_handle(id: u64) -> TextureHandle {
    let id = id & !RENDER_TARGET_CONTROL_BITS;
    RENDER_TARGET_TEXTURE_BIT | if id == 0 { 1 } else { id }
}

#[inline(always)]
#[must_use]
pub const fn is_render_target_texture(handle: TextureHandle) -> bool {
    handle & RENDER_TARGET_TEXTURE_BIT != 0
}

#[inline(always)]
#[must_use]
pub const fn render_target_sample_handle(handle: TextureHandle, nearest: bool) -> TextureHandle {
    let handle = render_target_base_handle(handle);
    handle
        | if nearest {
            RENDER_TARGET_NEAREST_BIT
        } else {
            0
        }
}

#[inline(always)]
#[must_use]
pub const fn render_target_base_handle(handle: TextureHandle) -> TextureHandle {
    handle & !RENDER_TARGET_NEAREST_BIT
}

#[inline(always)]
#[must_use]
pub const fn render_target_uses_nearest(handle: TextureHandle) -> bool {
    is_render_target_texture(handle) && handle & RENDER_TARGET_NEAREST_BIT != 0
}
pub type FastU64Map<V> = HashMap<u64, V, deadlib_hash::FxBuildHasher>;
pub type TMeshCacheKey = u64;
pub const INVALID_TMESH_CACHE_KEY: TMeshCacheKey = 0;

/// Maps stable `u64` identities to compact, non-zero backend-local slots.
///
/// GPU backends own this on the render thread for the session lifetime. The
/// map is used when a resource is admitted; recording resolves the returned
/// slot through contiguous storage without hashing again. Capacity and
/// eviction remain the owning backend's policy.
#[derive(Debug)]
pub struct DenseSlotMap<V> {
    slots: FastU64Map<u32>,
    values: Vec<V>,
}

impl<V> Default for DenseSlotMap<V> {
    fn default() -> Self {
        Self {
            slots: FastU64Map::default(),
            values: Vec::new(),
        }
    }
}

impl<V> DenseSlotMap<V> {
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: FastU64Map::with_capacity_and_hasher(
                capacity,
                deadlib_hash::FxBuildHasher::default(),
            ),
            values: Vec::with_capacity(capacity),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn get(&self, key: u64) -> Option<(u64, &V)> {
        let slot = *self.slots.get(&key)?;
        Some((u64::from(slot) + 1, self.values.get(slot as usize)?))
    }

    #[inline(always)]
    #[must_use]
    pub fn get_slot(&self, buffer_key: u64) -> Option<&V> {
        // Zero wraps to an invalid index and shares the ordinary bounds check.
        self.values
            .get(usize::try_from(buffer_key.wrapping_sub(1)).ok()?)
    }

    /// # Panics
    ///
    /// Panics if the function's input or state invariants are violated.
    pub fn insert(&mut self, key: u64, value: V) -> u64 {
        assert!(key != 0, "dense slot identity zero is reserved");
        let slot = match self.slots.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                let slot = *entry.get();
                self.values[slot as usize] = value;
                slot
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                let slot = u32::try_from(self.values.len()).expect("dense slot count exceeds u32");
                self.values.push(value);
                entry.insert(slot);
                slot
            }
        };
        u64::from(slot) + 1
    }

    #[inline(always)]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.values.len()
    }

    #[inline(always)]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn drain(&mut self) -> impl Iterator<Item = V> + '_ {
        self.slots.clear();
        self.values.drain(..)
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.values.clear();
    }
}

pub struct TextureHandleMap<V> {
    slots: Vec<Option<V>>,
}

impl<V> Default for TextureHandleMap<V> {
    #[inline(always)]
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<V> TextureHandleMap<V> {
    /// Reserves storage for at least `additional` more handle slots.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        self.slots.reserve(additional);
    }

    #[inline(always)]
    fn slot(handle: TextureHandle) -> Option<usize> {
        usize::try_from(handle).ok()
    }

    #[inline(always)]
    #[must_use]
    pub fn contains_key(&self, handle: &TextureHandle) -> bool {
        self.get(handle).is_some()
    }

    #[inline(always)]
    #[must_use]
    pub fn get(&self, handle: &TextureHandle) -> Option<&V> {
        self.slots.get(Self::slot(*handle)?)?.as_ref()
    }

    #[inline(always)]
    pub fn get_mut(&mut self, handle: &TextureHandle) -> Option<&mut V> {
        self.slots.get_mut(Self::slot(*handle)?)?.as_mut()
    }

    pub fn insert(&mut self, handle: TextureHandle, value: V) -> Option<V> {
        if handle == INVALID_TEXTURE_HANDLE {
            return None;
        }
        let slot = Self::slot(handle)?;
        if slot >= self.slots.len() {
            self.slots.resize_with(slot + 1, || None);
        }
        self.slots[slot].replace(value)
    }

    #[inline(always)]
    pub fn remove(&mut self, handle: &TextureHandle) -> Option<V> {
        self.slots.get_mut(Self::slot(*handle)?)?.take()
    }

    #[inline(always)]
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    #[inline(always)]
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    #[inline(always)]
    pub fn into_values(self) -> impl Iterator<Item = V> {
        self.slots.into_iter().flatten()
    }
}

upload_record! {
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct MeshVertex {
        pub pos: [f32; 2],
        pub color: [f32; 4],
    }
}

upload_record! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TexturedMeshVertex {
        /// Object-space normal; w selects texgen (bit 0 primary, bit 1 additive).
        /// Bit 2 enables the secondary additive texture stage.
        pub normal: [f32; 4],
        pub pos: [f32; 3],
        pub uv: [f32; 2],
        pub color: [f32; 4],
        pub tex_matrix_scale: [f32; 2],
    }
}

impl Default for TexturedMeshVertex {
    #[inline(always)]
    fn default() -> Self {
        Self {
            normal: [0.0; 4],
            pos: [0.0, 0.0, 0.0],
            uv: [0.0, 0.0],
            color: [0.0, 0.0, 0.0, 0.0],
            tex_matrix_scale: [1.0, 1.0],
        }
    }
}

/// Fixed-function GL_SPHERE_MAP, evaluated per vertex before interpolation.
pub fn sphere_texture_uv(pos: [f32; 3], normal: [f32; 3], rows: [[f32; 4]; 3]) -> [f32; 2] {
    sphere_texture_mapper(rows)(pos, normal)
}

fn sphere_texture_mapper(rows: [[f32; 4]; 3]) -> impl Fn([f32; 3], [f32; 3]) -> [f32; 2] {
    let matrix = deadlib_math::Mat3::from_cols(
        deadlib_math::Vec3::new(rows[0][0], rows[1][0], rows[2][0]),
        deadlib_math::Vec3::new(rows[0][1], rows[1][1], rows[2][1]),
        deadlib_math::Vec3::new(rows[0][2], rows[1][2], rows[2][2]),
    );
    let cofactor = deadlib_math::Mat3::from_cols(
        matrix.y_axis.cross(matrix.z_axis),
        matrix.z_axis.cross(matrix.x_axis),
        matrix.x_axis.cross(matrix.y_axis),
    );
    let sign = matrix.determinant().signum();
    move |pos, normal| {
        let n = (cofactor * deadlib_math::Vec3::from(normal) * sign).normalize_or_zero();
        let p = deadlib_math::Vec4::new(pos[0], pos[1], pos[2], 1.0);
        let eye = deadlib_math::Vec3::new(
            deadlib_math::Vec4::from(rows[0]).dot(p),
            deadlib_math::Vec4::from(rows[1]).dot(p),
            deadlib_math::Vec4::from(rows[2]).dot(p),
        )
        .normalize_or_zero();
        let reflection = eye - 2.0 * n * eye.dot(n);
        let denominator = (2.0 * (reflection + deadlib_math::Vec3::Z).length()).max(1e-20);
        [
            reflection.x / denominator + 0.5,
            reflection.y / denominator + 0.5,
        ]
    }
}

/// The two independent coordinate-generation modes share the diffuse matrix.
pub fn textured_mesh_uvs(
    vertex: TexturedMeshVertex,
    instance: TexturedMeshInstanceRaw,
) -> [[f32; 2]; 2] {
    textured_mesh_uvs_with_sphere(vertex, instance, || {
        sphere_texture_uv(
            vertex.pos,
            [vertex.normal[0], vertex.normal[1], vertex.normal[2]],
            instance.sphere_rows,
        )
    })
}

/// Prepares CPU texture-coordinate generation once for an instance's vertices.
/// The cofactor matrix and determinant sign are shared by all sphere-map samples.
pub fn textured_mesh_uv_mapper(
    instance: TexturedMeshInstanceRaw,
) -> impl Fn(TexturedMeshVertex) -> [[f32; 2]; 2] {
    let sphere = sphere_texture_mapper(instance.sphere_rows);
    move |vertex| {
        textured_mesh_uvs_with_sphere(vertex, instance, || {
            sphere(
                vertex.pos,
                [vertex.normal[0], vertex.normal[1], vertex.normal[2]],
            )
        })
    }
}

#[inline]
fn textured_mesh_uvs_with_sphere(
    vertex: TexturedMeshVertex,
    instance: TexturedMeshInstanceRaw,
    sphere: impl FnOnce() -> [f32; 2],
) -> [[f32; 2]; 2] {
    let mode = if instance.texture_mask > 0.5 {
        0
    } else {
        vertex.normal[3] as u8
    };
    let sphere = if mode & 3 != 0 { sphere() } else { vertex.uv };
    let uv = if mode & 1 != 0 { sphere } else { vertex.uv };
    let additive = if mode & 2 != 0 { sphere } else { vertex.uv };
    [
        std::array::from_fn(|axis| {
            uv[axis] * instance.uv_scale[axis]
                + instance.uv_offset[axis]
                + instance.uv_tex_shift[axis] * (vertex.tex_matrix_scale[axis] - 1.0)
        }),
        std::array::from_fn(|axis| {
            additive[axis] * instance.additive_uv[axis] + instance.additive_uv[axis + 2]
        }),
    ]
}

#[derive(Clone)]
pub enum TexturedMeshVertices {
    Shared(Arc<[TexturedMeshVertex]>),
    Reusable(Arc<Vec<TexturedMeshVertex>>),
    Transient(Vec<TexturedMeshVertex>),
}

impl AsRef<[TexturedMeshVertex]> for TexturedMeshVertices {
    #[inline(always)]
    fn as_ref(&self) -> &[TexturedMeshVertex] {
        match self {
            Self::Shared(vertices) => vertices.as_ref(),
            Self::Reusable(vertices) => vertices.as_slice(),
            Self::Transient(vertices) => vertices.as_slice(),
        }
    }
}

impl Deref for TexturedMeshVertices {
    type Target = [TexturedMeshVertex];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_ref()
    }
}

upload_record! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SpriteInstanceRaw {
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
}

/// Which winding to discard. Encoded identically in every mesh shader.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CullMode {
    #[default]
    None = 0,
    Back = 1,
    Front = 2,
}

upload_record! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TexturedMeshInstanceRaw {
        pub model_col0: [f32; 4],
        pub model_col1: [f32; 4],
        pub model_col2: [f32; 4],
        pub model_col3: [f32; 4],
        pub tint: [f32; 4],
        pub uv_scale: [f32; 2],
        pub uv_offset: [f32; 2],
        pub uv_tex_shift: [f32; 2],
        pub texture_mask: f32,
        /// CullMode encoded as a float: none=0, back=1, front=2.
        pub cull_mode: f32,
        /// Affine object-to-eye transform, stored as rows for vertex attributes.
        pub sphere_rows: [[f32; 4]; 3],
        /// Secondary texture scale.xy / offset.zw (shares the primary translation).
        pub additive_uv: [f32; 4],
        pub additive_texture: TextureHandle,
    }
}

impl TexturedMeshInstanceRaw {
    #[inline(always)]
    #[must_use]
    pub fn new(
        transform: Matrix4,
        tint: [f32; 4],
        uv_scale: [f32; 2],
        uv_offset: [f32; 2],
        uv_tex_shift: [f32; 2],
        texture_mask: bool,
    ) -> Self {
        Self {
            model_col0: [
                transform.x_axis.x,
                transform.x_axis.y,
                transform.x_axis.z,
                transform.x_axis.w,
            ],
            model_col1: [
                transform.y_axis.x,
                transform.y_axis.y,
                transform.y_axis.z,
                transform.y_axis.w,
            ],
            model_col2: [
                transform.z_axis.x,
                transform.z_axis.y,
                transform.z_axis.z,
                transform.z_axis.w,
            ],
            model_col3: [
                transform.w_axis.x,
                transform.w_axis.y,
                transform.w_axis.z,
                transform.w_axis.w,
            ],
            tint,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            texture_mask: f32::from(u8::from(texture_mask)),
            cull_mode: 0.0,
            sphere_rows: [[0.0; 4]; 3],
            additive_uv: [1.0, 1.0, 0.0, 0.0],
            additive_texture: 0,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn transform(&self) -> Matrix4 {
        Matrix4::from_cols_array(&[
            self.model_col0[0],
            self.model_col0[1],
            self.model_col0[2],
            self.model_col0[3],
            self.model_col1[0],
            self.model_col1[1],
            self.model_col1[2],
            self.model_col1[3],
            self.model_col2[0],
            self.model_col2[1],
            self.model_col2[2],
            self.model_col2[3],
            self.model_col3[0],
            self.model_col3[1],
            self.model_col3[2],
            self.model_col3[3],
        ])
    }

    #[inline(always)]
    pub fn set_transform(&mut self, transform: Matrix4) {
        self.model_col0 = [
            transform.x_axis.x,
            transform.x_axis.y,
            transform.x_axis.z,
            transform.x_axis.w,
        ];
        self.model_col1 = [
            transform.y_axis.x,
            transform.y_axis.y,
            transform.y_axis.z,
            transform.y_axis.w,
        ];
        self.model_col2 = [
            transform.z_axis.x,
            transform.z_axis.y,
            transform.z_axis.z,
            transform.z_axis.w,
        ];
        self.model_col3 = [
            transform.w_axis.x,
            transform.w_axis.y,
            transform.w_axis.z,
            transform.w_axis.w,
        ];
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SamplerFilter {
    Linear,
    Nearest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SamplerWrap {
    Clamp,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplerDesc {
    pub filter: SamplerFilter,
    pub wrap: SamplerWrap,
    pub mipmaps: bool,
}

/// Per-draw sampling policy, independent of a texture's mip storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeshSampler {
    /// Keep the texture's authored filtering/addressing, as a Sprite draw does.
    Texture,
    Override {
        filter: SamplerFilter,
        wrap: SamplerWrap,
    },
}

impl MeshSampler {
    #[must_use]
    pub const fn apply(self, texture: SamplerDesc) -> SamplerDesc {
        let Self::Override { filter, wrap } = self else {
            return texture;
        };
        SamplerDesc {
            filter,
            wrap,
            // ITGmania's nearest override samples the base image only.
            mipmaps: texture.mipmaps && matches!(filter, SamplerFilter::Linear),
        }
    }
}

#[must_use]
pub const fn texture_sampler_desc(
    texture: SamplerDesc,
    handle: TextureHandle,
    repeat: bool,
    sampler: Option<MeshSampler>,
) -> SamplerDesc {
    if let Some(sampler @ MeshSampler::Override { .. }) = sampler {
        return sampler.apply(texture);
    }
    SamplerDesc {
        wrap: if repeat && !matches!(sampler, Some(MeshSampler::Texture)) {
            SamplerWrap::Repeat
        } else {
            texture.wrap
        },
        filter: if render_target_uses_nearest(handle) {
            SamplerFilter::Nearest
        } else {
            texture.filter
        },
        mipmaps: texture.mipmaps && !render_target_uses_nearest(handle),
    }
}

/// All default and per-draw choices are prepared at texture creation. There
/// are at most six distinct descriptions in the fixed eight-slot domain;
/// drawing only indexes retained resources and never allocates or evicts.
#[must_use]
pub const fn texture_sampler_variants(texture: SamplerDesc) -> [SamplerDesc; 6] {
    [
        texture,
        SamplerDesc {
            wrap: SamplerWrap::Repeat,
            ..texture
        },
        MeshSampler::Override {
            filter: SamplerFilter::Linear,
            wrap: SamplerWrap::Clamp,
        }
        .apply(texture),
        MeshSampler::Override {
            filter: SamplerFilter::Nearest,
            wrap: SamplerWrap::Clamp,
        }
        .apply(texture),
        MeshSampler::Override {
            filter: SamplerFilter::Linear,
            wrap: SamplerWrap::Repeat,
        }
        .apply(texture),
        MeshSampler::Override {
            filter: SamplerFilter::Nearest,
            wrap: SamplerWrap::Repeat,
        }
        .apply(texture),
    ]
}

impl Default for SamplerDesc {
    #[inline(always)]
    fn default() -> Self {
        Self {
            filter: SamplerFilter::Linear,
            wrap: SamplerWrap::Clamp,
            mipmaps: false,
        }
    }
}

pub const SAMPLER_DESC_COUNT: usize = 8;

impl SamplerDesc {
    #[inline(always)]
    #[must_use]
    pub const fn slot(self) -> usize {
        let filter = match self.filter {
            SamplerFilter::Linear => 0,
            SamplerFilter::Nearest => 1,
        };
        let wrap = match self.wrap {
            SamplerWrap::Clamp => 0,
            SamplerWrap::Repeat => 2,
        };
        filter | wrap | ((self.mipmaps as usize) << 2)
    }
}

/// Fixed storage for the complete sampler-description domain.
///
/// GPU backends own this on the render thread for the renderer lifetime. It
/// warms on first texture creation, has no misses after all eight descriptions
/// are populated, and requires no hashing, heap allocation, eviction, or
/// pruning. On a miss the owning backend creates exactly one sampler; lookup is
/// one bounded array index. Values are released when the backend clears or
/// drops the table. The complete eight-slot domain is its capacity telemetry,
/// so runtime counters would add work without exposing unbounded behavior.
#[derive(Debug)]
pub struct SamplerCache<V> {
    slots: [Option<V>; SAMPLER_DESC_COUNT],
}

impl<V> Default for SamplerCache<V> {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
        }
    }
}

impl<V> SamplerCache<V> {
    #[inline(always)]
    pub const fn get(&self, desc: SamplerDesc) -> Option<&V> {
        self.slots[desc.slot()].as_ref()
    }

    #[inline(always)]
    pub const fn insert(&mut self, desc: SamplerDesc, value: V) -> Option<V> {
        self.slots[desc.slot()].replace(value)
    }

    #[inline(always)]
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    pub fn clear(&mut self) {
        self.slots.fill_with(|| None);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Alpha,
    Add,
    #[allow(dead_code)]
    Multiply,
    #[allow(dead_code)]
    Subtract,
    /// Preserve destination color and alpha while still rasterizing depth.
    NoEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendType {
    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    Vulkan,
    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    VulkanPreview,
    #[cfg(target_os = "macos")]
    Metal,
    #[cfg(target_os = "macos")]
    MetalPreview,
    OpenGL,
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    OpenGLPreview,
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    DirectXPreview,
    Software,
}

impl BackendType {
    /// Independent Direct3D 11 preview, available only on modern Windows.
    #[must_use]
    pub const fn preferred_directx_preview() -> Self {
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        {
            Self::DirectXPreview
        }
        #[cfg(not(all(target_os = "windows", not(target_vendor = "win7"))))]
        {
            Self::OpenGL
        }
    }

    /// Independent experimental Metal path, with portable fallback.
    #[must_use]
    pub const fn preferred_metal_preview() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MetalPreview
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::OpenGL
        }
    }

    /// Resolve the single native Vulkan implementation, or its portable
    /// fallback on targets where Vulkan is disabled.
    #[must_use]
    pub const fn preferred_vulkan() -> Self {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        {
            Self::Vulkan
        }
        #[cfg(any(target_pointer_width = "32", target_vendor = "win7"))]
        {
            Self::OpenGL
        }
    }
    /// Experimental Vulkan presentation path; portable fallback stays
    /// consistent with the established Vulkan choice.
    #[must_use]
    pub const fn preferred_vulkan_preview() -> Self {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        {
            Self::VulkanPreview
        }
        #[cfg(any(target_pointer_width = "32", target_vendor = "win7"))]
        {
            Self::OpenGL
        }
    }
    /// The independent WGL preview is opt-in on modern Windows. Other
    /// platforms and the Windows 7 target keep the existing native GL path.
    #[must_use]
    pub const fn preferred_opengl_preview() -> Self {
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        {
            Self::OpenGLPreview
        }
        #[cfg(not(all(target_os = "windows", not(target_vendor = "win7"))))]
        {
            Self::OpenGL
        }
    }
}

impl core::fmt::Display for BackendType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            Self::Vulkan => f.write_str("Vulkan"),
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            Self::VulkanPreview => f.write_str("Vulkan (Preview)"),
            #[cfg(target_os = "macos")]
            Self::Metal => f.write_str("Metal"),
            #[cfg(target_os = "macos")]
            Self::MetalPreview => f.write_str("Metal (Preview)"),
            Self::OpenGL => f.write_str("OpenGL"),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            Self::OpenGLPreview => f.write_str("OpenGL (Preview)"),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            Self::DirectXPreview => f.write_str("DirectX"),
            Self::Software => f.write_str("Software"),
        }
    }
}

impl core::str::FromStr for BackendType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            name if name.eq_ignore_ascii_case("vulkan (preview)")
                || name.eq_ignore_ascii_case("vulkan-preview")
                || name.eq_ignore_ascii_case("vulkan_preview") =>
            {
                Ok(Self::preferred_vulkan_preview())
            }
            name if name.eq_ignore_ascii_case("vulkan")
                || name.eq_ignore_ascii_case("vulkan (paced)")
                || name.eq_ignore_ascii_case("vulkan-paced")
                || name.eq_ignore_ascii_case("vulkan_paced")
                || name.eq_ignore_ascii_case("vulkan-wgpu")
                || name.eq_ignore_ascii_case("vulkan_wgpu")
                || name.eq_ignore_ascii_case("wgpu-vulkan")
                || name.eq_ignore_ascii_case("vulkan (wgpu)") =>
            {
                Ok(Self::preferred_vulkan())
            }
            name if name.eq_ignore_ascii_case("metal (preview)")
                || name.eq_ignore_ascii_case("metal-preview")
                || name.eq_ignore_ascii_case("metal_preview") =>
            {
                Ok(Self::preferred_metal_preview())
            }
            #[cfg(target_os = "macos")]
            name if name.eq_ignore_ascii_case("metal")
                || name.eq_ignore_ascii_case("metal-native")
                || name.eq_ignore_ascii_case("metal_native")
                || name.eq_ignore_ascii_case("native-metal")
                || name.eq_ignore_ascii_case("metal-wgpu")
                || name.eq_ignore_ascii_case("metal_wgpu")
                || name.eq_ignore_ascii_case("wgpu-metal")
                || name.eq_ignore_ascii_case("metal (wgpu)") =>
            {
                Ok(Self::Metal)
            }
            name if name.eq_ignore_ascii_case("opengl (preview)")
                || name.eq_ignore_ascii_case("opengl-preview")
                || name.eq_ignore_ascii_case("opengl_preview") =>
            {
                Ok(Self::preferred_opengl_preview())
            }
            name if name.eq_ignore_ascii_case("directx")
                || name.eq_ignore_ascii_case("directx (preview)")
                || name.eq_ignore_ascii_case("directx-preview")
                || name.eq_ignore_ascii_case("directx_preview") =>
            {
                Ok(Self::preferred_directx_preview())
            }
            // OpenGL is the portable native fallback for removed DX12/GLES.
            name if name.eq_ignore_ascii_case("opengl")
                || name.eq_ignore_ascii_case("opengl-wgpu")
                || name.eq_ignore_ascii_case("opengl_wgpu")
                || name.eq_ignore_ascii_case("wgpu-opengl")
                || name.eq_ignore_ascii_case("opengl (wgpu)")
                || name.eq_ignore_ascii_case("dx12")
                || name.eq_ignore_ascii_case("directx (wgpu)") =>
            {
                Ok(Self::OpenGL)
            }
            name if name.eq_ignore_ascii_case("software") || name.eq_ignore_ascii_case("cpu") => {
                Ok(Self::Software)
            }
            _ => Err(format!("'{s}' is not a valid video renderer")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentModePolicy {
    Mailbox,
    Immediate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PresentModeTrace {
    #[default]
    Unknown,
    Fifo,
    FifoRelaxed,
    Mailbox,
    Immediate,
}

impl PresentModeTrace {
    #[inline(always)]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Fifo => "fifo",
            Self::FifoRelaxed => "fifo_relaxed",
            Self::Mailbox => "mailbox",
            Self::Immediate => "immediate",
        }
    }
}

impl core::fmt::Display for PresentModeTrace {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClockDomainTrace {
    #[default]
    Unknown,
    Device,
    Monotonic,
    MonotonicRaw,
    Qpc,
}

impl ClockDomainTrace {
    #[inline(always)]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Device => "device",
            Self::Monotonic => "monotonic",
            Self::MonotonicRaw => "monotonic_raw",
            Self::Qpc => "qpc",
        }
    }
}

impl core::fmt::Display for ClockDomainTrace {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PresentStats {
    pub mode: PresentModeTrace,
    pub display_clock: ClockDomainTrace,
    pub host_clock: ClockDomainTrace,
    pub in_flight_images: u8,
    pub waited_for_image: bool,
    pub applied_back_pressure: bool,
    pub queue_idle_waited: bool,
    pub suboptimal: bool,
    pub submitted_present_id: u32,
    pub completed_present_id: u32,
    pub refresh_ns: u64,
    pub actual_interval_ns: u64,
    pub present_margin_ns: u64,
    pub host_present_ns: u64,
    pub calibration_error_ns: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DrawStats {
    /// A bounded presentation attempt deliberately skipped a busy GPU slot.
    pub present_deferred: bool,
    pub vertices: u32,
    pub acquire_us: u32,
    pub submit_us: u32,
    pub present_us: u32,
    pub present_stats: PresentStats,
    pub gpu_wait_us: u32,
    pub backend_setup_us: u32,
    pub backend_prepare_us: u32,
    pub backend_upload_us: u32,
    pub backend_record_us: u32,
    pub storage: DrawStorageStats,
}
impl PresentModePolicy {
    #[inline(always)]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mailbox => "mailbox",
            Self::Immediate => "immediate",
        }
    }
}

impl core::fmt::Display for PresentModePolicy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl core::str::FromStr for PresentModePolicy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            name if name.eq_ignore_ascii_case("mailbox")
                || name.eq_ignore_ascii_case("balanced") =>
            {
                Ok(Self::Mailbox)
            }
            name if name.eq_ignore_ascii_case("immediate")
                || name.eq_ignore_ascii_case("unhinged") =>
            {
                Ok(Self::Immediate)
            }
            other => {
                let mut error = format!("'{other}' is not a valid present mode policy");
                // The fixed message is already lowercase; fold the finished error in place.
                error.make_ascii_lowercase();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directx_name_and_preview_aliases_round_trip() {
        let preview = BackendType::preferred_directx_preview();
        for name in [
            "DirectX",
            "DIRECTX",
            "DirectX (Preview)",
            "directx-preview",
            "DIRECTX_PREVIEW",
        ] {
            assert_eq!(name.parse(), Ok(preview));
        }
        // In particular, old DX12 configs must not silently opt into a new backend.
        for name in ["dx12", "DirectX (wgpu)"] {
            assert_eq!(name.parse(), Ok(BackendType::OpenGL));
        }
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        assert_eq!(preview.to_string(), "DirectX");
        assert_eq!(preview.to_string().parse(), Ok(preview));
        #[cfg(not(all(target_os = "windows", not(target_vendor = "win7"))))]
        assert_eq!(preview, BackendType::OpenGL);
    }

    #[test]
    fn opengl_preview_is_explicit_opt_in() {
        let preview = BackendType::preferred_opengl_preview();
        for name in ["OpenGL (Preview)", "opengl-preview", "OPENGL_PREVIEW"] {
            assert_eq!(name.parse(), Ok(preview));
        }
        assert_eq!("OpenGL".parse(), Ok(BackendType::OpenGL));
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        assert_eq!(preview.to_string(), "OpenGL (Preview)");
        #[cfg(not(all(target_os = "windows", not(target_vendor = "win7"))))]
        assert_eq!(preview, BackendType::OpenGL);
    }

    #[test]
    fn render_target_sample_handles_preserve_identity_and_filter() {
        let base = render_target_texture_handle(42);
        let linear = render_target_sample_handle(base, false);
        let nearest = render_target_sample_handle(base, true);

        assert_eq!(linear, base);
        assert_ne!(nearest, base);
        assert!(is_render_target_texture(nearest));
        assert!(!render_target_uses_nearest(linear));
        assert!(render_target_uses_nearest(nearest));
        assert_eq!(render_target_base_handle(nearest), base);
    }

    #[test]
    fn texture_handles_are_direct_slots_with_invalid_zero_reserved() {
        let mut textures = TextureHandleMap::default();

        assert_eq!(textures.insert(INVALID_TEXTURE_HANDLE, 99), None);
        assert_eq!(textures.get(&INVALID_TEXTURE_HANDLE), None);
        assert_eq!(textures.insert(1, 10), None);
        assert_eq!(textures.insert(3, 30), None);
        assert_eq!(textures.get(&1), Some(&10));
        assert_eq!(textures.get(&2), None);
        assert_eq!(textures.get(&3), Some(&30));
        assert_eq!(textures.insert(1, 11), Some(10));
        assert_eq!(textures.remove(&1), Some(11));
        assert_eq!(textures.get(&1), None);
        assert_eq!(textures.values().copied().collect::<Vec<_>>(), vec![30]);
    }

    #[test]
    fn dense_slots_resolve_keys_without_hashing_the_slot() {
        let mut values = DenseSlotMap::with_capacity(3);

        let first = values.insert(41, "first");
        let second = values.insert(99, "second");
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        assert_eq!(values.get(41), Some((first, &"first")));
        assert_eq!(values.get_slot(second), Some(&"second"));
        assert_eq!(values.get_slot(0), None);
        assert_eq!(values.get_slot(3), None);

        assert_eq!(values.insert(41, "replacement"), first);
        assert_eq!(values.len(), 2);
        assert_eq!(values.get_slot(first), Some(&"replacement"));
        assert_eq!(
            values.drain().collect::<Vec<_>>(),
            vec!["replacement", "second"]
        );
        assert!(values.is_empty());
    }

    #[test]
    fn mesh_sampler_prewarms_cover_overrides_and_default_restore() {
        for filter in [SamplerFilter::Linear, SamplerFilter::Nearest] {
            for wrap in [SamplerWrap::Clamp, SamplerWrap::Repeat] {
                for mipmaps in [false, true] {
                    let texture = SamplerDesc {
                        filter,
                        wrap,
                        mipmaps,
                    };
                    let variants = texture_sampler_variants(texture);
                    for filter in [SamplerFilter::Linear, SamplerFilter::Nearest] {
                        for wrap in [SamplerWrap::Clamp, SamplerWrap::Repeat] {
                            let sampler = MeshSampler::Override { filter, wrap };
                            let wanted = texture_sampler_desc(texture, 1, true, Some(sampler));
                            assert!(variants.contains(&wanted));
                            assert_eq!(wanted.filter, filter);
                            assert_eq!(wanted.wrap, wrap);
                            assert_eq!(wanted.mipmaps, mipmaps && filter == SamplerFilter::Linear);
                        }
                    }
                    assert_eq!(texture_sampler_desc(texture, 1, false, None), texture);
                }
            }
        }
    }

    #[test]
    fn sprite_mesh_sampling_inherits_texture_settings_and_target_nearest() {
        for filter in [SamplerFilter::Linear, SamplerFilter::Nearest] {
            for wrap in [SamplerWrap::Clamp, SamplerWrap::Repeat] {
                for mipmaps in [false, true] {
                    let texture = SamplerDesc {
                        filter,
                        wrap,
                        mipmaps,
                    };
                    for handle in [
                        1,
                        render_target_texture_handle(7),
                        render_target_sample_handle(render_target_texture_handle(7), true),
                    ] {
                        let sprite = texture_sampler_desc(texture, handle, false, None);
                        let mesh =
                            texture_sampler_desc(texture, handle, true, Some(MeshSampler::Texture));
                        assert_eq!(mesh, sprite, "{texture:?}, handle={handle}");
                        assert!(texture_sampler_variants(texture).contains(&mesh));
                    }
                    assert_eq!(MeshSampler::Texture.apply(texture), texture);
                    // None still selects the established model-repeat policy.
                    assert_eq!(
                        texture_sampler_desc(texture, 1, true, None).wrap,
                        SamplerWrap::Repeat
                    );
                }
            }
        }
    }

    #[test]
    fn sampler_cache_maps_the_complete_domain_without_heap_storage() {
        let mut cache = SamplerCache::default();
        let mut seen = [false; SAMPLER_DESC_COUNT];

        for filter in [SamplerFilter::Linear, SamplerFilter::Nearest] {
            for wrap in [SamplerWrap::Clamp, SamplerWrap::Repeat] {
                for mipmaps in [false, true] {
                    let desc = SamplerDesc {
                        filter,
                        wrap,
                        mipmaps,
                    };
                    let slot = desc.slot();
                    assert!(!seen[slot]);
                    seen[slot] = true;
                    assert_eq!(cache.insert(desc, slot as u8), None);
                    assert_eq!(cache.get(desc), Some(&(slot as u8)));
                }
            }
        }

        assert!(seen.into_iter().all(|occupied| occupied));
        assert_eq!(cache.values().count(), SAMPLER_DESC_COUNT);
        cache.clear();
        assert_eq!(cache.values().count(), 0);
    }

    #[test]
    fn yuv420_upload_validates_even_dimensions_and_plane_lengths() {
        let valid = Yuv420Upload {
            width: 4,
            height: 2,
            y: &[0; 8],
            u: &[0; 2],
            v: &[0; 2],
            levels: [0.0; 4],
            coeffs: [0.0; 4],
        };
        assert!(valid.is_valid());
        assert!(!Yuv420Upload { width: 3, ..valid }.is_valid());
        assert!(!Yuv420Upload { u: &[0], ..valid }.is_valid());
    }

    #[test]
    fn retired_renderer_names_migrate_to_native_choices() {
        for old in [
            "Vulkan",
            "Vulkan (wgpu)",
            "vulkan-wgpu",
            "vulkan_wgpu",
            "wgpu-vulkan",
            "Vulkan (paced)",
            "VULKAN-PACED",
            "vulkan_paced",
        ] {
            assert_eq!(old.parse(), Ok(BackendType::preferred_vulkan()), "{old}");
        }
        for old in [
            "OpenGL (wgpu)",
            "opengl-wgpu",
            "opengl_wgpu",
            "wgpu-opengl",
            "DX12",
            "DirectX (wgpu)",
        ] {
            assert_eq!(old.parse(), Ok(BackendType::OpenGL), "{old}");
        }
        assert_eq!(
            BackendType::preferred_vulkan().to_string().parse(),
            Ok(BackendType::preferred_vulkan())
        );
        assert_eq!("invalid renderer".parse::<BackendType>().is_err(), true);
    }

    #[test]
    fn preview_renderer_is_explicit_and_round_trips() {
        let preview = BackendType::preferred_vulkan_preview();
        for name in ["Vulkan (Preview)", "vulkan-preview", "VULKAN_PREVIEW"] {
            assert_eq!(name.parse(), Ok(preview), "{name}");
        }
        assert_eq!(preview.to_string().parse(), Ok(preview));
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        {
            assert_ne!(preview, BackendType::preferred_vulkan());
            assert_eq!(preview.to_string(), "Vulkan (Preview)");
        }
        #[cfg(any(target_pointer_width = "32", target_vendor = "win7"))]
        assert_eq!(preview, BackendType::OpenGL);
    }

    #[test]
    fn metal_preview_is_explicit_and_round_trips() {
        let preview = BackendType::preferred_metal_preview();
        for name in ["Metal (Preview)", "metal-preview", "METAL_PREVIEW"] {
            assert_eq!(name.parse(), Ok(preview), "{name}");
        }
        assert_eq!(preview.to_string().parse(), Ok(preview));
        #[cfg(target_os = "macos")]
        assert_ne!(preview, BackendType::Metal);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(preview, BackendType::OpenGL);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn metal_backend_names_migrate_to_native() {
        assert_eq!("metal".parse(), Ok(BackendType::Metal));
        assert_eq!("Metal".parse(), Ok(BackendType::Metal));
        assert_eq!("metal-native".parse(), Ok(BackendType::Metal));
        assert_eq!("Metal (wgpu)".parse(), Ok(BackendType::Metal));
        assert_eq!("wgpu-metal".parse(), Ok(BackendType::Metal));
        assert_eq!(BackendType::Metal.to_string(), "Metal");
        assert_eq!("metal-preview".parse(), Ok(BackendType::MetalPreview));
        assert_eq!(BackendType::MetalPreview.to_string(), "Metal (Preview)");
    }
}
