use crate as assets;
use deadlib_present::actors::{ActorResourceArena, SpriteSource as ActorSpriteSource};
use deadlib_present::texture::TextureContext;
use deadlib_render_core::{SamplerDesc, TexturedMeshVertex};
use deadsync_noteskin::ModelVertex;
use deadsync_noteskin::mine::{
    MINE_GRADIENT_SAMPLES, MineGradientSampleWarning, mine_fill_slots as crate_mine_fill_slots,
    mine_gradient_samples_from_slot, mine_gradient_slot_plan, mine_gradient_texture,
};
use deadsync_noteskin::model::{ItgModelSlotPlan, ItgTextureAnimation, ItgTextureState};
#[cfg(test)]
use deadsync_noteskin::script::apply_sprite_animation_script_plans;
use deadsync_noteskin::script::{
    ModelDrawProgram, ScriptCommand, apply_sprite_animation_command_plans, normalized_script_command,
    parse_script_bool, parse_script_number, split_script_token,
};
use deadsync_noteskin::{
    AnimationRate, ModelAutoRotKey, ModelDrawState, ModelEffectState, ModelMesh, ModelTweenCursor,
    ModelTweenSegment, NotePartAnimation, NotePartTextureTranslate, NoteskinSlot,
    SpriteAnimatedUvCache, SpriteAtlasUvCache, SpriteDefinition, SpriteFrameTiming, SpriteSlotPlan,
    SpriteSourcePlan, all_frames_sprite_slot_plan, generated_animation_sprite_slot_plan,
    itg_all_frames_sprite_slot_plan_from_path, itg_animation_sprite_slot_plan_from_path,
    itg_frame_sprite_slot_plan_from_path, itg_sprite_slot_plan_from_path, model_draw_at,
    model_draw_at_cursor, model_glow_with_draw, model_vertex_for_sprite,
    neg_rot_sin_cos, sprite_frame_index_from_phase_with_timing, sprite_frame_index_with_timing,
    sprite_scrolled_uv, sprite_sheet_frame, sprite_state_properties_animation_owned,
};
use deadlib_assets::texture_source_size;
use deadlib_log::warn;
use deadlib_hash::FxHashMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, LazyLock, Mutex, RwLock,
    atomic::{AtomicU64, Ordering},
};

#[derive(Debug)]
pub enum SpriteSource {
    Atlas {
        texture_key: Arc<str>,
        tex_dims: (u32, u32),
        texel_scale: [f32; 2],
        uv_cache: SpriteAtlasUvCache,
        cached_handle: AtomicU64,
        cached_generation: AtomicU64,
        cached_actor_texture: AtomicU64,
    },
    Animated {
        texture_key: Arc<str>,
        tex_dims: (u32, u32),
        texel_scale: [f32; 2],
        frame_size: [i32; 2],
        grid: (usize, usize),
        frame_count: usize,
        frame_indices: Option<Arc<[usize]>>,
        rate: AnimationRate,
        frame_durations: Option<Arc<[f32]>>,
        frame_timing: Option<SpriteFrameTiming>,
        uv_cache: SpriteAnimatedUvCache,
        cached_handle: AtomicU64,
        cached_generation: AtomicU64,
        cached_actor_texture: AtomicU64,
    },
}

// An empty explicit list uses the frame-index identity fallback while retaining
// the indexed sheet origin in UV caching, source rebuilds and pause handling.
static SEQUENTIAL_FRAME_INDICES: LazyLock<Arc<[usize]>> = LazyLock::new(|| Arc::from([]));

// Every sprite starts with these immutable empty model arrays. Share their
// two Arc headers instead of allocating them again for each loaded slot.
static EMPTY_MODEL_TIMELINE: LazyLock<Arc<[ModelTweenSegment]>> = LazyLock::new(|| Arc::from([]));
static EMPTY_MODEL_AUTO_ROT_KEYS: LazyLock<Arc<[ModelAutoRotKey]>> =
    LazyLock::new(|| Arc::from([]));

// Empty meshes share their immutable output header after the first use.
static EMPTY_MODEL_GEOMETRY: LazyLock<Arc<[TexturedMeshVertex]>> = LazyLock::new(|| Arc::from([]));

impl SpriteSource {
    pub fn texture_key(&self) -> &str {
        match self {
            Self::Atlas { texture_key, .. } => texture_key,
            Self::Animated { texture_key, .. } => texture_key,
        }
    }

    #[inline(always)]
    pub fn texture_key_shared(&self) -> Arc<str> {
        match self {
            Self::Atlas { texture_key, .. } => texture_key.clone(),
            Self::Animated { texture_key, .. } => texture_key.clone(),
        }
    }

    #[inline(always)]
    pub fn actor_texture_source(
        &self,
        arena: &ActorResourceArena,
        textures: &(impl TextureContext + ?Sized),
    ) -> ActorSpriteSource {
        let (texture_key, cached_handle, cached_generation, cached_actor_texture) = match self {
            Self::Atlas {
                texture_key,
                cached_handle,
                cached_generation,
                cached_actor_texture,
                ..
            }
            | Self::Animated {
                texture_key,
                cached_handle,
                cached_generation,
                cached_actor_texture,
                ..
            } => (
                texture_key,
                cached_handle,
                cached_generation,
                cached_actor_texture,
            ),
        };
        let generation = textures.texture_registry_generation();
        let mut handle = cached_handle.load(Ordering::Relaxed);
        if cached_generation.load(Ordering::Relaxed) != generation {
            handle = textures.texture_handle(texture_key.as_ref());
            cached_handle.store(handle, Ordering::Relaxed);
            cached_generation.store(generation, Ordering::Relaxed);
        }
        arena.texture_source(texture_key, handle, generation, cached_actor_texture)
    }

    pub fn frame_count(&self) -> usize {
        match self {
            Self::Atlas { .. } => 1,
            Self::Animated { frame_count, .. } => (*frame_count).max(1),
        }
    }

    pub const fn frame_size(&self) -> Option<[i32; 2]> {
        match self {
            Self::Atlas { .. } => None,
            Self::Animated { frame_size, .. } => Some(*frame_size),
        }
    }

    pub const fn is_beat_based(&self) -> bool {
        matches!(
            self,
            Self::Animated {
                rate: AnimationRate::FramesPerBeat(_),
                ..
            }
        )
    }

    pub const fn texel_scale(&self) -> [f32; 2] {
        match self {
            Self::Atlas { texel_scale, .. } | Self::Animated { texel_scale, .. } => *texel_scale,
        }
    }
}

static NEXT_SLOT_ID: AtomicU64 = AtomicU64::new(1);

#[inline(always)]
fn next_slot_id() -> u64 {
    let id = NEXT_SLOT_ID.fetch_add(1, Ordering::Relaxed);
    assert_ne!(id, 0, "noteskin slot ID space exhausted");
    id
}

#[derive(Debug)]
pub struct SpriteSlot {
    pub sphere_mapped: bool,
    pub model_animation_length: f32,
    model_texture_states: Arc<[ItgTextureState]>,
    model_texture_cycle_seconds: f32,
    /// Song/skin-owned image identities. Load and prewarm before gameplay;
    /// drawing only indexes this immutable, INI-bounded (1000 states) table.
    pub model_texture_keys: Arc<[Arc<str>]>,
    pub model_additive: Option<Arc<SpriteSlot>>,
    stable_id: u64,
    pub def: SpriteDefinition,
    pub(crate) base_rot_sin_cos: [f32; 2],
    pub source_size: [i32; 2],
    pub source: Arc<SpriteSource>,
    sprite_uv_scale: [f32; 2],
    pub animation_start_frame: usize,
    animation_start_time: f32,
    pub actor_frame_child: bool,
    pub uv_velocity: [f32; 2],
    pub custom_uv: Option<[f32; 4]>,
    /// A clipped sprite keeps sprite UV clocks despite using mesh geometry.
    pub sprite_mesh: bool,
    pub uv_offset: [f32; 2],
    pub uv_cycle_seconds: Option<f32>,
    /// Three-state beat receptor, activated eight beats before the first note.
    /// The transition worker replaces the initial -8 with the song's threshold.
    pub beat_receptor_start: Option<f32>,
    pub note_color_translate: bool,
    /// Shared only by material layers belonging to one parsed Model actor.
    pub model_actor: Option<Arc<()>>,
    pub model: Option<Arc<ModelMesh>>,
    /// Only an unresolved model may use a generated mine-core approximation.
    pub model_fallback: bool,
    pub model_draw: ModelDrawState,
    pub model_timeline: Arc<[ModelTweenSegment]>,
    pub model_effect: ModelEffectState,
    /// Explosion wrappers keep their own animation and inherited draw state.
    pub(super) actor_frame_programs: Option<Arc<[ModelDrawProgram]>>,
    pub model_auto_rot_total_frames: f32,
    pub model_auto_rot_z_keys: Arc<[ModelAutoRotKey]>,
}

impl Clone for SpriteSlot {
    fn clone(&self) -> Self {
        Self {
            sphere_mapped: self.sphere_mapped,
            model_animation_length: self.model_animation_length,
            model_texture_states: Arc::clone(&self.model_texture_states),
            model_texture_cycle_seconds: self.model_texture_cycle_seconds,
            model_texture_keys: Arc::clone(&self.model_texture_keys),
            model_additive: self.model_additive.clone(),
            stable_id: next_slot_id(),
            def: self.def.clone(),
            base_rot_sin_cos: self.base_rot_sin_cos,
            source_size: self.source_size,
            source: self.source.clone(),
            sprite_uv_scale: self.sprite_uv_scale,
            animation_start_frame: self.animation_start_frame,
            animation_start_time: self.animation_start_time,
            actor_frame_child: self.actor_frame_child,
            uv_velocity: self.uv_velocity,
            custom_uv: self.custom_uv,
            sprite_mesh: self.sprite_mesh,
            uv_offset: self.uv_offset,
            uv_cycle_seconds: self.uv_cycle_seconds,
            beat_receptor_start: self.beat_receptor_start,
            note_color_translate: self.note_color_translate,
            model_actor: self.model_actor.clone(),
            model: self.model.clone(),
            model_fallback: self.model_fallback,
            model_draw: self.model_draw,
            model_timeline: self.model_timeline.clone(),
            model_effect: self.model_effect,
            actor_frame_programs: self.actor_frame_programs.clone(),
            model_auto_rot_total_frames: self.model_auto_rot_total_frames,
            model_auto_rot_z_keys: self.model_auto_rot_z_keys.clone(),
        }
    }
}

impl SpriteSlot {
    pub fn model_texture_states(&self) -> &[ItgTextureState] {
        &self.model_texture_states
    }

    fn set_model_texture_states(&mut self, states: Arc<[ItgTextureState]>) {
        self.model_texture_cycle_seconds =
            states.iter().fold(0.0_f32, |sum, state| sum + state.delay);
        self.model_texture_states = states;
    }

    #[inline(always)]
    pub fn set_rotation_deg(&mut self, rotation_deg: i32) {
        self.def.rotation_deg = rotation_deg;
        self.base_rot_sin_cos = neg_rot_sin_cos(rotation_deg);
    }

    #[inline(always)]
    #[must_use]
    pub const fn base_rot_sin_cos(&self) -> [f32; 2] {
        self.base_rot_sin_cos
    }

    #[must_use]
    pub fn texture_key(&self) -> &str {
        self.source.texture_key()
    }

    #[inline(always)]
    #[must_use]
    pub fn texture_key_shared(&self) -> Arc<str> {
        self.source.texture_key_shared()
    }

    #[inline(always)]
    pub fn actor_texture_source(
        &self,
        arena: &ActorResourceArena,
        textures: &(impl TextureContext + ?Sized),
    ) -> ActorSpriteSource {
        self.source.actor_texture_source(arena, textures)
    }

    #[must_use]
    pub const fn size(&self) -> [i32; 2] {
        self.def.size
    }

    #[inline(always)]
    #[must_use]
    pub fn logical_size(&self) -> [f32; 2] {
        <Self as NoteskinSlot>::logical_size(self)
    }

    #[must_use]
    pub fn frame_index(&self, time: f32, beat: f32) -> usize {
        if !self.model_texture_states.is_empty() {
            return self.model_frame_at(time + self.animation_start_time);
        }
        if let Some(start) = self.beat_receptor_start {
            return if beat < start {
                2
            } else {
                usize::from((1.0..9.0).contains(&(beat * 10.0).rem_euclid(10.0)))
            };
        }
        match self.source.as_ref() {
            SpriteSource::Atlas { .. } => 0,
            SpriteSource::Animated {
                rate,
                frame_count,
                frame_durations,
                frame_timing,
                ..
            } => sprite_frame_index_with_timing(
                *frame_count,
                *rate,
                frame_durations.as_deref(),
                *frame_timing,
                time + self.animation_start_time,
                beat + self.animation_start_time,
            ),
        }
    }

    #[must_use]
    pub fn frame_index_from_phase(&self, phase: f32) -> usize {
        if !self.model_texture_states.is_empty() {
            return self.model_frame_at(phase * self.model_texture_cycle_seconds);
        }
        match self.source.as_ref() {
            SpriteSource::Atlas { .. } => 0,
            SpriteSource::Animated {
                frame_count,
                frame_durations,
                frame_timing,
                ..
            } => sprite_frame_index_from_phase_with_timing(
                *frame_count,
                frame_durations.as_deref(),
                *frame_timing,
                phase,
            ),
        }
    }

    // NoteDisplay seeks the Model; standalone song Models use recorded Update
    // history instead. Match AnimatedTexture::SetSecondsIntoAnimation here.
    fn model_frame_at(&self, seconds: f32) -> usize {
        let cycle = self.model_texture_cycle_seconds;
        if cycle <= f32::EPSILON || !cycle.is_finite() {
            return 0;
        }
        let mut seconds = seconds % cycle;
        for (index, state) in self.model_texture_states.iter().enumerate() {
            if seconds < state.delay {
                return index;
            }
            seconds -= state.delay;
        }
        0
    }

    #[must_use]
    pub fn model_draw_at(&self, time: f32, beat: f32) -> ModelDrawState {
        let draw = model_draw_at(
            self.model_draw,
            self.model_timeline.as_ref(),
            self.model_effect,
            self.model_auto_rot_total_frames,
            self.model_auto_rot_z_keys.as_ref(),
            time,
            beat,
        );
        self.apply_actor_frames(draw, time, beat)
    }

    #[inline(always)]
    pub fn model_draw_at_cursor(
        &self,
        time: f32,
        beat: f32,
        cursor: &mut ModelTweenCursor,
    ) -> ModelDrawState {
        let draw = model_draw_at_cursor(
            self.model_draw,
            self.model_timeline.as_ref(),
            self.model_effect,
            self.model_auto_rot_total_frames,
            self.model_auto_rot_z_keys.as_ref(),
            [time, beat],
            cursor,
        );
        self.apply_actor_frames(draw, time, beat)
    }

    fn apply_actor_frames(&self, mut draw: ModelDrawState, time: f32, beat: f32) -> ModelDrawState {
        if let Some(parents) = &self.actor_frame_programs {
            for (base, timeline, effect) in parents.iter() {
                let parent = model_draw_at(*base, timeline, *effect, 0.0, &[], time, beat);
                for axis in 0..3 {
                    draw.pos[axis] += parent.pos[axis];
                    draw.rot[axis] += parent.rot[axis];
                    draw.zoom[axis] *= parent.zoom[axis];
                }
                for channel in 0..4 {
                    draw.tint[channel] *= parent.tint[channel];
                }
                draw.visible &= parent.visible;
                // ActorFrame does not set render states for its children.
                // In particular, the Sprite retains its own blend mode.
            }
        }
        draw
    }

    #[inline(always)]
    #[must_use]
    pub fn model_glow_with_draw(
        &self,
        draw: ModelDrawState,
        time: f32,
        beat: f32,
        diffuse_alpha: f32,
    ) -> Option<[f32; 4]> {
        let glow = model_glow_with_draw(draw, self.model_effect, time, beat, diffuse_alpha);
        let Some(parents) = &self.actor_frame_programs else {
            return glow;
        };
        let mut glow = glow.unwrap_or(draw.glow);
        for (base, timeline, effect) in parents.iter() {
            let parent = model_draw_at(*base, timeline, *effect, 0.0, &[], time, beat);
            if let Some(parent_glow) =
                model_glow_with_draw(parent, *effect, time, beat, parent.tint[3])
            {
                // Actor::PreDraw combines an ActorFrame's internal glow using Screen.
                for channel in 0..4 {
                    glow[channel] += parent_glow[channel] * (1.0 - glow[channel]);
                }
            }
        }
        (glow[3] > f32::EPSILON).then_some(glow)
    }

    #[inline(always)]
    #[must_use]
    pub fn model_glow_at(&self, time: f32, beat: f32, diffuse_alpha: f32) -> Option<[f32; 4]> {
        self.model_glow_with_draw(
            self.model_draw_at(time, beat),
            time,
            beat,
            diffuse_alpha,
        )
    }

    #[must_use]
    pub const fn uv_uses_phase(&self) -> bool {
        self.model.is_some() && !self.sprite_mesh
    }

    #[must_use]
    pub fn uv_for_frame_at(&self, frame_index: usize, elapsed: f32) -> [f32; 4] {
        if let Some(mut uv) = self.custom_uv {
            for axis in 0..2 {
                let shift = self.uv_velocity[axis] * elapsed;
                uv[axis] += shift;
                uv[axis + 2] += shift;
                let wrap = uv[axis].floor();
                uv[axis] -= wrap;
                uv[axis + 2] -= wrap;
            }
            return uv;
        }
        let uv = self.uv_for_frame(frame_index);

        // ITG model textures can scroll via AnimatedTexture TexVelocity/TexOffset.
        // NoteDisplay seeks its cached Model before drawing. Foreground Model
        // Update history is captured separately by the song Lua compiler.
        let scale = self.uv_translation_scale();
        sprite_scrolled_uv(
            uv,
            [
                self.uv_velocity[0] * scale[0],
                self.uv_velocity[1] * scale[1],
            ],
            [self.uv_offset[0] * scale[0], self.uv_offset[1] * scale[1]],
            elapsed,
            self.model
                .is_some()
                .then_some(self.uv_cycle_seconds)
                .flatten(),
        )
    }

    /// Cached image coordinates before any native material translation.
    pub fn uv_for_frame(&self, frame_index: usize) -> [f32; 4] {
        if !self.model_texture_states.is_empty() {
            return [0.0, 0.0, 1.0, 1.0];
        }
        match self.source.as_ref() {
            SpriteSource::Atlas { uv_cache, .. } => uv_cache.get(self.model.is_none()),
            SpriteSource::Animated {
                frame_indices,
                uv_cache,
                ..
            } => uv_cache.get(frame_indices.as_deref(), frame_index, self.model.is_none()),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn model_uv_params(&self, uv_rect: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
        let atlas_origin = if !self.model_texture_states.is_empty() {
            Some([0.0; 2])
        } else {
            match self.source.as_ref() {
                SpriteSource::Atlas { uv_cache, .. } => {
                    let uv = uv_cache.get(false);
                    Some([uv[0], uv[1]])
                }
                SpriteSource::Animated { .. } => None,
            }
        };
        deadsync_noteskin::model_texture_uv_params_cached(uv_rect, atlas_origin)
    }
}

impl NoteskinSlot for SpriteSlot {
    #[inline(always)]
    fn sprite_def(&self) -> &SpriteDefinition {
        &self.def
    }

    #[inline(always)]
    fn source_size(&self) -> [i32; 2] {
        self.source_size
    }

    #[inline(always)]
    #[allow(clippy::use_self)]
    fn texture_key_shared(&self) -> Arc<str> {
        SpriteSlot::texture_key_shared(self)
    }

    #[inline(always)]
    fn uv_uses_phase(&self) -> bool {
        Self::uv_uses_phase(self)
    }

    fn model_texture_keys(&self) -> &[Arc<str>] {
        &self.model_texture_keys
    }

    fn model_additive_keys(&self) -> &[Arc<str>] {
        self.model_additive
            .as_ref()
            .map_or(&[], |slot| &slot.model_texture_keys)
    }

    fn model(&self) -> Option<&ModelMesh> {
        self.model.as_deref()
    }

    fn model_actor_id(&self) -> Option<usize> {
        self.model_actor.as_ref().map(|actor| Arc::as_ptr(actor) as usize)
    }

    fn model_is_sprite_mesh(&self) -> bool {
        self.sprite_mesh
    }

    fn model_seconds_from_phase(&self, phase: f32) -> f32 {
        phase * self.model_animation_length
    }

    fn model_texture_mode(&self) -> u8 {
        u8::from(self.sphere_mapped)
            | self
                .model_additive
                .as_ref()
                .map_or(0, |slot| 4 | (u8::from(slot.sphere_mapped) << 1))
    }

    fn model_additive(&self, seconds: f32) -> Option<(Arc<str>, [f32; 4])> {
        let slot = self.model_additive.as_ref()?;
        let frame = slot.frame_index(seconds, 0.0);
        Some((slot.model_texture_at(seconds), slot.uv_for_frame(frame)))
    }

    fn model_cull_back(&self) -> bool {
        !self.sprite_mesh
    }

    #[inline(always)]
    fn base_rot_sin_cos(&self) -> [f32; 2] {
        Self::base_rot_sin_cos(self)
    }

    #[inline(always)]
    fn frame_count(&self) -> usize {
        if self.model_texture_states.is_empty() {
            self.source.frame_count()
        } else {
            self.model_texture_states.len()
        }
    }

    #[inline(always)]
    fn animation_is_beat_based(&self) -> bool {
        self.source.is_beat_based()
    }

    fn actor_frame_child(&self) -> bool {
        self.actor_frame_child
    }

    fn animation_start_time(&self) -> f32 {
        self.animation_start_time
    }

    #[inline(always)]
    fn frame_index(&self, time: f32, beat: f32) -> usize {
        Self::frame_index(self, time, beat)
    }

    #[inline(always)]
    fn frame_index_from_phase(&self, phase: f32) -> usize {
        Self::frame_index_from_phase(self, phase)
    }

    #[inline(always)]
    fn uv_for_frame_at(&self, frame_index: usize, elapsed: f32) -> [f32; 4] {
        Self::uv_for_frame_at(self, frame_index, elapsed)
    }

    #[inline]
    fn static_note_uv(&self, translation: Option<[f32; 2]>) -> Option<[f32; 4]> {
        let SpriteSource::Atlas { uv_cache, .. } = self.source.as_ref() else {
            return None;
        };
        if !self.model_texture_states.is_empty()
            || self.custom_uv.is_some()
            || self.uv_velocity != [0.0; 2]
            || self.uv_offset != [0.0; 2]
        {
            return None;
        }
        let uv = uv_cache.get(self.model.is_none());
        Some(if let Some(translation) = translation {
            self.translate_note_uv(uv, translation)
        } else {
            uv
        })
    }

    fn uv_translation_scale(&self) -> [f32; 2] {
        if !self.model_texture_states.is_empty() {
            return [1.0; 2];
        }
        if self.uv_uses_phase()
            && self.custom_uv.is_none()
            && let SpriteSource::Animated {
                frame_size,
                texel_scale,
                ..
            } = self.source.as_ref()
        {
            return [
                frame_size[0] as f32 * texel_scale[0],
                frame_size[1] as f32 * texel_scale[1],
            ];
        }
        if self.uv_uses_phase() {
            [1.0; 2]
        } else {
            self.sprite_uv_scale
        }
    }

    #[inline(always)]
    #[allow(clippy::use_self)]
    fn model_draw_at(&self, time: f32, beat: f32) -> ModelDrawState {
        SpriteSlot::model_draw_at(self, time, beat)
    }

    fn fixed_model_draw(&self) -> Option<ModelDrawState> {
        use deadsync_noteskin::draw::model_draw_is_fixed;

        self.model.as_ref()?;
        let fixed = model_draw_is_fixed(
            &self.model_timeline,
            self.model_effect,
            self.model_auto_rot_total_frames,
            &self.model_auto_rot_z_keys,
        ) && self.actor_frame_programs.as_ref().is_none_or(|parents| {
            parents
                .iter()
                .all(|(_, timeline, effect)| model_draw_is_fixed(timeline, *effect, 0.0, &[]))
        });
        fixed.then(|| self.model_draw_at(0.0, 0.0))
    }

    #[inline(always)]
    fn stable_id(&self) -> u64 {
        self.stable_id
    }

    #[inline(always)]
    fn model_draw_at_cursor(
        &self,
        time: f32,
        beat: f32,
        cursor: &mut ModelTweenCursor,
    ) -> ModelDrawState {
        Self::model_draw_at_cursor(self, time, beat, cursor)
    }

    #[inline(always)]
    fn model_glow_with_draw(
        &self,
        draw: ModelDrawState,
        time: f32,
        beat: f32,
        diffuse_alpha: f32,
    ) -> Option<[f32; 4]> {
        Self::model_glow_with_draw(self, draw, time, beat, diffuse_alpha)
    }

    #[inline(always)]
    fn model_uv_params(&self, uv_rect: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
        Self::model_uv_params(self, uv_rect)
    }
}

#[inline(always)]
#[must_use]
/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn build_model_geometry(slot: &SpriteSlot) -> Arc<[TexturedMeshVertex]> {
    let model = slot
        .model
        .as_ref()
        .expect("model geometry requested for non-model noteskin slot");
    if model.vertices.is_empty() {
        return Arc::clone(&EMPTY_MODEL_GEOMETRY);
    }
    let texture_mode = f32::from(slot.model_texture_mode());
    // Mapping the exact-length slice iterator builds the final Arc directly.
    model
        .vertices
        .iter()
        .copied()
        .map(|vertex| {
            let vertex = model_vertex_for_sprite(&slot.def, vertex);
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

#[must_use]
pub fn test_model_slot() -> SpriteSlot {
    SpriteSlot {
        sphere_mapped: false,
        model_animation_length: 1.0,
        model_texture_states: Arc::from([]),
        model_texture_cycle_seconds: 0.0,
        model_texture_keys: Arc::from([]),
        model_additive: None,
        stable_id: next_slot_id(),
        def: SpriteDefinition::default(),
        base_rot_sin_cos: [0.0, 1.0],
        source_size: [64, 64],
        sprite_uv_scale: [1.0; 2],
        animation_start_frame: 0,
        animation_start_time: 0.0,
        actor_frame_child: false,
        model_fallback: false,
        source: Arc::new(SpriteSource::Atlas {
            texture_key: Arc::from("test"),
            tex_dims: (64, 64),
            texel_scale: [1.0 / 64.0, 1.0 / 64.0],
            uv_cache: SpriteAtlasUvCache::new(
                [1.0 / 64.0, 1.0 / 64.0],
                &SpriteDefinition::default(),
            ),
            cached_handle: AtomicU64::new(deadlib_render_core::INVALID_TEXTURE_HANDLE),
            cached_generation: AtomicU64::new(u64::MAX),
            cached_actor_texture: AtomicU64::new(0),
        }),
        uv_velocity: [0.0, 0.0],
        custom_uv: None,
        sprite_mesh: false,
        uv_offset: [0.0, 0.0],
        uv_cycle_seconds: None,
        beat_receptor_start: None,
        note_color_translate: false,
        model_actor: None,
        model: Some(Arc::new(ModelMesh {
            material: None,
            vertices: Arc::from([ModelVertex {
                normal: [0.0, 0.0, 1.0],
                pos: [0.0, 0.0, 0.0],
                uv: [0.0, 0.0],
                tex_matrix_scale: [1.0, 1.0],
            }]),
            bounds: [0.0; 6],
        })),
        model_draw: ModelDrawState::default(),
        model_timeline: Arc::<[ModelTweenSegment]>::from([]),
        model_effect: ModelEffectState::default(),
        actor_frame_programs: None,
        model_auto_rot_total_frames: 0.0,
        model_auto_rot_z_keys: Arc::<[ModelAutoRotKey]>::from([]),
    }
}

pub(super) type TextureKeyCache = RwLock<FxHashMap<PathBuf, Option<String>>>;
const MAX_TEXTURE_KEYS: usize = 4096;
// Load workers retain path identities until a source/runtime-cache clear.
// Readers run concurrently; path discovery and filesystem probes happen outside
// the write lock. The 4096-entry cap saturates without eviction. Hits clone one
// key; misses do path/I/O work only at load boundaries, never in gameplay.
// clear_source_caches frees entries on the transition caller and logs counts.
static TEXTURE_KEYS: LazyLock<TextureKeyCache> = LazyLock::new(|| {
    RwLock::new(FxHashMap::with_capacity_and_hasher(
        MAX_TEXTURE_KEYS,
        Default::default(),
    ))
});

pub fn itg_texture_key(path: &Path, keys: &TextureKeyCache) -> Option<String> {
    if path == Path::new(deadsync_noteskin::model::MODEL_WHITE_TEXTURE) {
        return Some(deadlib_assets::WHITE_TEXTURE_KEY.to_string());
    }
    if let Some(key) = keys
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(path)
    {
        return key.clone();
    }
    let dirs = crate::paths();
    let asset_relative_path = dirs
        .strip_asset_prefix(path)
        .map(Path::to_path_buf)
        .or_else(|| path.strip_prefix("assets").ok().map(Path::to_path_buf))
        .or_else(|| workspace_asset_relative_path(path));
    let key = deadsync_noteskin::itg::texture_key_for_path(
        asset_relative_path.as_deref(),
        path,
        asset_relative_path.is_none() && path.is_file(),
    );
    let mut keys = keys
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if keys.len() < MAX_TEXTURE_KEYS {
        keys.insert(path.to_path_buf(), key.clone());
    }
    key
}

fn workspace_asset_relative_path(path: &Path) -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir()
        && let Some(relative) = workspace_asset_relative_path_from_base(path, &cwd)
    {
        return Some(relative);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
        && let Some(relative) = workspace_asset_relative_path_from_base(path, exe_dir)
    {
        return Some(relative);
    }
    workspace_asset_relative_path_from_base(path, Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn workspace_asset_relative_path_from_base(path: &Path, base: &Path) -> Option<PathBuf> {
    for ancestor in base.ancestors() {
        for asset_root in [
            ancestor.join("assets"),
            ancestor.join("deadsync").join("assets"),
        ] {
            if let Ok(relative) = path.strip_prefix(asset_root) {
                return Some(relative.to_path_buf());
            }
        }
    }
    None
}

pub fn itg_register_texture_dims_for_path(path: &Path) {
    if path == Path::new(deadsync_noteskin::model::MODEL_WHITE_TEXTURE) {
        return;
    }
    let Some(key) = itg_texture_key(path, &TEXTURE_KEYS) else {
        return;
    };
    if assets::texture_dims(&key).is_some() {
        return;
    }
    if let Ok((w, h)) = texture_source_size(path) {
        assets::register_texture_dims(&key, w, h);
    }
}

pub fn itg_model_slot_from_texture_path(path: &Path) -> Option<SpriteSlot> {
    itg_register_texture_dims_for_path(path);
    itg_slot_from_path(path)
}

pub fn apply_model_slot_plan(slot: &mut SpriteSlot, plan: ItgModelSlotPlan) {
    if plan.model.is_some() && !slot.sprite_mesh && !plan.texture_states.is_empty() {
        bind_model_source(slot);
    }
    slot.sphere_mapped = plan.sphere_mapped;
    slot.model_animation_length = plan.animation_length;
    slot.set_model_texture_states(plan.texture_states);
    slot.model_additive = plan.additive.and_then(|texture| {
        let mut additive = itg_slot_from_path_all_frames(&texture.texture_path, None, false)?;
        additive.sphere_mapped = texture.sphere_mapped;
        additive.set_model_texture_states(texture.states);
        additive.model = plan.model.clone();
        if additive.model.is_some() && !additive.model_texture_states.is_empty() {
            bind_model_source(&mut additive);
        }
        if let Some(animation) = texture.animation {
            match model_image_keys(&animation) {
                Ok(keys) => additive.model_texture_keys = keys,
                Err(error) => warn!(
                    "Model additive texture '{}': {error}",
                    animation.path.display()
                ),
            }
        }
        Some(Arc::new(additive))
    });
    if let Some(animation) = plan.texture_animation {
        match model_image_keys(&animation) {
            Ok(keys) => slot.model_texture_keys = keys,
            Err(error) => warn!(
                "Model texture animation '{}': {error}",
                animation.path.display()
            ),
        }
    }
    slot.model_fallback = plan.model.is_none();
    slot.model_actor = plan.actor;
    slot.model = plan.model;
    slot.model_draw = plan.model_draw;
    slot.model_timeline = plan.model_timeline;
    slot.model_effect = plan.model_effect;
    slot.model_auto_rot_total_frames = plan.model_auto_rot_total_frames;
    slot.model_auto_rot_z_keys = plan.model_auto_rot_z_keys;
    slot.note_color_translate = plan.note_color_translate;
    slot.uv_velocity = plan.uv_velocity;
    slot.uv_offset = plan.uv_offset;
    slot.uv_cycle_seconds = plan.uv_cycle_seconds;
}

// Keep actual image identities and dimensions; native Model textures never
// share a Sprite atlas. All I/O happens while the asset worker loads the skin.
fn model_image_keys(animation: &ItgTextureAnimation) -> Result<Arc<[Arc<str>]>, String> {
    animation
        .frames
        .iter()
        .map(|frame| {
            let (width, height) =
                texture_source_size(&frame.path).map_err(|error| error.to_string())?;
            let key = crate::textures::model_texture_key(&crate::textures::canonical_texture_key(&frame.path));
            let job = crate::textures::texture_decode_job(&key, true);
            let [width, height] = deadlib_assets::texture_image_size([width, height], &job.hints)
                .map_err(|error| error.to_string())?;
            assets::register_texture_dims(&key, width, height);
            Ok(Arc::<str>::from(key))
        })
        .collect()
}

fn bind_model_source(slot: &mut SpriteSlot) {
    let key = crate::textures::model_texture_key(slot.texture_key());
    if key == slot.texture_key() { return; }
    let dims = match slot.source.as_ref() {
        SpriteSource::Atlas { tex_dims, .. } | SpriteSource::Animated { tex_dims, .. } => *tex_dims,
    };
    let job = crate::textures::texture_decode_job(&key, true);
    if let Ok([width, height]) = deadlib_assets::texture_image_size([dims.0, dims.1], &job.hints) {
        assets::register_texture_dims(&key, width, height);
    }
    // Replace the worker-owned source; shared Sprite sources retain their raw
    // image identity, dimensions and UV cache. Native Model states own timing.
    replace_sprite_source(&mut slot.source, atlas_source(key.into(), dims, &slot.def));
}

pub fn load_itg_model_slots(
    meshes: &Path,
    materials: &Path,
    bones: &Path,
) -> Result<Arc<[SpriteSlot]>, String> {
    let paths = [meshes, materials, bones].map(|path| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            resolve_asset_path(path)
        }
    });
    deadsync_noteskin::itg_load_model_slots(
        &paths[0],
        &paths[1],
        &paths[2],
        itg_model_slot_from_texture_path,
        apply_model_slot_plan,
    )
    .map(Arc::from)
}

fn texture_texel_scale(tex_dims: (u32, u32)) -> [f32; 2] {
    [
        1.0 / tex_dims.0.max(1) as f32,
        1.0 / tex_dims.1.max(1) as f32,
    ]
}

fn atlas_source(
    texture_key: Arc<str>,
    tex_dims: (u32, u32),
    def: &SpriteDefinition,
) -> SpriteSource {
    let texel_scale = texture_texel_scale(tex_dims);
    SpriteSource::Atlas {
        texture_key,
        tex_dims,
        texel_scale,
        uv_cache: SpriteAtlasUvCache::new(texel_scale, def),
        cached_handle: AtomicU64::new(deadlib_render_core::INVALID_TEXTURE_HANDLE),
        cached_generation: AtomicU64::new(u64::MAX),
        cached_actor_texture: AtomicU64::new(0),
    }
}

fn animated_source(
    texture_key: Arc<str>,
    tex_dims: (u32, u32),
    frame_size: [i32; 2],
    grid: (usize, usize),
    frame_count: usize,
    frame_indices: Option<Arc<[usize]>>,
    rate: AnimationRate,
    frame_durations: Option<Arc<[f32]>>,
    def: &SpriteDefinition,
) -> SpriteSource {
    let texel_scale = texture_texel_scale(tex_dims);
    let frame_timing = frame_durations
        .as_deref()
        .map(|durations| SpriteFrameTiming::new(frame_count, durations));
    let uv_cache = SpriteAnimatedUvCache::new(
        texel_scale,
        def,
        frame_size,
        [grid.0, grid.1],
        frame_count,
        frame_indices.is_some(),
    );
    SpriteSource::Animated {
        texture_key,
        tex_dims,
        texel_scale,
        frame_size,
        grid,
        frame_count,
        frame_indices,
        rate,
        frame_durations,
        frame_timing,
        uv_cache,
        cached_handle: AtomicU64::new(deadlib_render_core::INVALID_TEXTURE_HANDLE),
        cached_generation: AtomicU64::new(u64::MAX),
        cached_actor_texture: AtomicU64::new(0),
    }
}

fn replace_sprite_source(current: &mut Arc<SpriteSource>, source: SpriteSource) {
    if let Some(current) = Arc::get_mut(current) {
        *current = source;
    } else {
        *current = Arc::new(source);
    }
}

fn source_from_plan(plan: SpriteSourcePlan, def: &SpriteDefinition) -> Arc<SpriteSource> {
    match plan {
        SpriteSourcePlan::Atlas {
            texture_key,
            tex_dims,
        } => Arc::new(atlas_source(texture_key.into(), tex_dims, def)),
        SpriteSourcePlan::Animated {
            texture_key,
            tex_dims,
            frame_size,
            grid,
            frame_count,
            frame_indices,
            rate,
            frame_durations,
        } => Arc::new(animated_source(
            texture_key.into(),
            tex_dims,
            frame_size,
            grid,
            frame_count,
            frame_indices.map(|indices| {
                if indices.is_empty() {
                    Arc::clone(&SEQUENTIAL_FRAME_INDICES)
                } else {
                    Arc::from(indices)
                }
            }),
            rate,
            frame_durations.map(Arc::<[f32]>::from),
            def,
        )),
    }
}

fn slot_from_plan(plan: SpriteSlotPlan) -> SpriteSlot {
    let def = plan.def;
    let source = source_from_plan(plan.source, &def);
    let tex_dims = match source.as_ref() {
        SpriteSource::Atlas { tex_dims, .. } | SpriteSource::Animated { tex_dims, .. } => *tex_dims,
    };
    let sprite_uv_scale =
        crate::textures::native_sprite_uv_scale(source.texture_key(), [tex_dims.0, tex_dims.1]);
    SpriteSlot {
        sphere_mapped: false,
        model_animation_length: 1.0,
        model_texture_states: Arc::from([]),
        model_texture_cycle_seconds: 0.0,
        model_texture_keys: Arc::from([]),
        model_additive: None,
        stable_id: next_slot_id(),
        def,
        base_rot_sin_cos: [0.0, 1.0],
        source_size: plan.source_size,
        source,
        sprite_uv_scale,
        animation_start_frame: 0,
        animation_start_time: 0.0,
        actor_frame_child: false,
        model_fallback: false,
        uv_velocity: [0.0, 0.0],
        custom_uv: None,
        sprite_mesh: false,
        uv_offset: [0.0, 0.0],
        uv_cycle_seconds: None,
        beat_receptor_start: None,
        note_color_translate: plan.note_color_translate,
        model_actor: None,
        model: None,
        model_draw: ModelDrawState::default(),
        model_timeline: Arc::clone(&EMPTY_MODEL_TIMELINE),
        model_effect: ModelEffectState::default(),
        actor_frame_programs: None,
        model_auto_rot_total_frames: 0.0,
        model_auto_rot_z_keys: Arc::clone(&EMPTY_MODEL_AUTO_ROT_KEYS),
    }
}

pub fn itg_slot_from_path(path: &Path) -> Option<SpriteSlot> {
    itg_sprite_slot_plan_from_path(
        path,
        |path| itg_texture_key(path, &TEXTURE_KEYS),
        texture_dimensions,
        assets::texture_source_frame_dims_from_real,
    )
    .map(slot_from_plan)
}

pub fn itg_apply_frame_override(slot: &mut SpriteSlot, frame: usize) {
    if let SpriteSource::Animated {
        frame_count,
        frame_durations,
        rate,
        ..
    } = slot.source.as_ref()
    {
        // setstate selects an animation state, not a new atlas origin.
        slot.animation_start_frame = frame.min(frame_count.saturating_sub(1));
        slot.animation_start_time = frame_durations.as_ref().map_or_else(
            || match rate {
                AnimationRate::FramesPerSecond(rate) | AnimationRate::FramesPerBeat(rate)
                    if *rate > 0.0 =>
                {
                    slot.animation_start_frame as f32 / rate
                }
                _ => 0.0,
            },
            |durations| durations.iter().take(slot.animation_start_frame).sum(),
        );
        return;
    }
    let (tex_w, tex_h) = match slot.source.as_ref() {
        SpriteSource::Atlas { tex_dims, .. } | SpriteSource::Animated { tex_dims, .. } => *tex_dims,
    };
    let (grid_x, grid_y) = assets::sprite_sheet_dims(slot.texture_key());
    let plan = sprite_sheet_frame(
        [tex_w, tex_h],
        [grid_x.max(1) as usize, grid_y.max(1) as usize],
        frame,
    );
    slot.def.src = plan.def.src;
    slot.def.size = plan.def.size;
    let source = atlas_source(slot.texture_key_shared(), (tex_w, tex_h), &slot.def);
    replace_sprite_source(&mut slot.source, source);
}

pub fn itg_slot_from_path_with_frame(path: &Path, frame: usize) -> Option<SpriteSlot> {
    itg_frame_sprite_slot_plan_from_path(
        path,
        frame,
        |path| itg_texture_key(path, &TEXTURE_KEYS),
        texture_dimensions,
        assets::sprite_sheet_dims,
        assets::texture_source_frame_dims_from_real,
    )
    .map(slot_from_plan)
}

pub(super) fn itg_apply_actor_frame_override(slot: &mut SpriteSlot, frame: usize) {
    // A wrapper's Frames={{Frame=n}} replaces the state table with one state.
    // Unlike Sprite:setstate, it does not keep cycling the original sheet.
    itg_apply_frame_override(slot, frame);
    freeze_sprite_animation(slot);
}

pub(super) fn itg_note_animation_source(
    slot: &SpriteSlot,
    animation: NotePartAnimation,
    translate: NotePartTextureTranslate,
    beat_based: bool,
) -> Option<Arc<SpriteSource>> {
    if slot.model.is_some() || matches!(slot.source.as_ref(), SpriteSource::Animated { .. }) {
        return None;
    }
    let key = slot.texture_key();
    let (grid_x, grid_y) = assets::sprite_sheet_dims(key);
    let (grid_x, grid_y) = (grid_x.max(1) as usize, grid_y.max(1) as usize);
    if grid_x.saturating_mul(grid_y) <= 1 {
        return None;
    }

    let color_x = translate.note_color_spacing[0].abs() > f32::EPSILON;
    let color_y = translate.note_color_spacing[1].abs() > f32::EPSILON;
    if color_x && color_y {
        return None;
    }
    let frame_w = slot.def.size[0].abs().max(1);
    let frame_h = slot.def.size[1].abs().max(1);
    let base_col = (slot.def.src[0].max(0) / frame_w) as usize % grid_x;
    let base_row = (slot.def.src[1].max(0) / frame_h) as usize % grid_y;
    let frame_count = match (color_x, color_y) {
        (false, false) => grid_x * grid_y,
        (true, false) => grid_y,
        (false, true) => grid_x,
        (true, true) => unreachable!(),
    };
    if frame_count <= 1 {
        return None;
    }
    // Explicit empty indices preserve the existing sheet-origin semantics.
    // Small color lanes stage on the stack; large lanes collect into their
    // final Arc without allocating and copying a temporary Vec.
    let frame_indices = if !color_x && !color_y {
        Arc::clone(&SEQUENTIAL_FRAME_INDICES)
    } else {
        let index = |frame| {
            if color_x {
                frame * grid_x + base_col
            } else {
                base_row * grid_x + frame
            }
        };
        if frame_count <= 64 {
            let mut indices = [0; 64];
            for (frame, value) in indices[..frame_count].iter_mut().enumerate() {
                *value = index(frame);
            }
            Arc::from(&indices[..frame_count])
        } else {
            (0..frame_count).map(index).collect()
        }
    };

    let tex_dims = match slot.source.as_ref() {
        SpriteSource::Atlas { tex_dims, .. } => *tex_dims,
        SpriteSource::Animated { .. } => return None,
    };
    let frames_per_cycle = frame_count as f32 / animation.length.max(1e-6);
    Some(Arc::new(animated_source(
        slot.texture_key_shared(),
        tex_dims,
        [frame_w, frame_h],
        (grid_x, grid_y),
        frame_count,
        Some(frame_indices),
        if beat_based {
            AnimationRate::FramesPerBeat(frames_per_cycle)
        } else {
            AnimationRate::FramesPerSecond(frames_per_cycle)
        },
        None,
        &slot.def,
    )))
}

pub fn itg_slot_from_path_animated(
    path: &Path,
    frame0: usize,
    frame_count: usize,
    frame_indices: Option<&[usize]>,
    frame_delays: Option<&[f32]>,
    beat_based: bool,
) -> Option<SpriteSlot> {
    itg_animation_sprite_slot_plan_from_path(
        path,
        frame0,
        frame_count,
        frame_indices,
        frame_delays,
        beat_based,
        |path| itg_texture_key(path, &TEXTURE_KEYS),
        texture_dimensions,
        assets::sprite_sheet_dims,
        assets::texture_source_frame_dims_from_real,
    )
    .map(slot_from_plan)
}

pub fn itg_slot_from_path_all_frames(
    path: &Path,
    frame_delay: Option<f32>,
    beat_based: bool,
) -> Option<SpriteSlot> {
    itg_all_frames_sprite_slot_plan_from_path(
        path,
        frame_delay,
        beat_based,
        |path| itg_texture_key(path, &TEXTURE_KEYS),
        texture_dimensions,
        assets::sprite_sheet_dims,
        assets::texture_source_frame_dims_from_real,
    )
    .map(slot_from_plan)
}

pub fn texture_dimensions(key: &str) -> Option<(u32, u32)> {
    if key == deadlib_assets::WHITE_TEXTURE_KEY {
        return Some((1, 1));
    }
    if let Some(meta) = assets::texture_dims(key) {
        return Some((meta.w, meta.h));
    }
    let path = resolve_asset_path(&PathBuf::from("assets").join(key));
    let (w, h) = texture_source_size(&path).ok()?;
    // Runtime construction precedes GPU upload. Retain the first header probe
    // so shared sprites and component variants do not reopen the same image.
    assets::register_texture_dims(key, w, h);
    Some((w, h))
}

fn slot_is_beat_based(slot: &SpriteSlot) -> bool {
    slot.source.is_beat_based()
}

#[inline(always)]
fn itg_apply_sprite_animation_plan(
    slot: &mut SpriteSlot,
    plan: deadsync_noteskin::script::SpriteAnimationCommandPlan,
    beat_based: bool,
) {
    if slot.model.is_some() {
        return;
    }
    match plan {
        deadsync_noteskin::script::SpriteAnimationCommandPlan::StateProperties(plan) => {
            apply_state_properties(slot, plan.frame_count, plan.frame_delays, beat_based);
        }
        deadsync_noteskin::script::SpriteAnimationCommandPlan::AllStateDelays(delay) => {
            apply_all_state_delays(slot, delay, beat_based);
        }
    }
}

fn apply_state_properties(
    slot: &mut SpriteSlot,
    frame_count: usize,
    frame_delays: Vec<f32>,
    beat_based: bool,
) {
    let tex_dims = match slot.source.as_ref() {
        SpriteSource::Atlas { tex_dims, .. } | SpriteSource::Animated { tex_dims, .. } => *tex_dims,
    };
    let key = slot.texture_key();
    let (columns, rows) = assets::sprite_sheet_dims(key);
    let Some(animation) = sprite_state_properties_animation_owned(
        [tex_dims.0, tex_dims.1],
        [columns as usize, rows as usize],
        slot.def.src,
        frame_count,
        frame_delays,
        beat_based,
    ) else {
        return;
    };
    let source_frame = assets::texture_source_frame_dims_from_real(key, tex_dims.0, tex_dims.1);
    let key = slot.texture_key_shared();
    slot.def.src = animation.start_src;
    slot.def.size = animation.frame_size;
    slot.source_size = [source_frame.0 as i32, source_frame.1 as i32];
    let source = animated_source(
        key,
        tex_dims,
        animation.frame_size,
        (columns.max(1) as usize, rows.max(1) as usize),
        animation.frame_count,
        None,
        animation.rate,
        Some(Arc::from(animation.frame_durations)),
        &slot.def,
    );
    replace_sprite_source(&mut slot.source, source);
}

fn apply_all_state_delays(slot: &mut SpriteSlot, delay: f32, beat_based: bool) {
    if !matches!(slot.source.as_ref(), SpriteSource::Animated { .. }) {
        return;
    }
    let delay = delay.max(1e-6);
    // Reuse only exclusively owned storage; shared and weak owners keep their
    // original delays. Length mismatches still construct a complete new array.
    let reused = (Arc::strong_count(&slot.source) == 1)
        .then(|| {
            Arc::get_mut(&mut slot.source).and_then(|source| {
                let SpriteSource::Animated {
                    frame_count,
                    frame_durations,
                    ..
                } = source
                else {
                    return None;
                };
                let durations = frame_durations.as_mut()?;
                if durations.len() != (*frame_count).max(1) {
                    return None;
                }
                Arc::get_mut(durations)?.fill(delay);
                frame_durations.take()
            })
        })
        .flatten();
    let SpriteSource::Animated {
        texture_key,
        tex_dims,
        frame_size,
        grid,
        frame_count,
        frame_indices,
        ..
    } = slot.source.as_ref()
    else {
        unreachable!()
    };
    let frame_count = (*frame_count).max(1);
    let durations = reused.unwrap_or_else(|| {
        if frame_count <= 64 {
            return Arc::from(&[delay; 64][..frame_count]);
        }
        // The exact frame count lets collect allocate only the final Arc.
        std::iter::repeat_n(delay, frame_count).collect()
    });
    let rate = if beat_based {
        AnimationRate::FramesPerBeat(1.0 / delay)
    } else {
        AnimationRate::FramesPerSecond(1.0 / delay)
    };
    let source = animated_source(
        Arc::clone(texture_key),
        *tex_dims,
        *frame_size,
        *grid,
        frame_count,
        frame_indices.clone(),
        rate,
        Some(durations),
        &slot.def,
    );
    replace_sprite_source(&mut slot.source, source);
}

pub fn itg_apply_state_properties_from_commands(
    slot: &mut SpriteSlot,
    commands: &std::collections::HashMap<String, String>,
) {
    slot.actor_frame_child |=
        commands.contains_key(deadsync_noteskin::actor::ITG_ACTOR_FRAME_CHILD);
    let beat_based = slot_is_beat_based(slot);
    apply_sprite_animation_command_plans(slot, commands, beat_based, |slot, plan, beat_based| {
        itg_apply_sprite_animation_plan(slot, plan, beat_based);
    });
    itg_apply_initial_sprite_state(slot, commands);
    if commands
        .get(deadsync_noteskin::actor::ITG_ACTOR_UPDATE_COMMAND)
        .is_some_and(|update| update == deadsync_noteskin::actor::ITG_BEAT_RECEPTOR_UPDATE)
    {
        // LoadActor has already resolved the actual file. The slot's texture
        // key may be asset-relative (installed skins), not a filesystem path.
        // Rebuild the state table from the loaded sheet, including when the
        // OnCommand above paused it on frame 2.
        let (cols, rows) = assets::sprite_sheet_dims(slot.texture_key());
        let tex_dims = match slot.source.as_ref() {
            SpriteSource::Atlas { tex_dims, .. } | SpriteSource::Animated { tex_dims, .. } => {
                *tex_dims
            }
        };
        if cols.saturating_mul(rows) >= 3
            && let Some(plan) = all_frames_sprite_slot_plan(
                slot.texture_key().to_owned(),
                tex_dims,
                (cols as usize, rows as usize),
                None,
                true,
                (
                    slot.source_size[0].unsigned_abs(),
                    slot.source_size[1].unsigned_abs(),
                ),
                slot.note_color_translate,
            )
        {
            slot.def.src = plan.def.src;
            slot.source = source_from_plan(plan.source, &plan.def);
            slot.beat_receptor_start = Some(-8.0);
        }
    }
}

fn itg_apply_initial_sprite_state(
    slot: &mut SpriteSlot,
    commands: &std::collections::HashMap<String, String>,
) {
    let mut frame = None;
    let mut seconds = None;
    let mut paused = false;
    for key in ["initcommand", "oncommand"] {
        let Some(script) = commands.get(key) else {
            continue;
        };
        let script = normalized_script_command(script);
        for raw in script.split(';') {
            let Some(token) = split_script_token(raw.trim()) else {
                continue;
            };
            match token.command() {
                ScriptCommand::CustomTextureRect => {
                    if let [a, b, c, d] = token.args()
                        && let (Some(a), Some(b), Some(c), Some(d)) = (
                            parse_script_number(a),
                            parse_script_number(b),
                            parse_script_number(c),
                            parse_script_number(d),
                        )
                    {
                        slot.custom_uv = Some([a, b, c, d]);
                    }
                }
                ScriptCommand::TexCoordVelocity => {
                    if let [x, y] = token.args()
                        && let (Some(x), Some(y)) = (parse_script_number(x), parse_script_number(y))
                    {
                        slot.uv_velocity = [x, y];
                        // Sprite::SetTexCoordVelocity starts from the active frame
                        // and scrolls across the whole wrapping texture.
                        if slot.custom_uv.is_none() {
                            slot.custom_uv = Some(slot.uv_for_frame_at(0, 0.0));
                        }
                    }
                }
                ScriptCommand::SetState => {
                    seconds = None;
                    frame = token
                        .args()
                        .first()
                        .and_then(|arg| parse_script_number(arg))
                        .map(|value| value.max(0.0) as usize);
                }
                ScriptCommand::SetSecondsIntoAnimation => {
                    seconds = token
                        .args()
                        .first()
                        .and_then(|arg| parse_script_number(arg));
                    frame = None;
                }
                ScriptCommand::Pause => paused = true,
                ScriptCommand::Play => paused = false,
                ScriptCommand::Animate => {
                    if let Some(enabled) = token.args().first().map(|arg| parse_script_bool(arg)) {
                        paused = !enabled;
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(frame) = frame {
        itg_apply_frame_override(slot, frame);
    }
    if let Some(seconds) = seconds {
        slot.animation_start_time = seconds;
        slot.animation_start_frame = slot.frame_index(0.0, 0.0);
    }
    if paused {
        freeze_sprite_animation(slot);
    }
}

fn freeze_sprite_animation(slot: &mut SpriteSlot) {
    let SpriteSource::Animated {
        texture_key,
        tex_dims,
        frame_size,
        grid,
        frame_indices,
        ..
    } = slot.source.as_ref()
    else {
        return;
    };
    let frame = slot.animation_start_frame;
    let (frame, origin) = frame_indices
        .as_ref()
        .map_or((frame, slot.def.src), |indices| {
            (indices.get(frame).copied().unwrap_or(frame), [0, 0])
        });
    slot.def.src = [
        origin[0] + (frame % grid.0.max(1)) as i32 * frame_size[0],
        origin[1] + (frame / grid.0.max(1)) as i32 * frame_size[1],
    ];
    slot.animation_start_frame = 0;
    slot.animation_start_time = 0.0;
    let source = atlas_source(Arc::clone(texture_key), *tex_dims, &slot.def);
    // Freshly loaded sprites usually own their source. Keep its allocation;
    // shared sources need a new value so other sprites retain their animation.
    if let Some(current) = Arc::get_mut(&mut slot.source) {
        *current = source;
    } else {
        slot.source = Arc::new(source);
    }
}

#[cfg(test)]
pub(super) fn itg_apply_state_properties_from_script(
    slot: &mut SpriteSlot,
    script: &str,
    beat_based: bool,
) {
    apply_sprite_animation_script_plans(slot, script, beat_based, |slot, plan, beat_based| {
        itg_apply_sprite_animation_plan(slot, plan, beat_based);
    });
}

type MineSampleKey = (Arc<str>, [i32; 2], [i32; 2], Option<[i32; 2]>);
type MineSamples = Option<Arc<[[f32; 4]]>>;
pub(super) type MineSampleCache = Mutex<HashMap<MineSampleKey, MineSamples>>;
const MAX_MINE_SAMPLES: usize = 512;
// Load workers share sampled colours until the next runtime-cache clear. The
// mutex covers lookup/insert only; decoding stays outside it. At most 512
// regions (64 colours each, ~512 KiB plus keys) are retained; overflow bypasses
// insertion, without pruning. Menu/gameplay transitions warm this data. Live
// gameplay never constructs skins; a miss here performs image I/O and sampling.
// Transition clearing frees the samples and logs the count. Hits only clone an
// Arc; each runtime still receives independent sprite state.
pub(super) static MINE_SAMPLES: LazyLock<MineSampleCache> =
    LazyLock::new(|| Mutex::new(HashMap::with_capacity(MAX_MINE_SAMPLES)));

pub(super) fn clear_source_caches() {
    let mut keys = TEXTURE_KEYS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    deadlib_log::debug!("Clearing {} noteskin texture paths", keys.len());
    keys.clear();
    drop(keys);
    let mut cache = MINE_SAMPLES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    deadlib_log::debug!("Clearing {} noteskin mine sample regions", cache.len());
    cache.clear();
}

pub fn mine_fill_slots(
    mines: &[Option<SpriteSlot>],
    samples: &MineSampleCache,
) -> Vec<Option<SpriteSlot>> {
    crate_mine_fill_slots(mines, |mine| {
        if !mine.model_fallback {
            return None;
        }
        let key = (
            mine.texture_key_shared(),
            mine.def.src,
            mine.def.size,
            mine.source.frame_size(),
        );
        let cached = samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .cloned();
        let colors = if let Some(cached) = cached {
            cached
        } else {
            let colors = load_mine_gradient_colors(mine).map(Arc::<[[f32; 4]]>::from);
            let mut cache = samples
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache.len() < MAX_MINE_SAMPLES {
                cache.insert(key, colors.clone());
            }
            colors
        }?;
        Some(build_mine_gradient_slot(&colors))
    })
}

fn load_mine_gradient_colors(slot: &SpriteSlot) -> Option<Vec<[f32; 4]>> {
    let texture_key = slot.texture_key();
    let candidate = Path::new("assets").join(texture_key);
    let path = resolve_asset_path(&candidate);
    let image = assets::open_image_fallback(&path).ok()?;

    mine_gradient_samples_from_slot(
        &image,
        texture_key,
        slot.def.src,
        slot.def.size,
        slot.source.frame_size(),
        MINE_GRADIENT_SAMPLES,
        |warning| match warning {
            MineGradientSampleWarning::InvalidSlotSize => {
                warn!("Mine fill slot has invalid size for gradient sampling");
            }
            MineGradientSampleWarning::RegionOutsideTexture { texture_key, src } => {
                warn!(
                    "Mine fill region ({}, {}) is outside of texture {}",
                    src[0], src[1], texture_key
                );
            }
            MineGradientSampleWarning::ZeroSampleSize { texture_key } => {
                warn!("Mine fill region has zero sample size for texture {texture_key}");
            }
        },
    )
}

pub(super) fn resolve_asset_path(path: &Path) -> PathBuf {
    let resolved = crate::paths().resolve_asset_path(&path.to_string_lossy());
    if resolved.exists() {
        return resolved;
    }
    workspace_asset_path(path).unwrap_or(resolved)
}

fn workspace_asset_path(path: &Path) -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir()
        && let Some(candidate) = workspace_asset_path_from_base(path, &cwd)
    {
        return Some(candidate);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
        && let Some(candidate) = workspace_asset_path_from_base(path, exe_dir)
    {
        return Some(candidate);
    }
    workspace_asset_path_from_base(path, Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn workspace_asset_path_from_base(path: &Path, base: &Path) -> Option<PathBuf> {
    for ancestor in base.ancestors() {
        for candidate in [ancestor.join(path), ancestor.join("deadsync").join(path)] {
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

fn build_mine_gradient_slot(colors: &[[f32; 4]]) -> SpriteSlot {
    let plan = mine_gradient_slot_plan(colors);
    if assets::texture_dims(&plan.texture_key).is_none() {
        let texture = mine_gradient_texture(colors);
        assets::register_generated_texture(&plan.texture_key, texture, SamplerDesc::default());
    }

    slot_from_plan(generated_animation_sprite_slot_plan(
        plan.texture_key,
        plan.tex_dims,
        plan.frame_size,
        plan.frame_count,
        AnimationRate::FramesPerBeat(1.0),
        false,
    ))
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    #[cfg(feature = "reference-tests")]
    #[test]
    fn model_material_loads_independent_secondary_animation() {
        crate::init_asset_paths();
        let root = std::env::temp_dir().join(format!("deadsync-material-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for (name, size, color) in [
            ("base.png", [8, 8], [128, 128, 128, 255]),
            ("a.png", [8, 16], [255, 0, 0, 255]),
            ("b.png", [32, 8], [0, 255, 0, 255]),
        ] {
            image::RgbaImage::from_pixel(size[0], size[1], image::Rgba(color))
                .save(root.join(name))
                .unwrap();
        }
        std::fs::write(
            root.join("reflection sphere.ini"),
            "[AnimatedTexture]\nFrame0000=a.png\nDelay0000=0.2\nFrame0001=b.png\nDelay0001=0.3\nFrame0002=a.png\nDelay0002=0.1\n",
        )
        .unwrap();
        let model = root.join("model.txt");
        std::fs::write(
            &model,
            r#"// MilkShape 3D ASCII
Meshes: 1
"shell" 0 0
3
0 -1 -1 0 0 0 -1
0 1 -1 0 1 0 -1
0 0 1 0 0 1 -1
1
0 0 2
1
0 0 1 2 0 0 0 1
Materials: 1
"material"
0 0 0 1
1 1 1 1
0 0 0 1
0 0 0 1
0
1
"base.png"
"reflection sphere.ini"
"#,
        )
        .unwrap();
        let slots = load_itg_model_slots(&model, &model, &model).unwrap();
        assert_eq!(slots.len(), 1);
        let slot = slots[0].clone();
        assert!(!slot.sphere_mapped);
        assert_eq!(slot.model_texture_mode(), 6);
        assert_eq!(slot.model_animation_length, 1.0);
        assert!(
            build_model_geometry(&slot)
                .iter()
                .all(|vertex| vertex.normal == [0.0, 0.0, 1.0, 6.0])
        );
        let (key, first) = slot.model_additive(0.1).unwrap();
        let (second_key, second) = slot.model_additive(0.3).unwrap();
        assert_eq!(
            key.as_ref(),
            crate::textures::model_texture_key(&crate::textures::canonical_texture_key(root.join("a.png")))
        );
        assert_eq!(
            second_key.as_ref(),
            crate::textures::model_texture_key(&crate::textures::canonical_texture_key(root.join("b.png")))
        );
        assert_eq!(first, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(second, first);
        assert_eq!(slot.model_additive(0.55).unwrap().0, key);
        assert_eq!(slot.model_additive(0.65).unwrap().0, key);
        assert_eq!(
            assets::texture_dims(&key).map(|meta| (meta.w, meta.h)),
            Some((8, 16))
        );
        assert_eq!(
            assets::texture_dims(&second_key).map(|meta| (meta.w, meta.h)),
            Some((32, 8))
        );
        let secondary = slot.model_additive.as_ref().unwrap();
        assert_eq!(secondary.model_texture_keys.len(), 3);
        assert_eq!(
            secondary.model_texture_keys[0],
            secondary.model_texture_keys[2]
        );
        // The primary texture's one-second cycle does not override the
        // secondary texture's independent frame sequence.
        assert_eq!(slot.texture_key_shared(), slots[0].texture_key_shared());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn noteskin_actor_source_uses_arena_ownership() {
        let slot = test_model_slot();
        let arena = ActorResourceArena::new(1);
        arena.begin_hit_stats(true);

        let first = slot.actor_texture_source(&arena, &deadlib_assets::METADATA_TEXTURE_CONTEXT);
        let second = slot.actor_texture_source(&arena, &deadlib_assets::METADATA_TEXTURE_CONTEXT);

        assert!(matches!(
            first,
            ActorSpriteSource::ArenaTextureHandle { .. }
        ));
        assert!(matches!(
            second,
            ActorSpriteSource::ArenaTextureHandle { .. }
        ));
        let texture_key = match slot.source.as_ref() {
            SpriteSource::Atlas { texture_key, .. }
            | SpriteSource::Animated { texture_key, .. } => texture_key,
        };
        assert_eq!(Arc::strong_count(texture_key), 2);
        assert_eq!(arena.stats().texture_misses, 1);
        assert_eq!(arena.stats().texture_hits, 1);
    }

    #[test]
    fn sprite_seek_uses_seconds_without_changing_sheet_rate() {
        for script in [
            "setstate,0;SetSecondsIntoAnimation,0.75;rate,2",
            "SetSecondsIntoAnimation,0.25;setstate,1;rate,0.5",
        ] {
            let mut slot = slot_from_plan(generated_animation_sprite_slot_plan(
                "tests/seek 3x1.png".into(),
                (192, 64),
                [64, 64],
                3,
                AnimationRate::FramesPerSecond(2.0),
                false,
            ));
            itg_apply_initial_sprite_state(
                &mut slot,
                &std::collections::HashMap::from([("initcommand".into(), script.into())]),
            );
            assert_eq!(slot.frame_index(0.0, 0.0), 1);
            assert_eq!(slot.frame_index(0.5, 0.0), 2);
        }
    }

    #[test]
    fn paused_initial_state_freezes_selected_sprite_frame() {
        let mut slot = slot_from_plan(generated_animation_sprite_slot_plan(
            "tests/paused 3x1.png".to_string(),
            (192, 64),
            [64, 64],
            3,
            AnimationRate::FramesPerSecond(30.0),
            false,
        ));
        let commands = std::collections::HashMap::from([(
            "initcommand".to_string(),
            "pause;setstate,2".to_string(),
        )]);

        itg_apply_initial_sprite_state(&mut slot, &commands);

        assert!(matches!(slot.source.as_ref(), SpriteSource::Atlas { .. }));
        assert_eq!(slot.def.src, [128, 0]);
        assert_eq!(slot.frame_index(10.0, 40.0), 0);
        assert_eq!(
            slot.uv_for_frame_at(0, 0.0).map(f32::to_bits),
            deadsync_noteskin::sprite_atlas_uv_scaled([1.0 / 192.0, 1.0 / 64.0], &slot.def, true,)
                .map(f32::to_bits),
        );
    }

    #[test]
    fn beat_receptor_rebuilds_paused_sheet_from_asset_key() {
        // No real file at this relative key. An installed noteskin's texture
        // was already resolved by LoadActor, so filesystem lookup is redundant.
        for key in [
            "noteskins/dance/test/Receptor 3x1.png",
            "song/Receptor 3x1.png",
        ] {
            let mut slot = slot_from_plan(generated_animation_sprite_slot_plan(
                key.to_owned(),
                (192, 64),
                [64, 64],
                3,
                AnimationRate::FramesPerSecond(30.0),
                false,
            ));
            let commands = HashMap::from([
                (
                    "oncommand".to_owned(),
                    "animate,false;setstate,2".to_owned(),
                ),
                (
                    deadsync_noteskin::actor::ITG_ACTOR_UPDATE_COMMAND.to_owned(),
                    deadsync_noteskin::actor::ITG_BEAT_RECEPTOR_UPDATE.to_owned(),
                ),
            ]);
            itg_apply_state_properties_from_commands(&mut slot, &commands);
            assert_eq!(slot.beat_receptor_start, Some(-8.0));
            assert_eq!(slot.texture_key(), key);
            assert_eq!(slot.def.src, [0, 0]);
            for (beat, frame) in [
                (-9.0, 2),
                (-8.0, 0),
                (-7.5, 1),
                (0.0, 0),
                (0.5, 1),
                (0.9, 0),
            ] {
                assert_eq!(slot.frame_index(123.0, beat), frame);
                let uv = slot.uv_for_frame_at(frame, 123.0);
                assert!((uv[0] - frame as f32 / 3.0).abs() < 0.01, "{uv:?}");
            }
        }
    }

    #[test]
    fn animated_setstate_wraps_without_shifting_atlas_origin() {
        let mut slot = slot_from_plan(generated_animation_sprite_slot_plan(
            "tests/override 3x1.png".to_string(),
            (192, 64),
            [64, 64],
            3,
            AnimationRate::FramesPerSecond(30.0),
            false,
        ));

        itg_apply_frame_override(&mut slot, 2);

        assert!(matches!(
            slot.source.as_ref(),
            SpriteSource::Animated { .. }
        ));
        assert_eq!(slot.def.src, [0, 0]);
        for (time, expected) in [(0.0, 2), (0.04, 0), (0.07, 1)] {
            let frame = slot.frame_index(time, 0.0);
            assert_eq!(frame, expected);
            let uv = slot.uv_for_frame_at(frame, time);
            assert!(uv[0] >= 0.0 && uv[2] <= 1.0);
        }
        // NoteDisplay seeks root sprites from the chart phase, overwriting setstate.
        assert_eq!(slot.frame_index_from_phase(0.0), 0);
    }

    #[test]
    fn authored_model_texture_frames_follow_the_cached_cycle() {
        let states = |delays: &[f32]| -> Arc<[ItgTextureState]> {
            delays
                .iter()
                .map(|&delay| ItgTextureState {
                    delay,
                    translation: [0.0; 2],
                })
                .collect()
        };
        let mut slot = test_model_slot();
        slot.model_animation_length = 8.0;
        slot.set_model_texture_states(states(&[0.125, 0.375, 0.5]));
        for (phase, frame) in [(0.0, 0), (0.124, 0), (0.125, 1), (0.5, 2), (1.0, 0)] {
            assert_eq!(slot.frame_index_from_phase(phase), frame);
            assert_eq!(slot.frame_index(phase, 0.0), frame);
        }
        let previous = slot.clone();
        slot.set_model_texture_states(states(&[0.5, 1.5]));
        assert_eq!(slot.frame_index_from_phase(0.25), 1);
        assert_eq!(slot.frame_index(2.125, 0.0), 0);
        assert_eq!(previous.frame_index(2.125, 0.0), 1);
    }

    #[test]
    fn static_note_uv_matches_atlas_sampling_with_native_padding() {
        let mut slot = slot_from_plan(SpriteSlotPlan {
            def: SpriteDefinition {
                src: [32, 16],
                size: [64; 2],
                ..SpriteDefinition::default()
            },
            source_size: [64; 2],
            source: SpriteSourcePlan::Atlas {
                texture_key: "tests/static-note.png".into(),
                tex_dims: (300, 96),
            },
            note_color_translate: true,
        });
        for model in [None, test_model_slot().model] {
            slot.model = model;
            for elapsed in [0.125, -1.0, f32::INFINITY, f32::NAN] {
                for translation in [None, Some([0.125, -0.25]), Some([-0.0, 0.0])] {
                    let frame = slot.frame_index_from_phase(elapsed);
                    let direct = if let Some(translation) = translation {
                        slot.uv_for_note_at(frame, elapsed, translation)
                    } else {
                        slot.uv_for_frame_at(frame, elapsed)
                    };
                    assert_eq!(
                        slot.static_note_uv(translation).unwrap().map(f32::to_bits),
                        direct.map(f32::to_bits),
                    );
                }
            }
        }
        slot.uv_velocity[0] = 0.25;
        assert!(slot.static_note_uv(None).is_none());
        slot.uv_velocity = [0.0; 2];
        slot.uv_offset[1] = 0.125;
        assert!(slot.static_note_uv(None).is_none());
    }

    #[test]
    fn model_frames_preserve_authored_uv_offsets() {
        // Six separate frame images, each containing eight horizontal colors.
        // A non-square atlas catches translations scaled by the wrong axis.
        let mut plan = generated_animation_sprite_slot_plan(
            "tests/model-frames".into(),
            (768, 128),
            [256, 64],
            6,
            AnimationRate::FramesPerSecond(6.0),
            false,
        );
        if let SpriteSourcePlan::Animated { grid, .. } = &mut plan.source {
            *grid = (3, 2);
        }
        let mut slot = slot_from_plan(plan);
        slot.model = test_model_slot().model;
        slot.uv_cycle_seconds = Some(1.0);
        for (velocity, offset) in [([0.0; 2], [0.0; 2]), ([0.02, -0.04], [0.01, 0.03])] {
            slot.uv_velocity = velocity;
            slot.uv_offset = offset;
            for frame in 0..6 {
                let phase = frame as f32 / 6.0;
                assert_eq!(slot.frame_index_from_phase(phase), frame);
                for quant in 0..8 {
                    let translation = [quant as f32 * 0.12, 0.02];
                    let uv = slot.uv_for_note_at(frame, phase, translation);
                    let (scale, origin, _) = slot.model_uv_params(uv);
                    for vertex in [[0.03, 0.18], [0.13, 0.82]] {
                        let expected = [
                            (frame as f32 % 3.0
                                + vertex[0]
                                + translation[0]
                                + velocity[0] * phase
                                + offset[0])
                                / 3.0,
                            ((frame / 3) as f32
                                + vertex[1]
                                + translation[1]
                                + velocity[1] * phase
                                + offset[1])
                                / 2.0,
                        ];
                        for axis in 0..2 {
                            let actual = vertex[axis] * scale[axis] + origin[axis];
                            assert!(
                                (actual - expected[axis]).abs() < 1e-6,
                                "frame {frame}, quant {quant}, axis {axis}: {actual} != {}",
                                expected[axis]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sprite_sheets_translate_in_native_allocation_space() {
        let mut slot = slot_from_plan(generated_animation_sprite_slot_plan(
            "tests/sprite-sheet".into(),
            (192, 64),
            [64, 64],
            3,
            AnimationRate::FramesPerSecond(6.0),
            false,
        ));
        for mesh in [false, true] {
            slot.model = mesh.then(|| test_model_slot().model.unwrap());
            slot.sprite_mesh = mesh;
            let uv = slot.uv_for_frame_at(1, 0.0);
            let actual = slot.uv_for_note_at(1, 0.0, [0.5, -0.1]);
            // A 192-pixel sheet occupies a native 256-pixel allocation. The
            // offset uses that allocation, including for Sprite cutout meshes.
            let shift_x = 0.5 * (256.0 / 192.0);
            assert_eq!(
                actual,
                [uv[0] + shift_x, uv[1] - 0.1, uv[2] + shift_x, uv[3] - 0.1]
            );
        }
        let slot = test_model_slot();
        let uv = slot.uv_for_frame_at(0, 0.0);
        assert_eq!(
            slot.uv_for_note_at(0, 0.0, [0.5, -0.1]),
            [uv[0] + 0.5, uv[1] - 0.1, uv[2] + 0.5, uv[3] - 0.1]
        );
    }

    #[test]
    fn model_layers_ignore_texture_resolution() {
        let mut slot = test_model_slot();
        slot.model = Some(Arc::new(ModelMesh {
            material: None,
            vertices: Arc::from([]),
            bounds: [-30.0, -31.0, 0.0, 30.0, 31.0, 8.0],
        }));
        for source_size in [[32, 32], [64, 64], [512, 512], [64, 128]] {
            slot.source_size = source_size;
            assert_eq!(slot.logical_size(), [60.0, 62.0]);
            assert_eq!(
                <SpriteSlot as NoteskinSlot>::logical_size(&slot),
                [60.0, 62.0]
            );
        }
        slot.model = None;
        assert_eq!(slot.logical_size(), [64.0, 128.0]);
    }

    #[test]
    fn model_cache_tracks_moved_slots_and_separates_mirrored_clones() {
        use deadsync_notefield::ModelMeshCache;

        let mut original = test_model_slot();
        let model = Arc::make_mut(original.model.as_mut().unwrap());
        model.vertices = Arc::from([ModelVertex {
            pos: [2.0, 3.0, 4.0],
            normal: [0.6, 0.8, 0.0],
            uv: [0.25, 0.75],
            tex_matrix_scale: [5.0, 6.0],
        }]);
        let mut mirrored = original.clone();
        mirrored.def.mirror_h = true;

        let mut cache = ModelMeshCache::with_capacity(2);
        assert!(cache.prewarm_slot(&original));
        assert!(cache.prewarm_slot(&mirrored));
        cache.seal();
        let (original_key, original_vertices) = cache.model_geometry(&original).unwrap();
        let (mirror_key, mirror_vertices) = cache.model_geometry(&mirrored).unwrap();
        assert_ne!(original_key, mirror_key);
        assert_eq!(original_vertices, build_model_geometry(&original));
        assert_eq!(mirror_vertices, build_model_geometry(&mirrored));
        assert_eq!(mirror_vertices[0].pos, [-2.0, 3.0, 4.0]);
        assert_eq!(mirror_vertices[0].normal[..3], [-0.6, 0.8, 0.0]);
        assert_eq!(mirror_vertices[0].uv, [0.75, 0.75]);

        // Move both slots and reverse their registration order in a fresh cache.
        let moved = Box::new([mirrored, original]);
        cache.begin_frame();
        let mut fresh = ModelMeshCache::default();
        for (slot, (key, vertices)) in moved.iter().zip([
            (mirror_key, mirror_vertices),
            (original_key, original_vertices),
        ]) {
            assert_ne!(key, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
            let (retained_key, retained) = cache.model_geometry(slot).unwrap();
            assert_eq!(retained_key, key);
            assert!(Arc::ptr_eq(&retained, &vertices));
            let (fresh_key, rebuilt) = fresh.model_geometry(slot).unwrap();
            assert_eq!(fresh_key, key);
            assert_eq!(rebuilt, vertices);
        }
    }

    #[test]
    fn noteskin_slot_contract_preserves_data_and_identity() {
        let slot = test_model_slot();
        let cloned_slot = slot.clone();
        let contract_def = <SpriteSlot as NoteskinSlot>::sprite_def(&slot);
        let contract_key = <SpriteSlot as NoteskinSlot>::texture_key_shared(&slot);
        let inherent_key = slot.texture_key_shared();
        let contract_model =
            <SpriteSlot as NoteskinSlot>::model(&slot).expect("test slot should retain its model");

        assert!(std::ptr::eq(contract_def, &slot.def));
        assert!(Arc::ptr_eq(&contract_key, &inherent_key));
        assert!(std::ptr::eq(
            contract_model,
            slot.model.as_deref().expect("test model")
        ));
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::stable_id(&slot),
            slot.stable_id
        );
        assert_ne!(
            <SpriteSlot as NoteskinSlot>::stable_id(&slot),
            <SpriteSlot as NoteskinSlot>::stable_id(&cloned_slot)
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::source_size(&slot),
            slot.source_size
        );
        assert_eq!(<SpriteSlot as NoteskinSlot>::size(&slot), slot.size());
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::logical_size(&slot),
            slot.logical_size()
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::base_rot_sin_cos(&slot),
            slot.base_rot_sin_cos()
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::animation_is_beat_based(&slot),
            slot.source.is_beat_based()
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::frame_index(&slot, 0.25, 1.5),
            slot.frame_index(0.25, 1.5)
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::frame_index_from_phase(&slot, 0.75),
            slot.frame_index_from_phase(0.75)
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::uv_for_frame_at(&slot, 0, 0.5),
            slot.uv_for_frame_at(0, 0.5)
        );

        let contract_draw = <SpriteSlot as NoteskinSlot>::model_draw_at(&slot, 0.25, 1.5);
        let inherent_draw = slot.model_draw_at(0.25, 1.5);
        assert_eq!(contract_draw.pos, inherent_draw.pos);
        assert_eq!(contract_draw.rot, inherent_draw.rot);
        assert_eq!(contract_draw.zoom, inherent_draw.zoom);
        assert_eq!(contract_draw.tint, inherent_draw.tint);
        assert_eq!(contract_draw.glow, inherent_draw.glow);
        assert_eq!(contract_draw.fade, inherent_draw.fade);
        assert_eq!(contract_draw.vert_align, inherent_draw.vert_align);
        assert_eq!(contract_draw.blend_add, inherent_draw.blend_add);
        assert_eq!(contract_draw.visible, inherent_draw.visible);
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::model_glow_with_draw(
                &slot,
                contract_draw,
                0.25,
                1.5,
                0.8,
            ),
            slot.model_glow_with_draw(inherent_draw, 0.25, 1.5, 0.8)
        );
        assert_eq!(
            <SpriteSlot as NoteskinSlot>::model_uv_params(&slot, [0.1, 0.2, 0.8, 0.9]),
            slot.model_uv_params([0.1, 0.2, 0.8, 0.9])
        );
    }

    #[test]
    fn noteskin_slot_contract_reports_animation_clock_and_frame_count() {
        let beat_slot = slot_from_plan(generated_animation_sprite_slot_plan(
            "beat-test".to_string(),
            (4, 1),
            [1, 1],
            4,
            AnimationRate::FramesPerBeat(1.0),
            false,
        ));
        assert!(<SpriteSlot as NoteskinSlot>::animation_is_beat_based(
            &beat_slot
        ));
        assert_eq!(<SpriteSlot as NoteskinSlot>::frame_count(&beat_slot), 4);

        let time_slot = slot_from_plan(generated_animation_sprite_slot_plan(
            "time-test".to_string(),
            (4, 1),
            [1, 1],
            4,
            AnimationRate::FramesPerSecond(30.0),
            false,
        ));
        assert!(!<SpriteSlot as NoteskinSlot>::animation_is_beat_based(
            &time_slot
        ));
    }
}
