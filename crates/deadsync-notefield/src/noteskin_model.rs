use crate::draw_list::push_draw;
use crate::note_animation::NoteAnimationSamples;
use crate::note_layers::NoteLayerPlan;
use crate::notes::LaneWindowCursor;
use deadlib_math::Fma;
use deadlib_math::{Mat4 as Matrix4, Vec3 as Vector3, Vec4};
use deadlib_present::actors::{
    Actor, ActorMeshId, ActorResourceArena, ActorTextureId, FlatDraw, FlatMeshVertices,
    FlatTexturedMesh, MeshEnvironment, MeshSphereMap, MeshTexture, SizeSpec,
};
use deadlib_present::compose::flat_mesh_supports_affine_placement;
use deadlib_present::texture::TextureContext;
use deadlib_render_core::{
    BlendMode, CullMode, INVALID_TEXTURE_HANDLE, TMeshCacheKey, TextureHandle, TexturedMeshVertex,
};
use deadsync_core::input::MAX_COLS;
use deadsync_noteskin::{
    ModelDrawState, ModelMesh, ModelTweenCursor, NoteskinRuntime, NoteskinSlot,
    model_vertex_for_sprite,
};
use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::sync::Arc;

const MIN_SLOT_LOOKUP_SIZE: usize = 2;

// Empty cached meshes share their immutable output header.
static EMPTY_MODEL_GEOMETRY: std::sync::LazyLock<Arc<[TexturedMeshVertex]>> =
    std::sync::LazyLock::new(|| Arc::from([]));

#[derive(Clone, Copy, Default)]
struct SlotLookup {
    stable_id: u64,
    slot_index: usize,
}

/// Dense index valid for the cache that warmed the stage's noteskins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotCacheIndex(NonZeroUsize);

impl SlotCacheIndex {
    fn new(index: usize) -> Self {
        Self(NonZeroUsize::new(index + 1).expect("one-based noteskin slot index"))
    }

    fn get(self) -> usize {
        self.0.get() - 1
    }
}

struct SlotFrameState {
    geometry: Option<RetainedModelGeometry>,
    draw: ModelDrawState,
    fixed_draw: bool,
    draw_time: u32,
    draw_beat: u32,
    draw_frame: u64,
    tween_cursor: ModelTweenCursor,
}

struct RetainedModelGeometry {
    key: TMeshCacheKey,
    vertices: Arc<[TexturedMeshVertex]>,
    flat_draw_index: usize,
    note_base_size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FlatModelTransformKey {
    height: u32,
    rotation_deg: u32,
    // A warmed, unmodified pose is constant for this model's cache entry.
    pose: Option<FlatModelPoseKey>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FlatModelPoseKey {
    pos: [u32; 3],
    rot: [u32; 3],
    zoom: [u32; 3],
    vert_align: u32,
}

#[derive(Clone, Copy)]
struct FlatModelProperties {
    model_height: f32,
    depth: bool,
    cull_mode: CullMode,
    has_environment: bool,
}

impl FlatModelProperties {
    fn new<S: NoteskinSlot>(slot: &S, model_height: f32) -> Self {
        // Native Models test and write depth. Sprite masks compiled to mesh
        // geometry retain sprite behavior, independently of face culling.
        Self {
            model_height,
            depth: !slot.model_is_sprite_mesh(),
            cull_mode: if slot.model_cull_back() {
                CullMode::Back
            } else {
                CullMode::None
            },
            has_environment: slot.model_texture_mode() != 0,
        }
    }
}

#[derive(Clone, Copy)]
struct ArenaMeshBinding {
    arena_id: u32,
    mesh_id: ActorMeshId,
    len: u32,
}

#[derive(Clone, Copy)]
struct ArenaTextureBinding {
    arena_id: u32,
    texture_id: ActorTextureId,
    generation: u64,
    handle: TextureHandle,
}

#[derive(Clone)]
struct FlatModelMaterial {
    diffuse: Arc<str>,
    has_environment: bool,
    additive: Option<(Arc<str>, [f32; 4])>,
}

impl FlatModelMaterial {
    fn sample<S: NoteskinSlot>(slot: &S, seconds: f32) -> Self {
        let has_environment = slot.model_texture_mode() != 0;
        Self {
            diffuse: slot.model_texture_at(seconds),
            has_environment,
            additive: has_environment
                .then(|| slot.model_additive(seconds))
                .flatten(),
        }
    }
}

struct PlainModelNoteTemplate {
    scale: u32,
    transform: (Matrix4, bool),
    offset: [f32; 2],
    tint: [f32; 4],
    blend: BlendMode,
}

/// Independent single-entry caches let static poses survive an animated
/// material clock, and let moving poses reuse the same texture selection.
struct FlatModelDrawState {
    properties: FlatModelProperties,
    transform: Option<(FlatModelTransformKey, (Matrix4, bool))>,
    material: Option<(u32, FlatModelMaterial)>,
    plain_note: Option<PlainModelNoteTemplate>,
    arena_mesh: Option<ArenaMeshBinding>,
    /// Static diffuse key when the slot's model texture never varies with time.
    static_diffuse_key: Option<Arc<str>>,
    static_diffuse_arena: Option<ArenaTextureBinding>,
}

impl FlatModelDrawState {
    #[inline]
    fn transform(
        &mut self,
        size: [f32; 2],
        rotation_deg: f32,
        draw: ModelDrawState,
        fixed_pose: bool,
    ) -> (Matrix4, bool) {
        let key = FlatModelTransformKey {
            height: size[1].to_bits(),
            rotation_deg: rotation_deg.to_bits(),
            pose: (!fixed_pose).then(|| FlatModelPoseKey {
                pos: draw.pos.map(f32::to_bits),
                rot: draw.rot.map(f32::to_bits),
                zoom: draw.zoom.map(f32::to_bits),
                vert_align: draw.vert_align.to_bits(),
            }),
        };
        if let Some((cached_key, matrix)) = self.transform
            && cached_key == key
        {
            return matrix;
        }
        let matrix = flat_model_transform(self.properties.model_height, size, rotation_deg, draw);
        let placement = (matrix, fixed_pose && flat_mesh_supports_affine_placement(&matrix));
        self.transform = Some((key, placement));
        placement
    }

    #[inline]
    fn material<S: NoteskinSlot>(&mut self, slot: &S, seconds: f32) -> &FlatModelMaterial {
        let clock = seconds.to_bits();
        if !self
            .material
            .as_ref()
            .is_some_and(|(cached_clock, _)| *cached_clock == clock)
        {
            let sample = FlatModelMaterial::sample(slot, seconds);
            self.material = Some((clock, sample));
        }
        &self.material.as_ref().expect("sampled model material").1
    }

    #[cold]
    fn prepare_plain_note<S: NoteskinSlot>(
        &mut self,
        slot: &S,
        geometry: &RetainedModelGeometry,
        draw: ModelDrawState,
        scale: f32,
    ) -> Option<()> {
        let size = scaled_note_layer_size(geometry.note_base_size, scale, draw)?;
        let rotation = -slot.sprite_def().rotation_deg as f32 + 0.0;
        let transform = self.transform(size, rotation, draw, true);
        let local_offset = [draw.pos[0] * scale, draw.pos[1] * scale];
        let color = model_tint([1.0; 4], draw);
        let tint =
            deadsync_noteskin::model_unlit_color(slot.model()?.material, model_tint(color, draw));
        self.plain_note = Some(PlainModelNoteTemplate {
            scale: scale.to_bits(),
            transform,
            offset: rotated_model_note_offset(local_offset, slot.base_rot_sin_cos()),
            tint,
            blend: model_blend(draw, BlendMode::Alpha),
        });
        Some(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelMeshCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub saturated_misses: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoteskinFrameCacheStats {
    pub hits: u64,
    pub evaluations: u64,
    pub unregistered_misses: u64,
    pub saturated_misses: u64,
}

/// Per-player notefield model geometry and draw cache.
///
/// Owner: the stage, with one cache per active player notefield.
/// Threading: single game/render frame path; callers hold it behind `RefCell`.
/// Lifetime: gameplay screen/session, cleared or rebuilt at song transitions.
/// Capacity: caller-sized dense slot states and a lookup table kept at or below
/// 50% load. Before sealing, both grow when the initial estimate is too small.
/// Warmup: stage preparation registers every noteskin slot and then seals
/// growth before live play. It supplies the exact unique slot count so normal
/// prewarming does not reallocate or rehash.
/// Flat draws retain one exact transform and one material sample per model.
/// Fixed draws share their warmed pose across frames with a live texture clock.
/// Miss: before sealing, registers the slot and prebuilds model geometry. A
/// sealed draw miss evaluates directly and is instrumented without retaining
/// state; the existing actor fallback may rebuild geometry to preserve output.
/// Eviction: none during gameplay. After sealing, unknown slots count a
/// `saturated_misses` event instead of growing or pruning.
/// Destruction: entries drop with the gameplay screen or explicit cache clear.
/// Instrumentation: misses and saturation are always collected to diagnose
/// failed prewarming. Geometry hits, frame hits, and draw evaluations are
/// opt-in so ordinary frames do not write diagnostic metadata.
/// Worst-case registered-slot frame cost: one draw evaluation per unique
/// `(slot, time, beat)` tuple; no allocation, pruning, or geometry conversion.
/// A sealed unregistered model is a counted prewarm failure and retains the
/// legacy conversion fallback for visual correctness.
/// Identity invariant: stable IDs are unique within the noteskin runtime.
pub struct ModelMeshCache {
    slots: Vec<SlotFrameState>,
    flat_model_draws: Vec<FlatModelDrawState>,
    lookup: Box<[SlotLookup]>,
    frame: u64,
    sealed: bool,
    collect_hit_stats: bool,
    stats: ModelMeshCacheStats,
    frame_stats: NoteskinFrameCacheStats,
    pub(crate) note_animation: NoteAnimationSamples,
    note_layer_plans: Vec<(usize, Arc<NoteLayerPlan>)>,
    note_window_cursors: [LaneWindowCursor; MAX_COLS],
    hold_window_cursors: [LaneWindowCursor; MAX_COLS],
    frame_has_environment: bool,
    bound_arena_id: u32,
    bound_texture_generation: u64,
    frame_use_arena: bool,
    frame_collect_arena_hits: bool,
    frame_arena_texture_hits: u32,
}

impl Default for ModelMeshCache {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl ModelMeshCache {
    /// Register every slot in the selected noteskins without growing the cache
    /// during warmup or playback.
    pub fn for_noteskins<S: NoteskinSlot>(skins: [Option<&NoteskinRuntime<S>>; 4]) -> Self {
        let (capacity, models) = {
            let mut stable_ids = HashSet::new();
            let mut models = 0;
            for skin in skins.into_iter().flatten() {
                skin.for_each_slot(|slot| {
                    if stable_ids.insert(slot.stable_id()) && slot.model().is_some() {
                        models += 1;
                    }
                });
            }
            (stable_ids.len(), models)
        };
        let mut cache = Self::with_capacity(capacity);
        cache.flat_model_draws.reserve_exact(models);
        cache.note_animation = NoteAnimationSamples::new();
        for skin in skins.into_iter().flatten() {
            let id = std::ptr::from_ref(skin) as usize;
            if cache.note_layer_plans.iter().any(|(known, _)| *known == id) {
                continue;
            }
            skin.for_each_slot(|slot| {
                let retained = cache.prewarm_slot(slot);
                debug_assert!(retained, "noteskin slot was lost during prewarming");
            });
            let plan = NoteLayerPlan::new(skin, |slot| cache.slot_cache_index(slot));
            cache.note_layer_plans.push((id, Arc::new(plan)));
        }
        cache.seal();
        cache.reset_stats();
        cache
    }

    #[inline(always)]
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: Vec::with_capacity(capacity),
            flat_model_draws: Vec::new(),
            lookup: vec![SlotLookup::default(); lookup_size_for_slots(capacity)].into_boxed_slice(),
            frame: 1,
            sealed: false,
            collect_hit_stats: false,
            stats: ModelMeshCacheStats::default(),
            frame_stats: NoteskinFrameCacheStats::default(),
            note_animation: NoteAnimationSamples::default(),
            note_layer_plans: Vec::new(),
            note_window_cursors: [LaneWindowCursor::default(); MAX_COLS],
            hold_window_cursors: [LaneWindowCursor::default(); MAX_COLS],
            frame_has_environment: false,
            bound_arena_id: 0,
            bound_texture_generation: 0,
            frame_use_arena: false,
            frame_collect_arena_hits: false,
            frame_arena_texture_hits: 0,
        }
    }

    /// Intern all warmed model geometries and static diffuse textures in `arena`
    /// before growth is locked, so live frames emit zero-`Arc` arena references.
    pub fn prewarm_actor_resources(&mut self, arena: &ActorResourceArena) {
        let arena_id = arena.id();
        for slot in &self.slots {
            let Some(geometry) = slot.geometry.as_ref() else {
                continue;
            };
            let state = &mut self.flat_model_draws[geometry.flat_draw_index];
            if let Ok(len) = u32::try_from(geometry.vertices.len())
                && let Some(mesh_id) = arena.intern_mesh(&geometry.vertices)
            {
                state.arena_mesh = Some(ArenaMeshBinding {
                    arena_id,
                    mesh_id,
                    len,
                });
            }
            if let Some(key) = state.static_diffuse_key.as_ref()
                && let Some(texture_id) = arena.intern_texture(key)
            {
                state.static_diffuse_arena = Some(ArenaTextureBinding {
                    arena_id,
                    texture_id,
                    generation: 0,
                    handle: INVALID_TEXTURE_HANDLE,
                });
            }
        }
    }

    /// Bind this frame's arena and texture registry generation. Rebinds model
    /// handles only when the arena or texture registry generation changes.
    #[inline(always)]
    pub(crate) fn bind_frame_resources(
        &mut self,
        arena: &ActorResourceArena,
        textures: &dyn TextureContext,
        allow_arena: bool,
    ) {
        self.frame_use_arena = allow_arena;
        self.frame_collect_arena_hits = allow_arena && arena.collecting_hit_stats();
        self.frame_arena_texture_hits = 0;
        if !allow_arena {
            return;
        }
        let arena_id = arena.id();
        let generation = textures.texture_registry_generation();
        if self.bound_arena_id == arena_id && self.bound_texture_generation == generation {
            return;
        }
        self.rebind_frame_resources(arena, textures, arena_id, generation);
    }

    #[cold]
    #[inline(never)]
    fn rebind_frame_resources(
        &mut self,
        arena: &ActorResourceArena,
        textures: &dyn TextureContext,
        arena_id: u32,
        generation: u64,
    ) {
        for slot in &self.slots {
            let Some(geometry) = slot.geometry.as_ref() else {
                continue;
            };
            let state = &mut self.flat_model_draws[geometry.flat_draw_index];
            if !state
                .arena_mesh
                .is_some_and(|binding| binding.arena_id == arena_id)
                && let Ok(len) = u32::try_from(geometry.vertices.len())
            {
                state.arena_mesh = arena.intern_mesh(&geometry.vertices).map(|mesh_id| {
                    ArenaMeshBinding {
                        arena_id,
                        mesh_id,
                        len,
                    }
                });
            }
            if let Some(key) = state.static_diffuse_key.as_ref() {
                let texture_id = if let Some(binding) = state.static_diffuse_arena
                    && binding.arena_id == arena_id
                {
                    Some(binding.texture_id)
                } else {
                    arena.intern_texture(key)
                };
                state.static_diffuse_arena = texture_id.map(|texture_id| ArenaTextureBinding {
                    arena_id,
                    texture_id,
                    generation,
                    handle: textures.texture_handle(key),
                });
            }
        }
        self.bound_arena_id = arena_id;
        self.bound_texture_generation = generation;
    }

    #[inline(always)]
    pub(crate) fn unbind_frame_resources(&mut self) -> u32 {
        self.frame_use_arena = false;
        self.frame_collect_arena_hits = false;
        std::mem::take(&mut self.frame_arena_texture_hits)
    }

    pub(crate) fn note_layer_plan<S>(&self, skin: &NoteskinRuntime<S>) -> Option<Arc<NoteLayerPlan>> {
        // Stage noteskins are immutable and retained by the caller alongside
        // this cache. A different runtime takes the direct resolution path.
        let id = std::ptr::from_ref(skin) as usize;
        self.note_layer_plans
            .iter()
            .find_map(|(known, plan)| (*known == id).then(|| Arc::clone(plan)))
    }

    #[inline(always)]
    #[must_use]
    pub const fn stats(&self) -> ModelMeshCacheStats {
        self.stats
    }

    #[inline(always)]
    pub fn reset_stats(&mut self) {
        self.stats = ModelMeshCacheStats::default();
        self.frame_stats = NoteskinFrameCacheStats::default();
    }

    /// Start or stop optional hit/evaluation collection and reset those counters.
    #[inline(always)]
    pub const fn begin_hit_stats(&mut self, enabled: bool) {
        self.collect_hit_stats = enabled;
        self.stats.hits = 0;
        self.frame_stats.hits = 0;
        self.frame_stats.evaluations = 0;
    }

    #[inline(always)]
    #[must_use]
    pub const fn frame_stats(&self) -> NoteskinFrameCacheStats {
        self.frame_stats
    }

    #[inline(always)]
    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1).max(1);
        self.note_animation.begin_frame();
        self.frame_has_environment = false;
    }

    #[inline(always)]
    pub(crate) const fn frame_has_environment(&self) -> bool {
        self.frame_has_environment
    }

    #[inline(always)]
    pub(crate) const fn note_window_cursor(&mut self, lane: usize) -> &mut LaneWindowCursor {
        &mut self.note_window_cursors[lane]
    }

    #[inline(always)]
    pub(crate) const fn hold_window_cursor(&mut self, lane: usize) -> &mut LaneWindowCursor {
        &mut self.hold_window_cursors[lane]
    }

    #[inline(always)]
    pub const fn seal(&mut self) {
        self.sealed = true;
    }

    #[inline(always)]
    pub fn prewarm_slot<S: NoteskinSlot>(&mut self, slot: &S) -> bool {
        if slot.model().is_some() {
            let _ = self.model_geometry(slot);
        } else {
            let _ = self.ensure_slot(slot);
        }
        if let Some(index) = self.find_slot(slot.stable_id()) {
            if let Some(draw) = slot.fixed_model_draw() {
                self.slots[index].draw = draw;
                self.slots[index].fixed_draw = true;
            }
            true
        } else {
            self.frame_stats.saturated_misses = self.frame_stats.saturated_misses.saturating_add(1);
            false
        }
    }

    #[inline(always)]
    pub fn draw_at<S: NoteskinSlot>(&mut self, slot: &S, time: f32, beat: f32) -> ModelDrawState {
        self.sample_slot(slot, None, time, beat).0
    }

    pub(crate) fn slot_cache_index<S: NoteskinSlot>(&self, slot: &S) -> Option<SlotCacheIndex> {
        self.find_slot(slot.stable_id()).map(SlotCacheIndex::new)
    }

    /// Sample a bound slot directly. Return the resolved index so a caller
    /// without a stage binding can still reuse this lookup when drawing it.
    #[inline(always)]
    pub(crate) fn sample_slot<S: NoteskinSlot>(
        &mut self,
        slot: &S,
        binding: Option<SlotCacheIndex>,
        time: f32,
        beat: f32,
    ) -> (ModelDrawState, Option<SlotCacheIndex>) {
        let index = binding.or_else(|| self.ensure_slot(slot).map(SlotCacheIndex::new));
        let Some(bound) = index else {
            self.frame_stats.unregistered_misses =
                self.frame_stats.unregistered_misses.saturating_add(1);
            self.frame_stats.saturated_misses = self.frame_stats.saturated_misses.saturating_add(1);
            return (slot.model_draw_at(time, beat), None);
        };
        let state = &mut self.slots[bound.get()];
        if state.fixed_draw {
            if self.collect_hit_stats {
                self.frame_stats.hits = self.frame_stats.hits.saturating_add(1);
            }
            return (
                ModelDrawState {
                    texture_seconds: time,
                    ..state.draw
                },
                index,
            );
        }
        if state.draw_frame == self.frame
            && state.draw_time == time.to_bits()
            && state.draw_beat == beat.to_bits()
        {
            if self.collect_hit_stats {
                self.frame_stats.hits = self.frame_stats.hits.saturating_add(1);
            }
            return (state.draw, index);
        }
        let draw = slot.model_draw_at_cursor(time, beat, &mut state.tween_cursor);
        state.draw = draw;
        state.draw_time = time.to_bits();
        state.draw_beat = beat.to_bits();
        state.draw_frame = self.frame;
        if self.collect_hit_stats {
            self.frame_stats.evaluations = self.frame_stats.evaluations.saturating_add(1);
        }
        (draw, index)
    }

    #[inline]
    pub(crate) fn note_layer_geometry<S: NoteskinSlot>(
        &self,
        slot: &S,
        binding: Option<SlotCacheIndex>,
    ) -> ([f32; 2], bool) {
        if let Some(geometry) = binding.and_then(|index| self.slots[index.get()].geometry.as_ref())
        {
            return (geometry.note_base_size, true);
        }
        if let Some(model) = slot.model() {
            (note_base_size(slot, model.size()), true)
        } else {
            (slot.logical_size(), false)
        }
    }

    /// Return the slot's retained geometry and stable renderer cache key.
    /// Callers should register known slots before sealing the song cache.
    #[inline(always)]
    pub fn model_geometry<S: NoteskinSlot>(
        &mut self,
        slot: &S,
    ) -> Option<(TMeshCacheKey, Arc<[TexturedMeshVertex]>)> {
        slot.model()?;
        let (key, vertices, _) = self.get_or_insert_with(slot, || build_model_geometry(slot));
        Some((key, vertices))
    }

    #[inline(always)]
    fn get_or_insert_with<S, F>(
        &mut self,
        slot: &S,
        build: F,
    ) -> (TMeshCacheKey, Arc<[TexturedMeshVertex]>, Option<usize>)
    where
        S: NoteskinSlot,
        F: FnOnce() -> Arc<[TexturedMeshVertex]>,
    {
        let stable_id = slot.stable_id();
        if let Some(index) = self.find_slot(stable_id)
            && let Some(geometry) = self.retained_geometry(index)
        {
            return geometry;
        }
        let geom_cache_key = hashed_model_cache_key(stable_id);
        self.stats.misses = self.stats.misses.saturating_add(1);
        let vertices = build();
        let flat_draw_index = self
            .register_slot(slot, Some((geom_cache_key, vertices.clone())))
            .and_then(|index| self.slots[index].geometry.as_ref())
            .map(|geometry| geometry.flat_draw_index);
        if flat_draw_index.is_none() {
            self.stats.saturated_misses = self.stats.saturated_misses.saturating_add(1);
        }
        (geom_cache_key, vertices, flat_draw_index)
    }

    #[inline(always)]
    fn retained_geometry(
        &mut self,
        index: usize,
    ) -> Option<(TMeshCacheKey, Arc<[TexturedMeshVertex]>, Option<usize>)> {
        let geometry = self.slots[index].geometry.as_ref()?;
        if self.collect_hit_stats {
            self.stats.hits = self.stats.hits.saturating_add(1);
        }
        Some((geometry.key, Arc::clone(&geometry.vertices), Some(geometry.flat_draw_index)))
    }

    #[inline(always)]
    fn ensure_slot<S: NoteskinSlot>(&mut self, slot: &S) -> Option<usize> {
        if let Some(index) = self.find_slot(slot.stable_id()) {
            return Some(index);
        }
        if self.sealed {
            return None;
        }
        let geometry = slot.model().map(|_| {
            (
                hashed_model_cache_key(slot.stable_id()),
                build_model_geometry(slot),
            )
        });
        if geometry.is_some() {
            self.stats.misses = self.stats.misses.saturating_add(1);
        }
        self.register_slot(slot, geometry)
    }

    fn register_slot<S: NoteskinSlot>(
        &mut self,
        slot: &S,
        geometry: Option<(TMeshCacheKey, Arc<[TexturedMeshVertex]>)>,
    ) -> Option<usize> {
        let stable_id = slot.stable_id();
        if let Some(index) = self.find_slot(stable_id) {
            if self.slots[index].geometry.is_none()
                && let Some((key, vertices)) = geometry
            {
                self.slots[index].geometry = Some(self.retain_model_geometry(slot, key, vertices));
            }
            return Some(index);
        }
        if self.sealed {
            return None;
        }
        self.ensure_lookup_capacity(self.slots.len() + 1);
        let index = self.slots.len();
        let geometry =
            geometry.map(|(key, vertices)| self.retain_model_geometry(slot, key, vertices));
        self.slots.push(SlotFrameState {
            geometry,
            draw: ModelDrawState::default(),
            fixed_draw: false,
            draw_time: 0,
            draw_beat: 0,
            draw_frame: 0,
            tween_cursor: ModelTweenCursor::default(),
        });
        insert_lookup_entry(
            &mut self.lookup,
            SlotLookup {
                stable_id,
                slot_index: index,
            },
        );
        Some(index)
    }

    fn retain_model_geometry<S: NoteskinSlot>(
        &mut self,
        slot: &S,
        key: TMeshCacheKey,
        vertices: Arc<[TexturedMeshVertex]>,
    ) -> RetainedModelGeometry {
        let model_size = slot.model().expect("retained noteskin model").size();
        let flat_draw_index = self.flat_model_draws.len();
        let model_keys = slot.model_texture_keys();
        let static_diffuse_key = if model_keys.is_empty() {
            Some(slot.texture_key_shared())
        } else if model_keys.len() == 1
            && (slot.frame_count() <= 1 || Arc::ptr_eq(&model_keys[0], &slot.texture_key_shared()))
        {
            Some(Arc::clone(&model_keys[0]))
        } else {
            None
        };
        self.flat_model_draws.push(FlatModelDrawState {
            properties: FlatModelProperties::new(slot, model_size[1]),
            transform: None,
            material: None,
            plain_note: None,
            arena_mesh: None,
            static_diffuse_key,
            static_diffuse_arena: None,
        });
        RetainedModelGeometry {
            key,
            vertices,
            flat_draw_index,
            note_base_size: note_base_size(slot, model_size),
        }
    }

    fn ensure_lookup_capacity(&mut self, slot_count: usize) {
        let lookup_size = lookup_size_for_slots(slot_count);
        if lookup_size <= self.lookup.len() {
            return;
        }

        let mut lookup = vec![SlotLookup::default(); lookup_size].into_boxed_slice();
        for entry in self.lookup.iter().copied() {
            if entry.stable_id != 0 {
                insert_lookup_entry(&mut lookup, entry);
            }
        }
        self.lookup = lookup;
    }

    #[inline(always)]
    fn find_slot(&self, stable_id: u64) -> Option<usize> {
        let lookup_mask = self.lookup.len() - 1;
        let mut cell = slot_lookup_start(stable_id, lookup_mask);
        loop {
            let entry = self.lookup[cell];
            if entry.stable_id == stable_id {
                return Some(entry.slot_index);
            }
            if entry.stable_id == 0 {
                return None;
            }
            cell = (cell + 1) & lookup_mask;
        }
    }
}

fn lookup_size_for_slots(slot_count: usize) -> usize {
    slot_count
        .checked_mul(2)
        .expect("noteskin slot cache capacity overflow")
        .max(MIN_SLOT_LOOKUP_SIZE)
        .checked_next_power_of_two()
        .expect("noteskin slot lookup capacity overflow")
}

const fn insert_lookup_entry(lookup: &mut [SlotLookup], entry: SlotLookup) {
    let lookup_mask = lookup.len() - 1;
    let mut cell = slot_lookup_start(entry.stable_id, lookup_mask);
    loop {
        if lookup[cell].stable_id == 0 {
            lookup[cell] = entry;
            return;
        }
        cell = (cell + 1) & lookup_mask;
    }
}

#[inline]
fn note_base_size<S: NoteskinSlot>(slot: &S, model_size: [f32; 2]) -> [f32; 2] {
    if model_size[0] > f32::EPSILON && model_size[1] > f32::EPSILON {
        model_size
    } else {
        slot.logical_size()
    }
}

#[inline(always)]
const fn slot_lookup_start(stable_id: u64, lookup_mask: usize) -> usize {
    let mixed = stable_id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed ^ (mixed >> 32)) as usize) & lookup_mask
}

#[inline(always)]
fn hashed_model_cache_key(stable_id: u64) -> TMeshCacheKey {
    let mixed = stable_id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (mixed ^ (mixed >> 32)).max(1)
}

#[inline(always)]
fn build_model_geometry<S: NoteskinSlot>(slot: &S) -> Arc<[TexturedMeshVertex]> {
    let model = slot
        .model()
        .expect("model geometry requested for non-model noteskin slot");
    if model.vertices.is_empty() {
        return Arc::clone(&EMPTY_MODEL_GEOMETRY);
    }
    let texture_mode = f32::from(slot.model_texture_mode());
    let def = slot.sprite_def();
    model
        .vertices
        .iter()
        .copied()
        .map(|vertex| {
            let vertex = model_vertex_for_sprite(def, vertex);
            TexturedMeshVertex {
                normal: [
                    vertex.normal[0],
                    vertex.normal[1],
                    vertex.normal[2],
                    texture_mode,
                ],
                pos: vertex.pos,
                uv: vertex.uv,
                color: [1.0; 4],
                tex_matrix_scale: vertex.tex_matrix_scale,
            }
        })
        .collect()
}

#[inline(always)]
pub(crate) fn model_tint(color: [f32; 4], draw: ModelDrawState) -> [f32; 4] {
    [
        color[0] * draw.tint[0],
        color[1] * draw.tint[1],
        color[2] * draw.tint[2],
        color[3] * draw.tint[3],
    ]
}

#[inline]
pub(crate) fn scaled_note_layer_size(
    base_size: [f32; 2],
    scale: f32,
    draw: ModelDrawState,
) -> Option<[f32; 2]> {
    let base_size = base_size.map(|size| size * scale);
    let size = [
        base_size[0] * draw.zoom[0].max(0.0),
        base_size[1] * draw.zoom[1].max(0.0),
    ];
    (size[0].is_finite()
        && size[1].is_finite()
        && size[0].abs() > f32::EPSILON
        && size[1].abs() > f32::EPSILON)
        .then_some(size)
}

#[inline]
pub(crate) fn rotated_model_note_offset([x, y]: [f32; 2], [sin_r, cos_r]: [f32; 2]) -> [f32; 2] {
    [y.fma(-sin_r, x * cos_r), y.fma(cos_r, x * sin_r)]
}

#[inline(always)]
const fn model_blend(draw: ModelDrawState, blend: BlendMode) -> BlendMode {
    if draw.blend_add {
        BlendMode::Add
    } else {
        blend
    }
}

#[inline(always)]
fn model_draw_transform(model_size: [f32; 2], affine: Matrix4) -> Matrix4 {
    let focal = model_size[0].max(model_size[1]).fma(6.0, 0.0).max(180.0);
    let inv_focal = focal.recip();
    Matrix4::from_cols(
        Vec4::new(
            affine.x_axis.x,
            -affine.x_axis.y,
            0.0,
            -affine.x_axis.z * inv_focal,
        ),
        Vec4::new(
            affine.y_axis.x,
            -affine.y_axis.y,
            0.0,
            -affine.y_axis.z * inv_focal,
        ),
        Vec4::new(
            affine.z_axis.x,
            -affine.z_axis.y,
            0.0,
            -affine.z_axis.z * inv_focal,
        ),
        Vec4::new(
            affine.w_axis.x,
            -affine.w_axis.y,
            0.0,
            affine.w_axis.z.fma(-inv_focal, 1.0),
        ),
    )
}

/// Restore model Z without changing its existing perspective or screen position.
/// The caller brackets each mine's meshes with depth clears.
pub fn noteskin_model_depth(model: &ModelMesh, transform: &mut Matrix4) {
    if transform.x_axis.w == 0.0
        && transform.y_axis.w == 0.0
        && transform.z_axis.w == 0.0
        && transform.w_axis.w == 1.0
    {
        return;
    }
    let size = model.size();
    let focal = (size[0].max(size[1]) * 6.0).max(180.0);
    transform.x_axis.z = -transform.x_axis.w * focal;
    transform.y_axis.z = -transform.y_axis.w * focal;
    transform.z_axis.z = -transform.z_axis.w * focal;
    transform.w_axis.z = (1.0 - transform.w_axis.w) * focal;
}

#[inline(always)]
fn model_affine_transform(
    model_h: f32,
    size: [f32; 2],
    rotation_deg: f32,
    draw: ModelDrawState,
) -> Matrix4 {
    // A zero or negative target height is an actual actor scale, including
    // Mini's collapse/inversion; only unusable source bounds need a fallback.
    let scale = if model_h > f32::EPSILON {
        size[1] / model_h
    } else {
        1.0
    };
    let local_scale = Vector3::new(
        scale * draw.zoom[0],
        scale * draw.zoom[1],
        scale * draw.zoom[2],
    );
    let align_y = (0.5 - draw.vert_align) * size[1];
    let rotation = sm_rotation_xyz(draw.rot[0], draw.rot[1], draw.rot[2] + rotation_deg);
    let position = Vector3::from_array(draw.pos);
    // Scale rotation columns and translate the aligned origin directly.
    let affine = Matrix4::from_cols(
        rotation.x_axis * local_scale.x,
        rotation.y_axis * local_scale.y,
        rotation.z_axis * local_scale.z,
        (position + rotation.y_axis.truncate() * align_y).extend(1.0),
    );
    if affine.is_finite() {
        return affine;
    }
    // General multiplication retains propagation through zero coefficients
    // for nonfinite authoring values and finite inputs that overflow.
    Matrix4::from_translation(position)
        * rotation
        * Matrix4::from_translation(Vector3::new(0.0, align_y, 0.0))
        * Matrix4::from_scale(local_scale)
}

#[inline]
fn flat_model_transform(
    model_height: f32,
    size: [f32; 2],
    rotation_deg: f32,
    draw: ModelDrawState,
) -> Matrix4 {
    // Lane rotation is in Y-up world coordinates. Keep the native actor
    // rotation before the Model flip and leave projection to the field camera.
    model_affine_transform(model_height, size, -rotation_deg, draw)
        * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0))
}

#[inline(always)]
fn sm_rotation_xyz(rot_x_deg: f32, rot_y_deg: f32, rot_z_deg: f32) -> Matrix4 {
    let (sin_x, cos_x) = rot_x_deg.to_radians().sin_cos();
    let (sin_y, cos_y) = rot_y_deg.to_radians().sin_cos();
    let (sin_z, cos_z) = rot_z_deg.to_radians().sin_cos();
    Matrix4::from_cols(
        Vec4::new(
            cos_z * cos_y,
            sin_z.fma(cos_x, cos_z * sin_y * sin_x),
            sin_z.fma(-sin_x, cos_z * sin_y * cos_x),
            0.0,
        ),
        Vec4::new(
            -sin_z * cos_y,
            cos_z.fma(cos_x, -sin_z * sin_y * sin_x),
            cos_z.fma(-sin_x, -sin_z * sin_y * cos_x),
            0.0,
        ),
        Vec4::new(-sin_y, cos_y * sin_x, cos_y * cos_x, 0.0),
        Vec4::new(0.0, 0.0, 0.0, 1.0),
    )
}

fn model_environment<S: NoteskinSlot>(
    slot: &S,
    affine: Matrix4,
    seconds: f32,
    uv_rect: [f32; 4],
) -> Option<MeshEnvironment> {
    if slot.model_texture_mode() == 0 {
        return None;
    }
    let additive = slot.model_additive(seconds);
    let (scale, _, shift) = slot.model_uv_params(uv_rect);
    Some(mesh_environment(
        Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0)) * affine,
        additive,
        scale,
        shift,
    ))
}

fn mesh_environment(
    transform: Matrix4,
    additive: Option<(Arc<str>, [f32; 4])>,
    scale: [f32; 2],
    shift: [f32; 2],
) -> MeshEnvironment {
    let (additive_texture, mut additive_uv) =
        additive.map_or((None, [0.0, 0.0, 1.0, 1.0]), |(key, uv)| (Some(key), uv));
    // Model::DrawPrimitives applies the diffuse texture matrix to both stages.
    for axis in 0..2 {
        let delta = if scale[axis].abs() > f32::EPSILON {
            shift[axis] / scale[axis]
        } else {
            0.0
        };
        let span = additive_uv[axis + 2] - additive_uv[axis];
        additive_uv[axis] += delta * span;
        additive_uv[axis + 2] += delta * span;
    }
    MeshEnvironment::sphere_map(
        None,
        MeshSphereMap {
            camera: None,
            transform,
            additive_texture,
            additive_uv,
        },
    )
}

#[inline(always)]
fn actor_from_vertices<S: NoteskinSlot>(
    slot: &S,
    texture_seconds: f32,
    xy: [f32; 2],
    tint: [f32; 4],
    vertices: Arc<[TexturedMeshVertex]>,
    geom_cache_key: TMeshCacheKey,
    local_transform: Matrix4,
    environment: Option<deadlib_present::actors::MeshEnvironment>,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    depth_test: bool,
    blend: BlendMode,
    z: i16,
) -> Actor {
    Actor::TexturedMesh {
        vertex_color_encoding: Default::default(),
        environment,
        align: [0.0, 0.0],
        offset: xy,
        world_z: 0.0,
        size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
        local_transform,
        texture: slot.model_texture_at(texture_seconds).into(),
        tint,
        glow: [1.0, 1.0, 1.0, 0.0],
        vertices,
        geom_cache_key,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        depth_test,
        depth_write: depth_test,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: if slot.model_cull_back() {
            deadlib_render_core::CullMode::Back
        } else {
            deadlib_render_core::CullMode::None
        },
        visible: true,
        blend,
        z,
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn push_flat_mesh(
    draws: &mut Vec<FlatDraw>,
    properties: &FlatModelProperties,
    texture: MeshTexture,
    xy: [f32; 2],
    tint: &[f32; 4],
    vertices: FlatMeshVertices,
    geom_cache_key: TMeshCacheKey,
    transform: &(Matrix4, bool),
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    blend: BlendMode,
    z: i16,
    world_z: f32,
) {
    let (local_transform, direct_affine_placement) = *transform;
    push_draw(draws, || {
        FlatDraw::TexturedMesh(FlatTexturedMesh {
            vertex_color_encoding: Default::default(),
            // Few materials map an environment, and its state is most of the mesh.
            // `set_last_environment` fills it in place for those that do.
            environment: None,
            offset: xy,
            world_z,
            local_transform,
            direct_affine_placement,
            texture,
            tint: *tint,
            glow: [1.0, 1.0, 1.0, 0.0],
            vertices,
            geom_cache_key,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            depth_test: properties.depth,
            depth_write: properties.depth,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: properties.cull_mode,
            blend,
            z,
        })
    });
}

#[inline(always)]
fn actor_from_draw<S: NoteskinSlot>(
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
) -> Option<Actor> {
    let model = slot.model()?;
    if !draw.visible || model.vertices.is_empty() {
        return None;
    }

    let tint = deadsync_noteskin::model_unlit_color(model.material, model_tint(color, draw));
    let blend = model_blend(draw, blend);
    let vertices = build_model_geometry(slot);
    let affine = model_affine_transform(model.size()[1], size, rotation_deg, draw);
    let local_transform = model_draw_transform(model.size(), affine);
    let (uv_scale, uv_offset, uv_tex_shift) = slot.model_uv_params(uv_rect);
    Some(actor_from_vertices(
        slot,
        draw.texture_seconds,
        xy,
        tint,
        vertices,
        deadlib_render_core::INVALID_TMESH_CACHE_KEY,
        local_transform,
        model_environment(slot, affine, draw.texture_seconds, uv_rect),
        uv_scale,
        uv_offset,
        uv_tex_shift,
        false,
        blend,
        z,
    ))
}

#[inline(always)]
pub fn noteskin_model_actor_from_draw<S: NoteskinSlot>(
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
) -> Option<Actor> {
    actor_from_draw(slot, draw, xy, size, uv_rect, rotation_deg, color, blend, z)
}

#[inline(always)]
pub fn noteskin_model_actor_from_draw_cached<S: NoteskinSlot>(
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
    cache: &mut ModelMeshCache,
) -> Option<Actor> {
    let model = slot.model()?;
    if !draw.visible || model.vertices.is_empty() {
        return None;
    }

    let tint = deadsync_noteskin::model_unlit_color(model.material, model_tint(color, draw));
    let affine = model_affine_transform(model.size()[1], size, rotation_deg, draw);
    let local_transform = model_draw_transform(model.size(), affine);
    let (geom_cache_key, vertices) = cache.model_geometry(slot)?;
    let (uv_scale, uv_offset, uv_tex_shift) = slot.model_uv_params(uv_rect);
    Some(actor_from_vertices(
        slot,
        draw.texture_seconds,
        xy,
        tint,
        vertices,
        geom_cache_key,
        local_transform,
        model_environment(slot, affine, draw.texture_seconds, uv_rect),
        uv_scale,
        uv_offset,
        uv_tex_shift,
        false,
        model_blend(draw, blend),
        z,
    ))
}

/// A fixed tap pose reuses its scaled geometry and color. The note center and
/// texture clocks can still change with each note.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(crate) fn compose_plain_model_note<S: NoteskinSlot>(
    draws: &mut Vec<FlatDraw>,
    cache: &mut ModelMeshCache,
    slot: &S,
    binding: SlotCacheIndex,
    center: [f32; 2],
    scale: f32,
    phase: f32,
    translation: [f32; 2],
    elapsed: f32,
    z: i16,
    world_z: f32,
) -> bool {
    let slot_state = &cache.slots[binding.get()];
    let Some(geometry) = slot_state.geometry.as_ref() else {
        return false;
    };
    if !slot_state.fixed_draw || !slot_state.draw.visible || geometry.vertices.is_empty() {
        return false;
    }
    let use_arena = cache.frame_use_arena;
    let bound_arena_id = cache.bound_arena_id;
    let bound_generation = cache.bound_texture_generation;
    let collect_arena_hits = cache.frame_collect_arena_hits;
    let state = &mut cache.flat_model_draws[geometry.flat_draw_index];
    if state
        .plain_note
        .as_ref()
        .is_none_or(|template| template.scale != scale.to_bits())
        && state
            .prepare_plain_note(slot, geometry, slot_state.draw, scale)
            .is_none()
    {
        return false;
    }
    let (texture, has_environment, additive) = if use_arena
        && !state.properties.has_environment
        && let Some(binding) = state.static_diffuse_arena
        && binding.arena_id == bound_arena_id
        && binding.generation == bound_generation
    {
        if collect_arena_hits {
            cache.frame_arena_texture_hits = cache.frame_arena_texture_hits.saturating_add(1);
        }
        (
            MeshTexture::ArenaHandle {
                id: binding.texture_id,
                handle: binding.handle,
                generation: binding.generation,
            },
            false,
            None,
        )
    } else {
        let texture_seconds = if slot.actor_frame_child() {
            elapsed
        } else {
            slot.model_seconds_from_phase(phase)
        };
        let material = state.material(slot, texture_seconds);
        (
            MeshTexture::Key(Arc::clone(&material.diffuse)),
            material.has_environment,
            material.additive.clone(),
        )
    };
    let vertices = if use_arena
        && let Some(binding) = state.arena_mesh
        && binding.arena_id == bound_arena_id
    {
        FlatMeshVertices::Arena {
            id: binding.mesh_id,
            len: binding.len,
        }
    } else {
        FlatMeshVertices::Shared(Arc::clone(&geometry.vertices))
    };
    let template = state
        .plain_note
        .as_ref()
        .expect("prepared plain note template");
    let properties = state.properties;
    let template_offset = template.offset;
    let template_tint = template.tint;
    let template_transform = template.transform;
    let template_blend = template.blend;
    let uv = cache
        .note_animation
        .note_uv(slot, phase, elapsed, translation);
    let (uv_scale, uv_offset, uv_tex_shift) = slot.model_uv_params(uv);
    if cache.collect_hit_stats {
        cache.stats.hits = cache.stats.hits.saturating_add(1);
        cache.frame_stats.hits = cache.frame_stats.hits.saturating_add(1);
    }
    push_flat_mesh(
        draws,
        &properties,
        texture,
        [center[0] + template_offset[0], center[1] + template_offset[1]],
        &template_tint,
        vertices,
        geometry.key,
        &template_transform,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        template_blend,
        z,
        world_z,
    );
    if has_environment {
        cache.frame_has_environment = true;
        set_last_environment(
            draws,
            template_transform.0,
            additive,
            uv_scale,
            uv_tex_shift,
        );
    }
    true
}

#[inline(never)]
fn set_last_environment(
    draws: &mut [FlatDraw],
    transform: Matrix4,
    additive: Option<(Arc<str>, [f32; 4])>,
    uv_scale: [f32; 2],
    uv_tex_shift: [f32; 2],
) {
    if let Some(FlatDraw::TexturedMesh(mesh)) = draws.last_mut() {
        mesh.environment = Some(mesh_environment(
            transform,
            additive,
            uv_scale,
            uv_tex_shift,
        ));
    }
}

/// Append a slot's Model, or return false when the slot draws no Model.
#[inline(always)]
pub(crate) fn push_cached_model_draw<S: NoteskinSlot>(
    draws: &mut Vec<FlatDraw>,
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
    world_z: f32,
    cache: &mut ModelMeshCache,
    slot_index: Option<SlotCacheIndex>,
    slot_pose_is_unmodified: bool,
) -> bool {
    let Some(model) = slot.model() else {
        return false;
    };
    if !draw.visible || model.vertices.is_empty() {
        return false;
    }

    let tint = deadsync_noteskin::model_unlit_color(model.material, model_tint(color, draw));
    let use_arena = cache.frame_use_arena;
    let bound_arena_id = cache.bound_arena_id;
    let bound_generation = cache.bound_texture_generation;
    let collect_arena_hits = cache.frame_collect_arena_hits;
    let (geom_cache_key, vertices, draw_index) = if let Some(index) = slot_index
        && let Some(geometry) = cache.slots[index.get()].geometry.as_ref()
    {
        if cache.collect_hit_stats {
            cache.stats.hits = cache.stats.hits.saturating_add(1);
        }
        let draw_index = geometry.flat_draw_index;
        let vertices = if use_arena
            && let Some(binding) = cache.flat_model_draws[draw_index].arena_mesh
            && binding.arena_id == bound_arena_id
        {
            FlatMeshVertices::Arena {
                id: binding.mesh_id,
                len: binding.len,
            }
        } else {
            FlatMeshVertices::Shared(Arc::clone(&geometry.vertices))
        };
        (geometry.key, vertices, Some(draw_index))
    } else {
        let (key, vertices, draw_index) =
            cache.get_or_insert_with(slot, || build_model_geometry(slot));
        (key, FlatMeshVertices::Shared(vertices), draw_index)
    };
    let fixed_pose = slot_pose_is_unmodified
        && slot_index.is_some_and(|index| cache.slots[index.get()].fixed_draw);
    let (transform, texture, has_environment, additive, properties) = if let Some(index) = draw_index {
        let state = &mut cache.flat_model_draws[index];
        let transform = state.transform(size, rotation_deg, draw, fixed_pose);
        let properties = state.properties;
        let (texture, has_environment, additive) = if use_arena
            && !properties.has_environment
            && let Some(binding) = state.static_diffuse_arena
            && binding.arena_id == bound_arena_id
            && binding.generation == bound_generation
        {
            if collect_arena_hits {
                cache.frame_arena_texture_hits = cache.frame_arena_texture_hits.saturating_add(1);
            }
            (
                MeshTexture::ArenaHandle {
                    id: binding.texture_id,
                    handle: binding.handle,
                    generation: binding.generation,
                },
                false,
                None,
            )
        } else {
            let material = state.material(slot, draw.texture_seconds);
            (
                MeshTexture::Key(Arc::clone(&material.diffuse)),
                material.has_environment,
                material.additive.clone(),
            )
        };
        (transform, texture, has_environment, additive, properties)
    } else {
        let properties = FlatModelProperties::new(slot, model.size()[1]);
        let material = FlatModelMaterial::sample(slot, draw.texture_seconds);
        (
            (flat_model_transform(properties.model_height, size, rotation_deg, draw), false),
            MeshTexture::Key(material.diffuse),
            material.has_environment,
            material.additive,
            properties,
        )
    };
    let (uv_scale, uv_offset, uv_tex_shift) = slot.model_uv_params(uv_rect);
    push_flat_mesh(
        draws,
        &properties,
        texture,
        xy,
        &tint,
        vertices,
        geom_cache_key,
        &transform,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        model_blend(draw, blend),
        z,
        world_z,
    );
    if has_environment {
        cache.frame_has_environment = true;
        set_last_environment(
            draws,
            transform.0,
            additive,
            uv_scale,
            uv_tex_shift,
        );
    }
    true
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn noteskin_model_flat_draw_cached<S: NoteskinSlot>(
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
    cache: &mut ModelMeshCache,
    slot_index: Option<SlotCacheIndex>,
    slot_pose_is_unmodified: bool,
) -> Option<FlatTexturedMesh> {
    let mut draws = Vec::new();
    push_cached_model_draw(
        &mut draws,
        slot,
        draw,
        xy,
        size,
        uv_rect,
        rotation_deg,
        color,
        blend,
        z,
        0.0,
        cache,
        slot_index,
        slot_pose_is_unmodified,
    )
    .then(|| match draws.pop() {
        Some(FlatDraw::TexturedMesh(mesh)) => mesh,
        other => panic!("expected one mesh, got {other:?}"),
    })
}

pub fn noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry<S: NoteskinSlot>(
    slot: &S,
    draw: ModelDrawState,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
    vertices: Arc<[TexturedMeshVertex]>,
    geom_cache_key: TMeshCacheKey,
) -> Option<Actor> {
    let model = slot.model()?;
    if !draw.visible || model.vertices.is_empty() || vertices.is_empty() {
        return None;
    }

    let tint = deadsync_noteskin::model_unlit_color(model.material, model_tint(color, draw));
    let blend = model_blend(draw, blend);
    let affine = model_affine_transform(model.size()[1], size, rotation_deg, draw);
    let local_transform = affine * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0));
    let (uv_scale, uv_offset, uv_tex_shift) = slot.model_uv_params(uv_rect);
    Some(actor_from_vertices(
        slot,
        draw.texture_seconds,
        xy,
        tint,
        vertices,
        geom_cache_key,
        local_transform,
        model_environment(slot, affine, draw.texture_seconds, uv_rect).map(|mut environment| {
            if let Some(sphere) = environment.sphere.as_deref_mut() {
                sphere.transform = local_transform;
            }
            environment
        }),
        uv_scale,
        uv_offset,
        uv_tex_shift,
        true,
        blend,
        z,
    ))
}

#[inline(always)]
pub fn noteskin_model_actor<S: NoteskinSlot>(
    slot: &S,
    xy: [f32; 2],
    size: [f32; 2],
    uv_rect: [f32; 4],
    rotation_deg: f32,
    elapsed: f32,
    beat: f32,
    color: [f32; 4],
    blend: BlendMode,
    z: i16,
) -> Option<Actor> {
    let draw = slot.model_draw_at(elapsed, beat);
    actor_from_draw(slot, draw, xy, size, uv_rect, rotation_deg, color, blend, z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_noteskin::{ModelVertex, SpriteDefinition};
    use std::cell::Cell;

    struct TestSlot {
        def: SpriteDefinition,
        model: Option<ModelMesh>,
        draw: ModelDrawState,
        texture: Arc<str>,
        other_texture: Option<Arc<str>>,
        diffuse_samples: Cell<usize>,
        additive_samples: Cell<usize>,
        identity_reads: Cell<usize>,
        fixed: bool,
        actor_frame_child: bool,
    }

    impl TestSlot {
        fn model() -> Self {
            Self {
                def: SpriteDefinition::default(),
                model: Some(ModelMesh {
                    material: None,
                    vertices: Arc::from([ModelVertex {
                        normal: [0.0, 0.0, 1.0],
                        pos: [2.0, 3.0, 4.0],
                        uv: [0.2, 0.3],
                        tex_matrix_scale: [5.0, 6.0],
                    }]),
                    bounds: [0.0, 0.0, 0.0, 64.0, 64.0, 4.0],
                }),
                draw: ModelDrawState::default(),
                texture: Arc::from("test-model"),
                other_texture: None,
                diffuse_samples: Cell::new(0),
                additive_samples: Cell::new(0),
                identity_reads: Cell::new(0),
                fixed: false,
                actor_frame_child: false,
            }
        }
    }

    impl NoteskinSlot for TestSlot {
        fn stable_id(&self) -> u64 {
            self.identity_reads.set(self.identity_reads.get() + 1);
            (self as *const Self as usize as u64).max(1)
        }

        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }

        fn source_size(&self) -> [i32; 2] {
            [64, 64]
        }

        fn logical_size(&self) -> [f32; 2] {
            [64.0, 64.0]
        }

        fn texture_key_shared(&self) -> Arc<str> {
            self.texture.clone()
        }

        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }

        fn model_texture_at(&self, seconds: f32) -> Arc<str> {
            self.diffuse_samples.set(self.diffuse_samples.get() + 1);
            if seconds.is_sign_negative() && let Some(other) = &self.other_texture {
                return Arc::clone(other);
            }
            Arc::clone(&self.texture)
        }

        fn model_texture_mode(&self) -> u8 {
            if self.other_texture.is_some() { 4 } else { 0 }
        }

        fn model_additive(&self, seconds: f32) -> Option<(Arc<str>, [f32; 4])> {
            self.additive_samples.set(self.additive_samples.get() + 1);
            let side = seconds.is_sign_negative() as u8 as f32 * 0.5;
            Some((Arc::clone(self.other_texture.as_ref()?), [side, 0.25, side + 0.5, 0.75]))
        }

        fn base_rot_sin_cos(&self) -> [f32; 2] {
            deadsync_noteskin::neg_rot_sin_cos(self.def.rotation_deg)
        }

        fn actor_frame_child(&self) -> bool {
            self.actor_frame_child
        }

        fn frame_index(&self, _time: f32, _beat: f32) -> usize {
            0
        }

        fn frame_index_from_phase(&self, _phase: f32) -> usize {
            0
        }

        fn uv_for_frame_at(&self, _frame_index: usize, _elapsed: f32) -> [f32; 4] {
            [0.0, 0.0, 1.0, 1.0]
        }

        fn model_draw_at(&self, time: f32, _beat: f32) -> ModelDrawState {
            if self.fixed {
                ModelDrawState { texture_seconds: time, ..self.draw }
            } else {
                self.draw
            }
        }

        fn fixed_model_draw(&self) -> Option<ModelDrawState> {
            self.fixed.then_some(self.draw)
        }

        fn model_glow_with_draw(
            &self,
            draw: ModelDrawState,
            _time: f32,
            _beat: f32,
            diffuse_alpha: f32,
        ) -> Option<[f32; 4]> {
            Some([
                draw.glow[0],
                draw.glow[1],
                draw.glow[2],
                draw.glow[3] * diffuse_alpha,
            ])
        }

        fn model_uv_params(&self, uv_rect: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
            (
                [uv_rect[2] - uv_rect[0], uv_rect[3] - uv_rect[1]],
                [uv_rect[0], uv_rect[1]],
                [0.125, 0.25],
            )
        }
    }

    fn assert_matrix_eq(actual: Matrix4, expected: Matrix4) {
        for (actual, expected) in actual
            .to_cols_array()
            .into_iter()
            .zip(expected.to_cols_array())
        {
            assert!((actual - expected).abs() <= 1e-5, "{actual} != {expected}");
        }
    }

    fn expected_affine(
        model: &ModelMesh,
        size: [f32; 2],
        rotation_deg: f32,
        draw: ModelDrawState,
    ) -> Matrix4 {
        let model_h = model.size()[1];
        let scale = if model_h > f32::EPSILON && size[1] > f32::EPSILON {
            size[1] / model_h
        } else {
            1.0
        };
        let scale = Vector3::new(
            scale * draw.zoom[0].max(0.0),
            scale * draw.zoom[1].max(0.0),
            scale * draw.zoom[2].max(0.0),
        );
        let align_y = (0.5 - draw.vert_align) * size[1];
        Matrix4::from_translation(Vector3::from_array(draw.pos))
            * Matrix4::from_rotation_x(-draw.rot[0].to_radians())
            * Matrix4::from_rotation_y(-draw.rot[1].to_radians())
            * Matrix4::from_rotation_z((draw.rot[2] + rotation_deg).to_radians())
            * Matrix4::from_translation(Vector3::new(0.0, align_y, 0.0))
            * Matrix4::from_scale(scale)
    }

    #[test]
    fn cached_geometry_reuses_stable_slot_key() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::default();
        let mut builds = 0usize;

        let (key_a, verts_a, draw_a) = cache.get_or_insert_with(&slot, || {
            builds += 1;
            Arc::from(vec![TexturedMeshVertex::default()])
        });
        let (key_b, verts_b, draw_b) = cache.get_or_insert_with(&slot, || {
            builds += 1;
            Arc::from(vec![TexturedMeshVertex::default()])
        });
        assert_eq!(cache.stats().hits, 0);
        cache.begin_hit_stats(true);
        let (key_c, verts_c, draw_c) =
            cache.get_or_insert_with(&slot, || panic!("retained geometry must remain cached"));

        assert_eq!(builds, 1);
        assert_ne!(key_a, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
        assert_eq!(key_a, key_b);
        assert_eq!(key_a, key_c);
        assert_eq!(draw_a, Some(0));
        assert_eq!(draw_a, draw_b);
        assert_eq!(draw_a, draw_c);
        assert!(Arc::ptr_eq(&verts_a, &verts_b));
        assert!(Arc::ptr_eq(&verts_a, &verts_c));
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 1,
                saturated_misses: 0,
            }
        );
    }

    #[test]
    fn cached_geometry_ignores_draw_state_changes() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::default();
        let mut builds = 0usize;
        let draw = ModelDrawState {
            pos: [12.0, -4.0, 1.0],
            rot: [10.0, 20.0, 30.0],
            zoom: [1.5, 0.75, 2.0],
            vert_align: 0.1,
            ..ModelDrawState::default()
        };

        let (_, verts_a, _) = cache.get_or_insert_with(&slot, || {
            builds += 1;
            Arc::from(vec![TexturedMeshVertex::default()])
        });
        let (_, verts_b, _) = cache.get_or_insert_with(&slot, || {
            builds += 1;
            Arc::from(vec![TexturedMeshVertex {
                normal: [0.0; 4],
                pos: [draw.pos[0], draw.pos[1], draw.pos[2]],
                ..TexturedMeshVertex::default()
            }])
        });

        assert_eq!(builds, 1);
        assert!(Arc::ptr_eq(&verts_a, &verts_b));
    }

    #[test]
    fn cache_grows_beyond_its_initial_capacity_without_rebuilding_geometry() {
        const SLOT_COUNT: usize = 700;
        let slots: Vec<Box<TestSlot>> = (0..SLOT_COUNT)
            .map(|_| Box::new(TestSlot::model()))
            .collect();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.begin_hit_stats(true);
        let mut builds = 0usize;

        for slot in &slots {
            cache.get_or_insert_with(slot.as_ref(), || {
                builds += 1;
                Arc::from([TexturedMeshVertex::default()])
            });
        }
        assert_eq!(builds, SLOT_COUNT);
        assert_eq!(cache.slots.len(), SLOT_COUNT);
        assert!(cache.lookup.len() >= SLOT_COUNT * 2);
        assert!(cache.lookup.len().is_power_of_two());
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 0,
                misses: SLOT_COUNT as u64,
                saturated_misses: 0,
            }
        );

        cache.get_or_insert_with(slots[0].as_ref(), || {
            panic!("retained geometry must remain cached after growth")
        });
        cache.get_or_insert_with(slots[SLOT_COUNT - 1].as_ref(), || {
            panic!("the last geometry must remain cached after growth")
        });
        assert_eq!(builds, SLOT_COUNT);
        assert_eq!(cache.slots.len(), SLOT_COUNT);
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 2,
                misses: SLOT_COUNT as u64,
                saturated_misses: 0,
            }
        );

        cache.reset_stats();
        assert_eq!(cache.stats(), ModelMeshCacheStats::default());
        assert_eq!(cache.slots.len(), SLOT_COUNT);
        cache.get_or_insert_with(slots[0].as_ref(), || {
            panic!("resetting stats must not clear retained geometry")
        });
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 0,
                saturated_misses: 0,
            }
        );
    }

    #[test]
    fn prewarm_registers_non_model_slots_without_geometry() {
        let mut slot = TestSlot::model();
        slot.model = None;
        let mut cache = ModelMeshCache::with_capacity(1);

        cache.prewarm_slot(&slot);

        assert_eq!(cache.slots.len(), 1);
        assert!(cache.slots[0].geometry.is_none());
        assert_eq!(cache.stats(), ModelMeshCacheStats::default());
    }

    #[test]
    fn geometry_can_fill_a_registered_non_model_slot() {
        let mut slot = TestSlot::model();
        let model = slot.model.take();
        let mut cache = ModelMeshCache::with_capacity(1);
        assert!(cache.prewarm_slot(&slot));
        assert!(cache.model_geometry(&slot).is_none());
        assert_eq!(cache.stats(), ModelMeshCacheStats::default());

        slot.model = model;
        let (key, vertices) = cache.model_geometry(&slot).expect("model geometry");
        assert_ne!(key, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
        assert_eq!(vertices[0].pos, [2.0, 3.0, 4.0]);
        cache.begin_hit_stats(true);
        let (cached_key, cached_vertices) = cache.model_geometry(&slot).expect("cached geometry");
        assert_eq!(key, cached_key);
        assert!(Arc::ptr_eq(&vertices, &cached_vertices));
        assert_eq!(cache.slots.len(), 1);
        assert_eq!(cache.stats().misses, 1);
        assert_eq!(cache.stats().hits, 1);
        assert_eq!(cache.stats().saturated_misses, 0);
    }

    #[test]
    fn sealed_geometry_misses_keep_building_without_retaining() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.seal();
        let (first_key, first) = cache.model_geometry(&slot).expect("first geometry");
        let (second_key, second) = cache.model_geometry(&slot).expect("second geometry");
        assert_eq!(first_key, second_key);
        assert_eq!(first[0].pos, second[0].pos);
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(cache.slots.is_empty());
        assert_eq!(cache.stats().misses, 2);
        assert_eq!(cache.stats().saturated_misses, 2);
        assert_eq!(cache.stats().hits, 0);
    }

    #[test]
    fn frame_cache_evaluates_each_slot_time_once_per_frame() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.prewarm_slot(&slot);
        cache.seal();
        cache.reset_stats();
        cache.begin_frame();

        let first = cache.draw_at(&slot, 1.25, 4.0);
        let second = cache.draw_at(&slot, 1.25, 4.0);

        assert_eq!(first.pos, second.pos);
        assert_eq!(cache.frame_stats(), NoteskinFrameCacheStats::default());
        cache.begin_hit_stats(true);
        cache.begin_frame();
        let first = cache.draw_at(&slot, 1.25, 4.0);
        let second = cache.draw_at(&slot, 1.25, 4.0);
        assert_eq!(first.pos, second.pos);
        assert_eq!(
            cache.frame_stats(),
            NoteskinFrameCacheStats {
                hits: 1,
                evaluations: 1,
                unregistered_misses: 0,
                saturated_misses: 0,
            }
        );
        cache.begin_frame();
        let _ = cache.draw_at(&slot, 1.25, 4.0);
        assert_eq!(cache.frame_stats().evaluations, 2);
    }

    #[test]
    fn sealed_frame_cache_saturates_without_allocating_or_retaining() {
        let registered = TestSlot::model();
        let missed = TestSlot::model();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.prewarm_slot(&registered);
        cache.seal();
        cache.reset_stats();
        cache.begin_frame();

        let expected = missed.model_draw_at(2.0, 8.0);
        let actual = cache.draw_at(&missed, 2.0, 8.0);

        assert_eq!(actual.pos, expected.pos);
        assert_eq!(cache.slots.len(), 1);
        assert_eq!(cache.frame_stats().unregistered_misses, 1);
        assert_eq!(cache.frame_stats().saturated_misses, 1);
    }

    #[test]
    fn model_geometry_preserves_mirror_and_vertex_fields() {
        let mut slot = TestSlot::model();
        slot.def.mirror_h = true;
        slot.def.mirror_v = true;

        let vertices = build_model_geometry(&slot);
        assert_eq!(vertices.len(), 1);
        assert_eq!(vertices[0].pos, [-2.0, -3.0, 4.0]);
        assert_eq!(vertices[0].uv, [0.8, 0.7]);
        assert_eq!(vertices[0].color, [1.0; 4]);
        assert_eq!(vertices[0].tex_matrix_scale, [5.0, 6.0]);
    }

    #[test]
    fn model_actor_preserves_draw_and_actor_fields() {
        let mut slot = TestSlot::model();
        let draw = ModelDrawState {
            pos: [4.0, 5.0, 6.0],
            rot: [10.0, 20.0, 30.0],
            zoom: [2.0, 0.5, 1.5],
            tint: [0.5, 0.25, 1.0, 0.75],
            vert_align: 0.25,
            blend_add: true,
            ..ModelDrawState::default()
        };
        slot.draw = draw;
        let xy = [120.0, 240.0];
        let size = [96.0, 128.0];
        let uv_rect = [0.1, 0.2, 0.8, 0.9];
        let rotation_deg = 15.0;
        let actor = noteskin_model_actor(
            &slot,
            xy,
            size,
            uv_rect,
            rotation_deg,
            3.0,
            4.0,
            [0.8, 0.4, 0.2, 0.5],
            BlendMode::Alpha,
            47,
        )
        .expect("model actor should build");

        let Actor::TexturedMesh {
            align,
            offset,
            world_z,
            size: actor_size,
            local_transform,
            texture,
            tint,
            glow,
            vertices,
            geom_cache_key,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            depth_test,
            cull_mode,
            visible,
            blend,
            z,
            ..
        } = actor
        else {
            panic!("expected textured mesh actor");
        };
        let expected_transform = Matrix4::from_cols_array(&[
            2.657_852_2,
            -2.953_440_7,
            0.0,
            -0.001_201_904_1,
            -0.664_463_04,
            -0.654_368_34,
            0.0,
            0.000_939_995_87,
            -1.026_060_5,
            -0.489_527_73,
            0.0,
            -0.007_229_817,
            -17.262_817,
            -25.939_787,
            0.0,
            1.014_454_8,
        ]);
        assert_eq!(align, [0.0, 0.0]);
        assert_eq!(offset, xy);
        assert_eq!(world_z, 0.0);
        assert!(matches!(
            actor_size,
            [SizeSpec::Px(width), SizeSpec::Px(height)] if width == 0.0 && height == 0.0
        ));
        assert_matrix_eq(local_transform, expected_transform);
        assert_eq!(texture.texture_key(), Some("test-model"));
        assert_eq!(tint, [0.4, 0.1, 0.2, 0.375]);
        assert_eq!(glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(vertices.len(), 1);
        assert_eq!(geom_cache_key, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
        assert_eq!(uv_scale, [0.7, 0.7]);
        assert_eq!(uv_offset, [0.1, 0.2]);
        assert_eq!(uv_tex_shift, [0.125, 0.25]);
        assert!(!depth_test);
        assert_eq!(cull_mode, deadlib_render_core::CullMode::Back);
        assert!(visible);
        assert_eq!(blend, BlendMode::Add);
        assert_eq!(z, 47);
    }

    #[test]
    fn cached_actor_reuses_geometry_and_nonzero_key() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::default();
        cache.begin_hit_stats(true);
        let actor_a = noteskin_model_actor_from_draw_cached(
            &slot,
            ModelDrawState::default(),
            [10.0, 20.0],
            [64.0, 64.0],
            [0.0, 0.0, 1.0, 1.0],
            0.0,
            [1.0; 4],
            BlendMode::Alpha,
            3,
            &mut cache,
        )
        .expect("first cached actor should build");
        let actor_b = noteskin_model_actor_from_draw_cached(
            &slot,
            ModelDrawState::default(),
            [10.0, 20.0],
            [64.0, 64.0],
            [0.0, 0.0, 1.0, 1.0],
            0.0,
            [0.5; 4],
            BlendMode::Alpha,
            3,
            &mut cache,
        )
        .expect("second cached actor should build");
        let (
            Actor::TexturedMesh {
                vertices: vertices_a,
                geom_cache_key: key_a,
                ..
            },
            Actor::TexturedMesh {
                vertices: vertices_b,
                geom_cache_key: key_b,
                ..
            },
        ) = (actor_a, actor_b)
        else {
            panic!("expected cached textured mesh actors");
        };
        assert_ne!(key_a, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
        assert_eq!(key_a, key_b);
        assert!(Arc::ptr_eq(&vertices_a, &vertices_b));
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 1,
                saturated_misses: 0,
            }
        );
    }

    #[test]
    fn depth_sorted_actor_keeps_affine_geometry_contract() {
        let slot = TestSlot::model();
        let draw = ModelDrawState {
            rot: [5.0, 15.0, 25.0],
            ..ModelDrawState::default()
        };
        let vertices: Arc<[TexturedMeshVertex]> = Arc::from([TexturedMeshVertex::default()]);
        let actor = noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry(
            &slot,
            draw,
            [1.0, 2.0],
            [64.0, 96.0],
            [0.0, 0.0, 1.0, 1.0],
            35.0,
            [1.0; 4],
            BlendMode::Alpha,
            -9,
            vertices.clone(),
            77,
        )
        .expect("depth-sorted actor should build");

        let Actor::TexturedMesh {
            local_transform,
            vertices: actual_vertices,
            geom_cache_key,
            depth_test,
            blend,
            z,
            ..
        } = actor
        else {
            panic!("expected textured mesh actor");
        };
        let affine = expected_affine(
            slot.model().expect("test slot should have a model"),
            [64.0, 96.0],
            35.0,
            draw,
        );
        assert_matrix_eq(
            local_transform,
            affine * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0)),
        );
        assert!(Arc::ptr_eq(&actual_vertices, &vertices));
        assert_eq!(geom_cache_key, 77);
        assert!(depth_test);
        assert_eq!(blend, BlendMode::Alpha);
        assert_eq!(z, -9);
    }

    #[test]
    fn flat_model_applies_native_rotation_before_model_y_flip() {
        let slot = TestSlot::model();
        let draw = ModelDrawState {
            pos: [2.0, 3.0, 4.0],
            rot: [30.0, 20.0, 15.0],
            ..Default::default()
        };
        let mesh = noteskin_model_flat_draw_cached(
            &slot,
            draw,
            [10.0, 20.0],
            [64.0; 2],
            [0.0, 0.0, 1.0, 1.0],
            -90.0,
            [1.0; 4],
            BlendMode::Alpha,
            140,
            &mut ModelMeshCache::default(),
            None,
            false,
        )
        .unwrap();
        // RageMatrixRotationXYZ uses negative X/Y and positive Z in column
        // vector notation. The -90 world lane heading is +90 native degrees.
        let flip_y = Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0));
        let native = Matrix4::from_translation(Vector3::new(2.0, 3.0, 4.0))
            * Matrix4::from_rotation_x(-30.0_f32.to_radians())
            * Matrix4::from_rotation_y(-20.0_f32.to_radians())
            * Matrix4::from_rotation_z(105.0_f32.to_radians())
            * flip_y;
        assert_matrix_eq(mesh.local_transform, native);
        let world = flip_y * mesh.local_transform;
        assert_matrix_eq(world, flip_y * native);
        assert_eq!(world.w_axis.truncate(), Vector3::new(2.0, -3.0, 4.0));
    }

    #[test]
    fn flat_model_preserves_zero_and_signed_target_scale() {
        let slot = TestSlot::model();
        let mut cache = ModelMeshCache::default();
        for zoom in [0.0, 0.005, -0.005, 0.01, -0.01] {
            let mesh = noteskin_model_flat_draw_cached(
                &slot,
                ModelDrawState::default(),
                [10.0, 20.0],
                [64.0 * zoom; 2],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                [1.0; 4],
                BlendMode::Alpha,
                140,
                &mut cache,
                None,
                false,
            )
            .expect("a degenerate target keeps its Model geometry");
            assert_eq!(mesh.offset, [10.0, 20.0]);
            // Player's uniform Mini scale preserves all three signed axes;
            // the flat coordinate bridge negates the Model's Y axis.
            assert_matrix_eq(
                mesh.local_transform,
                Matrix4::from_scale(Vector3::new(zoom, -zoom, zoom)),
            );
            for point in [Vector3::ZERO, Vector3::new(2.0, 3.0, 4.0)] {
                let actual = mesh.local_transform.transform_point3(point);
                let expected = Vector3::new(point.x * zoom, -point.y * zoom, point.z * zoom);
                assert!((actual - expected).abs().max_element() < 0.000001);
            }
        }
    }

    #[test]
    fn flat_model_reuses_material_by_clock_and_preserves_independent_poses() {
        let mut slot = TestSlot::model();
        slot.other_texture = Some(Arc::from("second-state"));
        let mut cached = ModelMeshCache::with_capacity(1);
        assert!(cached.prewarm_slot(&slot));
        let slot_index = cached.slot_cache_index(&slot);
        assert!(slot_index.is_some());
        cached.seal();
        let mut direct = ModelMeshCache::default();
        direct.seal();

        let normal = ModelDrawState::default();
        let rotated = ModelDrawState {
            pos: [-2.0, 3.0, 4.0],
            rot: [20.0, -30.0, 25.0],
            zoom: [1.0, -1.0, 1.5],
            vert_align: 0.25,
            ..normal
        };
        let cases = [
            (normal, 64.0, 0.0, 0.0, 0.0, true),
            (normal, 64.0, 0.0, 0.0, 0.125, false),
            (rotated, 64.0, 0.0, 0.0, 0.25, false),
            (rotated, -64.0, 90.0, -0.0, 0.0, true),
            (rotated, -64.0, 90.0, -0.0, 0.125, false),
            (rotated, -64.0, 90.0, 0.0, 0.125, true),
        ];
        for (index, (mut draw, height, rotation, clock, u, resampled)) in
            cases.into_iter().enumerate()
        {
            cached.begin_frame();
            draw.texture_seconds = clock;
            let xy = [32.0, index as f32 * 6.25];
            let uv = [u, 0.0, u + 0.5, 1.0];
            let emit = |cache: &mut ModelMeshCache, slot_index| {
                noteskin_model_flat_draw_cached(
                    &slot, draw, xy, [64.0, height], uv, rotation,
                    [1.0; 4], BlendMode::Alpha, 140, cache, slot_index, false,
                )
                .unwrap()
            };
            let diffuse_before = slot.diffuse_samples.get();
            let additive_before = slot.additive_samples.get();
            let identity_before = slot.identity_reads.get();
            let (_, sampled_index) = cached.sample_slot(&slot, slot_index, 1.0, 2.0);
            assert_eq!(sampled_index, slot_index);
            let actual = emit(&mut cached, sampled_index);
            assert_eq!(slot.identity_reads.get(), identity_before);
            assert_eq!(slot.diffuse_samples.get(), diffuse_before + usize::from(resampled));
            assert_eq!(slot.additive_samples.get(), additive_before + usize::from(resampled));
            let expected = emit(&mut direct, None);
            let matrix_bits = |matrix: Matrix4| matrix.to_cols_array().map(f32::to_bits);
            assert_eq!(matrix_bits(actual.local_transform), matrix_bits(expected.local_transform));
            assert_eq!(actual.offset, xy);
            assert_eq!(actual.texture.texture_key(), expected.texture.texture_key());
            assert_eq!(actual.uv_offset, expected.uv_offset);
            let actual_environment = actual.environment.unwrap();
            let expected_environment = expected.environment.unwrap();
            let actual_sphere = actual_environment.sphere.as_deref().unwrap();
            let expected_sphere = expected_environment.sphere.as_deref().unwrap();
            assert_eq!(actual_sphere.additive_texture, expected_sphere.additive_texture);
            assert_eq!(
                actual_sphere.additive_uv.map(f32::to_bits),
                expected_sphere.additive_uv.map(f32::to_bits),
            );
            assert_eq!(
                matrix_bits(actual_sphere.transform),
                matrix_bits(expected_sphere.transform),
            );
        }
        assert_eq!(cached.flat_model_draws.len(), 1);
        assert!(direct.flat_model_draws.is_empty());
    }

    #[test]
    fn warmed_fixed_pose_keeps_live_material_and_geometry_inputs() {
        let mut slot = TestSlot::model();
        slot.fixed = true;
        slot.other_texture = Some(Arc::from("second-state"));
        slot.draw.pos = [2.0, -3.0, 4.0];
        slot.draw.rot = [10.0, 20.0, -30.0];
        slot.draw.zoom = [1.0, 0.75, 0.5];
        slot.draw.vert_align = 0.375;
        slot.model.as_mut().unwrap().bounds[4] = 48.0;
        let mut cached = ModelMeshCache::with_capacity(1);
        assert!(cached.prewarm_slot(&slot));
        cached.seal();
        cached.begin_hit_stats(true);
        let binding = cached.slot_cache_index(&slot).unwrap();
        let mut direct = ModelMeshCache::default();
        direct.seal();

        for (time, height, rotation, modified) in [
            (0.25f32, 64.0, 0.0, false),
            (-0.25, 64.0, 0.0, false),
            (0.5, 64.0, 0.0, true),
            (0.125, 64.0, 0.0, false),
            (0.125, -64.0, -90.0, false),
        ] {
            cached.begin_frame();
            let (mut draw, index) = cached.sample_slot(&slot, Some(binding), time, 1.0);
            assert_eq!(draw.texture_seconds.to_bits(), time.to_bits());
            assert_eq!(
                cached.note_layer_geometry(&slot, index),
                ([64.0, 48.0], true)
            );
            if modified {
                draw.rot[0] += 15.0;
                draw.zoom[1] *= 1.25;
            }
            let emit = |cache, index, unmodified| {
                noteskin_model_flat_draw_cached(
                    &slot,
                    draw,
                    [32.0, 96.0],
                    [64.0, height],
                    [0.2, 0.0, 0.75, 1.0],
                    rotation,
                    [0.75; 4],
                    BlendMode::Alpha,
                    140,
                    cache,
                    index,
                    unmodified,
                )
                .unwrap()
            };
            let actual = emit(&mut cached, index, !modified);
            let mut expected = emit(&mut direct, None, false);
            expected.direct_affine_placement = actual.direct_affine_placement;
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
            let (key, _) = cached.flat_model_draws[0].transform.unwrap();
            assert_eq!(key.pose.is_some(), modified);
        }
        assert_eq!(cached.frame_stats.evaluations, 0);
    }

    #[test]
    fn plain_model_note_template_preserves_scaled_draws_and_live_textures() {
        for actor_frame_child in [false, true] {
            let mut slot = TestSlot::model();
            slot.fixed = true;
            slot.actor_frame_child = actor_frame_child;
            slot.def.rotation_deg = 90;
            slot.draw.pos = [3.0, -2.0, 0.5];
            slot.draw.zoom = [0.75, 1.25, 0.875];
            slot.draw.tint = [0.9, 0.5, 0.8, 0.75];
            slot.draw.blend_add = true;
            slot.other_texture = Some(Arc::from("animated-model"));

            let mut cached = ModelMeshCache::with_capacity(1);
            let mut generic = ModelMeshCache::with_capacity(1);
            for cache in [&mut cached, &mut generic] {
                assert!(cache.prewarm_slot(&slot));
                cache.seal();
                cache.begin_hit_stats(true);
            }
            let binding = cached.slot_cache_index(&slot).unwrap();
            let generic_binding = generic.slot_cache_index(&slot);
            let mut draws = Vec::new();
            for (scale, center, phase, translation, elapsed) in [
                (1.0, [8.0, 15.0], 0.25, [0.0, 0.0], -2.0),
                (1.0, [8.0, 24.0], -0.75, [0.25, 0.0], 3.0),
                (0.8, [16.0, 32.0], 0.5, [0.0, 0.25], -4.0),
                (1.0, [32.0, 48.0], -0.25, [0.0, 0.5], 5.0),
            ] {
                cached.begin_frame();
                generic.begin_frame();
                assert!(compose_plain_model_note(
                    &mut draws,
                    &mut cached,
                    &slot,
                    binding,
                    center,
                    scale,
                    phase,
                    translation,
                    elapsed,
                    140,
                    7.0,
                ));

                let (mut draw, index) = generic.sample_slot(&slot, generic_binding, elapsed, 0.0);
                if !slot.actor_frame_child() {
                    draw.texture_seconds = slot.model_seconds_from_phase(phase);
                }
                let (base_size, _) = generic.note_layer_geometry(&slot, index);
                let size = scaled_note_layer_size(base_size, scale, draw).unwrap();
                let [x, y] = rotated_model_note_offset(
                    [draw.pos[0] * scale, draw.pos[1] * scale],
                    slot.base_rot_sin_cos(),
                );
                let uv = generic
                    .note_animation
                    .note_uv(&slot, phase, elapsed, translation);
                let mut expected = noteskin_model_flat_draw_cached(
                    &slot,
                    draw,
                    [center[0] + x, center[1] + y],
                    size,
                    uv,
                    -90.0,
                    draw.tint,
                    BlendMode::Add,
                    140,
                    &mut generic,
                    index,
                    true,
                )
                .unwrap();
                expected.world_z = 7.0;
                let actual = draws.pop().unwrap();
                let expected = FlatDraw::TexturedMesh(expected);
                assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
            }
            assert_eq!(cached.stats().hits, generic.stats().hits);
            assert_eq!(cached.frame_stats(), generic.frame_stats());
            assert!(!compose_plain_model_note(
                &mut draws,
                &mut cached,
                &slot,
                binding,
                [0.0; 2],
                0.0,
                0.0,
                [0.0; 2],
                0.0,
                140,
                7.0,
            ));
            assert!(draws.is_empty());
        }
    }

    #[test]
    fn model_actor_rejects_missing_hidden_and_empty_models() {
        let mut missing = TestSlot::model();
        missing.model = None;
        assert!(
            noteskin_model_actor(
                &missing,
                [0.0; 2],
                [64.0; 2],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                BlendMode::Alpha,
                0,
            )
            .is_none()
        );

        let mut hidden = TestSlot::model();
        hidden.draw.visible = false;
        assert!(
            noteskin_model_actor(
                &hidden,
                [0.0; 2],
                [64.0; 2],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                BlendMode::Alpha,
                0,
            )
            .is_none()
        );

        let mut empty = TestSlot::model();
        empty
            .model
            .as_mut()
            .expect("test slot should have model")
            .vertices = Arc::from([]);
        assert!(
            noteskin_model_actor(
                &empty,
                [0.0; 2],
                [64.0; 2],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                BlendMode::Alpha,
                0,
            )
            .is_none()
        );

        let depth_sorted = TestSlot::model();
        assert!(
            noteskin_model_actor_from_draw_depth_sorted_affine_cached_geometry(
                &depth_sorted,
                ModelDrawState::default(),
                [0.0; 2],
                [64.0; 2],
                [0.0, 0.0, 1.0, 1.0],
                0.0,
                [1.0; 4],
                BlendMode::Alpha,
                0,
                Arc::<[TexturedMeshVertex]>::from([]),
                1,
            )
            .is_none()
        );
    }
}
