use crate::anim;
use deadlib_render_core::{
    BlendMode, CullMode, MeshVertex, TMeshCacheKey, TextureHandle, TexturedMeshVertex,
};
use deadlib_math::Mat4 as Matrix4;
use deadlib_hash::{FxBuildHasher, FxHashMap};
use std::cell::{Cell, Ref, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static NEXT_RESOURCE_ARENA_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_RETAINED_FRAME_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorTextureId(pub(crate) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorMeshId(pub(crate) u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActorResourceStats {
    pub texture_hits: u32,
    pub texture_misses: u32,
    pub texture_saturated: u32,
    pub textures: u32,
}

struct ActorResourceStorage {
    textures: Vec<Arc<str>>,
    texture_ids: FxHashMap<usize, ActorTextureId>,
    meshes: Vec<Arc<[TexturedMeshVertex]>>,
    mesh_ids: FxHashMap<usize, ActorMeshId>,
}

/// Song-lifetime ownership arena for resources referenced by transient actors.
///
/// Owner/thread model: the gameplay state owns this arena and the main thread
/// alone builds and composes actors from it. Capacity is a fixed texture count,
/// populated during gameplay transition prewarm. A miss clones one texture key
/// and inserts it until growth is locked; later misses fall back to their owned
/// source without allocating or scanning.
/// Entries are never evicted and are destroyed with gameplay state at the
/// screen transition. Miss/saturation counters are always collected; hit
/// collection is opt-in so ordinary frames do not write diagnostic metadata.
/// Each miss is one bounded hash insertion; the fastest hit is one relaxed
/// atomic load plus a predictable disabled-instrumentation branch.
pub struct ActorResourceArena {
    arena_id: u32,
    max_textures: usize,
    storage: RefCell<ActorResourceStorage>,
    texture_hits: Cell<u32>,
    collect_hit_stats: Cell<bool>,
    texture_misses: Cell<u32>,
    texture_saturated: Cell<u32>,
    growth_locked: Cell<bool>,
}

impl ActorResourceArena {
    pub fn new(max_textures: usize) -> Self {
        let max_textures = max_textures.min((u32::MAX - 1) as usize);
        let arena_id = NEXT_RESOURCE_ARENA_ID
            .fetch_add(1, Ordering::Relaxed)
            .max(1);
        Self {
            arena_id,
            max_textures,
            storage: RefCell::new(ActorResourceStorage {
                textures: Vec::with_capacity(max_textures.min(256)),
                texture_ids: FxHashMap::with_capacity_and_hasher(
                    max_textures.min(256),
                    FxBuildHasher,
                ),
                meshes: Vec::new(),
                mesh_ids: FxHashMap::with_hasher(FxBuildHasher),
            }),
            texture_hits: Cell::new(0),
            collect_hit_stats: Cell::new(false),
            texture_misses: Cell::new(0),
            texture_saturated: Cell::new(0),
            growth_locked: Cell::new(false),
        }
    }

    #[inline(always)]
    pub fn texture_source(
        &self,
        key: &Arc<str>,
        handle: TextureHandle,
        generation: u64,
        cached_arena_texture: &AtomicU64,
    ) -> SpriteSource {
        let cached = cached_arena_texture.load(Ordering::Relaxed);
        let cached_arena = (cached >> 32) as u32;
        let cached_id = cached as u32;
        if cached_arena == self.arena_id && cached_id != 0 {
            if self.collect_hit_stats.get() {
                self.texture_hits
                    .set(self.texture_hits.get().saturating_add(1));
            }
            return SpriteSource::ArenaTextureHandle {
                id: ActorTextureId(cached_id - 1),
                handle,
                generation,
            };
        }

        let key_ptr = key.as_ptr() as usize;
        let mut storage = self.storage.borrow_mut();
        let id = if let Some(id) = storage.texture_ids.get(&key_ptr).copied() {
            if self.collect_hit_stats.get() {
                self.texture_hits
                    .set(self.texture_hits.get().saturating_add(1));
            }
            id
        } else if !self.growth_locked.get() && storage.textures.len() < self.max_textures {
            let id = ActorTextureId(storage.textures.len() as u32);
            storage.textures.push(Arc::clone(key));
            storage.texture_ids.insert(key_ptr, id);
            self.texture_misses
                .set(self.texture_misses.get().saturating_add(1));
            id
        } else {
            self.texture_saturated
                .set(self.texture_saturated.get().saturating_add(1));
            return SpriteSource::TextureHandle {
                key: Arc::clone(key),
                handle,
                generation,
            };
        };
        drop(storage);
        cached_arena_texture.store(
            (u64::from(self.arena_id) << 32) | u64::from(id.0.saturating_add(1)),
            Ordering::Relaxed,
        );
        SpriteSource::ArenaTextureHandle {
            id,
            handle,
            generation,
        }
    }

    #[inline(always)]
    pub const fn id(&self) -> u32 {
        self.arena_id
    }

    #[inline(always)]
    pub fn collecting_hit_stats(&self) -> bool {
        self.collect_hit_stats.get()
    }

    #[inline(always)]
    pub fn add_texture_hits(&self, count: u32) {
        if self.collect_hit_stats.get() && count != 0 {
            self.texture_hits
                .set(self.texture_hits.get().saturating_add(count));
        }
    }

    #[inline(always)]
    pub fn record_texture_hit(&self) {
        if self.collect_hit_stats.get() {
            self.texture_hits
                .set(self.texture_hits.get().saturating_add(1));
        }
    }

    /// Intern a texture key in this arena and return its handle-backed ID if capacity permits.
    #[inline(always)]
    pub fn intern_texture(&self, key: &Arc<str>) -> Option<ActorTextureId> {
        let key_ptr = key.as_ptr() as usize;
        let mut storage = self.storage.borrow_mut();
        if let Some(id) = storage.texture_ids.get(&key_ptr).copied() {
            if self.collect_hit_stats.get() {
                self.texture_hits
                    .set(self.texture_hits.get().saturating_add(1));
            }
            return Some(id);
        }
        if !self.growth_locked.get() && storage.textures.len() < self.max_textures {
            let id = ActorTextureId(storage.textures.len() as u32);
            storage.textures.push(Arc::clone(key));
            storage.texture_ids.insert(key_ptr, id);
            self.texture_misses
                .set(self.texture_misses.get().saturating_add(1));
            return Some(id);
        }
        self.texture_saturated
            .set(self.texture_saturated.get().saturating_add(1));
        None
    }

    /// Intern a shared textured-mesh vertex buffer in this arena so flat draws
    /// can reference it by index without per-draw `Arc::clone` / `Arc::drop`.
    #[inline(always)]
    pub fn intern_mesh(&self, vertices: &Arc<[TexturedMeshVertex]>) -> Option<ActorMeshId> {
        let key_ptr = vertices.as_ptr() as usize;
        let mut storage = self.storage.borrow_mut();
        if let Some(id) = storage.mesh_ids.get(&key_ptr).copied() {
            return Some(id);
        }
        if !self.growth_locked.get() && storage.meshes.len() < self.max_textures {
            let id = ActorMeshId(storage.meshes.len() as u32);
            storage.meshes.push(Arc::clone(vertices));
            storage.mesh_ids.insert(key_ptr, id);
            return Some(id);
        }
        None
    }

    #[inline(always)]
    pub(crate) fn texture_keys(&self) -> Ref<'_, [Arc<str>]> {
        Ref::map(self.storage.borrow(), |storage| storage.textures.as_slice())
    }

    #[inline(always)]
    pub(crate) fn mesh_geometries(&self) -> Ref<'_, [Arc<[TexturedMeshVertex]>]> {
        Ref::map(self.storage.borrow(), |storage| storage.meshes.as_slice())
    }

    pub fn stats(&self) -> ActorResourceStats {
        ActorResourceStats {
            texture_hits: self.texture_hits.get(),
            texture_misses: self.texture_misses.get(),
            texture_saturated: self.texture_saturated.get(),
            textures: self.storage.borrow().textures.len().min(u32::MAX as usize) as u32,
        }
    }

    pub fn reset_stats(&self) {
        self.texture_hits.set(0);
        self.texture_misses.set(0);
        self.texture_saturated.set(0);
    }

    /// Start or stop optional hit collection and reset its counter.
    #[inline(always)]
    pub fn begin_hit_stats(&self, enabled: bool) {
        self.collect_hit_stats.set(enabled);
        self.texture_hits.set(0);
    }

    pub fn lock_growth(&self) {
        self.growth_locked.set(true);
    }
}

impl Default for ActorResourceArena {
    fn default() -> Self {
        Self::new(4096)
    }
}

#[derive(Clone, Debug)]
pub enum Background {
    Color([f32; 4]),
    Texture(&'static str),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub enum SizeSpec {
    Px(f32),
    Fill,
}

/// A sprite can be sourced from either a texture or a solid color.
/// For `Solid`, the final color is `tint` (no sampling).
#[derive(Clone, Debug)]
pub enum SpriteSource {
    TextureStatic(&'static str),
    TextureHandle {
        key: Arc<str>,
        handle: TextureHandle,
        generation: u64,
    },
    ArenaTextureHandle {
        id: ActorTextureId,
        handle: TextureHandle,
        generation: u64,
    },
    RenderTarget {
        handle: TextureHandle,
        size: [f32; 2],
    },
    Texture(Arc<str>),
    Solid,
}

/// Mesh sampling uses either a prewarmed asset key or an existing GPU target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshTexture {
    Key(Arc<str>),
    Handle(TextureHandle),
    TextureHandle {
        key: Arc<str>,
        handle: TextureHandle,
        generation: u64,
    },
    ArenaHandle {
        id: ActorTextureId,
        handle: TextureHandle,
        generation: u64,
    },
}

impl MeshTexture {
    pub fn texture_key(&self) -> Option<&str> {
        match self {
            Self::Key(key) | Self::TextureHandle { key, .. } => Some(key),
            Self::Handle(_) | Self::ArenaHandle { .. } => None,
        }
    }

    pub const fn texture_handle(&self) -> Option<TextureHandle> {
        match self {
            Self::Handle(handle) => Some(*handle),
            Self::Key(_) | Self::TextureHandle { .. } | Self::ArenaHandle { .. } => None,
        }
    }
}

impl From<Arc<str>> for MeshTexture {
    fn from(key: Arc<str>) -> Self {
        Self::Key(key)
    }
}

impl From<&str> for MeshTexture {
    fn from(key: &str) -> Self {
        Self::Key(Arc::from(key))
    }
}

impl SpriteSource {
    #[inline(always)]
    #[must_use]
    pub const fn static_texture(key: &'static str) -> Self {
        Self::TextureStatic(key)
    }

    #[inline(always)]
    #[must_use]
    pub fn texture_key(&self) -> Option<&str> {
        match self {
            Self::TextureStatic(key) => Some(key),
            Self::TextureHandle { key, .. } => Some(key.as_ref()),
            Self::ArenaTextureHandle { .. } => None,
            Self::RenderTarget { .. } => None,
            Self::Texture(key) => Some(key.as_ref()),
            Self::Solid => None,
        }
    }
}

pub trait IntoTextureKey {
    fn into_texture_key(self) -> Arc<str>;

    #[inline(always)]
    fn into_sprite_source(self) -> SpriteSource
    where
        Self: Sized,
    {
        SpriteSource::Texture(self.into_texture_key())
    }
}

pub struct TextureKeyHandle {
    pub key: Arc<str>,
    pub handle: TextureHandle,
    pub generation: u64,
}

impl IntoTextureKey for TextureKeyHandle {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        self.key
    }

    #[inline(always)]
    fn into_sprite_source(self) -> SpriteSource {
        SpriteSource::TextureHandle {
            key: self.key,
            handle: self.handle,
            generation: self.generation,
        }
    }
}

impl IntoTextureKey for Arc<str> {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        self
    }
}

impl IntoTextureKey for &Arc<str> {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        self.clone()
    }
}

impl IntoTextureKey for String {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        Arc::<str>::from(self)
    }
}

impl IntoTextureKey for &String {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        Arc::<str>::from(self.as_str())
    }
}

impl IntoTextureKey for &str {
    #[inline(always)]
    fn into_texture_key(self) -> Arc<str> {
        Arc::<str>::from(self)
    }
}

/// Encoding applied to final vertex colors after inherited actor tint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VertexColorEncoding {
    #[default]
    Float,
    /// Native `RageVColor` conversion through clamped eight-bit RGBA channels.
    RageVColor,
    /// `ActorMultiVertex` packs authored colors before multiplying byte channels
    /// by the final diffuse color; glow still uses ordinary `RageVColor`.
    RageMultiVertex,
}

#[derive(Clone, Debug)]
pub enum Actor {
    /// Unified Sprite
    Sprite {
        align: [f32; 2],
        offset: [f32; 2],
        world_z: f32,
        size: [SizeSpec; 2],
        source: SpriteSource,
        tint: [f32; 4],
        vertex_color_encoding: VertexColorEncoding,
        glow: [f32; 4],
        z: i16,
        cell: Option<(u32, u32)>,
        grid: Option<(u32, u32)>,
        uv_rect: Option<[f32; 4]>,
        visible: bool,
        flip_x: bool,
        flip_y: bool,
        cropleft: f32,
        cropright: f32,
        croptop: f32,
        cropbottom: f32,
        fadeleft: f32,
        faderight: f32,
        fadetop: f32,
        fadebottom: f32,
        blend: BlendMode,
        mask_source: bool,
        mask_dest: bool,
        rot_x_deg: f32,
        rot_y_deg: f32,
        rot_z_deg: f32,
        /// `StepMania` actor-local shear amounts. Applied after rotation and
        /// before the sprite geometry scale.
        skew: [f32; 2],
        local_offset: [f32; 2],
        local_offset_rot_sin_cos: [f32; 2],
        texcoordvelocity: Option<[f32; 2]>,
        animate: bool,
        state_delay: f32,
        scale: [f32; 2],
        shadow_len: [f32; 2],
        shadow_color: [f32; 4],
        effect: anim::EffectState,
    },

    /// Text actor (BitmapText-like)
    Text {
        align: [f32; 2],  // halign/valign pivot inside line box
        offset: [f32; 2], // parent top-left space
        local_transform: Matrix4,
        color: [f32; 4],
        stroke_color: Option<[f32; 4]>,
        glow: [f32; 4],
        font: &'static str,
        content: TextContent,
        attributes: TextAttributes,
        align_text: TextAlign, // talign: left/center/right
        z: i16,
        scale: [f32; 2],
        fit_width: Option<f32>,
        fit_height: Option<f32>,
        line_spacing: Option<i32>,
        wrap_width_pixels: Option<i32>,
        max_width: Option<f32>,
        max_height: Option<f32>,
        max_w_pre_zoom: bool,
        max_h_pre_zoom: bool,
        jitter: bool,
        distortion: f32,
        /// Clip rect in parent TL space: [x, y, w, h].
        clip: Option<[f32; 4]>,
        /// BitmapText crop: [left, right] fractions of the laid-out glyphs,
        /// counted across lines, that are not drawn. Layout is unaffected.
        glyph_crop: [f32; 2],
        mask_dest: bool,
        blend: BlendMode,
        shadow_len: [f32; 2],
        shadow_color: [f32; 4],
        effect: anim::EffectState,
    },

    /// Mesh actor (ActorMultiVertex-like)
    Mesh {
        align: [f32; 2],
        offset: [f32; 2],
        size: [SizeSpec; 2],
        tint: [f32; 4],
        vertex_color_encoding: VertexColorEncoding,
        vertices: Arc<[MeshVertex]>,
        visible: bool,
        blend: BlendMode,
        z: i16,
    },

    /// Dynamic untextured mesh backed by storage retained by its owner across frames.
    /// The owner must not mutate the buffer while any cloned actor is live.
    ReusableMesh {
        align: [f32; 2],
        offset: [f32; 2],
        size: [SizeSpec; 2],
        tint: [f32; 4],
        vertex_color_encoding: VertexColorEncoding,
        vertices: Arc<Vec<MeshVertex>>,
        /// Select a contiguous set of triangles from the shared buffer.
        vertex_range: Option<std::ops::Range<usize>>,
        visible: bool,
        blend: BlendMode,
        z: i16,
    },

    /// Textured mesh actor (model-style triangles with UVs)
    TexturedMesh {
        environment: Option<MeshEnvironment>,
        align: [f32; 2],
        offset: [f32; 2],
        world_z: f32,
        size: [SizeSpec; 2],
        local_transform: Matrix4,
        texture: MeshTexture,
        tint: [f32; 4],
        vertex_color_encoding: VertexColorEncoding,
        glow: [f32; 4],
        vertices: Arc<[TexturedMeshVertex]>,
        geom_cache_key: TMeshCacheKey,
        uv_scale: [f32; 2],
        uv_offset: [f32; 2],
        uv_tex_shift: [f32; 2],
        depth_test: bool,
        depth_write: bool,
        depth_test_on_fail: bool,
        /// Clear depth before this actor's first visible pass.
        clear_depth: bool,
        /// Clear depth after this actor's last visible pass.
        clear_depth_after: bool,
        cull_mode: CullMode,
        visible: bool,
        blend: BlendMode,
        z: i16,
    },

    /// Dynamic textured mesh backed by storage retained by its owner across frames.
    /// The owner must not mutate the buffer while any cloned actor is live.
    ReusableTexturedMesh {
        environment: Option<MeshEnvironment>,
        align: [f32; 2],
        offset: [f32; 2],
        world_z: f32,
        size: [SizeSpec; 2],
        local_transform: Matrix4,
        texture: MeshTexture,
        tint: [f32; 4],
        vertex_color_encoding: VertexColorEncoding,
        glow: [f32; 4],
        vertices: Arc<Vec<TexturedMeshVertex>>,
        geom_cache_key: TMeshCacheKey,
        uv_scale: [f32; 2],
        uv_offset: [f32; 2],
        uv_tex_shift: [f32; 2],
        depth_test: bool,
        depth_write: bool,
        depth_test_on_fail: bool,
        /// Clear depth before this actor's first visible pass.
        clear_depth: bool,
        /// Clear depth after this actor's last visible pass.
        clear_depth_after: bool,
        cull_mode: CullMode,
        visible: bool,
        blend: BlendMode,
        z: i16,
    },

    /// Frame/group box
    Frame {
        align: [f32; 2],
        offset: [f32; 2],
        size: [SizeSpec; 2],
        children: Vec<Self>,
        background: Option<Background>,
        z: i16,
    },

    /// Frame whose children are shared by capture/proxy render paths.
    SharedFrame {
        align: [f32; 2],
        offset: [f32; 2],
        size: [SizeSpec; 2],
        children: Arc<[Self]>,
        background: Option<Background>,
        z: i16,
        tint: [f32; 4],
        blend: Option<BlendMode>,
    },

    /// Shared children drawn through a model transform. Cameras inside the
    /// shared source are remapped from `source_view_proj` into the transformed
    /// destination, which is required for ActorProxy-style screen captures.
    SharedTransform {
        transform: Matrix4,
        source_view_proj: Matrix4,
        children: Arc<[Self]>,
        /// Sort child layers locally, then keep them together at this actor's
        /// layer. Explicit draw sequences must not interleave sibling sources.
        isolate_order: bool,
        z: i16,
        tint: [f32; 4],
        blend: Option<BlendMode>,
    },

    /// Actor children whose composed output may be retained by the song-local
    /// composition cache. The wrapper stays compact and may change placement,
    /// visibility, tint, blend, and z without rebuilding children.
    RetainedFrame {
        align: [f32; 2],
        offset: [f32; 2],
        size: [SizeSpec; 2],
        frame: Arc<RetainedActorFrame>,
        z: i16,
        tint: [f32; 4],
        blend: Option<BlendMode>,
        visible: bool,
    },

    /// Camera wrapper: renders all child actors using the provided view-projection matrix.
    /// The matrix is expected to map world coordinates to clip space.
    Camera {
        view_proj: Matrix4,
        children: Vec<Self>,
    },

    /// Replays a retained draw in its recorded absolute coordinate space.
    /// Parent layout and camera remapping do not alter the recorded matrices.
    SharedCamera {
        view_proj: Matrix4,
        children: Arc<[Self]>,
    },

    /// Begin a flat camera scope for subsequent sibling actors.
    CameraPush { view_proj: Matrix4 },

    /// End the most recent flat camera scope.
    CameraPop,

    /// Shadow wrapper: draws child's objects once more with an offset and tint,
    /// matching `StepMania`'s `shadowlength*` and `shadowcolor` behavior.
    Shadow {
        len: [f32; 2],    // (x, y) shadow length in screen units
        color: [f32; 4],  // shadow color; alpha multiplies the child's alpha
        child: Box<Self>, // wrapped actor
    },
}

/// An explicit offscreen presentation pass in producer-defined dependency order.
///
/// Each pass executes before the main actors and may sample earlier targets.
/// Main-actor placement, tint, and camera scopes do not cross this boundary.
#[derive(Clone, Debug)]
pub struct RenderTarget {
    pub texture_handle: TextureHandle,
    /// Backing texture dimensions in render pixels.
    pub size: [u32; 2],
    /// Drawing viewport at the texture's logical top left. Remaining backing
    /// pixels are padding and still participate in attachment clears.
    pub viewport: [u32; 2],
    /// Coordinate-space dimensions used while composing the children.
    pub logical_size: [f32; 2],
    pub float_color: bool,
    pub alpha: bool,
    pub depth: bool,
    pub preserve: bool,
    /// Retained capture actors shared with the producer's song-lifetime storage.
    pub children: Arc<[Actor]>,
}

/// Compact actor-free payload for dynamic sprite draws whose layout is already
/// resolved by the owning screen. Unlike [`Actor::Sprite`], this carries no
/// animation, sizing, masking, cropping, or shadow state for the presentation
/// layer to interpret every frame.
#[derive(Clone, Debug)]
pub struct FlatSprite {
    pub center: [f32; 2],
    pub world_z: f32,
    pub size: [f32; 2],
    pub source: SpriteSource,
    pub tint: [f32; 4],
    pub vertex_color_encoding: VertexColorEncoding,
    pub glow: [f32; 4],
    pub uv_rect: [f32; 4],
    pub flip_x: bool,
    pub flip_y: bool,
    pub fade: [f32; 4],
    pub blend: BlendMode,
    pub rot_x_deg: f32,
    pub rot_y_deg: f32,
    pub rot_z_deg: f32,
    pub z: i16,
}

/// Compact actor-free payload for one retained textured-mesh draw.
#[derive(Clone, Debug)]
pub enum FlatMeshVertices {
    Shared(Arc<[TexturedMeshVertex]>),
    Reusable(Arc<Vec<TexturedMeshVertex>>),
    Arena { id: ActorMeshId, len: u32 },
}

/// Sphere-map transform and additive reflection stage for metallic models.
#[derive(Clone, Debug)]
pub struct MeshSphereMap {
    /// Matching world-to-clip and world-to-eye cameras, before model projection.
    pub camera: Option<(Matrix4, Matrix4)>,
    pub transform: Matrix4,
    pub additive_texture: Option<Arc<str>>,
    pub additive_uv: [f32; 4],
}

/// Material texture stages and an affine transform before model projection.
///
/// The rare sphere-map matrices live behind `Option<Box<MeshSphereMap>>` so
/// ordinary `FlatDraw` and `Actor` values stay compact without heap allocation.
#[derive(Clone, Debug)]
pub struct MeshEnvironment {
    pub sampler: Option<deadlib_render_core::MeshSampler>,
    /// When `true` and `sphere` is `None`, `compose` derives sphere-map rows
    /// from the mesh's `local_transform` with default UV `[0, 0, 1, 1]` and no
    /// additive texture.
    pub sphere_from_local: bool,
    pub sphere: Option<Box<MeshSphereMap>>,
}

impl MeshEnvironment {
    #[inline(always)]
    #[must_use]
    pub const fn sampler_only(sampler: Option<deadlib_render_core::MeshSampler>) -> Self {
        Self {
            sampler,
            sphere_from_local: false,
            sphere: None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn sampler_with_local_sphere(
        sampler: Option<deadlib_render_core::MeshSampler>,
    ) -> Self {
        Self {
            sampler,
            sphere_from_local: true,
            sphere: None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn sphere_map(
        sampler: Option<deadlib_render_core::MeshSampler>,
        sphere: MeshSphereMap,
    ) -> Self {
        Self {
            sampler,
            sphere_from_local: false,
            sphere: Some(Box::new(sphere)),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn additive_uv(&self) -> [f32; 4] {
        self.sphere
            .as_deref()
            .map_or([0.0, 0.0, 1.0, 1.0], |sphere| sphere.additive_uv)
    }
}

#[derive(Clone, Debug)]
pub struct FlatTexturedMesh {
    pub environment: Option<MeshEnvironment>,
    pub offset: [f32; 2],
    pub world_z: f32,
    pub local_transform: Matrix4,
    /// Set when `compose::flat_mesh_supports_affine_placement` validates the
    /// local transform. Clear this after changing the matrix.
    pub direct_affine_placement: bool,
    pub texture: MeshTexture,
    pub tint: [f32; 4],
    pub vertex_color_encoding: VertexColorEncoding,
    pub glow: [f32; 4],
    pub vertices: FlatMeshVertices,
    pub geom_cache_key: TMeshCacheKey,
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub uv_tex_shift: [f32; 2],
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_test_on_fail: bool,
    /// Clear depth before this draw to isolate a new model in painter order.
    pub clear_depth: bool,
    /// Clear depth after this draw so subsequent draws cannot inherit it.
    pub clear_depth_after: bool,
    pub cull_mode: CullMode,
    pub blend: BlendMode,
    pub z: i16,
}

/// Compact actor-free payload for one prewarmed unsigned decimal run.
///
/// This is deliberately narrower than [`Actor::Text`]: the owning screen has
/// already selected the font, prepared-number slot, placement, and static
/// styling. The presentation layer only rebuilds the bounded digit geometry
/// when the value changes.
#[derive(Clone, Copy, Debug)]
pub struct FlatPreparedU32 {
    pub align: [f32; 2],
    pub offset: [f32; 2],
    pub color: [f32; 4],
    pub font: &'static str,
    pub text: InlineU32Text,
    pub slot: u8,
    pub align_text: TextAlign,
    pub z: i16,
    pub scale: [f32; 2],
    pub blend: BlendMode,
    pub shadow_len: [f32; 2],
    pub shadow_color: [f32; 4],
}

/// Compact actor-free payload for one prewarmed bounded inline run.
///
/// The caller owns the fixed-capacity formatting contract and prepared slot.
/// Unlike [`Actor::Text`], this payload has no owned strings, attributes,
/// fitting, wrapping, clipping, effects, or custom stroke color.
#[derive(Clone, Copy, Debug)]
pub struct FlatPreparedInline {
    pub align: [f32; 2],
    pub offset: [f32; 2],
    pub color: [f32; 4],
    pub font: &'static str,
    pub text: InlineText,
    pub slot: u8,
    pub align_text: TextAlign,
    pub z: i16,
    pub scale: [f32; 2],
    pub blend: BlendMode,
    pub shadow_len: [f32; 2],
    pub shadow_color: [f32; 4],
}

/// Narrow dynamic presentation stream used when a screen has already resolved
/// its high-volume draws. It deliberately supports only payloads that can
/// bypass actor interpretation without losing presentation semantics.
#[derive(Clone, Debug)]
pub enum FlatDraw {
    Sprite(FlatSprite),
    TexturedMesh(FlatTexturedMesh),
    PreparedU32(FlatPreparedU32),
    PreparedInline(FlatPreparedInline),
}

/// Scene- or screen-owned reusable backing for an identity `SharedFrame`.
///
/// The game/render thread is the sole writer. `refill` reuses the child `Vec`
/// whenever the previous frame has released its cloned `Arc`; renderer overlap
/// replaces the slot instead of mutating shared actors. Capacity grows only
/// when a caller exceeds its prewarmed high-water mark. There is no eviction or
/// pruning, and storage is released with the owning screen.
#[derive(Debug)]
pub struct SharedActorFrameScratch {
    source: Arc<[Actor]>,
    initial_capacity: usize,
    replacements: u64,
    growths: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharedActorFrameScratchStats {
    pub capacity: usize,
    pub replacements: u64,
    pub growths: u64,
}

impl SharedActorFrameScratch {
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            source: Self::new_source(capacity),
            initial_capacity: capacity,
            replacements: 0,
            growths: 0,
        }
    }

    /// Borrow the current identity frame without incrementing its reference
    /// count. Callers must not retain the slice across the next mutation.
    #[must_use]
    pub fn actors(&self) -> &[Actor] {
        self.source.as_ref()
    }

    fn new_source(capacity: usize) -> Arc<[Actor]> {
        Arc::from([Actor::Frame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Vec::with_capacity(capacity),
            background: None,
            z: 0,
        }])
    }

    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn refill(
        &mut self,
        offset: [f32; 2],
        fill: impl FnOnce(&mut Vec<Actor>),
    ) -> Option<Arc<[Actor]>> {
        if Arc::strong_count(&self.source) != 1 {
            let capacity = self.capacity().max(self.initial_capacity);
            self.source = Self::new_source(capacity);
            self.replacements = self.replacements.saturating_add(1);
        }
        let source = Arc::get_mut(&mut self.source)
            .expect("shared actor scratch is uniquely owned after replacement");
        let [
            Actor::Frame {
                offset: frame_offset,
                children,
                ..
            },
        ] = source
        else {
            panic!("shared actor scratch source must remain one identity frame");
        };
        *frame_offset = offset;
        children.clear();
        let old_capacity = children.capacity();
        fill(children);
        if children.capacity() > old_capacity {
            self.growths = self.growths.saturating_add(1);
        }
        (!children.is_empty()).then(|| Arc::clone(&self.source))
    }

    pub fn capture_range(&mut self, actors: &mut Vec<Actor>, start: usize) -> Option<Arc<[Actor]>> {
        if start >= actors.len() {
            return None;
        }
        self.refill([0.0, 0.0], |children| {
            children.extend(actors.drain(start..));
        })
    }

    /// Release retained child references while preserving the child buffer.
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn clear(&mut self) {
        if Arc::strong_count(&self.source) != 1 {
            let capacity = self.capacity().max(self.initial_capacity);
            self.source = Self::new_source(capacity);
            self.replacements = self.replacements.saturating_add(1);
        }
        let [Actor::Frame { children, .. }] = Arc::get_mut(&mut self.source)
            .expect("shared actor scratch is uniquely owned after replacement")
        else {
            panic!("shared actor scratch source must remain one identity frame");
        };
        children.clear();
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        let [Actor::Frame { children, .. }] = self.source.as_ref() else {
            return 0;
        };
        children.capacity()
    }

    #[must_use]
    pub fn stats(&self) -> SharedActorFrameScratchStats {
        SharedActorFrameScratchStats {
            capacity: self.capacity(),
            replacements: self.replacements,
            growths: self.growths,
        }
    }
}

impl Actor {
    fn retained_static(&self) -> bool {
        match self {
            Self::Sprite {
                texcoordvelocity,
                animate,
                effect,
                ..
            } => texcoordvelocity.is_none() && !*animate && effect.mode == anim::EffectMode::None,
            Self::Text { jitter, effect, .. } => !*jitter && effect.mode == anim::EffectMode::None,
            Self::Frame { children, .. } | Self::Camera { children, .. } => {
                children.iter().all(Self::retained_static)
            }
            Self::SharedFrame { children, .. } | Self::SharedTransform { children, .. }
            | Self::SharedCamera { children, .. } => children.iter().all(Self::retained_static),
            Self::Shadow { child, .. } => child.retained_static(),
            Self::Mesh { .. }
            | Self::ReusableMesh { .. }
            | Self::TexturedMesh { .. }
            | Self::ReusableTexturedMesh { .. }
            | Self::RetainedFrame { .. }
            | Self::CameraPush { .. }
            | Self::CameraPop => true,
        }
    }

    pub fn mul_alpha(&mut self, alpha: f32) {
        match self {
            Self::Sprite {
                tint,
                glow,
                shadow_color,
                ..
            } => {
                tint[3] *= alpha;
                glow[3] *= alpha;
                shadow_color[3] *= alpha;
            }
            Self::Text {
                color,
                shadow_color,
                ..
            } => {
                color[3] *= alpha;
                shadow_color[3] *= alpha;
            }
            Self::Mesh { tint, .. } => tint[3] *= alpha,
            Self::ReusableMesh { tint, .. } => tint[3] *= alpha,
            Self::TexturedMesh { tint, glow, .. }
            | Self::ReusableTexturedMesh { tint, glow, .. } => {
                tint[3] *= alpha;
                glow[3] *= alpha;
            }
            Self::Frame {
                background,
                children,
                ..
            } => {
                if let Some(Background::Color(color)) = background {
                    color[3] *= alpha;
                }
                for child in children {
                    child.mul_alpha(alpha);
                }
            }
            Self::SharedFrame {
                background, tint, ..
            } => {
                if let Some(Background::Color(color)) = background {
                    color[3] *= alpha;
                }
                tint[3] *= alpha;
            }
            Self::RetainedFrame { tint, .. } => tint[3] *= alpha,
            Self::SharedTransform { tint, .. } => tint[3] *= alpha,
            Self::Camera { children, .. } => {
                for child in children {
                    child.mul_alpha(alpha);
                }
            }
            Self::SharedCamera { children, .. } => {
                for child in Arc::make_mut(children) {
                    child.mul_alpha(alpha);
                }
            }
            Self::CameraPush { .. } | Self::CameraPop => {}
            Self::Shadow { color, child, .. } => {
                color[3] *= alpha;
                child.mul_alpha(alpha);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActorTreeStats {
    pub total: u32,
    pub sprites: u32,
    pub texts: u32,
    pub meshes: u32,
    pub textured_meshes: u32,
    pub frames: u32,
    pub cameras: u32,
    pub shadows: u32,
    pub text_chars: u32,
}

#[inline(always)]
const fn saturating_u32(value: usize) -> u32 {
    if value > u32::MAX as usize {
        u32::MAX
    } else {
        value as u32
    }
}

#[must_use]
pub fn actor_tree_stats(actors: &[Actor]) -> ActorTreeStats {
    fn visit(stats: &mut ActorTreeStats, actor: &Actor) {
        stats.total = stats.total.saturating_add(1);
        match actor {
            Actor::Sprite { .. } => {
                stats.sprites = stats.sprites.saturating_add(1);
            }
            Actor::Text { content, .. } => {
                stats.texts = stats.texts.saturating_add(1);
                stats.text_chars = stats
                    .text_chars
                    .saturating_add(saturating_u32(content.len()));
            }
            Actor::Mesh { .. } | Actor::ReusableMesh { .. } => {
                stats.meshes = stats.meshes.saturating_add(1);
            }
            Actor::TexturedMesh { .. } | Actor::ReusableTexturedMesh { .. } => {
                stats.textured_meshes = stats.textured_meshes.saturating_add(1);
            }
            Actor::Frame { children, .. } => {
                stats.frames = stats.frames.saturating_add(1);
                for child in children {
                    visit(stats, child);
                }
            }
            Actor::SharedFrame { children, .. } => {
                stats.frames = stats.frames.saturating_add(1);
                for child in children.iter() {
                    visit(stats, child);
                }
            }
            Actor::RetainedFrame { frame, .. } => {
                stats.frames = stats.frames.saturating_add(1);
                for child in frame.children() {
                    visit(stats, child);
                }
            }
            Actor::SharedTransform { children, .. } => {
                stats.frames = stats.frames.saturating_add(1);
                stats.cameras = stats.cameras.saturating_add(1);
                for child in children.iter() {
                    visit(stats, child);
                }
            }
            Actor::Camera { children, .. } => {
                stats.cameras = stats.cameras.saturating_add(1);
                for child in children {
                    visit(stats, child);
                }
            }
            Actor::SharedCamera { children, .. } => {
                stats.cameras = stats.cameras.saturating_add(1);
                for child in children.iter() {
                    visit(stats, child);
                }
            }
            Actor::CameraPush { .. } => {
                stats.cameras = stats.cameras.saturating_add(1);
            }
            Actor::CameraPop => {}
            Actor::Shadow { child, .. } => {
                stats.shadows = stats.shadows.saturating_add(1);
                visit(stats, child);
            }
        }
    }

    let mut stats = ActorTreeStats::default();
    for actor in actors {
        visit(&mut stats, actor);
    }
    stats
}

/// Song-owned presentation fragment.
///
/// The screen state owns this value for one song and may emit cheap
/// `Actor::RetainedFrame` wrappers every frame. Children must not depend on a
/// frame clock; animation belongs in the wrapper's compact live values or in a
/// separate dynamic actor fragment. Composition output is retained outside this
/// value and is explicitly cleared at gameplay prewarm/transition boundaries.
///
/// A fragment made by `new` never changes. One made by `live` holds content
/// that changes now and then, such as a count: its owner calls `refill`, which
/// tells the composer to replace what it kept.
///
/// `refill_moving` also names children that may change on every frame, such as
/// a pulsing lamp. The composer composes those each time, in their place among
/// the kept ones.
#[derive(Debug)]
pub struct RetainedActorFrame {
    id: u64,
    revision: u64,
    live: bool,
    children: Vec<Actor>,
    /// Indices of the moving children, in ascending order.
    moving: Vec<u32>,
}

impl RetainedActorFrame {
    pub fn new(children: Vec<Actor>) -> Self {
        Self::with_children(children, false)
    }

    /// An empty fragment for its owner to fill.
    #[must_use]
    pub fn live() -> Arc<Self> {
        Arc::new(Self::with_children(Vec::new(), true))
    }

    fn with_children(children: Vec<Actor>, live: bool) -> Self {
        debug_assert!(
            children.iter().all(Actor::retained_static),
            "retained actor frames cannot contain frame-clock animation"
        );
        Self {
            id: NEXT_RETAINED_FRAME_ID
                .fetch_add(1, Ordering::Relaxed)
                .max(1),
            revision: 0,
            live,
            children,
            moving: Vec::new(),
        }
    }

    /// Rebuilds a live fragment in place. `build` receives the previous children
    /// so it can reuse their storage. They are missing while a capture still
    /// shares the fragment, which then keeps its own copy.
    pub fn refill(frame: &mut Arc<Self>, build: impl FnOnce(&mut Vec<Actor>)) {
        Self::refill_moving(frame, |children, moving| {
            moving.clear();
            build(children);
        });
    }

    /// Rebuilds a live fragment like `refill`. `build` also replaces the indices
    /// of the children that `update_moving` may change. They ascend, and each
    /// names a sprite, text, or mesh.
    pub fn refill_moving(
        frame: &mut Arc<Self>,
        build: impl FnOnce(&mut Vec<Actor>, &mut Vec<u32>),
    ) {
        debug_assert!(frame.live, "static retained frames never change");
        if Arc::get_mut(frame).is_none() {
            *frame = Arc::new(Self {
                children: Vec::new(),
                moving: Vec::new(),
                ..**frame
            });
        }
        let this = Arc::get_mut(frame).expect("the fragment was just made unique");
        this.revision += 1;
        build(&mut this.children, &mut this.moving);
        debug_assert!(
            this.children.iter().enumerate().all(|(index, child)| {
                child.retained_static() || this.moving.contains(&saturating_u32(index))
            }),
            "retained actor frames cannot contain frame-clock animation"
        );
        debug_assert!(
            this.moving.windows(2).all(|pair| pair[0] < pair[1])
                && this.moving.iter().all(|&child| matches!(
                    this.children.get(child as usize),
                    Some(Actor::Sprite { .. } | Actor::Text { .. } | Actor::Mesh { .. })
                )),
            "moving children are ascending leaf actors"
        );
    }

    /// Hands each moving child and its position among them to `update`. The
    /// composer keeps the output of the others.
    pub fn update_moving(frame: &mut Arc<Self>, mut update: impl FnMut(usize, &mut Actor)) {
        if frame.moving.is_empty() {
            return;
        }
        if Arc::get_mut(frame).is_none() {
            // A capture still shares the fragment and keeps the old children.
            *frame = Arc::new(Self {
                children: frame.children.clone(),
                moving: frame.moving.clone(),
                ..**frame
            });
        }
        let Self {
            children, moving, ..
        } = Arc::get_mut(frame).expect("the fragment was just made unique");
        for (position, &child) in moving.iter().enumerate() {
            update(position, &mut children[child as usize]);
        }
    }

    /// The wrapper that draws a fragment in its parent's own space.
    #[inline(always)]
    #[must_use]
    pub fn actor(frame: &Arc<Self>) -> Actor {
        Actor::RetainedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            frame: Arc::clone(frame),
            z: 0,
            tint: [1.0; 4],
            blend: None,
            visible: true,
        }
    }

    #[inline(always)]
    pub(crate) const fn id(&self) -> u64 {
        self.id
    }

    #[inline(always)]
    pub(crate) const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the owner may refill this fragment.
    #[inline(always)]
    #[must_use]
    pub const fn is_live(&self) -> bool {
        self.live
    }

    #[inline(always)]
    #[must_use]
    pub fn children(&self) -> &[Actor] {
        &self.children
    }

    #[inline(always)]
    #[must_use]
    pub fn moving(&self) -> &[u32] {
        &self.moving
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextAttribute {
    pub start: usize,
    pub length: usize,
    pub color: [f32; 4],
    pub vertex_colors: Option<[[f32; 4]; 4]>,
    pub glow: Option<[f32; 4]>,
}

/// Attribute storage for transient text actors.
///
/// Most text has no attributes, while compiled theme text owns an immutable
/// song-lifetime slice. Keeping those cases distinct avoids both an empty
/// `Arc` allocation and a per-frame clone of the compiled slice. Dynamic theme
/// attributes can use an owner-retained `Reusable` vector; the owner must not
/// mutate it while a cloned actor is live. `Owned` is retained for one-off
/// callers and tests that naturally build a `Vec`.
#[derive(Clone, Debug, Default)]
pub enum TextAttributes {
    #[default]
    Empty,
    Owned(Vec<TextAttribute>),
    Shared(Arc<[TextAttribute]>),
    Reusable(Arc<Vec<TextAttribute>>),
    /// Reveal a fraction of the laid-out glyphs of a plain text actor in
    /// reading order. The complete text still determines wrap and alignment.
    GlyphReveal(f32),
}

impl TextAttributes {
    /// The per-character color and glow spans, when present.
    #[inline(always)]
    #[must_use]
    pub fn as_slice(&self) -> &[TextAttribute] {
        match self {
            Self::Empty | Self::GlyphReveal(_) => &[],
            Self::Owned(attributes) => attributes,
            Self::Shared(attributes) => attributes,
            Self::Reusable(attributes) => attributes,
        }
    }

    /// Whether there are no spans or other per-glyph effects.
    #[inline(always)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !matches!(self, Self::GlyphReveal(_)) && self.as_slice().is_empty()
    }

    #[inline]
    pub(crate) fn visible_glyphs(&self, count: usize) -> usize {
        match self {
            Self::GlyphReveal(fraction) => {
                ((fraction.clamp(0.0, 1.0) * count as f32).round() as usize).min(count)
            }
            _ => count,
        }
    }
}

impl From<Vec<TextAttribute>> for TextAttributes {
    fn from(attributes: Vec<TextAttribute>) -> Self {
        if attributes.is_empty() {
            Self::Empty
        } else {
            Self::Owned(attributes)
        }
    }
}

impl From<Arc<[TextAttribute]>> for TextAttributes {
    fn from(attributes: Arc<[TextAttribute]>) -> Self {
        if attributes.is_empty() {
            Self::Empty
        } else {
            Self::Shared(attributes)
        }
    }
}

impl From<Arc<Vec<TextAttribute>>> for TextAttributes {
    fn from(attributes: Arc<Vec<TextAttribute>>) -> Self {
        if attributes.is_empty() {
            Self::Empty
        } else {
            Self::Reusable(attributes)
        }
    }
}

impl std::ops::Deref for TextAttributes {
    type Target = [TextAttribute];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl TextAttribute {
    #[inline(always)]
    #[must_use]
    pub fn colors(self) -> [[f32; 4]; 4] {
        self.vertex_colors.unwrap_or([self.color; 4])
    }
}

#[derive(Clone, Debug)]
pub enum TextContent {
    Static(&'static str),
    Owned(String),
    Shared(Arc<str>),
    /// Long changing text in a replaceable layout slot (0..8). Callers sharing
    /// a slot must not display different values in the same frame.
    Dynamic(Arc<DynamicText>),
    Inline(InlineText),
    /// Short changing text laid out through an independently reusable frame
    /// slot instead of the persistent whole-string layout cache.
    FrameInline {
        text: InlineText,
        slot: u8,
    },
    InlineU16(InlineU16Text),
    /// Heap-free decimal text resolved through a caller-prewarmed dense domain.
    PrewarmedU16 {
        text: InlineU16Text,
        domain: u8,
    },
    InlineU32(InlineU32Text),
    /// Heap-free decimal text resolved through a caller-prewarmed glyph slot.
    PreparedU32 {
        text: InlineU32Text,
        slot: u8,
    },
}

/// The changing text and slot share one allocation so `TextContent` stays compact.
#[derive(Clone, Debug)]
pub struct DynamicText {
    pub text: String,
    pub slot: u8,
}

/// Heap-free UTF-8 text for short, frame-local formatted values.
///
/// The payload stays below `String`'s size so adding this variant does not
/// enlarge [`TextContent`]. Writers fail instead of spilling onto the heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineText {
    bytes: [u8; 14],
    len: u8,
}

#[inline(always)]
const fn decimal_digits(value: u32) -> usize {
    match value {
        0..=9 => 1,
        10..=99 => 2,
        100..=999 => 3,
        1_000..=9_999 => 4,
        10_000..=99_999 => 5,
        100_000..=999_999 => 6,
        1_000_000..=9_999_999 => 7,
        10_000_000..=99_999_999 => 8,
        100_000_000..=999_999_999 => 9,
        _ => 10,
    }
}

impl InlineText {
    pub const CAPACITY: usize = 14;

    #[inline(always)]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: [0; Self::CAPACITY],
            len: 0,
        }
    }

    #[inline(always)]
    #[must_use]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).expect("inline text contains valid UTF-8")
    }

    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    /// Formats text into the fixed payload and fails instead of allocating.
    #[inline]
    #[must_use]
    pub fn format(args: std::fmt::Arguments<'_>) -> Option<Self> {
        let mut text = Self::new();
        std::fmt::write(&mut text, args).ok()?;
        Some(text)
    }

    /// Copies text into the fixed payload and fails instead of allocating.
    #[inline]
    #[must_use]
    pub fn copy_from(value: &str) -> Option<Self> {
        let mut text = Self::new();
        std::fmt::Write::write_str(&mut text, value).ok()?;
        Some(text)
    }

    #[inline(always)]
    pub const fn push_ascii(&mut self, byte: u8) -> bool {
        let index = self.len as usize;
        if !byte.is_ascii() || index == Self::CAPACITY {
            return false;
        }
        self.bytes[index] = byte;
        self.len += 1;
        true
    }

    #[inline]
    pub const fn push_u32(&mut self, mut value: u32) -> bool {
        let digits = decimal_digits(value);
        let start = self.len as usize;
        let end = start + digits;
        if end > Self::CAPACITY {
            return false;
        }
        let mut index = end;
        loop {
            index -= 1;
            self.bytes[index] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                self.len = end as u8;
                return true;
            }
        }
    }

    #[inline]
    pub fn push_i32(&mut self, value: i32) -> bool {
        let negative = value.is_negative();
        let magnitude = value.unsigned_abs();
        if self.len as usize + decimal_digits(magnitude) + usize::from(negative) > Self::CAPACITY {
            return false;
        }
        if negative {
            let inserted = self.push_ascii(b'-');
            debug_assert!(inserted);
        }
        let inserted = self.push_u32(magnitude);
        debug_assert!(inserted);
        true
    }
}

impl Default for InlineText {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Write for InlineText {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        let end = self.len as usize + value.len();
        if end > self.bytes.len() {
            return Err(std::fmt::Error);
        }
        self.bytes[self.len as usize..end].copy_from_slice(value.as_bytes());
        self.len = end as u8;
        Ok(())
    }
}

/// Heap-free decimal text for the full `u16` range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineU16Text {
    bytes: [u8; 5],
    start: u8,
    value: u16,
}

impl InlineU16Text {
    #[inline(always)]
    #[must_use]
    pub const fn new(mut value: u16) -> Self {
        let original = value;
        let mut bytes = [0; 5];
        let mut start = bytes.len();
        loop {
            start -= 1;
            bytes[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        Self {
            bytes,
            start: start as u8,
            value: original,
        }
    }

    #[inline(always)]
    #[must_use]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes())
            .expect("inline u16 text contains only ASCII decimal digits")
    }

    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[self.start as usize..]
    }

    #[inline(always)]
    #[must_use]
    pub const fn value(&self) -> u16 {
        self.value
    }
}

/// Heap-free decimal text for the full `u32` range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineU32Text {
    bytes: [u8; 10],
    start: u8,
}

impl InlineU32Text {
    pub const CAPACITY: usize = 10;

    #[inline(always)]
    #[must_use]
    pub const fn new(mut value: u32) -> Self {
        let mut bytes = [0; Self::CAPACITY];
        let mut start = bytes.len();
        loop {
            start -= 1;
            bytes[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        Self {
            bytes,
            start: start as u8,
        }
    }

    #[inline(always)]
    #[must_use]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes())
            .expect("inline u32 text contains only ASCII decimal digits")
    }

    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[self.start as usize..]
    }
}

impl TextContent {
    #[inline(always)]
    #[must_use]
    pub const fn static_str(value: &'static str) -> Self {
        Self::Static(value)
    }

    #[inline(always)]
    #[must_use]
    pub const fn inline_u16(value: u16) -> Self {
        Self::InlineU16(InlineU16Text::new(value))
    }

    #[inline(always)]
    #[must_use]
    pub const fn prewarmed_u16(value: u16, domain: u8) -> Self {
        Self::PrewarmedU16 {
            text: InlineU16Text::new(value),
            domain,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn inline_u32(value: u32) -> Self {
        Self::InlineU32(InlineU32Text::new(value))
    }

    #[inline(always)]
    #[must_use]
    pub const fn prepared_u32(value: u32, slot: u8) -> Self {
        Self::PreparedU32 {
            text: InlineU32Text::new(value),
            slot,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn frame_inline(value: InlineText) -> Self {
        Self::FrameInline {
            text: value,
            slot: 0,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn frame_inline_slot(value: InlineText, slot: u8) -> Self {
        Self::FrameInline { text: value, slot }
    }

    /// Routes a heap-free numeric payload through one prewarmed frame slot.
    /// Other storage variants retain their original lifetime semantics.
    #[inline]
    #[must_use]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn with_frame_inline_slot(self, slot: u8) -> Self {
        let text =
            match self {
                Self::Inline(text) | Self::FrameInline { text, .. } => text,
                Self::InlineU16(text) => InlineText::copy_from(text.as_str())
                    .expect("a u16 decimal value fits inline text"),
                Self::PrewarmedU16 { text, .. } => InlineText::copy_from(text.as_str())
                    .expect("a u16 decimal value fits inline text"),
                Self::InlineU32(text) => InlineText::copy_from(text.as_str())
                    .expect("a u32 decimal value fits inline text"),
                Self::PreparedU32 { text, .. } => InlineText::copy_from(text.as_str())
                    .expect("a u32 decimal value fits inline text"),
                other => return other,
            };
        Self::frame_inline_slot(text, slot)
    }

    /// Formats a short value directly into the actor without allocating.
    /// Returns `None` when the result exceeds the inline payload.
    #[inline]
    pub fn inline_format(args: std::fmt::Arguments<'_>) -> Option<Self> {
        InlineText::format(args).map(Self::Inline)
    }

    /// Copies short text into the actor without allocating.
    #[inline]
    pub fn inline_str(value: &str) -> Option<Self> {
        InlineText::copy_from(value).map(Self::Inline)
    }

    #[inline(always)]
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Owned(s) => s.as_str(),
            Self::Shared(s) => s.as_ref(),
            Self::Dynamic(text) => text.text.as_str(),
            Self::Inline(s) => s.as_str(),
            Self::FrameInline { text, .. } => text.as_str(),
            Self::InlineU16(s) => s.as_str(),
            Self::PrewarmedU16 { text, .. } => text.as_str(),
            Self::InlineU32(s) => s.as_str(),
            Self::PreparedU32 { text, .. } => text.as_str(),
        }
    }

    /// The text as bytes. Unlike `as_str`, this never checks inline text.
    #[inline(always)]
    #[must_use]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Static(s) => s.as_bytes(),
            Self::Owned(s) => s.as_bytes(),
            Self::Shared(s) => s.as_bytes(),
            Self::Dynamic(text) => text.text.as_bytes(),
            Self::Inline(s) => s.as_bytes(),
            Self::FrameInline { text, .. } => text.as_bytes(),
            Self::InlineU16(s) => s.as_bytes(),
            Self::PrewarmedU16 { text, .. } => text.as_bytes(),
            Self::InlineU32(s) => s.as_bytes(),
            Self::PreparedU32 { text, .. } => text.as_bytes(),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }

    #[inline(always)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }
}

impl Default for TextContent {
    fn default() -> Self {
        Self::Static("")
    }
}

impl AsRef<str> for TextContent {
    #[inline(always)]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::ops::Deref for TextContent {
    type Target = str;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl std::fmt::Display for TextContent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<String> for TextContent {
    fn from(value: String) -> Self {
        Self::Owned(value)
    }
}

impl From<&'static str> for TextContent {
    fn from(value: &'static str) -> Self {
        Self::Static(value)
    }
}

impl From<Arc<str>> for TextContent {
    fn from(value: Arc<str>) -> Self {
        Self::Shared(value)
    }
}

impl From<&Arc<str>> for TextContent {
    fn from(value: &Arc<str>) -> Self {
        Self::Shared(value.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_render_core::BlendMode;
    use std::sync::atomic::AtomicU64;

    fn approx_eq(lhs: f32, rhs: f32) {
        assert!((lhs - rhs).abs() < 1e-6, "expected {rhs}, got {lhs}");
    }

    fn text(color: [f32; 4]) -> Actor {
        Actor::Text {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            local_transform: Matrix4::IDENTITY,
            color,
            stroke_color: None,
            glow: [0.0, 0.0, 0.0, 0.0],
            font: "test",
            content: TextContent::Static("x"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: anim::EffectState::default(),
        }
    }

    #[test]
    fn inline_u16_text_preserves_decimal_display() {
        for value in [0, 7, 42, 250, 500, 8_191, u16::MAX] {
            let text = TextContent::inline_u16(value);
            assert_eq!(text.as_str(), value.to_string());
            let prewarmed = TextContent::prewarmed_u16(value, 3);
            assert_eq!(prewarmed.as_str(), text.as_str());
            assert!(matches!(
                prewarmed,
                TextContent::PrewarmedU16 { text, domain: 3 } if text.value() == value
            ));
        }
    }

    #[test]
    fn inline_u32_text_preserves_decimal_display() {
        for value in [0, 7, 42, 250, 500, 8_191, u32::from(u16::MAX), u32::MAX] {
            let text = TextContent::inline_u32(value);
            assert_eq!(text.as_str(), value.to_string());
            let prepared = TextContent::prepared_u32(value, 9);
            assert_eq!(prepared.as_str(), text.as_str());
            assert!(matches!(prepared, TextContent::PreparedU32 { slot: 9, .. }));
        }
    }

    #[test]
    fn numeric_text_routes_to_requested_frame_slot_without_changing_bytes() {
        for (source, expected) in [
            (TextContent::inline_u16(u16::MAX), "65535"),
            (TextContent::inline_u32(u32::MAX), "4294967295"),
            (
                TextContent::inline_format(format_args!("-12.34ms")).expect("text fits"),
                "-12.34ms",
            ),
        ] {
            let text = source.with_frame_inline_slot(17);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(text, TextContent::FrameInline { slot: 17, .. }));
        }
        assert!(matches!(
            TextContent::Static("--").with_frame_inline_slot(17),
            TextContent::Static("--")
        ));
    }

    #[test]
    fn inline_format_preserves_short_utf8_text_and_rejects_overflow() {
        let text = TextContent::inline_format(format_args!(
            "{hours}:{mins:02}:{secs:02}",
            hours = 2,
            mins = 3,
            secs = 4
        ))
        .expect("short time text fits inline");
        assert_eq!(text.as_str(), "2:03:04");

        let utf8 = TextContent::inline_format(format_args!("sync {symbol}", symbol = '±'))
            .expect("short UTF-8 text fits inline");
        assert_eq!(utf8.as_str(), "sync ±");
        assert!(TextContent::inline_format(format_args!("{}", "x".repeat(15))).is_none());
        assert_eq!(std::mem::size_of::<TextContent>(), 24);
    }

    #[test]
    fn text_content_exposes_its_string_view() {
        let text = TextContent::inline_str("  Medium  ").expect("choice fits inline");
        let borrowed: &str = text.as_ref();

        assert_eq!(borrowed, "  Medium  ");
        assert_eq!(text.trim(), "Medium");
        assert_eq!(text.to_string(), "  Medium  ");
    }

    #[test]
    fn inline_text_writes_numeric_values_without_fmt() {
        let mut text = InlineText::new();
        assert!(text.push_i32(i32::MIN));
        assert!(text.push_ascii(b'/'));
        assert!(text.push_u32(42));

        assert_eq!(text.as_str(), "-2147483648/42");
        assert_eq!(
            std::mem::size_of::<TextContent>(),
            std::mem::size_of::<String>()
        );
    }

    #[test]
    fn shared_actor_frame_scratch_reuses_storage_and_preserves_children() {
        let mut scratch = SharedActorFrameScratch::with_capacity(4);
        let first = scratch
            .refill([2.0, 3.0], |children| {
                children.extend([
                    Actor::CameraPush {
                        view_proj: Matrix4::IDENTITY,
                    },
                    Actor::CameraPop,
                ]);
            })
            .expect("non-empty source");
        drop(first);
        let second = scratch
            .refill([4.0, 5.0], |children| children.push(Actor::CameraPop))
            .expect("non-empty source");

        let [
            Actor::Frame {
                offset, children, ..
            },
        ] = second.as_ref()
        else {
            panic!("scratch should expose one identity frame");
        };
        assert_eq!(*offset, [4.0, 5.0]);
        assert!(matches!(children.as_slice(), [Actor::CameraPop]));
        assert_eq!(scratch.stats().replacements, 0);
        assert_eq!(scratch.stats().growths, 0);
    }

    #[test]
    fn mul_alpha_recurses_through_wrappers() {
        let mut actor = Actor::Frame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            children: vec![Actor::Shadow {
                len: [0.0, 0.0],
                color: [1.0, 1.0, 1.0, 0.8],
                child: Box::new(text([1.0, 1.0, 1.0, 0.6])),
            }],
            background: Some(Background::Color([0.0, 0.0, 0.0, 0.4])),
            z: 0,
        };

        actor.mul_alpha(0.5);

        let Actor::Frame {
            background: Some(Background::Color(bg)),
            children,
            ..
        } = actor
        else {
            panic!("expected frame actor");
        };
        approx_eq(bg[3], 0.2);

        let Actor::Shadow { color, child, .. } = &children[0] else {
            panic!("expected shadow child");
        };
        approx_eq(color[3], 0.4);

        let Actor::Text { color, .. } = child.as_ref() else {
            panic!("expected text child");
        };
        approx_eq(color[3], 0.3);
    }

    #[test]
    fn mul_alpha_shares_mesh_vertices_and_modulates_tint() {
        let original: Arc<[MeshVertex]> = Arc::from(vec![MeshVertex {
            pos: [4.0, 8.0],
            color: [1.0, 1.0, 1.0, 0.8],
        }]);
        let mut actor = Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [1.0, 1.0, 1.0, 0.8],
            vertices: Arc::clone(&original),
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };

        actor.mul_alpha(0.25);

        approx_eq(original[0].color[3], 0.8);

        let Actor::Mesh { tint, vertices, .. } = actor else {
            panic!("expected mesh actor");
        };
        assert!(Arc::ptr_eq(&vertices, &original));
        approx_eq(tint[3], 0.2);
    }

    #[test]
    fn actor_tree_stats_counts_nested_actors() {
        let actors = vec![
            Actor::Frame {
                align: [0.0, 0.0],
                offset: [0.0, 0.0],
                size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
                children: vec![Actor::Shadow {
                    len: [0.0, 0.0],
                    color: [0.0, 0.0, 0.0, 0.5],
                    child: Box::new(text([1.0, 1.0, 1.0, 1.0])),
                }],
                background: None,
                z: 0,
            },
            Actor::CameraPush {
                view_proj: Matrix4::IDENTITY,
            },
        ];

        let stats = actor_tree_stats(&actors);

        assert_eq!(stats.total, 4);
        assert_eq!(stats.frames, 1);
        assert_eq!(stats.shadows, 1);
        assert_eq!(stats.texts, 1);
        assert_eq!(stats.text_chars, 1);
        assert_eq!(stats.cameras, 1);
    }

    #[test]
    fn actor_resource_arena_owns_texture_once() {
        let key: Arc<str> = Arc::from("noteskin/tap");
        let cached = AtomicU64::new(0);
        let arena = ActorResourceArena::new(4);

        let first = arena.texture_source(&key, 17, 3, &cached);
        let second = arena.texture_source(&key, 17, 3, &cached);
        assert_eq!(arena.stats().texture_hits, 0);
        arena.begin_hit_stats(true);
        let third = arena.texture_source(&key, 17, 3, &cached);

        let (
            SpriteSource::ArenaTextureHandle { id: first_id, .. },
            SpriteSource::ArenaTextureHandle { id: second_id, .. },
        ) = (first, second)
        else {
            panic!("warmed texture sources should use arena IDs");
        };
        let SpriteSource::ArenaTextureHandle { id: third_id, .. } = third else {
            panic!("warmed texture sources should use arena IDs");
        };
        assert_eq!(first_id, second_id);
        assert_eq!(first_id, third_id);
        assert_eq!(Arc::strong_count(&key), 2);
        assert_eq!(
            arena.texture_keys()[first_id.0 as usize].as_ref(),
            key.as_ref()
        );
        assert_eq!(
            arena.stats(),
            ActorResourceStats {
                texture_hits: 1,
                texture_misses: 1,
                texture_saturated: 0,
                textures: 1,
            }
        );
    }

    #[test]
    fn actor_resource_arena_saturates_without_eviction() {
        let key: Arc<str> = Arc::from("noteskin/tap");
        let cached = AtomicU64::new(0);
        let arena = ActorResourceArena::new(0);

        let source = arena.texture_source(&key, 17, 3, &cached);

        assert!(matches!(source, SpriteSource::TextureHandle { .. }));
        assert_eq!(Arc::strong_count(&key), 2);
        assert_eq!(arena.stats().texture_saturated, 1);
        assert_eq!(arena.stats().textures, 0);
    }

    #[test]
    fn actor_resource_arena_saturates_new_keys_after_growth_lock() {
        let first_key: Arc<str> = Arc::from("noteskin/tap");
        let second_key: Arc<str> = Arc::from("noteskin/mine");
        let first_cached = AtomicU64::new(0);
        let second_cached = AtomicU64::new(0);
        let arena = ActorResourceArena::new(4);
        let _ = arena.texture_source(&first_key, 17, 3, &first_cached);
        arena.lock_growth();

        let source = arena.texture_source(&second_key, 18, 3, &second_cached);

        assert!(matches!(source, SpriteSource::TextureHandle { .. }));
        assert_eq!(arena.stats().textures, 1);
        assert_eq!(arena.stats().texture_saturated, 1);
    }

    #[test]
    fn cached_texture_id_rebinds_to_new_arena() {
        let key: Arc<str> = Arc::from("noteskin/tap");
        let cached = AtomicU64::new(0);
        let first_arena = ActorResourceArena::new(1);
        let second_arena = ActorResourceArena::new(1);

        let _ = first_arena.texture_source(&key, 17, 3, &cached);
        let source = second_arena.texture_source(&key, 17, 3, &cached);

        assert!(matches!(source, SpriteSource::ArenaTextureHandle { .. }));
        assert_eq!(first_arena.stats().texture_misses, 1);
        assert_eq!(second_arena.stats().texture_misses, 1);
    }
}
