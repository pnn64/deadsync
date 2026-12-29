use crate::draw_list::push_draw;
use crate::feedback::{hold_glow_color, itg_actor_glow_alpha};
use crate::note_animation::{NoteAnimationSamples, NoteFrameClock};
use crate::style::*;
use crate::transforms::{
    NoteAlphaParams, NoteAppearanceCache, appearance_needs_rows, appearance_note_alpha_glow_cached,
    visual_note_rotation_y,
};
use deadlib_math::Fma;
use deadlib_math::Mat4 as Matrix4;
use deadlib_present::actors::{
    FlatDraw, FlatMeshVertices, FlatSprite, FlatTexturedMesh, SpriteSource,
};
use deadlib_render_core::{BlendMode, TexturedMeshVertex};
use deadsync_core::song_time::SongTimeNs;
use deadsync_core::{input::MAX_COLS, note::NoteType};
use deadsync_gameplay::let_go_head_beat as gameplay_let_go_head_beat;
use deadsync_noteskin::{HoldVisuals, NoteAnimPart, NoteskinSlot};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HoldAnimParts {
    pub head: NoteAnimPart,
    pub body: NoteAnimPart,
    pub topcap: NoteAnimPart,
    pub bottomcap: NoteAnimPart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TapReplacementHead {
    pub is_roll: bool,
    pub part: NoteAnimPart,
}

#[derive(Debug)]
pub(crate) struct HoldEntryPlanRequest<'a, T> {
    pub note_type: NoteType,
    pub head_travel: f32,
    pub tail_travel: f32,
    pub head_y: f32,
    pub tail_y: f32,
    pub receptor_y: f32,
    pub draw_bounds: [f32; 2],
    pub field_zoom: f32,
    pub lane_reverse: bool,
    pub engaged: bool,
    pub use_active: bool,
    pub flip_body_reverse: bool,
    pub flip_head_tail_reverse: bool,
    pub start_body_offset: f32,
    pub stop_body_offset: f32,
    pub let_go_gray: f32,
    pub life: f32,
    pub head_phase: f32,
    pub body_phase: f32,
    pub top_cap_phase: f32,
    pub bottom_cap_phase: f32,
    pub visuals: &'a HoldVisuals<T>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct HoldEntryPlan<'a, T> {
    pub body_flipped: bool,
    pub y_head: f32,
    pub y_tail: f32,
    pub draw_span: Option<(f32, f32)>,
    pub diffuse: [f32; 4],
    pub head_anchor_y: f32,
    pub head_anchor_travel: f32,
    pub parts: HoldAnimParts,
    pub head_phase: f32,
    pub body_phase: f32,
    pub top_cap_phase: f32,
    pub bottom_cap_phase: f32,
    pub top_cap_slot: Option<&'a T>,
    pub bottom_cap_slot: Option<&'a T>,
    pub body_slot: Option<&'a T>,
    pub head_layers: Option<&'a [T]>,
    pub head_slot: Option<&'a T>,
}

/// Renderer-neutral geometry sampled along one hold's transformed path.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HoldPathSample {
    pub adjusted_travel: f32,
    pub center_x: f32,
    pub world_z: f32,
    pub arrow_px: f32,
    pub position_offset: [f32; 3],
    pub spline_derivative: [f32; 3],
    pub rotation_y_deg: Option<f32>,
    pub spline_absolute: bool,
    pub spline_step: f32,
    pub cap_step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StaticHoldBodyPosition {
    pub center_x: f32,
    pub world_z: f32,
}

#[derive(Clone, Copy)]
struct HoldPathEndpoint {
    y: f32,
    sample: HoldPathSample,
    appearance: Option<(f32, f32)>,
}

/// Canonical body and cap inputs after concrete noteskin/state resolution.
#[derive(Debug)]
pub(crate) struct HoldBodyCapRequest<'a, S> {
    pub animation: Option<&'a NoteAnimationSamples>,
    pub body_slot: Option<&'a S>,
    pub top_cap_slot: Option<&'a S>,
    pub bottom_cap_slot: Option<&'a S>,
    pub y_head: f32,
    pub y_tail: f32,
    pub draw_span: Option<(f32, f32)>,
    pub body_flipped: bool,
    pub lane_reverse: bool,
    pub top_anchor_reverse: bool,
    pub body_phase: f32,
    pub top_cap_phase: f32,
    pub bottom_cap_phase: f32,
    pub body_uv_translation: [f32; 2],
    pub top_cap_uv_translation: [f32; 2],
    pub bottom_cap_uv_translation: [f32; 2],
    pub target_arrow_px: f32,
    pub diffuse: [f32; 4],
    pub elapsed_s: f32,
    /// Tipsy offset used by appearance; MoveY changes only geometry.
    pub lane_offset: f32,
    /// Converts sampled screen travel to native travel before field zoom.
    pub fade_travel_scale: f32,
    pub appearance: NoteAlphaParams,
    pub appearance_cache: &'a NoteAppearanceCache,
    pub use_legacy_sprites: bool,
    /// Legacy sprite bodies with constant position, no twist, and full alpha.
    pub static_body_position: Option<StaticHoldBodyPosition>,
    pub rotation_y_deg: f32,
    pub twirl: f32,
    pub depth_test: bool,
    pub draw_bounds: [f32; 2],
    pub body_z: i16,
    pub cap_z: i16,
    pub glow_z: i16,
}

impl<S> Copy for HoldBodyCapRequest<'_, S> {}

impl<S> HoldBodyCapRequest<'_, S> {
    fn path_rotation(&self, sample: &HoldPathSample) -> f32 {
        sample.rotation_y_deg.unwrap_or_else(|| {
            self.rotation_y_deg + visual_note_rotation_y(sample.adjusted_travel, self.twirl)
        })
    }
}

impl<S: NoteskinSlot> HoldBodyCapRequest<'_, S> {
    #[inline]
    fn part_uv(&self, slot: &S, phase: f32, translation: [f32; 2], is_model: bool) -> [f32; 4] {
        let uv_elapsed = if is_model { phase } else { self.elapsed_s };
        let clock = NoteFrameClock::Phase(phase);
        if let Some(animation) = self.animation {
            animation.uv(slot, clock, uv_elapsed, Some(translation))
        } else {
            clock.sample_uv(slot, uv_elapsed, Some(translation))
        }
    }
}

impl<S> Clone for HoldBodyCapRequest<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

#[derive(Default)]
struct RenderedHoldBody {
    top: Option<f32>,
    bottom: Option<f32>,
    head_row: Option<[[f32; 3]; 2]>,
    tail_row: Option<[[f32; 3]; 2]>,
}

const HOLD_BODY_BUFFER_VERTICES: usize = 2048;
// Curved caps use the same four/sixteen-pixel steps as NoteDisplay bodies.
// Preallocate at song construction, including the same capacity as body strips.
const HOLD_CAP_BUFFER_VERTICES: usize = HOLD_BODY_BUFFER_VERTICES;
const HOLD_MESH_PAIRS_PER_FRAME: usize = MAX_COLS * 2;
type HoldMeshBuffer = Arc<Vec<TexturedMeshVertex>>;
type HoldMeshPair = [HoldMeshBuffer; 2];
type SharedHoldMeshPair = (Option<HoldMeshBuffer>, Option<HoldMeshBuffer>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoldMeshScratchStats {
    pub buffer_grows: u64,
    pub capacity_grows: u64,
    pub busy_replacements: u64,
    pub saturated_pairs: u64,
    pub high_water_pairs: usize,
}

struct HoldMeshBufferPool {
    pairs: Vec<HoldMeshPair>,
    next_pair: usize,
    current_pairs: usize,
    max_pairs: usize,
    stats: HoldMeshScratchStats,
}

impl HoldMeshBufferPool {
    fn new(enabled: bool, max_pairs: usize, initial_capacity: usize) -> Self {
        let max_pairs = usize::from(enabled) * max_pairs.min(u64::BITS as usize);
        Self {
            pairs: (0..max_pairs)
                .map(|_| {
                    [
                        Arc::new(Vec::with_capacity(initial_capacity)),
                        Arc::new(Vec::with_capacity(initial_capacity)),
                    ]
                })
                .collect(),
            next_pair: 0,
            current_pairs: 0,
            max_pairs,
            stats: HoldMeshScratchStats::default(),
        }
    }

    #[inline(always)]
    const fn begin_frame(&mut self) {
        self.next_pair = 0;
        self.current_pairs = 0;
    }

    fn with_pair<R>(
        &mut self,
        fill: impl FnOnce(&mut Vec<TexturedMeshVertex>, &mut Vec<TexturedMeshVertex>) -> R,
    ) -> Option<(usize, R)> {
        while self.next_pair < self.max_pairs {
            let pair = self.next_pair;
            self.next_pair += 1;
            let [first, second] = &mut self.pairs[pair];
            let Some(first) = Arc::get_mut(first) else {
                continue;
            };
            let Some(second) = Arc::get_mut(second) else {
                continue;
            };
            first.clear();
            second.clear();
            self.current_pairs += 1;
            self.stats.high_water_pairs = self.stats.high_water_pairs.max(self.current_pairs);
            return Some((pair * 2, fill(first, second)));
        }
        self.stats.saturated_pairs = self.stats.saturated_pairs.saturating_add(1);
        None
    }

    fn shared_nonempty_pair(&self, start: usize) -> SharedHoldMeshPair {
        let [first, second] = &self.pairs[start / 2];
        (
            (!first.is_empty()).then(|| Arc::clone(first)),
            (!second.is_empty()).then(|| Arc::clone(second)),
        )
    }

    #[cfg(test)]
    fn shared_pair(
        &self,
        start: usize,
    ) -> (Arc<Vec<TexturedMeshVertex>>, Arc<Vec<TexturedMeshVertex>>) {
        let [first, second] = &self.pairs[start / 2];
        (Arc::clone(first), Arc::clone(second))
    }
}

/// Per-player reusable storage for transformed hold bodies and caps.
///
/// Owner: the game-thread notefield state for one player. Thread safety: none;
/// callers hold `&mut self`. Lifetime: one song. Capacity: twice the engine lane
/// bound in body pairs and twice that many cap pairs are populated at song
/// construction. Warmup: gameplay state construction. Each frame selects only
/// uniquely owned pairs, letting composition avoid storage still held by the
/// renderer. Up to twice the engine lane bound of simultaneous visible holds
/// covers dense and malformed overlap without live allocation; larger combined
/// composition/render ownership saturates to the allocation-backed compatibility path.
/// There is no repeated full-pool scan, eviction, or destruction on a frame.
/// Buffers are freed with gameplay state. Counters expose saturation and unexpected
/// references. Visible holds advance one bounded availability scan only as far
/// as demand requires, while hold-free frames do no pool work. Normal frame
/// work is bounded to one monotonic pass over the pool plus clearing two vectors
/// per visible hold; empty diffuse/glow buffers are not shared with the renderer
/// and retained capacity is not initialized. Each cap reserves 2,048 vertices
/// and emits at most 341 quads. Curved caps use native four/sixteen-pixel rows;
/// oversized caps use wider rows within that warm capacity and fixed work bound.
pub struct HoldMeshScratch {
    bodies: HoldMeshBufferPool,
    caps: HoldMeshBufferPool,
}

impl Default for HoldMeshScratch {
    fn default() -> Self {
        Self::with_columns(0)
    }
}

impl HoldMeshScratch {
    #[must_use]
    pub fn with_columns(columns: usize) -> Self {
        Self::with_pair_limit(columns, HOLD_MESH_PAIRS_PER_FRAME)
    }

    fn with_pair_limit(columns: usize, body_pairs: usize) -> Self {
        let columns = columns.min(MAX_COLS);
        let enabled = columns > 0;
        Self {
            bodies: HoldMeshBufferPool::new(enabled, body_pairs, HOLD_BODY_BUFFER_VERTICES),
            caps: HoldMeshBufferPool::new(enabled, body_pairs * 2, HOLD_CAP_BUFFER_VERTICES),
        }
    }

    #[inline(always)]
    pub const fn begin_frame(&mut self) {
        self.bodies.begin_frame();
        self.caps.begin_frame();
    }

    #[must_use]
    pub const fn stats(&self) -> HoldMeshScratchStats {
        let body = self.bodies.stats;
        let cap = self.caps.stats;
        HoldMeshScratchStats {
            buffer_grows: body.buffer_grows.saturating_add(cap.buffer_grows),
            capacity_grows: body.capacity_grows.saturating_add(cap.capacity_grows),
            busy_replacements: body.busy_replacements.saturating_add(cap.busy_replacements),
            saturated_pairs: body.saturated_pairs.saturating_add(cap.saturated_pairs),
            high_water_pairs: body.high_water_pairs.saturating_add(cap.high_water_pairs),
        }
    }

    pub fn reset_stats(&mut self) {
        self.bodies.stats = HoldMeshScratchStats::default();
        self.caps.stats = HoldMeshScratchStats::default();
    }
}

/// Resolve the beat used by a hold head without exposing gameplay hold state to
/// the canonical notefield planner.
pub(crate) const fn hold_entry_head_beat(
    note_beat: f32,
    end_beat: f32,
    last_held_beat: f32,
    visible_beat: f32,
    dynamic: bool,
) -> f32 {
    if !dynamic {
        return note_beat;
    }
    gameplay_let_go_head_beat(note_beat, end_beat, last_held_beat, visible_beat)
}

/// Plan one hold's canonical geometry, noteskin state fallbacks, and tint. The
/// caller retains concrete asset lookup and presentation emission. The adapter
/// supplies only Hold/Roll entries and phases computed from
/// `hold_parts_for_note_type(note_type)` at the original note beat; keeping
/// those eligibility and noteskin calls outside preserves their existing
/// runtime ownership.
pub(crate) fn hold_entry_plan<T>(request: HoldEntryPlanRequest<'_, T>) -> HoldEntryPlan<'_, T> {
    let mut hold_start_y = if request.lane_reverse {
        request.tail_y
    } else {
        request.head_y
    };
    let mut hold_end_y = if request.lane_reverse {
        request.head_y
    } else {
        request.tail_y
    };
    let mut hold_start_travel = if request.lane_reverse {
        request.tail_travel
    } else {
        request.head_travel
    };
    let mut hold_end_travel = if request.lane_reverse {
        request.head_travel
    } else {
        request.tail_travel
    };
    if request.engaged {
        if request.lane_reverse {
            hold_end_y = request.receptor_y;
            hold_end_travel = 0.0;
        } else {
            hold_start_y = request.receptor_y;
            hold_start_travel = 0.0;
        }
    }

    // Native NoteField applies its outer zoom after NoteDisplay's pixel offsets.
    // Our endpoints are already in screen space, so scale those offsets too.
    let start_offset = request.start_body_offset * request.field_zoom;
    let stop_offset = request.stop_body_offset * request.field_zoom;
    let body_flipped = request.lane_reverse && request.flip_body_reverse;
    let (y_head, y_tail) = if body_flipped {
        (hold_start_y - stop_offset, hold_end_y - start_offset)
    } else {
        (hold_start_y + start_offset, hold_end_y + stop_offset)
    };
    let flip_head_tail = request.lane_reverse && request.flip_head_tail_reverse;
    let (head_anchor_y, head_anchor_travel) = if flip_head_tail {
        (hold_end_y, hold_end_travel)
    } else {
        (hold_start_y, hold_start_travel)
    };

    let let_go_gray = request.let_go_gray.clamp(0.0, 1.0);
    let life = request.life.clamp(0.0, 1.0);
    let color_scale = (1.0 - let_go_gray).fma(life, let_go_gray);
    let mut parts = hold_parts_for_note_type(request.note_type);
    let mut top_cap_phase = request.top_cap_phase;
    let mut bottom_cap_phase = request.bottom_cap_phase;
    let mut top_cap_slot = preferred_hold_visual(
        request.visuals.topcap_active.as_ref(),
        request.visuals.topcap_inactive.as_ref(),
        request.use_active,
    );
    let mut bottom_cap_slot = preferred_hold_visual(
        request.visuals.bottomcap_active.as_ref(),
        request.visuals.bottomcap_inactive.as_ref(),
        request.use_active,
    );
    if body_flipped {
        std::mem::swap(&mut top_cap_slot, &mut bottom_cap_slot);
        std::mem::swap(&mut parts.topcap, &mut parts.bottomcap);
        std::mem::swap(&mut top_cap_phase, &mut bottom_cap_phase);
    }

    let body_slot = preferred_hold_visual(
        request.visuals.body_active.as_ref(),
        request.visuals.body_inactive.as_ref(),
        request.use_active,
    );
    let head_layers = preferred_hold_visual(
        request.visuals.head_active_layers.as_deref(),
        request.visuals.head_inactive_layers.as_deref(),
        request.use_active,
    );
    let head_slot = if head_layers.is_none() {
        preferred_hold_visual(
            request.visuals.head_active.as_ref(),
            request.visuals.head_inactive.as_ref(),
            request.use_active,
        )
    } else {
        None
    };

    HoldEntryPlan {
        body_flipped,
        y_head,
        y_tail,
        draw_span: hold_draw_span(y_head, y_tail, request.draw_bounds),
        diffuse: [color_scale, color_scale, color_scale, 1.0],
        head_anchor_y,
        head_anchor_travel,
        parts,
        head_phase: request.head_phase,
        body_phase: request.body_phase,
        top_cap_phase,
        bottom_cap_phase,
        top_cap_slot,
        bottom_cap_slot,
        body_slot,
        head_layers,
        head_slot,
    }
}

/// Append one hold's body, top cap, and bottom cap in canonical ITG order.
///
/// Concrete asset owners inject sprite sources and a path sampler. The sampler
/// keeps theme/profile state outside this crate while canonical hold geometry,
/// UV clipping, draw ordering, and glow passes remain shared by every theme.
/// The sampler receives the row Y for ArrowEffects and a separate Y mapped to
/// the spline beat. These differ on caps, whose spline beat stays at the end.
pub(crate) fn compose_hold_body_caps<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    request: HoldBodyCapRequest<'_, S>,
    sample_path: &P,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32, f32) -> HoldPathSample,
{
    let body_path = |y| sample_path(y, y);
    let rendered = compose_hold_body(draws, mesh_scratch, &request, &body_path, sprite_source);
    // DrawHoldPart advances ArrowEffects along each row, but uses the fixed
    // endpoint beat for every spline component of a cap (position AND zoom).
    let sample_top_cap = |y| {
        let mut sample = sample_path(y, request.y_head);
        sample.cap_step = sample.spline_step;
        sample
    };
    let sample_bottom_cap = |y| {
        let mut sample = sample_path(y, request.y_tail);
        sample.cap_step = sample.spline_step;
        sample
    };
    compose_top_cap(
        draws,
        mesh_scratch,
        &request,
        &rendered,
        &sample_top_cap,
        sprite_source,
    );
    compose_bottom_cap(
        draws,
        mesh_scratch,
        &request,
        &rendered,
        &sample_bottom_cap,
        sprite_source,
    )
}

fn hold_alpha_glow<S>(request: &HoldBodyCapRequest<'_, S>, sample: &HoldPathSample) -> (f32, f32) {
    let y_offset = sample.adjusted_travel * request.fade_travel_scale;
    let (alpha, glow) = appearance_note_alpha_glow_cached(
        y_offset + request.lane_offset,
        y_offset,
        request.appearance_cache,
    );
    (alpha, itg_actor_glow_alpha(glow))
}

#[inline(always)]
fn hold_endpoint_alpha_glow(
    sample: &HoldPathSample,
    cached_appearance: Option<(f32, f32)>,
    lane_offset: f32,
    fade_travel_scale: f32,
    appearance_cache: &NoteAppearanceCache,
) -> (f32, f32) {
    if let Some(appearance) = cached_appearance {
        return appearance;
    }
    let y_offset = sample.adjusted_travel * fade_travel_scale;
    let (alpha, glow) =
        appearance_note_alpha_glow_cached(y_offset + lane_offset, y_offset, appearance_cache);
    (alpha, itg_actor_glow_alpha(glow))
}

struct HoldSpritePass<'a, S> {
    slot: &'a S,
    center: [f32; 2],
    size: [f32; 2],
    uv: [f32; 4],
    rotation_y_deg: f32,
    rotation_z_deg: f32,
    diffuse: [f32; 4],
    alpha: f32,
    glow: f32,
    diffuse_z: i16,
    glow_z: i16,
    world_z: f32,
}

fn compose_hold_sprite<S, F>(
    draws: &mut Vec<FlatDraw>,
    pass: HoldSpritePass<'_, S>,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let diffuse_visible = pass.alpha > f32::EPSILON;
    let glow_visible = pass.glow > f32::EPSILON;
    if !diffuse_visible && !glow_visible {
        return;
    }
    // The sprite compositor treats uv_rect as unsigned bounds. Preserve the
    // directed coordinates used by ITGmania's hold strips via explicit flips.
    let [u0, v0, u1, v1] = pass.uv;
    let mut sprite = FlatSprite {
        vertex_color_encoding: Default::default(),
        center: pass.center,
        world_z: pass.world_z,
        size: pass.size,
        source: sprite_source(pass.slot),
        tint: [
            pass.diffuse[0],
            pass.diffuse[1],
            pass.diffuse[2],
            pass.diffuse[3] * pass.alpha,
        ],
        glow: [1.0, 1.0, 1.0, 0.0],
        uv_rect: [u0.min(u1), v0.min(v1), u0.max(u1), v0.max(v1)],
        flip_x: u0 > u1,
        flip_y: v0 > v1,
        fade: [0.0; 4],
        blend: BlendMode::Alpha,
        rot_x_deg: 0.0,
        rot_y_deg: pass.rotation_y_deg,
        rot_z_deg: pass.rotation_z_deg,
        z: pass.diffuse_z,
    };
    if glow_visible {
        if diffuse_visible {
            push_draw(draws, || FlatDraw::Sprite(sprite.clone()));
        }
        sprite.tint = [1.0, 1.0, 1.0, 0.0];
        sprite.glow = [1.0, 1.0, 1.0, pass.glow];
        sprite.z = pass.glow_z;
    }
    push_draw(draws, || FlatDraw::Sprite(sprite));
}

fn compose_hold_body<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    request: &HoldBodyCapRequest<'_, S>,
    sample_path: &P,
    sprite_source: &F,
) -> RenderedHoldBody
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    let Some((body_top, mut body_bottom)) = request.draw_span else {
        return RenderedHoldBody::default();
    };
    if let Some(cap_slot) = request.bottom_cap_slot {
        let cap_size = scale_hold_part(cap_slot.source_size(), request.target_arrow_px);
        body_bottom = hold_body_bottom_for_tail_cap(body_bottom, request.y_tail, cap_size[1]);
    }
    if request.y_tail <= request.y_head || body_bottom <= body_top {
        return RenderedHoldBody::default();
    }
    let Some(body_slot) = request.body_slot else {
        return RenderedHoldBody::default();
    };
    let texture_size = body_slot.source_size();
    let texture_width = texture_size[0].max(1) as f32;
    let texture_height = texture_size[1].max(1) as f32;
    if texture_width <= f32::EPSILON || texture_height <= f32::EPSILON {
        return RenderedHoldBody::default();
    }

    let Some((clipped_top, clipped_bottom)) =
        clipped_hold_body_bounds(body_top, body_bottom, request.y_head, request.y_tail)
    else {
        return RenderedHoldBody::default();
    };
    let hold_length = request.y_tail - request.y_head;
    if hold_length <= f32::EPSILON {
        return RenderedHoldBody::default();
    }

    let scale = request.target_arrow_px / 64.0;
    let segment_height = (texture_height * scale).max(f32::EPSILON);
    let is_model = body_slot.model().is_some();
    let body_uv = maybe_flip_uv_vert(
        request.part_uv(
            body_slot,
            request.body_phase,
            request.body_uv_translation,
            is_model,
        ),
        request.body_flipped,
    );
    let visible_top_distance = clipped_top - request.y_head;
    let visible_bottom_distance = clipped_bottom - request.y_head;
    let visible_span = visible_bottom_distance - visible_top_distance;
    let (max_segments, allow_legacy_sprites) =
        hold_body_segment_budget(visible_span, segment_height);
    let phase_offset = hold_body_phase_offset(
        hold_length,
        segment_height,
        request.lane_reverse && request.top_anchor_reverse,
    );
    let phase = visible_top_distance / segment_height + phase_offset;
    let phase_end = visible_bottom_distance / segment_height + phase_offset;
    let uv = [body_uv[0], body_uv[2], body_uv[1], body_uv[3]];
    let fade_lane_offset = if request.appearance.stealth_type {
        0.0
    } else {
        request.lane_offset
    };
    let stealth_crosses_receptor = !request.appearance.stealth_past_receptors
        && (request.appearance.stealth != 0.0 || request.appearance.stealth_col != 0.0)
        && ((sample_path(body_top).adjusted_travel * request.fade_travel_scale + fade_lane_offset
            < 0.0)
            != (sample_path(body_bottom).adjusted_travel * request.fade_travel_scale
                + fade_lane_offset
                < 0.0));
    if request.use_legacy_sprites
        && allow_legacy_sprites
        && !appearance_needs_rows(request.appearance)
        && !stealth_crosses_receptor
        && request.twirl == 0.0
    {
        compose_legacy_hold_body(
            draws,
            request,
            body_slot,
            body_top,
            body_bottom,
            segment_height,
            phase,
            phase_end,
            max_segments,
            uv,
            phase_offset,
            sample_path,
            sprite_source,
        )
    } else {
        compose_sliced_hold_body(
            draws,
            mesh_scratch,
            request,
            body_slot,
            is_model,
            body_top,
            body_bottom,
            segment_height,
            phase,
            phase_end,
            max_segments,
            uv,
            phase_offset,
            sample_path,
            sprite_source,
        )
    }
}

const SEGMENT_PHASE_EPS: f32 = 1e-4;

fn hold_body_phase_offset(hold_length: f32, segment_height: f32, anchor_to_top: bool) -> f32 {
    if anchor_to_top {
        return 0.0;
    }
    let total_phase = hold_length / segment_height;
    if total_phase < 1.0 + SEGMENT_PHASE_EPS {
        return 0.0;
    }
    let fractional = total_phase.fract();
    if fractional > SEGMENT_PHASE_EPS && (1.0 - fractional) > SEGMENT_PHASE_EPS {
        1.0 - fractional
    } else {
        0.0
    }
}

fn next_body_phase(phase: f32, phase_end: f32) -> Option<f32> {
    let mut next = (phase.floor() + 1.0).min(phase_end);
    if next - phase < SEGMENT_PHASE_EPS {
        next = phase_end;
    }
    (next - phase >= SEGMENT_PHASE_EPS).then_some(next)
}

fn body_segment_v(
    phase: f32,
    next_phase: f32,
    v_top: f32,
    v_bottom: f32,
    segment_size: f32,
    segment_height: f32,
    body_bottom: f32,
    segment_bottom: f32,
    natural_bottom: f32,
    phase_end: f32,
    anchor_to_top: bool,
) -> (f32, f32) {
    let v_range = v_bottom - v_top;
    let base_floor = crate::hud::fast_floor_f32(phase);
    let mut v0 = v_range.fma((phase - base_floor).clamp(0.0, 1.0), v_top);
    let mut v1 = v_range.fma((next_phase - base_floor).clamp(0.0, 1.0), v_top);
    let portion = (segment_size / segment_height).clamp(0.0, 1.0);
    let body_reaches_tail = (natural_bottom - body_bottom).max(0.0) <= segment_height + 1.0;
    let is_last_visible =
        (body_bottom - segment_bottom).abs() <= 0.5 || next_phase >= phase_end - SEGMENT_PHASE_EPS;
    // ITGmania leaves top-anchored bodies at their original texture phase.
    // Tail-aligning a partial tile breaks its join with the cap or prior tile.
    if !anchor_to_top && body_reaches_tail && is_last_visible {
        v1 = v_bottom;
        v0 = if v_range >= 0.0 {
            v_range.abs().fma(-portion, v_bottom)
        } else {
            v_range.abs().fma(portion, v_bottom)
        };
    }
    (v0, v1)
}

#[allow(clippy::too_many_arguments)]
fn compose_legacy_hold_body<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    request: &HoldBodyCapRequest<'_, S>,
    slot: &S,
    body_top: f32,
    body_bottom: f32,
    segment_height: f32,
    mut phase: f32,
    phase_end: f32,
    max_segments: usize,
    uv: [f32; 4],
    phase_offset: f32,
    sample_path: &P,
    sprite_source: &F,
) -> RenderedHoldBody
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    let [u0, u1, v_top, v_bottom] = uv;
    let width = scale_hold_part(slot.source_size(), request.target_arrow_px)[0];
    let static_rotation_y_deg = request.rotation_y_deg + 0.0;
    let mut rendered = RenderedHoldBody::default();
    let mut emitted = 0;
    while phase + SEGMENT_PHASE_EPS < phase_end && emitted < max_segments {
        let Some(next_phase) = next_body_phase(phase, phase_end) else {
            break;
        };
        let y_start = (phase - phase_offset).fma(segment_height, request.y_head);
        let y_end = (next_phase - phase_offset).fma(segment_height, request.y_head);
        let segment_top = y_start.max(body_top);
        let segment_bottom = y_end.min(body_bottom);
        if segment_bottom - segment_top <= f32::EPSILON {
            phase = next_phase;
            continue;
        }

        let segment_size = segment_bottom - segment_top;
        let (v0, v1) = body_segment_v(
            phase,
            next_phase,
            v_top,
            v_bottom,
            segment_size,
            segment_height,
            body_bottom,
            segment_bottom,
            request.y_tail,
            phase_end,
            request.lane_reverse && request.top_anchor_reverse,
        );
        let center_y = f32::midpoint(segment_top, segment_bottom);
        let (center_x, world_z, rotation_y_deg, alpha, glow) =
            if let Some(position) = request.static_body_position {
                (
                    position.center_x,
                    position.world_z,
                    static_rotation_y_deg,
                    1.0,
                    0.0,
                )
            } else {
                let sample = sample_path(center_y);
                let (alpha, glow) = hold_alpha_glow(request, &sample);
                (
                    sample.center_x,
                    sample.world_z,
                    request.path_rotation(&sample),
                    alpha,
                    glow,
                )
            };
        if alpha > f32::EPSILON || glow > f32::EPSILON {
            rendered.top = Some(rendered.top.map_or(segment_top, |v| v.min(segment_top)));
            rendered.bottom = Some(
                rendered
                    .bottom
                    .map_or(segment_bottom, |v| v.max(segment_bottom)),
            );
            compose_hold_sprite(
                draws,
                HoldSpritePass {
                    slot,
                    center: [center_x, center_y],
                    size: [width, segment_size],
                    uv: [u0, v0, u1, v1],
                    rotation_y_deg,
                    rotation_z_deg: 0.0,
                    diffuse: request.diffuse,
                    alpha,
                    glow,
                    diffuse_z: request.body_z,
                    glow_z: request.glow_z,
                    world_z,
                },
                sprite_source,
            );
        }
        phase = next_phase;
        emitted += 1;
    }
    rendered
}

#[allow(clippy::too_many_arguments)]
fn compose_sliced_hold_body<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    request: &HoldBodyCapRequest<'_, S>,
    slot: &S,
    is_model: bool,
    body_top: f32,
    body_bottom: f32,
    segment_height: f32,
    phase: f32,
    phase_end: f32,
    max_segments: usize,
    uv: [f32; 4],
    phase_offset: f32,
    sample_path: &P,
    sprite_source: &F,
) -> RenderedHoldBody
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    let use_mesh = !is_model;
    let mut pooled_pair = None;
    let mut owned_diffuse = Vec::new();
    let mut owned_glow = Vec::new();
    let rendered = if use_mesh {
        if let Some((start, rendered)) = mesh_scratch.bodies.with_pair(|diffuse, glow| {
            compose_sliced_hold_body_into(
                draws,
                request,
                slot,
                use_mesh,
                body_top,
                body_bottom,
                segment_height,
                phase,
                phase_end,
                max_segments,
                uv,
                phase_offset,
                sample_path,
                sprite_source,
                diffuse,
                glow,
            )
        }) {
            pooled_pair = Some(start);
            rendered
        } else {
            compose_sliced_hold_body_into(
                draws,
                request,
                slot,
                use_mesh,
                body_top,
                body_bottom,
                segment_height,
                phase,
                phase_end,
                max_segments,
                uv,
                phase_offset,
                sample_path,
                sprite_source,
                &mut owned_diffuse,
                &mut owned_glow,
            )
        }
    } else {
        compose_sliced_hold_body_into(
            draws,
            request,
            slot,
            use_mesh,
            body_top,
            body_bottom,
            segment_height,
            phase,
            phase_end,
            max_segments,
            uv,
            phase_offset,
            sample_path,
            sprite_source,
            &mut owned_diffuse,
            &mut owned_glow,
        )
    };

    if let Some(start) = pooled_pair {
        let (diffuse, glow) = mesh_scratch.bodies.shared_nonempty_pair(start);
        if let Some(diffuse) = diffuse {
            push_draw(draws, || {
                hold_reusable_strip_draw(
                    slot.texture_key_shared(),
                    diffuse,
                    BlendMode::Alpha,
                    request.depth_test,
                    request.body_z,
                )
            });
        }
        if let Some(glow) = glow {
            push_draw(draws, || {
                hold_reusable_strip_glow_draw(
                    slot.texture_key_shared(),
                    glow,
                    request.depth_test,
                    request.glow_z,
                )
            });
        }
    } else {
        if !owned_diffuse.is_empty() {
            push_draw(draws, || {
                hold_strip_draw(
                    slot.texture_key_shared(),
                    Arc::from(owned_diffuse),
                    BlendMode::Alpha,
                    request.depth_test,
                    request.body_z,
                )
            });
        }
        if !owned_glow.is_empty() {
            push_draw(draws, || {
                hold_strip_glow_draw(
                    slot.texture_key_shared(),
                    Arc::from(owned_glow),
                    request.depth_test,
                    request.glow_z,
                )
            });
        }
    }
    rendered
}

#[allow(clippy::too_many_arguments)]
fn compose_sliced_hold_body_into<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    request: &HoldBodyCapRequest<'_, S>,
    slot: &S,
    use_mesh: bool,
    body_top: f32,
    body_bottom: f32,
    segment_height: f32,
    mut phase: f32,
    phase_end: f32,
    max_segments: usize,
    uv: [f32; 4],
    phase_offset: f32,
    sample_path: &P,
    sprite_source: &F,
    diffuse_vertices: &mut Vec<TexturedMeshVertex>,
    glow_vertices: &mut Vec<TexturedMeshVertex>,
) -> RenderedHoldBody
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    let [u0, u1, v_top, v_bottom] = uv;
    let slice_step = if request.depth_test { 4.0 } else { 16.0 };
    let mut prev_row: Option<[[f32; 3]; 2]> = None;
    let mut previous_endpoint: Option<HoldPathEndpoint> = None;
    let mut rendered = RenderedHoldBody::default();
    let mut emitted = 0;

    while phase + SEGMENT_PHASE_EPS < phase_end && emitted < max_segments {
        let Some(next_phase) = next_body_phase(phase, phase_end) else {
            break;
        };
        let y_start = (phase - phase_offset).fma(segment_height, request.y_head);
        let y_end = (next_phase - phase_offset).fma(segment_height, request.y_head);
        let segment_top = y_start.max(body_top);
        let segment_bottom = y_end.min(body_bottom);
        if segment_bottom - segment_top <= f32::EPSILON {
            phase = next_phase;
            continue;
        }

        let segment_size = segment_bottom - segment_top;
        let (v0, v1) = body_segment_v(
            phase,
            next_phase,
            v_top,
            v_bottom,
            segment_size,
            segment_height,
            body_bottom,
            segment_bottom,
            request.y_tail,
            phase_end,
            request.lane_reverse && request.top_anchor_reverse,
        );
        let inverse_segment_size = segment_size.recip();
        let mut slice_top = segment_top;
        let mut slice_v0 =
            hold_segment_slice_v(slice_top, segment_top, inverse_segment_size, v0, v1);
        while slice_top + f32::EPSILON < segment_bottom {
            let slice_bottom = (slice_top + slice_step).min(segment_bottom);
            let slice_size = slice_bottom - slice_top;
            if slice_size <= f32::EPSILON {
                break;
            }
            let slice_v1 =
                hold_segment_slice_v(slice_bottom, segment_top, inverse_segment_size, v0, v1);
            let center_y = f32::midpoint(slice_top, slice_bottom);
            let center = sample_path(center_y);
            let (alpha, glow) = hold_alpha_glow(request, &center);
            if alpha <= f32::EPSILON && glow <= f32::EPSILON {
                prev_row = None;
                slice_top = slice_bottom;
                slice_v0 = slice_v1;
                continue;
            }

            let mut sampled_top = None;
            let (top, cached_top_appearance) = hold_path_endpoint_sample(
                slice_top,
                previous_endpoint.as_ref(),
                &mut sampled_top,
                sample_path,
            );
            let bottom = sample_path(slice_bottom);
            rendered.top = Some(rendered.top.map_or(slice_top, |v| v.min(slice_top)));
            rendered.bottom = Some(
                rendered
                    .bottom
                    .map_or(slice_bottom, |v| v.max(slice_bottom)),
            );

            if use_mesh {
                let top_appearance = hold_endpoint_alpha_glow(
                    top,
                    cached_top_appearance,
                    request.lane_offset,
                    request.fade_travel_scale,
                    request.appearance_cache,
                );
                let bottom_appearance = hold_alpha_glow(request, &bottom);
                append_hold_body_mesh_slice(
                    request,
                    u0,
                    u1,
                    slice_v0,
                    slice_v1,
                    top,
                    &bottom,
                    top_appearance,
                    bottom_appearance,
                    slice_top,
                    slice_bottom,
                    &mut prev_row,
                    &mut rendered,
                    diffuse_vertices,
                    glow_vertices,
                );
                previous_endpoint = Some(HoldPathEndpoint {
                    y: slice_bottom,
                    sample: bottom,
                    appearance: Some(bottom_appearance),
                });
            } else {
                let (center_xy, slice_height) =
                    hold_segment_bounds([top.center_x, slice_top], [bottom.center_x, slice_bottom]);
                previous_endpoint = Some(HoldPathEndpoint {
                    y: slice_bottom,
                    sample: bottom,
                    appearance: None,
                });
                if slice_height <= f32::EPSILON {
                    slice_top = slice_bottom;
                    slice_v0 = slice_v1;
                    continue;
                }
                compose_hold_sprite(
                    draws,
                    HoldSpritePass {
                        slot,
                        center: center_xy,
                        size: [
                            scale_hold_part(slot.source_size(), request.target_arrow_px)[0],
                            slice_height,
                        ],
                        uv: [u0, slice_v0, u1, slice_v1],
                        rotation_y_deg: request.path_rotation(&center),
                        rotation_z_deg: 0.0,
                        diffuse: request.diffuse,
                        alpha,
                        glow,
                        diffuse_z: request.body_z,
                        glow_z: request.glow_z,
                        world_z: center.world_z,
                    },
                    sprite_source,
                );
            }
            slice_top = slice_bottom;
            slice_v0 = slice_v1;
        }
        phase = next_phase;
        emitted += 1;
    }

    rendered
}

/// Borrow the previous endpoint when it is this one, or sample the path.
///
/// The endpoint was just stored field by field. Copying it out with wider loads
/// would wait for all of those stores.
#[inline(always)]
fn hold_path_endpoint_sample<'a, P>(
    y: f32,
    previous: Option<&'a HoldPathEndpoint>,
    sampled: &'a mut Option<HoldPathSample>,
    sample_path: &P,
) -> (&'a HoldPathSample, Option<(f32, f32)>)
where
    P: Fn(f32) -> HoldPathSample,
{
    match previous {
        Some(endpoint) if endpoint.y.to_bits() == y.to_bits() => {
            (&endpoint.sample, endpoint.appearance)
        }
        _ => (sampled.insert(sample_path(y)), None),
    }
}

#[inline(always)]
fn hold_segment_slice_v(
    y: f32,
    segment_top: f32,
    inverse_segment_size: f32,
    v0: f32,
    v1: f32,
) -> f32 {
    let t = ((y - segment_top) * inverse_segment_size).clamp(0.0, 1.0);
    (v1 - v0).fma(t, v0)
}

#[allow(clippy::too_many_arguments)]
fn append_hold_body_mesh_slice<S: NoteskinSlot>(
    request: &HoldBodyCapRequest<'_, S>,
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
    top: &HoldPathSample,
    bottom: &HoldPathSample,
    top_appearance: (f32, f32),
    bottom_appearance: (f32, f32),
    top_y: f32,
    bottom_y: f32,
    prev_row: &mut Option<[[f32; 3]; 2]>,
    rendered: &mut RenderedHoldBody,
    diffuse_vertices: &mut Vec<TexturedMeshVertex>,
    glow_vertices: &mut Vec<TexturedMeshVertex>,
) {
    let width_ratio = request
        .body_slot
        .map_or(1.0, |slot| slot.source_size()[0].max(0) as f32 / 64.0);
    let (top_alpha, top_glow) = top_appearance;
    let (bottom_alpha, bottom_glow) = bottom_appearance;
    let top_row_positions = prev_row.unwrap_or_else(|| {
        hold_row_positions(
            top,
            top_y,
            top.arrow_px * width_ratio * 0.5,
            request.path_rotation(top),
        )
    });
    let top_row = hold_strip_row_from_positions(
        top_row_positions[0],
        top_row_positions[1],
        u0,
        u1,
        v0,
        [
            request.diffuse[0],
            request.diffuse[1],
            request.diffuse[2],
            request.diffuse[3] * top_alpha,
        ],
    );
    if rendered.head_row.is_none() {
        rendered.head_row = Some(top_row_positions);
    }
    // The vertices store positions in pieces that are slow to read back, so the
    // next slice gets the values they were built from.
    let bottom_row_positions = hold_row_positions(
        bottom,
        bottom_y,
        bottom.arrow_px * width_ratio * 0.5,
        request.path_rotation(bottom),
    );
    let bottom_row = hold_strip_row_from_positions(
        bottom_row_positions[0],
        bottom_row_positions[1],
        u0,
        u1,
        v1,
        [
            request.diffuse[0],
            request.diffuse[1],
            request.diffuse[2],
            request.diffuse[3] * bottom_alpha,
        ],
    );
    if top_alpha > f32::EPSILON || bottom_alpha > f32::EPSILON {
        diffuse_vertices.extend_from_slice(&hold_strip_quad(top_row, bottom_row));
    }
    if top_glow > f32::EPSILON || bottom_glow > f32::EPSILON {
        let top_glow_row = hold_strip_row_from_positions(
            top_row_positions[0],
            top_row_positions[1],
            u0,
            u1,
            v0,
            hold_glow_color(top_glow),
        );
        let bottom_glow_row = hold_strip_row_from_positions(
            bottom_row_positions[0],
            bottom_row_positions[1],
            u0,
            u1,
            v1,
            hold_glow_color(bottom_glow),
        );
        glow_vertices.extend_from_slice(&hold_strip_quad(top_glow_row, bottom_glow_row));
    }
    rendered.tail_row = Some(bottom_row_positions);
    *prev_row = Some(bottom_row_positions);
}

fn compose_top_cap<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    request: &HoldBodyCapRequest<'_, S>,
    rendered: &RenderedHoldBody,
    sample_path: &P,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    if request.draw_span.is_none() {
        return;
    }
    let Some(slot) = request.top_cap_slot else {
        return;
    };

    let cap_size = scale_hold_part(slot.source_size(), request.target_arrow_px);
    let cap_width = cap_size[0];
    let mut cap_height = cap_size[1];
    let mut cap_top = request.y_head - cap_height;
    let mut cap_bottom = request.y_head;
    let mut uv_trim = None;
    if cap_height > f32::EPSILON && request.y_tail < cap_bottom {
        let trimmed = (cap_bottom - request.y_tail).clamp(0.0, cap_height);
        if trimmed >= cap_height - f32::EPSILON {
            cap_height = 0.0;
        } else if trimmed > f32::EPSILON {
            uv_trim = Some(-(trimmed / cap_height));
            cap_bottom -= trimmed;
            cap_height = cap_bottom - cap_top;
        }
    }
    if cap_height <= f32::EPSILON {
        return;
    }

    let original_top = cap_top;
    let original_bottom = cap_bottom;
    cap_top = cap_top.max(request.draw_bounds[0]);
    cap_bottom = cap_bottom.min(request.draw_bounds[1]);
    cap_height = cap_bottom - cap_top;
    if cap_height <= f32::EPSILON {
        return;
    }
    let center_y = f32::midpoint(cap_top, cap_bottom);
    let center = sample_path(center_y);
    let (alpha, glow) = hold_alpha_glow(request, &center);
    if request.use_legacy_sprites
        && request.twirl == 0.0
        && alpha <= f32::EPSILON
        && glow <= f32::EPSILON
    {
        return;
    }
    let is_model = slot.model().is_some();
    // NoteDisplay::DrawHoldPart flips top/bottom only, including swapped caps.
    let uv = maybe_flip_uv_vert(
        request.part_uv(
            slot,
            request.top_cap_phase,
            request.top_cap_uv_translation,
            is_model,
        ),
        request.body_flipped,
    );
    let [u0, mut v0, u1, mut v1] = uv;
    if let Some(trim) = uv_trim {
        v1 = (v1 - v0).fma(trim, v1);
    }
    let span = v1 - v0;
    let start = v0;
    v0 = start + span * ((cap_top - original_top) / (original_bottom - original_top));
    v1 = start + span * ((cap_bottom - original_top) / (original_bottom - original_top));
    let mut top = sample_path(cap_top);
    top.cap_step = 0.0;
    let bottom = sample_path(cap_bottom);
    let use_mesh = (request.twirl != 0.0 || !request.use_legacy_sprites) && !is_model;
    if use_mesh {
        let (top_alpha, top_glow) = hold_alpha_glow(request, &top);
        let (bottom_alpha, bottom_glow) = hold_alpha_glow(request, &bottom);
        let top_row = hold_path_row(
            &top,
            cap_top,
            scale_hold_part(slot.source_size(), top.arrow_px)[0] * 0.5,
            request.path_rotation(&top),
            u0,
            u1,
            v0,
            [
                request.diffuse[0],
                request.diffuse[1],
                request.diffuse[2],
                request.diffuse[3] * top_alpha,
            ],
        );
        let bottom_row = if let Some(body_head_row) = rendered.head_row
            && bottom.spline_step == 0.0
            && request
                .body_slot
                .is_some_and(|body| body.source_size()[0] == slot.source_size()[0])
            && rendered
                .top
                .is_some_and(|body_top| (body_top - cap_bottom).abs() <= 2.0)
        {
            hold_strip_row_from_positions(
                body_head_row[0],
                body_head_row[1],
                u0,
                u1,
                v1,
                [
                    request.diffuse[0],
                    request.diffuse[1],
                    request.diffuse[2],
                    request.diffuse[3] * bottom_alpha,
                ],
            )
        } else {
            hold_path_row(
                &bottom,
                cap_bottom,
                scale_hold_part(slot.source_size(), bottom.arrow_px)[0] * 0.5,
                request.path_rotation(&bottom),
                u0,
                u1,
                v1,
                [
                    request.diffuse[0],
                    request.diffuse[1],
                    request.diffuse[2],
                    request.diffuse[3] * bottom_alpha,
                ],
            )
        };
        compose_cap_mesh(
            draws,
            mesh_scratch,
            slot,
            top_row,
            bottom_row,
            [u0, v0, u1, v1],
            top_glow,
            bottom_glow,
            top_alpha,
            bottom_alpha,
            request,
            cap_top,
            cap_bottom,
            sample_path,
        );
    } else {
        let (center_xy, draw_height) =
            hold_segment_bounds([top.center_x, cap_top], [bottom.center_x, cap_bottom]);
        if draw_height <= f32::EPSILON {
            return;
        }
        compose_hold_sprite(
            draws,
            HoldSpritePass {
                slot,
                center: center_xy,
                size: [cap_width, draw_height],
                uv: [u0, v0, u1, v1],
                rotation_y_deg: request.path_rotation(&center),
                rotation_z_deg: 0.0,
                diffuse: request.diffuse,
                alpha,
                glow,
                diffuse_z: request.cap_z,
                glow_z: request.glow_z,
                world_z: center.world_z,
            },
            sprite_source,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_cap_mesh<S, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    slot: &S,
    top_row: [TexturedMeshVertex; 2],
    bottom_row: [TexturedMeshVertex; 2],
    uv: [f32; 4],
    top_glow: f32,
    bottom_glow: f32,
    top_alpha: f32,
    bottom_alpha: f32,
    request: &HoldBodyCapRequest<'_, S>,
    top_y: f32,
    bottom_y: f32,
    sample_path: &P,
) where
    S: NoteskinSlot,
    P: Fn(f32) -> HoldPathSample,
{
    let fill = |diffuse: &mut Vec<TexturedMeshVertex>, glow: &mut Vec<TexturedMeshVertex>| {
        let [u0, v0, u1, v1] = uv;
        let span = bottom_y - top_y;
        let curved = request.twirl != 0.0 || !request.use_legacy_sprites;
        let row_step = if request.depth_test {
            4.0_f32
        } else {
            16.0_f32
        };
        let slices = if curved {
            (span / row_step)
                .ceil()
                .clamp(1.0, (HOLD_CAP_BUFFER_VERTICES / 6) as f32) as usize
        } else {
            1
        };
        let step = if curved {
            row_step.max(span / slices as f32)
        } else {
            span
        };
        let mut y = top_y;
        let mut row = top_row;
        let mut alpha = top_alpha;
        let mut glow_alpha = top_glow;
        for slice in 0..slices {
            let next_y = if slice + 1 == slices {
                bottom_y
            } else {
                (y + step).min(bottom_y)
            };
            if next_y <= y {
                break;
            }
            let (next_row, next_alpha, next_glow) = if next_y == bottom_y {
                (bottom_row, bottom_alpha, bottom_glow)
            } else {
                let sample = sample_path(next_y);
                let (alpha, glow) = hold_alpha_glow(request, &sample);
                let v = (v1 - v0).fma((next_y - top_y) / (bottom_y - top_y), v0);
                let row = hold_path_row(
                    &sample,
                    next_y,
                    scale_hold_part(slot.source_size(), sample.arrow_px)[0] * 0.5,
                    request.path_rotation(&sample),
                    u0,
                    u1,
                    v,
                    [
                        request.diffuse[0],
                        request.diffuse[1],
                        request.diffuse[2],
                        request.diffuse[3] * alpha,
                    ],
                );
                (row, alpha, glow)
            };
            if alpha > f32::EPSILON || next_alpha > f32::EPSILON {
                diffuse.extend_from_slice(&hold_strip_quad(row, next_row));
            }
            if glow_alpha > f32::EPSILON || next_glow > f32::EPSILON {
                let mut glow_row = row;
                let mut next_glow_row = next_row;
                for vertex in &mut glow_row {
                    vertex.color = hold_glow_color(glow_alpha);
                }
                for vertex in &mut next_glow_row {
                    vertex.color = hold_glow_color(next_glow);
                }
                glow.extend_from_slice(&hold_strip_quad(glow_row, next_glow_row));
            }
            y = next_y;
            row = next_row;
            alpha = next_alpha;
            glow_alpha = next_glow;
        }
    };
    if let Some((start, ())) = mesh_scratch.caps.with_pair(fill) {
        let (diffuse, glow) = mesh_scratch.caps.shared_nonempty_pair(start);
        if let Some(diffuse) = diffuse {
            push_draw(draws, || {
                hold_reusable_strip_draw(
                    slot.texture_key_shared(),
                    diffuse,
                    BlendMode::Alpha,
                    request.depth_test,
                    request.cap_z,
                )
            });
        }
        if let Some(glow) = glow {
            push_draw(draws, || {
                hold_reusable_strip_glow_draw(
                    slot.texture_key_shared(),
                    glow,
                    request.depth_test,
                    request.glow_z,
                )
            });
        }
        return;
    }

    let mut diffuse = Vec::new();
    let mut glow = Vec::new();
    fill(&mut diffuse, &mut glow);
    if !diffuse.is_empty() {
        push_draw(draws, || {
            hold_strip_draw(
                slot.texture_key_shared(),
                Arc::from(diffuse),
                BlendMode::Alpha,
                request.depth_test,
                request.cap_z,
            )
        });
    }
    if !glow.is_empty() {
        push_draw(draws, || {
            hold_strip_glow_draw(
                slot.texture_key_shared(),
                Arc::from(glow),
                request.depth_test,
                request.glow_z,
            )
        });
    }
}

fn compose_bottom_cap<S, F, P>(
    draws: &mut Vec<FlatDraw>,
    mesh_scratch: &mut HoldMeshScratch,
    request: &HoldBodyCapRequest<'_, S>,
    rendered: &RenderedHoldBody,
    sample_path: &P,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    P: Fn(f32) -> HoldPathSample,
{
    if request.draw_span.is_none() {
        return;
    }
    let Some(slot) = request.bottom_cap_slot else {
        return;
    };
    let tail_position = request.y_tail + 1.0;

    let cap_size = scale_hold_part(slot.source_size(), request.target_arrow_px);
    let cap_width = cap_size[0];
    let cap_span = cap_size[1];
    let Some((raw_top, mut draw_bottom)) =
        hold_tail_cap_bounds(tail_position, cap_span, rendered.top, rendered.bottom)
    else {
        return;
    };
    if !(cap_span > f32::EPSILON) {
        return;
    }
    let mut draw_top = if request.y_head > raw_top {
        request.y_head.min(draw_bottom)
    } else {
        raw_top
    };
    let original_top = draw_top;
    let original_bottom = draw_bottom;
    draw_top = draw_top.max(request.draw_bounds[0]);
    draw_bottom = draw_bottom.min(request.draw_bounds[1]);
    let draw_height = draw_bottom - draw_top;
    if !(draw_height > f32::EPSILON) {
        return;
    }

    let center_y = f32::midpoint(draw_top, draw_bottom);
    let center = sample_path(center_y);
    let (alpha, glow) = hold_alpha_glow(request, &center);
    if request.use_legacy_sprites
        && request.twirl == 0.0
        && alpha <= f32::EPSILON
        && glow <= f32::EPSILON
    {
        return;
    }
    let is_model = slot.model().is_some();
    let uv = maybe_flip_uv_vert(
        request.part_uv(
            slot,
            request.bottom_cap_phase,
            request.bottom_cap_uv_translation,
            is_model,
        ),
        request.body_flipped,
    );
    let [u0, base_v0, u1, base_v1] = uv;
    let Some((mut v0, mut v1)) = bottom_cap_uv_window(
        base_v0,
        base_v1,
        original_bottom - original_top,
        cap_span,
        request.lane_reverse && request.top_anchor_reverse,
    ) else {
        return;
    };
    let span = v1 - v0;
    let start = v0;
    v0 = start + span * ((draw_top - original_top) / (original_bottom - original_top));
    v1 = start + span * ((draw_bottom - original_top) / (original_bottom - original_top));
    let mut top = sample_path(draw_top);
    top.cap_step = 0.0;
    let bottom = sample_path(draw_bottom);
    let use_mesh = (request.twirl != 0.0 || !request.use_legacy_sprites) && !is_model;
    if use_mesh {
        let (top_alpha, top_glow) = hold_alpha_glow(request, &top);
        let (bottom_alpha, bottom_glow) = hold_alpha_glow(request, &bottom);
        let top_row = if let Some(body_tail_row) = rendered.tail_row
            && top.spline_step == 0.0
            && request
                .body_slot
                .is_some_and(|body| body.source_size()[0] == slot.source_size()[0])
        {
            hold_strip_row_from_positions(
                body_tail_row[0],
                body_tail_row[1],
                u0,
                u1,
                v0,
                [
                    request.diffuse[0],
                    request.diffuse[1],
                    request.diffuse[2],
                    request.diffuse[3] * top_alpha,
                ],
            )
        } else {
            hold_path_row(
                &top,
                draw_top,
                scale_hold_part(slot.source_size(), top.arrow_px)[0] * 0.5,
                request.path_rotation(&top),
                u0,
                u1,
                v0,
                [
                    request.diffuse[0],
                    request.diffuse[1],
                    request.diffuse[2],
                    request.diffuse[3] * top_alpha,
                ],
            )
        };
        let bottom_row = hold_path_row(
            &bottom,
            draw_bottom,
            scale_hold_part(slot.source_size(), bottom.arrow_px)[0] * 0.5,
            request.path_rotation(&bottom),
            u0,
            u1,
            v1,
            [
                request.diffuse[0],
                request.diffuse[1],
                request.diffuse[2],
                request.diffuse[3] * bottom_alpha,
            ],
        );
        compose_cap_mesh(
            draws,
            mesh_scratch,
            slot,
            top_row,
            bottom_row,
            [u0, v0, u1, v1],
            top_glow,
            bottom_glow,
            top_alpha,
            bottom_alpha,
            request,
            draw_top,
            draw_bottom,
            sample_path,
        );
    } else {
        let (center_xy, cap_draw_height) =
            hold_segment_bounds([top.center_x, draw_top], [bottom.center_x, draw_bottom]);
        if cap_draw_height <= f32::EPSILON {
            return;
        }
        compose_hold_sprite(
            draws,
            HoldSpritePass {
                slot,
                center: center_xy,
                size: [cap_width, cap_draw_height],
                uv: [u0, v0, u1, v1],
                rotation_y_deg: request.path_rotation(&center),
                rotation_z_deg: 0.0,
                diffuse: request.diffuse,
                alpha,
                glow,
                diffuse_z: request.cap_z,
                glow_z: request.glow_z,
                world_z: center.world_z,
            },
            sprite_source,
        );
    }
}

fn preferred_hold_visual<'a, T: ?Sized>(
    active: Option<&'a T>,
    inactive: Option<&'a T>,
    use_active: bool,
) -> Option<&'a T> {
    if use_active {
        active.or(inactive)
    } else {
        inactive.or(active)
    }
}

pub(crate) const fn maybe_flip_uv_vert(mut uv: [f32; 4], flip: bool) -> [f32; 4] {
    if flip {
        uv.swap(1, 3);
    }
    uv
}

pub(crate) fn scale_effect_size(
    logical_size: [f32; 2],
    field_zoom: f32,
    effect_zoom: f32,
) -> [f32; 2] {
    [
        logical_size[0] * field_zoom * effect_zoom,
        logical_size[1] * field_zoom * effect_zoom,
    ]
}

pub(crate) fn scale_sprite_to_arrow(size: [i32; 2], target_arrow_px: f32) -> [f32; 2] {
    let width = size[0].max(0) as f32;
    let height = size[1].max(0) as f32;
    if height <= 0.0 {
        return [width, height];
    }
    let scale = target_arrow_px / height;
    [width * scale, target_arrow_px]
}

pub(crate) fn scale_hold_part(size: [i32; 2], target_arrow_px: f32) -> [f32; 2] {
    let width = size[0].max(0) as f32;
    let height = size[1].max(0) as f32;
    if width <= 0.0 {
        return [width, height];
    }
    // NoteDisplay scales the sprite's logical dimensions by ArrowEffects zoom.
    // Narrow hold textures must retain their width relative to a 64px arrow.
    let scale = target_arrow_px / 64.0;
    [width * scale, height * scale]
}

#[must_use]
pub fn offset_center(
    center: [f32; 2],
    local_offset: [f32; 2],
    local_offset_rot_sin_cos: [f32; 2],
) -> [f32; 2] {
    let [s, c] = local_offset_rot_sin_cos;
    [
        local_offset[1].fma(-s, local_offset[0].fma(c, center[0])),
        local_offset[1].fma(c, local_offset[0].fma(s, center[1])),
    ]
}

pub(crate) fn hold_tail_cap_bounds(
    body_tail_y: f32,
    cap_height: f32,
    body_top: Option<f32>,
    body_bottom: Option<f32>,
) -> Option<(f32, f32)> {
    let default_bounds = (body_tail_y, body_tail_y + cap_height);
    let rendered_bottom = match (body_top, body_bottom) {
        (Some(top), Some(bottom)) if bottom > top + 0.5 => bottom,
        _ => return Some(default_bounds),
    };

    let dist = body_tail_y - rendered_bottom;
    if dist < -2.0 || dist > cap_height + 2.0 {
        return Some(default_bounds);
    }

    Some((rendered_bottom, rendered_bottom + cap_height))
}

pub(crate) fn clipped_hold_body_bounds(
    body_top: f32,
    body_bottom: f32,
    natural_top: f32,
    natural_bottom: f32,
) -> Option<(f32, f32)> {
    let top = body_top.max(natural_top);
    let bottom = body_bottom.min(natural_bottom);
    (bottom > top).then_some((top, bottom))
}

pub(crate) fn hold_body_bottom_for_tail_cap(body_bottom: f32, y_tail: f32, cap_height: f32) -> f32 {
    if cap_height > 0.0 && body_bottom >= y_tail - 1.0 {
        y_tail + 1.0
    } else {
        body_bottom
    }
}

pub(crate) fn hold_draw_span(y_head: f32, y_tail: f32, bounds: [f32; 2]) -> Option<(f32, f32)> {
    if ![y_head, y_tail, bounds[0], bounds[1]]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let top = y_head.min(y_tail).max(bounds[0]);
    let bottom = y_head.max(y_tail).min(bounds[1]);
    (bottom >= top).then_some((top, bottom))
}

pub(crate) fn hold_body_segment_budget(visible_span: f32, segment_height: f32) -> (usize, bool) {
    let estimated = if visible_span <= f32::EPSILON || segment_height <= f32::EPSILON {
        1
    } else {
        let ratio = visible_span / segment_height;
        if ratio < 8_388_608.0 {
            crate::hud::fast_ceil_to_i32(ratio) as usize
        } else {
            ceil_usize_cold(ratio)
        }
    };
    let max_segments = estimated
        .saturating_add(2)
        .clamp(2048, HOLD_BODY_SEGMENT_SAFETY_MAX);
    (max_segments, estimated <= HOLD_BODY_LEGACY_SEGMENT_LIMIT)
}

#[cold]
#[inline(never)]
fn ceil_usize_cold(ratio: f32) -> usize {
    ratio.ceil() as usize
}

// NoteDisplay's spline hold basis uses RageVec3Cross and RageAARotate.
// Keep the native Y sign and the normalization of both quaternion products.
fn hold_spline_axes(
    derivative: [f32; 3],
    absolute: bool,
    rotation_y_deg: f32,
) -> ([f32; 3], [f32; 3]) {
    let normalize = |vector: [f32; 3]| {
        let square = vector.iter().map(|value| value * value).sum::<f32>();
        let scale = if square > 0.0 {
            1.0 / square.sqrt()
        } else {
            1.0
        };
        vector.map(|value| value * scale)
    };
    let derivative = normalize(derivative);
    // NoteDisplay removes ArrowEffects' +Y direction in Position mode.
    // Adding it to a reversed absolute tangent would cancel the strip's width.
    let base_y = if absolute { 0.0 } else { 1.0 };
    let forward = normalize([derivative[0], derivative[1] + base_y, derivative[2]]);
    let left = if forward[2].abs() > 0.9 {
        [forward[2], 0.0, -forward[0]]
    } else {
        [-forward[1], -forward[0], 0.0]
    };
    let multiply = |a: [f32; 4], b: [f32; 4]| {
        let out = [
            a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
            a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
            a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
            a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
        ];
        let square = out.iter().map(|value| value * value).sum::<f32>();
        let scale = if square > 0.0 {
            1.0 / square.sqrt()
        } else {
            1.0
        };
        out.map(|value| value * scale)
    };
    let (sine, cosine) = (-rotation_y_deg * std::f32::consts::PI / 180.0 / 2.0).sin_cos();
    let quat = [
        forward[0] * sine,
        forward[1] * sine,
        forward[2] * sine,
        cosine,
    ];
    let conjugate = [-quat[0], -quat[1], -quat[2], quat[3]];
    let left = multiply(multiply(quat, [left[0], left[1], left[2], 0.0]), conjugate);
    (forward, [left[0], left[1], left[2]])
}

fn hold_path_row(
    sample: &HoldPathSample,
    y: f32,
    half_width: f32,
    rotation_y_deg: f32,
    u0: f32,
    u1: f32,
    v: f32,
    color: [f32; 4],
) -> [TexturedMeshVertex; 2] {
    let [left, right] = hold_row_positions(sample, y, half_width, rotation_y_deg);
    hold_strip_row_from_positions(left, right, u0, u1, v, color)
}

/// Left and right positions of a row across the path.
#[inline(always)]
fn hold_row_positions(
    sample: &HoldPathSample,
    y: f32,
    half_width: f32,
    rotation_y_deg: f32,
) -> [[f32; 3]; 2] {
    let center = [
        sample.center_x + sample.position_offset[0],
        y + sample.position_offset[1],
        sample.world_z + sample.position_offset[2],
    ];
    if !sample.spline_absolute && sample.spline_derivative == [0.0; 3] && sample.cap_step == 0.0 {
        return strip_row_positions(center, half_width, rotation_y_deg);
    }
    spline_row_positions(sample, center, half_width, rotation_y_deg)
}

#[inline(never)]
fn spline_row_positions(
    sample: &HoldPathSample,
    mut center: [f32; 3],
    half_width: f32,
    rotation_y_deg: f32,
) -> [[f32; 3]; 2] {
    let (forward, left) = hold_spline_axes(
        sample.spline_derivative,
        sample.spline_absolute,
        rotation_y_deg,
    );
    // Native cap rows after the first advance one field-local unit.
    for axis in 0..3 {
        center[axis] += forward[axis] * sample.cap_step;
    }
    [
        std::array::from_fn(|axis| center[axis] + left[axis] * half_width),
        std::array::from_fn(|axis| center[axis] - left[axis] * half_width),
    ]
}

#[cfg(test)]
pub(crate) fn hold_strip_row_3d(
    center: [f32; 3],
    half_width: f32,
    rotation_y_deg: f32,
    u0: f32,
    u1: f32,
    v: f32,
    color: [f32; 4],
) -> [TexturedMeshVertex; 2] {
    let [left, right] = strip_row_positions(center, half_width, rotation_y_deg);
    hold_strip_row_from_positions(left, right, u0, u1, v, color)
}

#[inline(always)]
fn strip_row_positions(center: [f32; 3], half_width: f32, rotation_y_deg: f32) -> [[f32; 3]; 2] {
    // NoteDisplay keeps ArrowEffects strips horizontal. Only a position
    // spline's derivative can tilt the cross-section, not Drunk/Tornado.
    // NoteDisplay twists the cross-section around +Y by -GetRotationY.
    let (sine, cosine) = if rotation_y_deg == 0.0 {
        (0.0, 1.0)
    } else {
        rotation_y_deg.to_radians().sin_cos()
    };
    let x = half_width * cosine;
    let z = half_width * sine;
    [
        [center[0] - x, center[1], center[2] - z],
        [center[0] + x, center[1], center[2] + z],
    ]
}

pub(crate) const fn hold_strip_row_from_positions(
    left: [f32; 3],
    right: [f32; 3],
    u0: f32,
    u1: f32,
    v: f32,
    color: [f32; 4],
) -> [TexturedMeshVertex; 2] {
    [
        TexturedMeshVertex {
            normal: [0.0; 4],
            pos: left,
            uv: [u0, v],
            color,
            tex_matrix_scale: [1.0, 1.0],
        },
        TexturedMeshVertex {
            normal: [0.0; 4],
            pos: right,
            uv: [u1, v],
            color,
            tex_matrix_scale: [1.0, 1.0],
        },
    ]
}

pub(crate) const fn hold_strip_quad(
    top: [TexturedMeshVertex; 2],
    bottom: [TexturedMeshVertex; 2],
) -> [TexturedMeshVertex; 6] {
    [top[0], top[1], bottom[1], top[0], bottom[1], bottom[0]]
}

pub(crate) const fn hold_strip_draw(
    texture: Arc<str>,
    vertices: Arc<[TexturedMeshVertex]>,
    blend: BlendMode,
    depth_test: bool,
    z: i16,
) -> FlatDraw {
    FlatDraw::TexturedMesh(FlatTexturedMesh {
        vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::Float,
        environment: None,
        offset: [0.0, 0.0],
        world_z: 0.0,
        local_transform: Matrix4::IDENTITY,
        direct_affine_placement: true,
        texture: deadlib_present::actors::MeshTexture::Key(texture),
        tint: [1.0, 1.0, 1.0, 1.0],
        glow: [1.0, 1.0, 1.0, 0.0],
        vertices: FlatMeshVertices::Shared(vertices),
        geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        uv_tex_shift: [0.0, 0.0],
        depth_test,
        depth_write: depth_test,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: deadlib_render_core::CullMode::None,
        blend,
        z,
    })
}

pub(crate) const fn hold_strip_glow_draw(
    texture: Arc<str>,
    vertices: Arc<[TexturedMeshVertex]>,
    depth_test: bool,
    z: i16,
) -> FlatDraw {
    FlatDraw::TexturedMesh(FlatTexturedMesh {
        vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::Float,
        environment: None,
        offset: [0.0, 0.0],
        world_z: 0.0,
        local_transform: Matrix4::IDENTITY,
        direct_affine_placement: true,
        texture: deadlib_present::actors::MeshTexture::Key(texture),
        tint: [1.0, 1.0, 1.0, 0.0],
        glow: [1.0, 1.0, 1.0, 1.0],
        vertices: FlatMeshVertices::Shared(vertices),
        geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        uv_tex_shift: [0.0, 0.0],
        depth_test,
        depth_write: depth_test,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: deadlib_render_core::CullMode::None,
        blend: BlendMode::Alpha,
        z,
    })
}

const fn hold_reusable_strip_draw(
    texture: Arc<str>,
    vertices: Arc<Vec<TexturedMeshVertex>>,
    blend: BlendMode,
    depth_test: bool,
    z: i16,
) -> FlatDraw {
    FlatDraw::TexturedMesh(FlatTexturedMesh {
        vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::Float,
        environment: None,
        offset: [0.0, 0.0],
        world_z: 0.0,
        local_transform: Matrix4::IDENTITY,
        direct_affine_placement: true,
        texture: deadlib_present::actors::MeshTexture::Key(texture),
        tint: [1.0, 1.0, 1.0, 1.0],
        glow: [1.0, 1.0, 1.0, 0.0],
        vertices: FlatMeshVertices::Reusable(vertices),
        geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        uv_tex_shift: [0.0, 0.0],
        depth_test,
        depth_write: depth_test,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: deadlib_render_core::CullMode::None,
        blend,
        z,
    })
}

const fn hold_reusable_strip_glow_draw(
    texture: Arc<str>,
    vertices: Arc<Vec<TexturedMeshVertex>>,
    depth_test: bool,
    z: i16,
) -> FlatDraw {
    FlatDraw::TexturedMesh(FlatTexturedMesh {
        vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::Float,
        environment: None,
        offset: [0.0, 0.0],
        world_z: 0.0,
        local_transform: Matrix4::IDENTITY,
        direct_affine_placement: true,
        texture: deadlib_present::actors::MeshTexture::Key(texture),
        tint: [1.0, 1.0, 1.0, 0.0],
        glow: [1.0, 1.0, 1.0, 1.0],
        vertices: FlatMeshVertices::Reusable(vertices),
        geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        uv_tex_shift: [0.0, 0.0],
        depth_test,
        depth_write: depth_test,
        depth_test_on_fail: false,
        clear_depth: false,
        clear_depth_after: false,
        cull_mode: deadlib_render_core::CullMode::None,
        blend: BlendMode::Alpha,
        z,
    })
}

pub(crate) const fn tap_part_for_note_type(note_type: NoteType) -> NoteAnimPart {
    match note_type {
        NoteType::Lift => NoteAnimPart::Lift,
        NoteType::Fake => NoteAnimPart::Fake,
        _ => NoteAnimPart::Tap,
    }
}

pub(crate) const fn mine_part() -> NoteAnimPart {
    NoteAnimPart::Mine
}

pub(crate) const fn hold_parts_for_note_type(note_type: NoteType) -> HoldAnimParts {
    match note_type {
        NoteType::Roll => HoldAnimParts {
            head: NoteAnimPart::RollHead,
            body: NoteAnimPart::RollBody,
            topcap: NoteAnimPart::RollTopCap,
            bottomcap: NoteAnimPart::RollBottomCap,
        },
        _ => HoldAnimParts {
            head: NoteAnimPart::HoldHead,
            body: NoteAnimPart::HoldBody,
            topcap: NoteAnimPart::HoldTopCap,
            bottomcap: NoteAnimPart::HoldBottomCap,
        },
    }
}

#[cfg(test)]
pub(crate) const fn hold_head_part_for_roll(is_roll: bool) -> NoteAnimPart {
    if is_roll {
        NoteAnimPart::RollHead
    } else {
        NoteAnimPart::HoldHead
    }
}

pub(crate) const fn tap_replacement_head(
    note_type: NoteType,
    has_hold: bool,
    has_roll: bool,
    draw_hold: bool,
    draw_roll: bool,
    hold_priority: bool,
) -> Option<TapReplacementHead> {
    match note_type {
        NoteType::Tap | NoteType::Lift => {
            if has_hold && draw_hold && (hold_priority || !has_roll || !draw_roll) {
                Some(TapReplacementHead {
                    is_roll: false,
                    part: NoteAnimPart::HoldHead,
                })
            } else if has_roll && draw_roll {
                Some(TapReplacementHead {
                    is_roll: true,
                    part: NoteAnimPart::RollHead,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn bottom_cap_uv_window(
    v0: f32,
    v1: f32,
    visible: f32,
    full: f32,
    reverse: bool,
) -> Option<(f32, f32)> {
    if visible <= 0.0 || full <= 0.0 {
        return None;
    }
    let t = (visible / full).clamp(0.0, 1.0);
    if reverse {
        Some((v0, (v1 - v0).fma(t, v0)))
    } else {
        Some(((v1 - v0).fma(-t, v1), v1))
    }
}

pub(crate) fn hold_segment_bounds(top: [f32; 2], bottom: [f32; 2]) -> ([f32; 2], f32) {
    (
        [
            f32::midpoint(top[0], bottom[0]),
            f32::midpoint(top[1], bottom[1]),
        ],
        bottom[1] - top[1],
    )
}

pub(crate) fn song_time_ns_to_seconds(time_ns: SongTimeNs) -> f32 {
    (time_ns as f64 * 1.0e-9) as f32
}

#[inline]
pub(crate) fn song_time_ns_delta_seconds(lhs: SongTimeNs, rhs: SongTimeNs) -> f32 {
    // Two times in one song are close enough for 64 bits. Only invalid ones need
    // the wide subtraction, whose conversion is a library call.
    let delta = lhs.checked_sub(rhs).map_or_else(
        || (i128::from(lhs) - i128::from(rhs)) as f64,
        |delta| delta as f64,
    );
    (delta * 1.0e-9) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_noteskin::{ModelDrawState, ModelMesh, ModelVertex, SpriteDefinition};
    use std::cell::Cell;

    /// Requests borrow the cache from the frame. Fixtures outlive their setup.
    fn appearance_cache(
        elapsed: f32,
        mini: f32,
        params: NoteAlphaParams,
    ) -> &'static NoteAppearanceCache {
        Box::leak(Box::new(crate::note_appearance_cache(
            elapsed, mini, params,
        )))
    }

    struct TestSlot {
        def: SpriteDefinition,
        resolution: i32,
        model: Option<ModelMesh>,
        texture: Arc<str>,
        uv: [f32; 4],
        uv_elapsed: Cell<f32>,
        uv_calls: Cell<usize>,
        frame_calls: Cell<usize>,
    }

    impl TestSlot {
        fn sprite(texture: &str) -> Self {
            Self {
                def: SpriteDefinition {
                    size: [64, 64],
                    ..SpriteDefinition::default()
                },
                resolution: 1,
                model: None,
                texture: Arc::from(texture),
                uv: [0.1, 0.2, 0.9, 0.8],
                uv_elapsed: Cell::new(f32::NAN),
                uv_calls: Cell::new(0),
                frame_calls: Cell::new(0),
            }
        }

        fn model(texture: &str) -> Self {
            Self {
                model: Some(ModelMesh {
                    material: None,
                    vertices: Arc::from([ModelVertex {
                        normal: [0.0, 0.0, 1.0],
                        pos: [0.0, 0.0, 0.0],
                        uv: [0.0, 0.0],
                        tex_matrix_scale: [1.0, 1.0],
                    }]),
                    bounds: [0.0, 0.0, 0.0, 64.0, 64.0, 0.0],
                }),
                ..Self::sprite(texture)
            }
        }
    }

    impl NoteskinSlot for TestSlot {
        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }

        fn source_size(&self) -> [i32; 2] {
            self.def.size.map(|size| size / self.resolution)
        }

        fn texture_key_shared(&self) -> Arc<str> {
            Arc::clone(&self.texture)
        }

        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }

        fn base_rot_sin_cos(&self) -> [f32; 2] {
            [0.0, 1.0]
        }

        fn frame_index(&self, _time: f32, _beat: f32) -> usize {
            0
        }

        fn frame_index_from_phase(&self, _phase: f32) -> usize {
            self.frame_calls.set(self.frame_calls.get() + 1);
            0
        }

        fn uv_for_frame_at(&self, _frame_index: usize, elapsed: f32) -> [f32; 4] {
            self.uv_elapsed.set(elapsed);
            self.uv_calls.set(self.uv_calls.get() + 1);
            self.uv
        }

        fn model_draw_at(&self, _time: f32, _beat: f32) -> ModelDrawState {
            ModelDrawState::default()
        }

        fn model_glow_with_draw(
            &self,
            _draw: ModelDrawState,
            _time: f32,
            _beat: f32,
            _diffuse_alpha: f32,
        ) -> Option<[f32; 4]> {
            None
        }

        fn model_uv_params(&self, uv: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
            ([uv[2] - uv[0], uv[3] - uv[1]], [uv[0], uv[1]], [0.0, 0.0])
        }
    }

    fn body_cap_request<'a>(
        body: Option<&'a TestSlot>,
        top: Option<&'a TestSlot>,
        bottom: Option<&'a TestSlot>,
    ) -> HoldBodyCapRequest<'a, TestSlot> {
        let appearance = NoteAlphaParams {
            stealth: 0.25,
            ..NoteAlphaParams::default()
        };
        HoldBodyCapRequest {
            animation: None,
            body_slot: body,
            top_cap_slot: top,
            bottom_cap_slot: bottom,
            y_head: 100.0,
            y_tail: 164.0,
            draw_span: Some((100.0, 164.0)),
            body_flipped: false,
            lane_reverse: false,
            top_anchor_reverse: false,
            body_phase: 2.0,
            top_cap_phase: 3.0,
            bottom_cap_phase: 4.0,
            body_uv_translation: [0.0, 0.0],
            top_cap_uv_translation: [0.0, 0.0],
            bottom_cap_uv_translation: [0.0, 0.0],
            target_arrow_px: 64.0,
            diffuse: [0.5, 0.5, 0.5, 1.0],
            elapsed_s: 9.0,
            lane_offset: 0.0,
            fade_travel_scale: 1.0,
            appearance,
            appearance_cache: appearance_cache(9.0, 0.0, appearance),
            use_legacy_sprites: true,
            static_body_position: None,
            rotation_y_deg: 0.0,
            twirl: 0.0,
            depth_test: false,
            draw_bounds: [-400.0, 880.0],
            body_z: 110,
            cap_z: 110,
            glow_z: 111,
        }
    }

    #[test]
    fn offset_spline_hold_rows_match_native_orientation() {
        // NoteDisplay.cpp cross products and RageMath.cpp rotation/normalize,
        // evaluated by MSVC /O2. Includes Bunny's almost negative-Y tangent.
        let cases = [
            (
                [0f32, -216f32, 0.200000003f32],
                0f32,
                [1f32, 0f32, 0f32],
                [0f32, 0.000450611231f32, 0.999999821f32],
            ),
            (
                [0f32, -216f32, 0.200000003f32],
                45f32,
                [0.707106829f32, -0.707106709f32, 0.000318630278f32],
                [0f32, 0.000450611231f32, 0.999999821f32],
            ),
            (
                [0f32, -216f32, 0.200000003f32],
                -90f32,
                [4.74863739e-08f32, 1f32, -0.000450611318f32],
                [0f32, 0.000450611231f32, 0.999999821f32],
            ),
            (
                [48f32, -216f32, 0.200000003f32],
                0f32,
                [-0.109118469f32, -0.994028747f32, 0f32],
                [0.994020224f32, 0.10911753f32, 0.00414175075f32],
            ),
            (
                [48f32, -216f32, 0.200000003f32],
                45f32,
                [-0.143227533f32, -0.709497929f32, 0.689998925f32],
                [0.994020224f32, 0.10911753f32, 0.00414175075f32],
            ),
            (
                [48f32, -216f32, 0.200000003f32],
                -90f32,
                [-0.211517721f32, -0.0241230205f32, -0.977076471f32],
                [0.994020224f32, 0.10911753f32, 0.00414175075f32],
            ),
            (
                [-48f32, 216f32, -0.200000003f32],
                0f32,
                [-0.994028926f32, 0.109116748f32, 0f32],
                [-0.109116741f32, 0.994028807f32, -0.000454653084f32],
            ),
            (
                [-48f32, 216f32, -0.200000003f32],
                45f32,
                [-0.709852695f32, 0.139995679f32, -0.690297306f32],
                [-0.109116741f32, 0.994028807f32, -0.000454653084f32],
            ),
            (
                [-48f32, 216f32, -0.200000003f32],
                -90f32,
                [-0.0236211419f32, 0.216087013f32, 0.976088405f32],
                [-0.109116741f32, 0.994028807f32, -0.000454653084f32],
            ),
            (
                [12f32, 18f32, 3f32],
                0f32,
                [-0.957508862f32, -0.288403869f32, 0f32],
                [0.287657112f32, 0.955029607f32, 0.071914278f32],
            ),
            (
                [12f32, 18f32, 3f32],
                45f32,
                [-0.738138914f32, -0.309331894f32, -0.599553823f32],
                [0.287657112f32, 0.955029607f32, 0.071914278f32],
            ),
            (
                [12f32, 18f32, 3f32],
                -90f32,
                [-0.137721106f32, -0.594954371f32, 0.791872621f32],
                [0.287657112f32, 0.955029607f32, 0.071914278f32],
            ),
            (
                [0f32, 0f32, 1f32],
                0f32,
                [-1f32, 0f32, 0f32],
                [0f32, 0.707106769f32, 0.707106769f32],
            ),
            (
                [0f32, 0f32, 1f32],
                45f32,
                [-0.707106829f32, 0.5f32, -0.5f32],
                [0f32, 0.707106769f32, 0.707106769f32],
            ),
            (
                [0f32, 0f32, 1f32],
                -90f32,
                [-2.98023259e-08f32, -0.707106769f32, 0.707106769f32],
                [0f32, 0.707106769f32, 0.707106769f32],
            ),
        ];
        for (derivative, angle, left, forward) in cases {
            let sample = HoldPathSample {
                center_x: 100.0,
                world_z: 3.0,
                arrow_px: 64.0,
                position_offset: [12.0, 54.0, 0.05],
                spline_derivative: derivative,
                rotation_y_deg: None,
                ..Default::default()
            };
            let row = hold_path_row(&sample, 200.0, 32.0, angle, 0.0, 1.0, 0.5, [1.0; 4]);
            let center = [112.0, 254.0, 3.05];
            let cap = hold_path_row(
                &HoldPathSample {
                    cap_step: 1.5,
                    ..sample
                },
                200.0,
                32.0,
                angle,
                0.0,
                1.0,
                0.5,
                [1.0; 4],
            );
            for axis in 0..3 {
                assert!(
                    (row[0].pos[axis] - (center[axis] + left[axis] * 32.0)).abs() < 0.002,
                    "derivative={derivative:?}, angle={angle}, axis={axis}: {:?}",
                    row[0].pos
                );
                assert!((row[1].pos[axis] - (center[axis] - left[axis] * 32.0)).abs() < 0.002);
                assert!((cap[0].pos[axis] - row[0].pos[axis] - forward[axis] * 1.5).abs() < 0.002);
            }
        }
    }

    fn straight_path(y: f32) -> HoldPathSample {
        HoldPathSample {
            position_offset: [0.0; 3],
            spline_derivative: [0.0; 3],
            rotation_y_deg: None,
            spline_absolute: false,
            spline_step: 0.0,
            cap_step: 0.0,
            adjusted_travel: y,
            center_x: 32.0,
            world_z: y * 0.1,
            arrow_px: 64.0,
        }
    }

    #[test]
    fn absolute_spline_caps_stay_at_the_native_endpoint() {
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        for direction in [-1.0, 1.0] {
            for zoom in [0.7, 1.0] {
                let mut request = body_cap_request(None, Some(&top), Some(&bottom));
                request.y_head = 100.0;
                request.y_tail = 300.0;
                request.draw_span = Some((100.0, 300.0));
                request.use_legacy_sprites = false;
                let mut draws = Vec::new();
                compose_hold_body_caps(
                    &mut draws, &mut HoldMeshScratch::with_columns(1), request,
                    &|y, spline_y| {
                        let base = straight_path(y);
                        HoldPathSample {
                            position_offset: [
                                300.0 - base.center_x,
                                400.0 + direction * (spline_y - 100.0) * zoom - y,
                                12.0 - base.world_z,
                            ],
                            spline_derivative: [0.0, direction * 200.0, 0.0],
                            rotation_y_deg: None,
                            spline_absolute: true,
                            spline_step: zoom,
                            arrow_px: 32.0 + spline_y * 0.2,
                            ..base
                        }
                    },
                    &test_source,
                );
                for (key, endpoint, width) in [("top", 400.0, 52.0), ("bottom", 400.0 + direction * 200.0 * zoom, 92.0)] {
                    let vertices = draws.iter().find_map(|draw| match draw {
                        FlatDraw::TexturedMesh(mesh) if mesh.texture.texture_key() == Some(key) => {
                            Some(match &mesh.vertices {
                                FlatMeshVertices::Shared(v) => v.as_ref(),
                                FlatMeshVertices::Reusable(v) => v.as_slice(),
                        FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                            })
                        }
                        _ => None,
                    }).expect("absolute spline cap");
                    // Native DrawHoldPart fixes cur_beat for a cap, clears
                    // ae_pos.y in Position mode, then advances later rows by
                    // one local unit along the spline tangent.
                    for vertex in vertices {
                        assert!((vertex.pos[2] - 12.0).abs() < 0.001);
                        assert!(((vertex.pos[0] - 300.0).abs() - width * 0.5).abs() < 0.001,
                            "{key}: cap width must use its endpoint beat: {:?}", vertex.pos);
                        assert!((vertex.pos[1] - endpoint).abs() < 0.001
                            || (vertex.pos[1] - endpoint - direction * zoom).abs() < 0.001,
                            "{key} dir={direction}, zoom={zoom}: {:?}", vertex.pos);
                    }
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn seventh_caps_match_native_drawn_rows_in_both_directions() {
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/seventh-swap-native.json"
        ))
        .unwrap();
        for caps in native["caps"].as_array().unwrap() {
            for part in ["top", "bottom"] {
                let vertices: Vec<Vec<f32>> = serde_json::from_value(caps[part].clone()).unwrap();
                let center: [f32; 3] = std::array::from_fn(|axis| vertices[1][axis]);
                let forward: [f32; 3] = std::array::from_fn(|axis| vertices[4][axis] - center[axis]);
                let half_width = (0..3)
                    .map(|axis| (vertices[0][axis] - center[axis]).powi(2))
                    .sum::<f32>()
                    .sqrt();
                // This is the native cap's entire extent, not a missing
                // bottom-cap asset: later rows advance one tangent unit.
                assert!((forward.iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs() < 0.0001);
                for (index, vertices) in vertices.chunks_exact(3).enumerate() {
                    let row = hold_path_row(
                        &HoldPathSample {
                            center_x: center[0],
                            world_z: center[2],
                            position_offset: [0.0, center[1], 0.0],
                            spline_derivative: forward,
                            rotation_y_deg: None,
                            spline_absolute: true,
                            cap_step: if index == 0 { 0.0 } else { 1.0 },
                            ..straight_path(0.0)
                        },
                        0.0,
                        half_width,
                        0.0,
                        0.0,
                        1.0,
                        0.0,
                        [1.0; 4],
                    );
                    for (actual, expected) in row.iter().zip([&vertices[0], &vertices[2]]) {
                        for axis in 0..3 {
                            assert!(
                                (actual.pos[axis] - expected[axis]).abs() < 0.001,
                                "native cap beat {}, {part}, row {index}: {:?} vs {expected:?}",
                                caps["beat"],
                                actual.pos
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn absolute_spline_holds_keep_width_and_cap_direction_through_reversals() {
        // NoteDisplay NCSM_Position uses the normalized spline derivative
        // alone. Both +/-Y paths must have full-width strips, with opposite
        // winding and cap advance. A zero tangent has no defined width.
        for (derivative, left, forward) in [
            ([0.0, 216.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, -216.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0; 3], [0.0; 3], [0.0; 3]),
        ] {
            for zoom in [0.4, 0.7, 1.0] {
                let sample = HoldPathSample {
                    spline_derivative: derivative,
                    rotation_y_deg: None,
                    spline_absolute: true,
                    ..straight_path(100.0)
                };
                for cap_step in [0.0, zoom] {
                    let row = hold_path_row(
                        &HoldPathSample { cap_step, ..sample },
                        100.0,
                        32.0 * zoom,
                        0.0,
                        0.0,
                        1.0,
                        0.5,
                        [1.0; 4],
                    );
                    for axis in 0..3 {
                        let center = [32.0, 100.0, 10.0][axis] + forward[axis] * cap_step;
                        assert!((row[0].pos[axis] - center - left[axis] * 32.0 * zoom).abs() < 0.001);
                        assert!((row[1].pos[axis] - center + left[axis] * 32.0 * zoom).abs() < 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn draw_limits_clip_caps_without_sliding_their_textures() {
        for (top, bounds, native_uv) in [
            (true, [60.0, 90.0], [0.425, 0.70625]),
            (false, [180.0, 210.0], [0.340625, 0.621875]),
        ] {
            for flipped in [false, true] {
                for mesh in [false, true] {
                    let slot = TestSlot::sprite("cap");
                    let mut request =
                        body_cap_request(None, top.then_some(&slot), (!top).then_some(&slot));
                    request.draw_bounds = bounds;
                    request.body_flipped = flipped;
                    request.use_legacy_sprites = !mesh;
                    request.appearance = NoteAlphaParams::default();
                    request.appearance_cache = appearance_cache(9.0, 0.0, request.appearance);
                    let mut draws = Vec::new();
                    compose_hold_body_caps(
                        &mut draws,
                        &mut HoldMeshScratch::default(),
                        request,
                        &|y, _| straight_path(y),
                        &test_source,
                    );
                    assert_eq!(draws.len(), 1);
                    let expected_uv: [f32; 2] = if flipped {
                        [1.0 - native_uv[0], 1.0 - native_uv[1]]
                    } else {
                        native_uv
                    };
                    match &draws[0] {
                        FlatDraw::Sprite(s) => {
                            assert_eq!(s.center[1], (bounds[0] + bounds[1]) * 0.5);
                            assert_eq!(s.size[1], bounds[1] - bounds[0]);
                            assert_eq!(s.flip_y, flipped);
                            for (actual, expected) in
                                [s.uv_rect[1], s.uv_rect[3]].into_iter().zip([
                                    expected_uv[0].min(expected_uv[1]),
                                    expected_uv[0].max(expected_uv[1]),
                                ])
                            {
                                assert!((actual - expected).abs() < 0.000001);
                            }
                        }
                        FlatDraw::TexturedMesh(m) => {
                            let vertices = match &m.vertices {
                                FlatMeshVertices::Shared(v) => v.as_ref(),
                                FlatMeshVertices::Reusable(v) => v.as_slice(),
                        FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                            };
                            for v in vertices {
                                assert!(v.pos[1] >= bounds[0] && v.pos[1] <= bounds[1]);
                                let t = (v.pos[1] - bounds[0]) / (bounds[1] - bounds[0]);
                                let expected =
                                    expected_uv[0] + t * (expected_uv[1] - expected_uv[0]);
                                assert!((v.uv[1] - expected).abs() < 0.000001);
                            }
                        }
                        _ => panic!("hold caps emit sprites or textured meshes"),
                    }
                }
            }
        }
    }

    #[test]
    fn static_hold_tiles_match_sampled_draws_bitwise() {
        use std::cell::Cell;

        let mut body = TestSlot::sprite("body");
        body.def.size = [24, 16];
        let mut top = TestSlot::sprite("top");
        top.def.size = [20, 12];
        let mut bottom = TestSlot::sprite("bottom");
        bottom.def.size = [28, 12];
        let mut scratch = HoldMeshScratch::with_columns(0);
        let appearance = NoteAlphaParams::default();
        let mut request = body_cap_request(Some(&body), Some(&top), Some(&bottom));
        request.appearance = appearance;
        request.appearance_cache = appearance_cache(9.0, 0.0, appearance);
        request.y_tail = 300.25;
        request.draw_span = Some((106.25, 299.0));
        request.draw_bounds = [94.0, 306.5];
        request.diffuse = [0.25, 0.55, 0.75, 0.75];
        request.body_uv_translation = [0.125, -0.25];
        request.rotation_y_deg = -0.0;

        for zoom in [0.5, 1.0, 1.5] {
            for (reverse, top_anchor) in [(false, false), (true, false), (true, true)] {
                request.target_arrow_px = 64.0 * zoom;
                request.lane_reverse = reverse;
                request.body_flipped = reverse;
                request.top_anchor_reverse = top_anchor;
                let position = StaticHoldBodyPosition {
                    center_x: -112.375 * zoom,
                    world_z: if reverse { -0.0 } else { 14.25 * zoom },
                };
                let calls = Cell::new(0);
                let sample_path = |y: f32, _| {
                    calls.set(calls.get() + 1);
                    HoldPathSample {
                        adjusted_travel: (y - 104.5) * if reverse { -1.0 } else { 1.0 },
                        center_x: position.center_x,
                        world_z: position.world_z,
                        arrow_px: request.target_arrow_px,
                        ..HoldPathSample::default()
                    }
                };
                let mut sampled = Vec::new();
                compose_hold_body_caps(
                    &mut sampled,
                    &mut scratch,
                    request,
                    &sample_path,
                    &test_source,
                );
                let sampled_calls = calls.replace(0);
                let mut reused = Vec::new();
                compose_hold_body_caps(
                    &mut reused,
                    &mut scratch,
                    HoldBodyCapRequest {
                        static_body_position: Some(position),
                        ..request
                    },
                    &sample_path,
                    &test_source,
                );
                assert_eq!(sampled.len(), reused.len());
                let mut body_tiles = 0;
                for (expected, actual) in sampled.iter().zip(&reused) {
                    let (FlatDraw::Sprite(expected), FlatDraw::Sprite(actual)) = (expected, actual)
                    else {
                        panic!("expected a legacy hold sprite");
                    };
                    let key = expected.source.texture_key();
                    body_tiles += usize::from(key == Some("body"));
                    assert_eq!(actual.source.texture_key(), key);
                    assert_eq!(
                        actual.center.map(f32::to_bits),
                        expected.center.map(f32::to_bits),
                    );
                    assert_eq!(actual.size.map(f32::to_bits), expected.size.map(f32::to_bits));
                    assert_eq!(
                        actual.uv_rect.map(f32::to_bits),
                        expected.uv_rect.map(f32::to_bits),
                    );
                    assert_eq!(actual.world_z.to_bits(), expected.world_z.to_bits());
                    assert_eq!(actual.rot_y_deg.to_bits(), expected.rot_y_deg.to_bits());
                    assert_eq!(actual.tint.map(f32::to_bits), expected.tint.map(f32::to_bits));
                    assert_eq!(actual.glow.map(f32::to_bits), expected.glow.map(f32::to_bits));
                    assert_eq!(
                        (actual.flip_x, actual.flip_y, actual.z),
                        (expected.flip_x, expected.flip_y, expected.z),
                    );
                }
                assert!(body_tiles > 1);
                assert!(calls.get() > 0, "caps still sample their endpoints");
                assert_eq!(sampled_calls, calls.get() + body_tiles);
            }
        }
    }

    #[test]
    fn hold_parts_keep_native_width_and_tile_height() {
        for resolution in [1, 2] {
            let mut body = TestSlot::sprite("body");
            body.def.size = [24 * resolution, 32 * resolution];
            body.resolution = resolution;
            let mut top = TestSlot::sprite("top");
            top.def.size = [20 * resolution, 12 * resolution];
            top.resolution = resolution;
            let mut bottom = TestSlot::sprite("bottom");
            bottom.def.size = [28 * resolution, 12 * resolution];
            bottom.resolution = resolution;
            for zoom in [0.5, 1.0, 1.5] {
                for legacy in [false, true] {
                    for reverse in [false, true] {
                        let mut request = body_cap_request(Some(&body), Some(&top), Some(&bottom));
                        request.use_legacy_sprites = legacy;
                        request.lane_reverse = reverse;
                        request.target_arrow_px = 64.0 * zoom;
                        request.y_tail = 300.0;
                        request.draw_span = Some((100.0, 300.0));
                        let mut draws = Vec::new();
                        let mut scratch = HoldMeshScratch::with_columns(1);
                        scratch.begin_frame();
                        compose_hold_body_caps(
                            &mut draws,
                            &mut scratch,
                            request,
                            &|y, _| HoldPathSample {
                                position_offset: [0.0; 3],
                                spline_derivative: [0.0; 3],
                                rotation_y_deg: None,
                                spline_step: 0.0,
                                cap_step: 0.0,
                                arrow_px: 64.0 * zoom,
                                ..straight_path(y)
                            },
                            &test_source,
                        );
                        assert!(!draws.is_empty());
                        for draw in draws {
                            let (key, width) = match &draw {
                                FlatDraw::Sprite(sprite) => {
                                    (sprite.source.texture_key().unwrap(), sprite.size[0])
                                }
                                FlatDraw::TexturedMesh(mesh) => {
                                    let vertices = match &mesh.vertices {
                                        FlatMeshVertices::Shared(vertices) => vertices.as_ref(),
                                        FlatMeshVertices::Reusable(vertices) => vertices.as_slice(),
                                        FlatMeshVertices::Arena { .. } => {
                                            unreachable!("unbound test draw")
                                        }
                                    };
                                    let left = vertices
                                        .iter()
                                        .map(|v| v.pos[0])
                                        .fold(f32::INFINITY, f32::min);
                                    let right = vertices
                                        .iter()
                                        .map(|v| v.pos[0])
                                        .fold(f32::NEG_INFINITY, f32::max);
                                    (
                                        mesh.texture.texture_key().expect("asset mesh"),
                                        right - left,
                                    )
                                }
                                _ => panic!("unexpected hold draw"),
                            };
                            if key == "body" {
                                let (height, v_span) = match &draw {
                                    FlatDraw::Sprite(sprite) => (
                                        sprite.size[1],
                                        (sprite.uv_rect[3] - sprite.uv_rect[1]).abs(),
                                    ),
                                    FlatDraw::TexturedMesh(mesh) => {
                                        let vertices = match &mesh.vertices {
                                            FlatMeshVertices::Shared(vertices) => vertices.as_ref(),
                                            FlatMeshVertices::Reusable(vertices) => {
                                                vertices.as_slice()
                                            }
                                            FlatMeshVertices::Arena { .. } => {
                                                unreachable!("unbound test draw")
                                            }
                                        };
                                        let first = vertices[0];
                                        let other = vertices
                                            .iter()
                                            .find(|v| (v.pos[1] - first.pos[1]).abs() > 1e-4)
                                            .unwrap();
                                        (
                                            (other.pos[1] - first.pos[1]).abs(),
                                            (other.uv[1] - first.uv[1]).abs(),
                                        )
                                    }
                                    _ => unreachable!(),
                                };
                                // A 32px-tall texture repeats every 32px * zoom,
                                // independently of its 24px width and resolution.
                                let expected = (body.uv[3] - body.uv[1]).abs() / (32.0 * zoom);
                                assert!((v_span / height - expected).abs() < 1e-4);
                            }
                            let native = match key {
                                "body" => 24.0,
                                "top" => 20.0,
                                "bottom" => 28.0,
                                _ => unreachable!(),
                            };
                            assert!(
                                (width - native * zoom).abs() < 1e-5,
                                "{key} width={width}, zoom={zoom}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stealth_type_uses_raw_travel_for_body_and_caps() {
        let body = TestSlot::sprite("body");
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        for sudden in [false, true] {
            for stealth_type in [false, true] {
                for zoom in [0.5_f32, 1.0, 1.5] {
                    let mut request = body_cap_request(Some(&body), Some(&top), Some(&bottom));
                    request.y_head = 292.0;
                    request.y_tail = 356.0;
                    request.draw_span = Some((292.0, 356.0));
                    request.target_arrow_px = 16.0;
                    request.lane_offset = 256.0;
                    request.fade_travel_scale = zoom.recip();
                    request.appearance = NoteAlphaParams {
                        hidden: f32::from(!sudden),
                        sudden: f32::from(sudden),
                        stealth_type,
                        ..Default::default()
                    };
                    request.appearance_cache = appearance_cache(0.0, 0.0, request.appearance);
                    let sample = |y: f32| HoldPathSample {
                        position_offset: [0.0; 3],
                        spline_derivative: [0.0; 3],
                        rotation_y_deg: None,
                        spline_step: 0.0,
                        cap_step: 0.0,
                        adjusted_travel: (y - 256.0) * zoom,
                        ..straight_path(y)
                    };
                    let mut draws = Vec::new();
                    compose_hold_body_caps(
                        &mut draws,
                        &mut HoldMeshScratch::default(),
                        request,
                        &|y, _| sample(y),
                        &test_source,
                    );
                    assert_eq!(
                        !draws.is_empty(),
                        sudden == stealth_type,
                        "sudden={sudden}, type={stealth_type}"
                    );
                    if !draws.is_empty() {
                        for key in ["body", "top", "bottom"] {
                            assert!(
                                draws.iter().any(|draw| match draw {
                                    FlatDraw::Sprite(_) => sprite_key(draw) == key,
                                    FlatDraw::TexturedMesh(m) =>
                                        m.texture.texture_key().expect("asset mesh") == key,
                                    _ => false,
                                }),
                                "{key}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn lane_stealth_hold_crosses_receptor_without_hiding_visible_section() {
        use deadlib_present::actors::FlatMeshVertices;
        let body = TestSlot::sprite("body");
        for stealth_type in [false, true] {
            for lane_offset in [0.0, 64.0] {
                for past in [false, true] {
                    let mut request = body_cap_request(Some(&body), None, None);
                    request.lane_offset = lane_offset;
                    request.y_head = -64.0;
                    request.y_tail = 64.0;
                    request.draw_span = Some((-64.0, 64.0));
                    request.appearance = NoteAlphaParams {
                        stealth_type,
                        stealth_col: 1.0,
                        stealth_past_receptors: past,
                        ..NoteAlphaParams::default()
                    };
                    request.appearance_cache = appearance_cache(0.0, 0.0, request.appearance);
                    let mut draws = Vec::new();
                    compose_hold_body_caps(
                        &mut draws,
                        &mut HoldMeshScratch::default(),
                        request,
                        &|y, _| straight_path(y),
                        &test_source,
                    );
                    assert_eq!(
                        draws.is_empty(),
                        past || (!stealth_type && lane_offset == 64.0),
                        "type={stealth_type}, offset={lane_offset}, past={past}"
                    );
                    for draw in &draws {
                        match draw {
                            FlatDraw::Sprite(sprite) => assert!(sprite.center[1] < 0.0),
                            FlatDraw::TexturedMesh(mesh) => {
                                let vertices = match &mesh.vertices {
                                    FlatMeshVertices::Shared(v) => v.as_ref(),
                                    FlatMeshVertices::Reusable(v) => v.as_slice(),
                        FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                };
                                assert!(vertices.iter().all(|v| v.pos[1] <= 0.0));
                            }
                            _ => panic!("hold body draw"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn twirl_rotates_each_hold_body_and_cap_row_in_native_direction() {
        let body = TestSlot::sprite("body");
        let top_cap = TestSlot::sprite("top");
        let bottom_cap = TestSlot::sprite("bottom");
        for twirl in [-2.5, 2.5] {
            for reverse in [false, true] {
                let mut request = body_cap_request(Some(&body), Some(&top_cap), Some(&bottom_cap));
                request.twirl = twirl;
                request.depth_test = true;
                request.lane_reverse = reverse;
                let sample = |y: f32| HoldPathSample {
                    position_offset: [0.0; 3],
                    spline_derivative: [0.0; 3],
                    rotation_y_deg: None,
                    spline_step: 0.0,
                    cap_step: 0.0,
                    spline_absolute: false,
                    adjusted_travel: if reverse { -y } else { y },
                    center_x: 32.0,
                    world_z: 0.0,
                    arrow_px: 64.0,
                };
                let mut draws = Vec::new();
                let mut scratch = HoldMeshScratch::with_columns(1);
                compose_hold_body_caps(&mut draws, &mut scratch, request, &|y, _| sample(y), &test_source);
                let mut parts = Vec::new();
                for draw in &draws {
                    let FlatDraw::TexturedMesh(mesh) = draw else {
                        panic!("Twirl requires hold mesh rows")
                    };
                    assert!(mesh.depth_test);
                    parts.push(mesh.texture.texture_key().expect("asset mesh"));
                    let vertices = match &mesh.vertices {
                        FlatMeshVertices::Shared(v) => v.as_ref(),
                        FlatMeshVertices::Reusable(v) => v.as_slice(),
                        FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                    };
                    // Strip winding repeats left/right vertices in each six-vertex quad.
                    for quad in vertices.chunks_exact(6) {
                        for (left, right) in
                            [(quad[0].pos, quad[1].pos), (quad[5].pos, quad[2].pos)]
                        {
                            let y_offset = if reverse { -left[1] } else { left[1] };
                            let angle = (twirl * y_offset / 2.0).to_radians();
                            let half_width = 0.5 * (left[0] - right[0]).hypot(left[2] - right[2]);
                            assert!((left[0] - (32.0 - half_width * angle.cos())).abs() < 0.0001);
                            assert!((left[2] + half_width * angle.sin()).abs() < 0.0001);
                        }
                    }
                }
                assert!(parts.contains(&"body"));
                assert!(parts.contains(&"top"));
                assert!(parts.contains(&"bottom"));
                drop(parts);
                let pointers: Vec<_> = draws
                    .iter()
                    .map(|draw| reusable_vertices(draw).as_ptr())
                    .collect();
                draws.clear();
                scratch.begin_frame();
                compose_hold_body_caps(&mut draws, &mut scratch, request, &|y, _| sample(y), &test_source);
                assert_eq!(
                    draws
                        .iter()
                        .map(|draw| reusable_vertices(draw).as_ptr())
                        .collect::<Vec<_>>(),
                    pointers
                );
                assert_eq!(scratch.stats().saturated_pairs, 0);
            }
        }
    }

    #[test]
    fn twirl_caps_stay_within_preallocated_vertex_budget() {
        let mut cap = TestSlot::sprite("oversized-cap");
        cap.def.size[1] = 10_000;
        let mut request = body_cap_request(None, Some(&cap), Some(&cap));
        request.twirl = 2.5;
        request.depth_test = true;
        let mut scratch = HoldMeshScratch::with_columns(1);
        let mut draws = Vec::new();
        compose_hold_body_caps(
            &mut draws,
            &mut scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );
        assert!(!draws.is_empty());
        for draw in &draws {
            let vertices = reusable_vertices(draw);
            assert!(vertices.len() <= HOLD_CAP_BUFFER_VERTICES);
            assert_eq!(vertices.capacity(), HOLD_CAP_BUFFER_VERTICES);
        }
        for pair in &scratch.caps.pairs {
            assert!(
                pair.iter()
                    .all(|buffer| buffer.capacity() == HOLD_CAP_BUFFER_VERTICES)
            );
        }
        assert_eq!(scratch.stats().saturated_pairs, 0);
    }

    #[test]
    fn twirl_cap_keeps_visible_rows_when_stealth_hides_its_midpoint() {
        let cap = TestSlot::sprite("partially-visible-cap");
        let mut request = body_cap_request(None, Some(&cap), None);
        request.twirl = 2.5;
        request.depth_test = true;
        request.y_head = 32.0;
        request.y_tail = 64.0;
        request.draw_span = Some((32.0, 64.0));
        request.appearance.stealth = 1.0;
        request.appearance_cache = appearance_cache(0.0, 0.0, request.appearance);
        let mut scratch = HoldMeshScratch::with_columns(1);
        let mut draws = Vec::new();
        compose_hold_body_caps(
            &mut draws,
            &mut scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );
        assert!(!draws.is_empty());
        for draw in &draws {
            let vertices = reusable_vertices(draw);
            assert!(vertices.iter().any(|vertex| vertex.color[3] > 0.0));
            assert!(
                vertices
                    .iter()
                    .filter(|vertex| vertex.color[3] > 0.0)
                    .all(|vertex| vertex.pos[1] < 0.0)
            );
        }
    }

    #[test]
    fn cached_hold_endpoint_sample_matches_direct_sampling() {
        let sample = |y: f32| HoldPathSample {
            position_offset: [0.0; 3],
            spline_derivative: [0.0; 3],
            rotation_y_deg: None,
            spline_step: 0.0,
            cap_step: 0.0,
            spline_absolute: false,
            adjusted_travel: y.mul_add(1.25, -3.0),
            center_x: y.mul_add(-0.5, 17.0),
            world_z: y * 0.125,
            arrow_px: y.mul_add(0.0625, 64.0),
        };
        let previous_y = 48.0;
        let previous = sample(previous_y);
        let calls = Cell::new(0);
        let counted = |y| {
            calls.set(calls.get() + 1);
            sample(y)
        };

        let previous = HoldPathEndpoint {
            y: previous_y,
            sample: previous,
            appearance: Some((0.25, 0.5)),
        };
        let mut sampled = None;
        let reused = hold_path_endpoint_sample(previous_y, Some(&previous), &mut sampled, &counted);
        assert_eq!(reused, (&sample(previous_y), Some((0.25, 0.5))));
        assert_eq!(calls.get(), 0);

        let fresh = hold_path_endpoint_sample(52.0, Some(&previous), &mut sampled, &counted);
        assert_eq!(fresh, (&sample(52.0), None));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn cached_hold_endpoint_appearance_matches_direct_evaluation() {
        let request: HoldBodyCapRequest<'_, TestSlot> = body_cap_request(None, None, None);
        let sample = HoldPathSample {
            position_offset: [0.0; 3],
            spline_derivative: [0.0; 3],
            rotation_y_deg: None,
            spline_step: 0.0,
            cap_step: 0.0,
            spline_absolute: false,
            adjusted_travel: 37.5,
            center_x: -12.0,
            world_z: 4.0,
            arrow_px: 63.0,
        };
        let direct = hold_alpha_glow(&request, &sample);
        assert_eq!(
            hold_endpoint_alpha_glow(
                &sample,
                None,
                request.lane_offset,
                request.fade_travel_scale,
                request.appearance_cache
            ),
            direct
        );

        let cached = (0.375, 0.625);
        let endpoint = HoldPathEndpoint {
            y: 52.0,
            sample,
            appearance: Some(cached),
        };
        assert_eq!(
            hold_endpoint_alpha_glow(
                &sample,
                endpoint.appearance,
                request.lane_offset,
                request.fade_travel_scale,
                request.appearance_cache,
            ),
            cached
        );
    }

    #[test]
    fn reused_slice_uv_matches_independent_endpoint_interpolation() {
        let cases: [(f32, f32, f32, f32, f32); 3] = [
            (-128.0, 64.0, 0.0, 1.0, 4.0),
            (17.25, 37.5, 0.125, 0.875, 5.0),
            (240.0, 11.75, 0.8, 0.2, 2.0),
        ];
        for (segment_top, segment_size, v0, v1, slice_size) in cases {
            let inverse_segment_size = segment_size.recip();
            let segment_bottom = segment_top + segment_size;
            let mut slice_top = segment_top;
            let mut reused_v0 =
                hold_segment_slice_v(slice_top, segment_top, inverse_segment_size, v0, v1);
            while slice_top + f32::EPSILON < segment_bottom {
                let slice_bottom = (slice_top + slice_size).min(segment_bottom);
                let independent_v0 =
                    hold_segment_slice_v(slice_top, segment_top, inverse_segment_size, v0, v1);
                let independent_v1 =
                    hold_segment_slice_v(slice_bottom, segment_top, inverse_segment_size, v0, v1);
                assert_eq!(reused_v0.to_bits(), independent_v0.to_bits());
                reused_v0 = independent_v1;
                slice_top = slice_bottom;
            }
        }
    }

    #[test]
    fn mesh_caps_preserve_curved_geometry_without_sprite_fallback() {
        let top = TestSlot::sprite("top-mesh");
        let bottom = TestSlot::sprite("bottom-mesh");
        let mut request = body_cap_request(None, Some(&top), Some(&bottom));
        request.use_legacy_sprites = false;
        request.depth_test = true;
        let source_calls = Cell::new(0);
        let mut draws = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();
        let curved_path = |y: f32| HoldPathSample {
            position_offset: [0.0; 3],
            spline_derivative: [0.0; 3],
            rotation_y_deg: None,
            spline_step: 0.0,
            cap_step: 0.0,
            spline_absolute: false,
            adjusted_travel: y,
            center_x: y.mul_add(0.125, 12.0),
            world_z: y * 0.25,
            arrow_px: y.mul_add(0.01, 62.0),
        };

        compose_hold_body_caps(
            &mut draws,
            &mut mesh_scratch,
            request,
            &|y, _| curved_path(y),
            &|slot| {
                source_calls.set(source_calls.get() + 1);
                test_source(slot)
            },
        );

        assert!(!draws.is_empty());
        assert_eq!(source_calls.get(), 0);
        assert!(draws.iter().all(|draw| {
            matches!(
                draw,
                FlatDraw::TexturedMesh(FlatTexturedMesh {
                    depth_test: true,
                    depth_write: true,
                    depth_test_on_fail: false,
                    clear_depth: false,
                    clear_depth_after: false,
                    cull_mode: deadlib_render_core::CullMode::None,
                    vertices: FlatMeshVertices::Reusable(vertices),
                    ..
                }) if vertices.iter().all(|vertex| vertex.pos.into_iter().all(f32::is_finite))
            )
        }));
    }

    #[test]
    fn parabola_curves_hold_body_and_caps_with_native_row_steps() {
        let body = TestSlot::sprite("body");
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        for (x_amount, z_amount) in [(-2.5, 0.0), (0.0, 2.5), (2.5, -2.5)] {
            for reverse in [false, true] {
                let visual = deadsync_gameplay::VisualEffects {
                    parabola_x: x_amount,
                    parabola_z: z_amount,
                    ..deadsync_gameplay::VisualEffects::default()
                };
                let z_params = crate::gameplay_visual_effect_params(&visual, 0);
                let z_cache = crate::lane_note_transform_cache(0.0, z_params);
                let mut request = body_cap_request(Some(&body), Some(&top), Some(&bottom));
                request.use_legacy_sprites = false;
                request.depth_test = crate::visual_hold_body_needs_z_buffer(&z_params);
                request.lane_reverse = reverse;
                let sample = |y: f32| {
                    let travel = if reverse { -y } else { y };
                    HoldPathSample {
                        position_offset: [0.0; 3],
                        spline_derivative: [0.0; 3],
                        rotation_y_deg: None,
                        spline_step: 0.0,
                        cap_step: 0.0,
                        spline_absolute: false,
                        adjusted_travel: travel,
                        center_x: crate::note_x_offset(
                            0,
                            travel,
                            0.0,
                            0.0,
                            &[32.0],
                            &[0.0],
                            &[crate::TornadoBounds::default()],
                            &[],
                            &crate::NoteXParams {
                                parabola_x: x_amount,
                                ..crate::NoteXParams::default()
                            },
                            0.0,
                        ),
                        world_z: crate::note_world_z_cached(
                            travel,
                            crate::note_depth_frame_cache(0.0, 0.0, 0.0, 480.0),
                            &z_cache,
                        ),
                        arrow_px: 64.0,
                    }
                };
                let mut scratch = HoldMeshScratch::with_columns(1);
                let mut draws = Vec::new();
                compose_hold_body_caps(&mut draws, &mut scratch, request, &|y, _| sample(y), &test_source);
                let mut parts = Vec::new();
                for draw in &draws {
                    let FlatDraw::TexturedMesh(mesh) = draw else {
                        panic!("curved hold must use mesh")
                    };
                    assert_eq!(mesh.depth_test, z_amount != 0.0);
                    parts.push(mesh.texture.texture_key().expect("asset mesh"));
                    let vertices = reusable_vertices(draw);
                    for quad in vertices.chunks_exact(6) {
                        assert!(
                            quad[5].pos[1] - quad[0].pos[1]
                                <= if request.depth_test { 4.001 } else { 16.001 }
                        );
                        for (left, right) in [(&quad[0], &quad[1]), (&quad[5], &quad[4])] {
                            let y = left.pos[1];
                            assert_eq!(right.pos[1], y);
                            let square = (y / 64.0) * (y / 64.0);
                            assert!((left.pos[0] - x_amount * square).abs() < 0.0001);
                            assert!((right.pos[0] - (64.0 + x_amount * square)).abs() < 0.0001);
                            assert!((left.pos[2] - z_amount * square).abs() < 0.0001);
                            assert_eq!(left.pos[2], right.pos[2]);
                        }
                    }
                }
                for name in ["body", "top", "bottom"] {
                    assert!(parts.contains(&name));
                }
                assert_eq!(scratch.stats().capacity_grows, 0);
                assert_eq!(scratch.stats().saturated_pairs, 0);
            }
        }
    }

    #[test]
    fn spooky_drunk_hold_rows_match_native_cross_sections() {
        let body = TestSlot::sprite("body");
        let cap = TestSlot::sprite("cap");
        let mut request = body_cap_request(Some(&body), Some(&cap), Some(&cap));
        request.use_legacy_sprites = false;
        request.y_tail = 620.0;
        request.draw_span = Some((100.0, 620.0));
        request.draw_bounds = [-400.0, 1120.0];
        let mut scratch = HoldMeshScratch::with_columns(1);
        scratch.begin_frame();
        let sample = |y: f32| HoldPathSample {
            position_offset: [0.0; 3],
            spline_derivative: [0.0; 3],
            rotation_y_deg: None,
            spline_step: 0.0,
            cap_step: 0.0,
            spline_absolute: false,
            adjusted_travel: y - 100.0,
            center_x: 200.0
                + crate::drunk_x_extra(
                    2,
                    y - 100.0,
                    65.5,
                    &crate::NoteXParams {
                        screen_height: 480.0,
                        drunk: -2.0,
                        ..crate::NoteXParams::default()
                    },
                ),
            world_z: 0.0,
            arrow_px: 64.0,
        };
        let mut draws = Vec::new();
        compose_hold_body_caps(&mut draws, &mut scratch, request, &|y, _| sample(y), &test_source);
        let mut triangles = 0;
        for draw in draws {
            let FlatDraw::TexturedMesh(mesh) = draw else {
                panic!("expected hold mesh")
            };
            let FlatMeshVertices::Reusable(vertices) = mesh.vertices else {
                panic!("expected retained vertices")
            };
            for quad in vertices.chunks_exact(6) {
                for (left, right) in [(&quad[0], &quad[1]), (&quad[5], &quad[4])] {
                    let y = left.pos[1];
                    let expected = sample(y);
                    // NoteDisplay uses (0,1,0) under ArrowEffects.
                    assert_eq!(right.pos[1], y);
                    assert!((left.pos[0] - (expected.center_x - 32.0)).abs() < 0.001);
                    assert!((right.pos[0] - (expected.center_x + 32.0)).abs() < 0.001);
                }
                triangles += 2;
            }
        }
        assert!(triangles > 20, "must exercise tiled body and caps");
    }

    fn test_source(slot: &TestSlot) -> SpriteSource {
        SpriteSource::Texture(Arc::clone(&slot.texture))
    }

    fn sprite_key(draw: &FlatDraw) -> &str {
        let FlatDraw::Sprite(FlatSprite { source, .. }) = draw else {
            panic!("expected sprite draw");
        };
        source.texture_key().expect("sprite texture")
    }

    fn draw_z(draw: &FlatDraw) -> i16 {
        match draw {
            FlatDraw::Sprite(sprite) => sprite.z,
            FlatDraw::TexturedMesh(mesh) => mesh.z,
            FlatDraw::PreparedU32(text) => text.z,
            FlatDraw::PreparedInline(text) => text.z,
        }
    }

    fn reusable_vertices(draw: &FlatDraw) -> &Arc<Vec<TexturedMeshVertex>> {
        let FlatDraw::TexturedMesh(FlatTexturedMesh {
            vertices: FlatMeshVertices::Reusable(vertices),
            ..
        }) = draw
        else {
            panic!("sliced hold should use reusable mesh storage");
        };
        vertices
    }

    #[test]
    fn hold_sprite_preserves_pass_visibility_and_geometry() {
        let slot = TestSlot::sprite("hold-passes");
        for alpha in [0.0, -0.0, f32::EPSILON, 0.5, f32::NAN] {
            for glow in [0.0, -0.0, f32::EPSILON, 0.75, f32::NAN] {
                let mut draws = Vec::new();
                let source_calls = Cell::new(0);
                compose_hold_sprite(
                    &mut draws,
                    HoldSpritePass {
                        slot: &slot,
                        center: [13.0, 27.0],
                        size: [31.0, 49.0],
                        uv: [0.1, 0.2, 0.8, 0.9],
                        rotation_y_deg: 17.0,
                        rotation_z_deg: -23.0,
                        diffuse: [0.2, 0.4, 0.6, 0.8],
                        alpha,
                        glow,
                        diffuse_z: 110,
                        glow_z: 111,
                        world_z: -0.0,
                    },
                    &|slot| {
                        source_calls.set(source_calls.get() + 1);
                        test_source(slot)
                    },
                );

                let diffuse_visible = alpha > f32::EPSILON;
                let glow_visible = glow > f32::EPSILON;
                assert_eq!(
                    draws.len(),
                    usize::from(diffuse_visible) + usize::from(glow_visible)
                );
                assert_eq!(source_calls.get(), usize::from(!draws.is_empty()));
                for (index, draw) in draws.iter().enumerate() {
                    let FlatDraw::Sprite(sprite) = draw else {
                        panic!("expected hold sprite");
                    };
                    assert_eq!(sprite.center, [13.0, 27.0]);
                    assert_eq!(sprite.size, [31.0, 49.0]);
                    assert_eq!(sprite.source.texture_key(), Some("hold-passes"));
                    assert_eq!(sprite.uv_rect, [0.1, 0.2, 0.8, 0.9]);
                    assert_eq!((sprite.flip_x, sprite.flip_y), (false, false));
                    assert_eq!(sprite.fade, [0.0; 4]);
                    assert_eq!(sprite.blend, BlendMode::Alpha);
                    assert_eq!(sprite.rot_y_deg, 17.0);
                    assert_eq!(sprite.rot_z_deg, -23.0);
                    assert_eq!(sprite.world_z.to_bits(), (-0.0_f32).to_bits());
                    if index == 0 && diffuse_visible {
                        assert_eq!(sprite.tint, [0.2, 0.4, 0.6, 0.4]);
                        assert_eq!(sprite.glow, [1.0, 1.0, 1.0, 0.0]);
                        assert_eq!(sprite.z, 110);
                    } else {
                        assert_eq!(sprite.tint, [1.0, 1.0, 1.0, 0.0]);
                        assert_eq!(sprite.glow, [1.0, 1.0, 1.0, 0.75]);
                        assert_eq!(sprite.z, 111);
                    }
                }
            }
        }
    }

    #[test]
    fn legacy_body_and_caps_preserve_diffuse_glow_order() {
        let body = TestSlot::sprite("body");
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();

        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            body_cap_request(Some(&body), Some(&top), Some(&bottom)),
            &|y, _| straight_path(y),
            &test_source,
        );

        assert_eq!(actors.len(), 6);
        assert_eq!(
            actors.iter().map(sprite_key).collect::<Vec<_>>(),
            ["body", "body", "top", "top", "bottom", "bottom"]
        );
        assert_eq!(
            actors.iter().map(draw_z).collect::<Vec<_>>(),
            [110, 111, 110, 111, 110, 111]
        );
        let FlatDraw::Sprite(FlatSprite {
            tint,
            glow,
            world_z,
            blend,
            ..
        }) = &actors[1]
        else {
            panic!("body glow should be a sprite");
        };
        assert_eq!(*tint, [1.0, 1.0, 1.0, 0.0]);
        assert!(glow[3] > 0.0);
        assert!(*world_z > 0.0);
        assert_eq!(*blend, BlendMode::Alpha);
    }

    #[test]
    fn sliced_body_mesh_preserves_depth_and_vertex_world_z() {
        let body = TestSlot::sprite("body-mesh");
        let mut request = body_cap_request(Some(&body), None, None);
        request.use_legacy_sprites = false;
        request.depth_test = true;
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();

        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );

        assert_eq!(actors.len(), 2);
        assert_eq!(actors.iter().map(draw_z).collect::<Vec<_>>(), [110, 111]);
        for draw in &actors {
            let FlatDraw::TexturedMesh(FlatTexturedMesh {
                depth_test,
                world_z,
                blend,
                ..
            }) = draw
            else {
                panic!("deformed sprite hold should use a strip mesh");
            };
            assert!(*depth_test);
            assert_eq!(*world_z, 0.0);
            assert_eq!(*blend, BlendMode::Alpha);
            assert!(
                reusable_vertices(draw)
                    .iter()
                    .any(|vertex| vertex.pos[2] > 0.0)
            );
        }
    }

    #[test]
    fn sliced_body_mesh_reuses_vertex_storage_across_frames() {
        let body = TestSlot::sprite("body-reuse");
        let mut request = body_cap_request(Some(&body), None, None);
        request.use_legacy_sprites = false;
        request.depth_test = true;
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);

        mesh_scratch.begin_frame();
        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );
        let first_ptrs = actors
            .iter()
            .map(|draw| reusable_vertices(draw).as_ptr())
            .collect::<Vec<_>>();
        let first_vertices = actors
            .iter()
            .map(|draw| reusable_vertices(draw).as_slice().to_vec())
            .collect::<Vec<_>>();

        actors.clear();
        mesh_scratch.begin_frame();
        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );
        for ((draw, first_ptr), first_vertices) in actors.iter().zip(first_ptrs).zip(first_vertices)
        {
            let vertices = reusable_vertices(draw);
            assert_eq!(vertices.as_ptr(), first_ptr);
            assert_eq!(vertices.as_slice(), first_vertices.as_slice());
        }
        assert_eq!(
            mesh_scratch.stats(),
            HoldMeshScratchStats {
                high_water_pairs: 1,
                ..HoldMeshScratchStats::default()
            }
        );
    }

    #[test]
    fn hold_mesh_scratch_rotates_while_prior_frame_is_retained() {
        let mut scratch = HoldMeshScratch::with_columns(1);
        scratch.begin_frame();
        let first = scratch
            .bodies
            .with_pair(|_, _| ())
            .expect("prewarmed body pair")
            .0;
        let (held_diffuse, held_glow) = scratch.bodies.shared_pair(first);

        scratch.begin_frame();
        let second = scratch
            .bodies
            .with_pair(|_, _| ())
            .expect("second frame body pair")
            .0;
        assert_eq!(first, 0);
        assert_eq!(second, 2);
        let (next_diffuse, next_glow) = scratch.bodies.shared_pair(second);

        assert!(!Arc::ptr_eq(&held_diffuse, &next_diffuse));
        assert!(!Arc::ptr_eq(&held_glow, &next_glow));
        assert_eq!(scratch.stats().busy_replacements, 0);
    }

    #[test]
    fn hold_mesh_pool_does_not_share_empty_pass_buffers() {
        let mut pool = HoldMeshBufferPool::new(true, 1, 6);
        pool.begin_frame();
        let start = pool
            .with_pair(|diffuse, _| diffuse.push(TexturedMeshVertex::default()))
            .expect("prewarmed pair")
            .0;
        let (diffuse, glow) = pool.shared_nonempty_pair(start);

        assert!(diffuse.is_some());
        assert!(glow.is_none());
        assert_eq!(Arc::strong_count(&pool.pairs[start / 2][0]), 2);
        assert_eq!(Arc::strong_count(&pool.pairs[start / 2][1]), 1);
    }

    #[test]
    fn hold_mesh_pool_handles_retained_and_saturated_frames() {
        const PAIRS: usize = 8;
        let mut pool = HoldMeshBufferPool::new(true, PAIRS, 12);
        let mut retained = (0..3)
            .map(|_| Vec::with_capacity(PAIRS))
            .collect::<Vec<_>>();
        let mut expected_saturations = 0_u64;
        let mut expected_high_water = 0_usize;

        for (frame_index, demand) in [1, 3, 5, 8, 2, 9, 0, 4, 8, 1].into_iter().enumerate() {
            let slot = frame_index % retained.len();
            retained[slot].clear();
            pool.begin_frame();
            let mut acquired = 0_usize;

            for pair_index in 0..demand {
                let vertex_count = 1 + (frame_index + pair_index) % 11;
                let pair = pool.with_pair(|diffuse, glow| {
                    diffuse.resize(vertex_count, TexturedMeshVertex::default());
                    glow.resize(vertex_count / 2, TexturedMeshVertex::default());
                    (diffuse.len(), glow.len())
                });

                match pair {
                    Some((start, lengths)) => {
                        acquired += 1;
                        assert_eq!(lengths, (vertex_count, vertex_count / 2));
                        let shared = pool.shared_pair(start);
                        assert_eq!(shared.0.len(), vertex_count);
                        assert_eq!(shared.1.len(), vertex_count / 2);
                        retained[slot].push(shared);
                    }
                    None => expected_saturations += 1,
                }
            }
            expected_high_water = expected_high_water.max(acquired);
        }

        assert_eq!(pool.stats.saturated_pairs, expected_saturations);
        assert_eq!(pool.stats.high_water_pairs, expected_high_water);
    }

    #[test]
    fn hold_mesh_scratch_saturates_without_growing_past_overlap_bound() {
        let mut scratch = HoldMeshScratch::with_columns(MAX_COLS);
        scratch.begin_frame();
        for _ in 0..HOLD_MESH_PAIRS_PER_FRAME {
            assert!(scratch.bodies.with_pair(|_, _| ()).is_some());
        }
        assert!(scratch.bodies.with_pair(|_, _| ()).is_none());
        assert_eq!(scratch.bodies.pairs.len(), HOLD_MESH_PAIRS_PER_FRAME);
        assert_eq!(
            scratch.stats(),
            HoldMeshScratchStats {
                saturated_pairs: 1,
                high_water_pairs: HOLD_MESH_PAIRS_PER_FRAME,
                ..HoldMeshScratchStats::default()
            }
        );
    }

    #[test]
    fn model_body_uses_phase_clock_and_sliced_sprite_fallback() {
        let body = TestSlot::model("model-body");
        let mut request = body_cap_request(Some(&body), None, None);
        request.use_legacy_sprites = false;
        let source_calls = Cell::new(0);
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();

        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &|slot| {
                source_calls.set(source_calls.get() + 1);
                test_source(slot)
            },
        );

        assert!(!actors.is_empty());
        assert!(
            actors
                .iter()
                .all(|draw| matches!(draw, FlatDraw::Sprite(_)))
        );
        assert_eq!(source_calls.get() * 2, actors.len());
        assert_eq!(body.uv_elapsed.get(), 2.0);
        assert!(actors.iter().all(|actor| sprite_key(actor) == "model-body"));
    }

    fn render_hold_draws(draws: &[FlatDraw]) -> deadlib_render_core::RenderFrame {
        use deadlib_present::{compose, font, space, texture};
        struct HoldTextures;
        impl texture::TextureContext for HoldTextures {
            fn texture_registry_generation(&self) -> u64 {
                1
            }
            fn texture_dims(&self, _key: &str) -> Option<texture::TextureMeta> {
                None
            }
            fn sprite_sheet_dims(&self, _key: &str) -> (u32, u32) {
                (1, 1)
            }
            fn texture_handle(&self, _key: &str) -> deadlib_render_core::TextureHandle {
                1
            }
        }
        compose::build_passes(
            [compose::ActorSegment::flat_proxy(
                draws,
                [0.0; 2],
                0,
                &[1.0; 4],
                BlendMode::Alpha,
            )]
            .into_iter(),
            &[],
            [0.0; 4],
            &space::Metrics::centered(640.0, 480.0),
            &font::FontMap::default(),
            0.0,
            &mut compose::TextLayoutCache::default(),
            &mut compose::ComposeScratch::default(),
            &HoldTextures,
            None,
        )
    }

    #[test]
    fn reverse_roll_body_keeps_vertical_flip_through_compositor() {
        // Cel's active roll body is a 4x1 atlas of 64x256 frames. ITGmania's
        // DrawHoldPart swaps rect.top/bottom and leaves left/right unchanged.
        let mut body = TestSlot::sprite("cel-roll-body");
        body.def.size = [64, 256];
        body.uv = [0.25, 0.0, 0.5, 1.0];
        for legacy in [true, false] {
            for reverse in [false, true] {
                let mut request = body_cap_request(Some(&body), None, None);
                request.y_tail = request.y_head + 256.0;
                request.draw_span = Some((request.y_head, request.y_tail));
                request.lane_reverse = reverse;
                request.body_flipped = reverse;
                request.top_anchor_reverse = true;
                request.use_legacy_sprites = legacy;
                let mut draws = Vec::new();
                compose_hold_body_caps(
                    &mut draws,
                    &mut HoldMeshScratch::default(),
                    request,
                    &|y, _| straight_path(y),
                    &test_source,
                );
                let frame = render_hold_draws(&draws);
                if legacy {
                    assert!(!frame.sprite_instances.is_empty());
                    for sprite in &frame.sprite_instances {
                        assert_eq!(sprite.rot_sin_cos, [0.0, 1.0]);
                        assert_eq!(sprite.uv_offset[0], 0.25);
                        assert_eq!(sprite.uv_scale[0], 0.25);
                        assert_eq!(sprite.uv_offset[1], if reverse { 1.0 } else { 0.0 });
                        assert_eq!(sprite.uv_scale[1], if reverse { -1.0 } else { 1.0 });
                    }
                } else {
                    assert!(!frame.tmesh_geometries.is_empty());
                    for geometry in &frame.tmesh_geometries {
                        for quad in geometry.vertices.as_ref().chunks_exact(6) {
                            let left = quad
                                .iter()
                                .min_by(|a, b| a.pos[0].total_cmp(&b.pos[0]))
                                .expect("quad has six vertices");
                            let right = quad
                                .iter()
                                .max_by(|a, b| a.pos[0].total_cmp(&b.pos[0]))
                                .expect("quad has six vertices");
                            assert_eq!((left.uv[0], right.uv[0]), (0.25, 0.5));
                            let top = quad
                                .iter()
                                .min_by(|a, b| a.pos[1].total_cmp(&b.pos[1]))
                                .expect("quad has six vertices");
                            let bottom = quad
                                .iter()
                                .max_by(|a, b| a.pos[1].total_cmp(&b.pos[1]))
                                .expect("quad has six vertices");
                            assert_eq!(top.uv[1] > bottom.uv[1], reverse);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reverse_partial_tiles_keep_itg_top_anchor() {
        let mut body = TestSlot::sprite("cel-roll-body");
        body.def.size = [64, 256];
        body.uv = [0.25, 0.0, 0.5, 1.0];
        for legacy in [true, false] {
            for length in [32.0, 128.0, 255.0, 256.0, 257.0, 320.0, 511.0, 544.0] {
                for clip in [0.0, 17.0] {
                    let mut request = body_cap_request(Some(&body), None, None);
                    request.y_tail = request.y_head + length;
                    request.draw_span = Some((request.y_head + clip, request.y_tail));
                    request.lane_reverse = true;
                    request.body_flipped = true;
                    request.top_anchor_reverse = true;
                    request.use_legacy_sprites = legacy;
                    request.appearance = NoteAlphaParams::default();
                    request.appearance_cache = appearance_cache(9.0, 0.0, request.appearance);
                    let mut draws = Vec::new();
                    compose_hold_body_caps(
                        &mut draws,
                        &mut HoldMeshScratch::default(),
                        request,
                        &|y, _| straight_path(y),
                        &test_source,
                    );
                    let frame = render_hold_draws(&draws);
                    // NoteDisplay::DrawHoldPart uses SCALE(distance, 0, height,
                    // rect.top, rect.bottom), with no tail adjustment when
                    // TopHoldAnchorWhenReverse is set. Sampling within each
                    // tile avoids the ambiguous wrapped UV at its endpoints.
                    let check = |y: f32, v: f32| {
                        let expected = 1.0 - ((y - 100.0) / 256.0).rem_euclid(1.0);
                        assert!(
                            (v - expected).abs() < 1e-5,
                            "legacy={legacy} length={length} clip={clip} y={y}: {v} != {expected}"
                        );
                    };
                    if legacy {
                        assert_eq!(draws.len(), frame.sprite_instances.len());
                        assert!(!draws.is_empty());
                        for (draw, sprite) in draws.iter().zip(&frame.sprite_instances) {
                            let FlatDraw::Sprite(draw) = draw else {
                                panic!("body sprite")
                            };
                            check(
                                draw.center[1],
                                sprite.uv_scale[1].mul_add(0.5, sprite.uv_offset[1]),
                            );
                        }
                    } else {
                        assert!(!frame.tmesh_geometries.is_empty());
                        for geometry in &frame.tmesh_geometries {
                            for quad in geometry.vertices.as_ref().chunks_exact(6) {
                                check(
                                    quad.iter().map(|v| v.pos[1]).sum::<f32>() / 6.0,
                                    quad.iter().map(|v| v.uv[1]).sum::<f32>() / 6.0,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn reverse_short_hold_matches_cel_cap_pixels() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/noteskins/dance/cel");
        for active in [false, true] {
            let state = if active { "Active" } else { "Inactive" };
            let body_image = image::open(root.join(format!("Down Hold Body {state}.png")))
                .expect("bundled cel hold body")
                .into_rgba8();
            let cap_image = image::open(root.join(format!(
                "Down Hold BottomCap {}.png",
                state.to_ascii_lowercase()
            )))
            .expect("bundled cel hold cap")
            .into_rgba8();
            let mut body = TestSlot::sprite("cel-hold-body");
            body.def.size = [body_image.width() as i32, body_image.height() as i32];
            body.uv = [0.0, 0.0, 1.0, 1.0];
            let mut cap = TestSlot::sprite("cel-hold-cap");
            cap.def.size = [cap_image.width() as i32, cap_image.height() as i32];
            cap.uv = body.uv;
            for length in [32.0, 100.0, 127.0] {
                let mut request = body_cap_request(Some(&body), Some(&cap), None);
                request.y_tail = request.y_head + length;
                request.draw_span = Some((request.y_head, request.y_tail));
                request.lane_reverse = true;
                request.body_flipped = true;
                request.top_anchor_reverse = true;
                request.appearance = NoteAlphaParams::default();
                request.appearance_cache = appearance_cache(9.0, 0.0, request.appearance);
                let mut draws = Vec::new();
                compose_hold_body_caps(
                    &mut draws,
                    &mut HoldMeshScratch::default(),
                    request,
                    &|y, _| straight_path(y),
                    &test_source,
                );
                let frame = render_hold_draws(&draws);
                assert_eq!(frame.sprite_instances.len(), 2);
                let body_sprite = &frame.sprite_instances[0];
                let cap_sprite = &frame.sprite_instances[1];
                assert_eq!(body_sprite.tint, cap_sprite.tint);
                let body_v =
                    body_sprite.uv_scale[1].mul_add(0.5 / length, body_sprite.uv_offset[1]);
                let cap_v =
                    cap_sprite.uv_scale[1].mul_add(1.0 - 0.5 / 32.0, cap_sprite.uv_offset[1]);
                let body_row = (body_v * body_image.height() as f32).floor() as u32;
                let cap_row = (cap_v * cap_image.height() as f32).floor() as u32;
                for x in [8, 16, 32, 48, 55] {
                    assert_eq!(
                        body_image.get_pixel(x, body_row),
                        cap_image.get_pixel(x, cap_row),
                        "{state} length={length} x={x}: body row {body_row}, cap row {cap_row}"
                    );
                }
            }
        }
    }

    #[test]
    fn reverse_hold_cap_keeps_body_shading_through_compositor() {
        // Cel's visible bottom cap moves above the body in Reverse. Its
        // asymmetric shading must retain the body's left/right orientation.
        let mut cap = TestSlot::sprite("cel-hold-bottomcap");
        cap.def.size = [64, 32];
        cap.uv = [0.0, 0.0, 1.0, 1.0];
        for reverse in [false, true] {
            let mut request =
                body_cap_request(None, reverse.then_some(&cap), (!reverse).then_some(&cap));
            request.lane_reverse = reverse;
            request.body_flipped = reverse;
            request.top_anchor_reverse = true;
            let mut draws = Vec::new();
            compose_hold_body_caps(
                &mut draws,
                &mut HoldMeshScratch::default(),
                request,
                &|y, _| straight_path(y),
                &test_source,
            );
            let frame = render_hold_draws(&draws);
            assert!(!frame.sprite_instances.is_empty());
            for sprite in &frame.sprite_instances {
                assert_eq!(sprite.rot_sin_cos, [0.0, 1.0]);
                assert_eq!(sprite.uv_offset[0], 0.0);
                assert_eq!(sprite.uv_scale[0], 1.0);
                assert_eq!(sprite.uv_offset[1], if reverse { 1.0 } else { 0.0 });
                assert_eq!(sprite.uv_scale[1], if reverse { -1.0 } else { 1.0 });
            }
        }
    }

    #[test]
    fn reverse_flipped_caps_keep_horizontal_uvs_and_zero_rotation() {
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        let mut request = body_cap_request(None, Some(&top), Some(&bottom));
        request.body_flipped = true;
        request.lane_reverse = true;
        request.top_anchor_reverse = true;
        request.top_cap_uv_translation = [0.01, 0.02];
        request.bottom_cap_uv_translation = [0.01, 0.02];
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();

        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );

        assert_eq!(actors.len(), 4);
        let FlatDraw::Sprite(FlatSprite {
            uv_rect: top_uv,
            rot_z_deg: top_rotation,
            flip_x: top_flip_x,
            flip_y: top_flip_y,
            ..
        }) = &actors[0]
        else {
            panic!("top cap should use reverse-safe sprite fallback");
        };
        let FlatDraw::Sprite(FlatSprite {
            uv_rect: bottom_uv,
            rot_z_deg: bottom_rotation,
            flip_x: bottom_flip_x,
            flip_y: bottom_flip_y,
            ..
        }) = &actors[2]
        else {
            panic!("bottom cap should use reverse-safe sprite fallback");
        };
        for actual in [*top_uv, *bottom_uv] {
            for (actual, expected) in actual.into_iter().zip([0.11, 0.22, 0.91, 0.82]) {
                assert!((actual - expected).abs() <= 1e-6);
            }
        }
        assert_eq!((*top_flip_x, *bottom_flip_x), (false, false));
        assert_eq!((*top_flip_y, *bottom_flip_y), (true, true));
        assert_eq!(*top_rotation, 0.0);
        assert_eq!(*bottom_rotation, 0.0);
    }

    #[test]
    fn rejected_hold_parts_preserve_empty_draws() {
        for (part, reason) in [
            ("body", "clipped"),
            ("body", "short"),
            ("top", "trimmed"),
            ("top", "small"),
            ("top", "hidden"),
            ("bottom", "trimmed"),
            ("bottom", "small"),
            ("bottom", "hidden"),
            ("bottom", "nan"),
        ] {
            let slot = TestSlot::sprite(part);
            let mut request = body_cap_request(
                (part == "body").then_some(&slot),
                (part == "top").then_some(&slot),
                (part == "bottom").then_some(&slot),
            );
            match reason {
                "clipped" => request.draw_span = Some((200.0, 220.0)),
                "short" => {
                    request.y_head = 0.0;
                    request.y_tail = f32::EPSILON;
                    request.draw_span = Some((0.0, f32::EPSILON));
                }
                "trimmed" if part == "top" => request.y_tail = request.y_head - 64.0,
                "trimmed" => request.y_head = request.y_tail + 65.0,
                "small" => request.target_arrow_px = f32::EPSILON,
                "nan" => request.target_arrow_px = f32::NAN,
                "hidden" => {
                    request.appearance = NoteAlphaParams {
                        hidden: 1.0,
                        ..Default::default()
                    };
                    request.appearance_cache = appearance_cache(9.0, 0.0, request.appearance);
                }
                _ => unreachable!(),
            }
            let mut draws = Vec::new();
            compose_hold_body_caps(
                &mut draws,
                &mut HoldMeshScratch::default(),
                request,
                &|y, _| HoldPathSample {
                    position_offset: [0.0; 3],
                    spline_derivative: [0.0; 3],
                    rotation_y_deg: None,
                    spline_step: 0.0,
                    cap_step: 0.0,
                    adjusted_travel: if reason == "hidden" { 0.0 } else { y },
                    ..straight_path(y)
                },
                &|_| panic!("rejected hold part must not resolve a sprite source"),
            );
            assert!(draws.is_empty(), "{part}/{reason}");
            assert_eq!(slot.frame_calls.get(), 0, "{part}/{reason}");
            assert_eq!(slot.uv_calls.get(), 0, "{part}/{reason}");
        }
    }

    #[test]
    fn trimmed_caps_preserve_uv_bits_and_animation_clocks() {
        for model in [false, true] {
            for (flipped, reverse) in [(false, false), (true, false), (false, true), (true, true)] {
                let top = if model {
                    TestSlot::model("top")
                } else {
                    TestSlot::sprite("top")
                };
                let bottom = if model {
                    TestSlot::model("bottom")
                } else {
                    TestSlot::sprite("bottom")
                };
                let mut request = body_cap_request(None, Some(&top), Some(&bottom));
                let animation = NoteAnimationSamples::new();
                request.animation = Some(&animation);
                request.y_tail = 80.0;
                request.body_flipped = flipped;
                request.lane_reverse = reverse;
                request.top_anchor_reverse = true;
                request.top_cap_uv_translation = [0.01, 0.02];
                request.bottom_cap_uv_translation = [0.01, 0.02];
                let mut draws = Vec::new();
                for _ in 0..2 {
                    draws.clear();
                    compose_hold_body_caps(
                        &mut draws,
                        &mut HoldMeshScratch::default(),
                        request,
                        &|y, _| straight_path(y),
                        &test_source,
                    );
                }
                assert_eq!(draws.len(), 4);
                let [u0, mut v0, u1, mut v1] = [
                    0.1_f32 + 0.01,
                    0.2_f32 + 0.02,
                    0.9_f32 + 0.01,
                    0.8_f32 + 0.02,
                ];
                if flipped {
                    std::mem::swap(&mut v0, &mut v1);
                }
                let top_uv = [u0, v0, u1, (v1 - v0).mul_add(-(20.0 / 64.0), v1)];
                let bottom_uv = if reverse {
                    [u0, v0, u1, (v1 - v0).mul_add(45.0 / 64.0, v0)]
                } else {
                    [u0, (v1 - v0).mul_add(-(45.0 / 64.0), v1), u1, v1]
                };
                for (index, draw) in draws.iter().enumerate() {
                    let FlatDraw::Sprite(sprite) = draw else {
                        panic!("cap sprite")
                    };
                    let (key, size, center, uv) = if index < 2 {
                        ("top", [64.0, 44.0], [32.0, 58.0], top_uv)
                    } else {
                        ("bottom", [64.0, 45.0], [32.0, 122.5], bottom_uv)
                    };
                    assert_eq!(sprite.source.texture_key(), Some(key));
                    assert_eq!(sprite.size, size);
                    assert_eq!(sprite.center, center);
                    let [u0, v0, u1, v1] = uv;
                    let bounds = [u0.min(u1), v0.min(v1), u0.max(u1), v0.max(v1)];
                    assert_eq!(sprite.uv_rect.map(f32::to_bits), bounds.map(f32::to_bits));
                    assert_eq!((sprite.flip_x, sprite.flip_y), (false, flipped));
                    assert_eq!(sprite.z, if index % 2 == 0 { 110 } else { 111 });
                    assert_eq!(sprite.blend, BlendMode::Alpha);
                    assert_eq!(
                        sprite.tint,
                        if index % 2 == 0 {
                            [0.5, 0.5, 0.5, 1.0]
                        } else {
                            [1.0, 1.0, 1.0, 0.0]
                        }
                    );
                }
                for (slot, phase) in [(&top, 3.0), (&bottom, 4.0)] {
                    assert_eq!(slot.frame_calls.get(), 1);
                    assert_eq!(slot.uv_calls.get(), 1);
                    assert_eq!(slot.uv_elapsed.get(), if model { phase } else { 9.0 });
                }
            }
        }
    }

    #[test]
    fn invisible_top_cap_keeps_later_hold_parts_eligible() {
        let body = TestSlot::sprite("body");
        let top = TestSlot::sprite("top");
        let bottom = TestSlot::sprite("bottom");
        let mut request = body_cap_request(Some(&body), Some(&top), Some(&bottom));
        let appearance = NoteAlphaParams {
            hidden: 1.0,
            ..NoteAlphaParams::default()
        };
        request.appearance = appearance;
        request.appearance_cache = appearance_cache(9.0, 0.0, appearance);
        let mut actors = Vec::new();
        let mut mesh_scratch = HoldMeshScratch::with_columns(1);
        mesh_scratch.begin_frame();

        compose_hold_body_caps(
            &mut actors,
            &mut mesh_scratch,
            request,
            &|y, _| straight_path(y),
            &test_source,
        );

        assert!(
            !actors.is_empty(),
            "visible body slices should remain emitted"
        );
        assert_eq!(top.uv_calls.get(), 0);
        assert_eq!(bottom.uv_calls.get(), 1);
        assert!(
            actors.iter().any(|draw| {
                matches!(
                    draw,
                    FlatDraw::Sprite(FlatSprite { source, .. })
                        if source.texture_key() == Some("bottom")
                )
            }),
            "an invisible top cap must not suppress later hold parts"
        );
    }

    fn visuals() -> HoldVisuals<u8> {
        HoldVisuals {
            head_inactive: Some(10),
            head_active: Some(11),
            head_inactive_layers: None,
            head_active_layers: None,
            body_inactive: Some(20),
            body_active: Some(21),
            topcap_inactive: Some(30),
            topcap_active: Some(31),
            bottomcap_inactive: Some(40),
            bottomcap_active: Some(41),
            explosion: None,
            emitter: None,
        }
    }

    fn request<T>(visuals: &HoldVisuals<T>) -> HoldEntryPlanRequest<'_, T> {
        HoldEntryPlanRequest {
            note_type: NoteType::Hold,
            head_travel: 10.0,
            tail_travel: 40.0,
            head_y: 100.0,
            tail_y: 220.0,
            receptor_y: 80.0,
            draw_bounds: [-400.0, 880.0],
            field_zoom: 1.0,
            lane_reverse: false,
            engaged: false,
            use_active: false,
            flip_body_reverse: false,
            flip_head_tail_reverse: false,
            start_body_offset: 5.0,
            stop_body_offset: 7.0,
            let_go_gray: 0.25,
            life: 0.5,
            head_phase: 1.0,
            body_phase: 2.0,
            top_cap_phase: 3.0,
            bottom_cap_phase: 4.0,
            visuals,
        }
    }

    #[test]
    fn hold_offsets_follow_field_zoom() {
        let visuals = visuals();
        // ScreenEdit scales the whole native NoteField, including pixel metrics.
        for note_type in [NoteType::Hold, NoteType::Roll] {
            for reverse in [false, true] {
                for flip_body in [false, true] {
                    let mut base = request(&visuals);
                    base.note_type = note_type;
                    base.lane_reverse = reverse;
                    base.flip_body_reverse = flip_body;
                    base.start_body_offset = -22.0; // pump/cmd
                    base.stop_body_offset = -32.0; // common and DDR skins
                    let normal = hold_entry_plan(base);
                    for zoom in [0.5, 0.75, 1.0, 1.5] {
                        let mut scaled = request(&visuals);
                        scaled.note_type = note_type;
                        scaled.lane_reverse = reverse;
                        scaled.flip_body_reverse = flip_body;
                        scaled.start_body_offset = -22.0;
                        scaled.stop_body_offset = -32.0;
                        scaled.field_zoom = zoom;
                        scaled.head_y *= zoom;
                        scaled.tail_y *= zoom;
                        let plan = hold_entry_plan(scaled);
                        assert_eq!(
                            [plan.y_head, plan.y_tail, plan.head_anchor_y],
                            [normal.y_head, normal.y_tail, normal.head_anchor_y].map(|y| y * zoom),
                            "{note_type:?}, reverse={reverse}, flip={flip_body}, zoom={zoom}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn zoomed_hold_caps_keep_their_tail_row() {
        let mut cap = TestSlot::sprite("tail-cap");
        cap.def.size = [64, 32];
        let visuals = HoldVisuals {
            body_inactive: Some(TestSlot::sprite("body")),
            bottomcap_inactive: Some(cap),
            ..HoldVisuals::default()
        };
        // A -32 offset places this cap's tip on the tail row; zero places
        // its base there (cel). Both conventions must survive editor zoom.
        for offset in [-32.0, 0.0] {
            for reverse in [false, true] {
                for zoom in [0.5, 0.75, 1.0, 1.5] {
                    let dir = if reverse { -1.0 } else { 1.0 };
                    let origin = if reverse { 440.0 } else { 0.0 };
                    let mut entry = request(&visuals);
                    entry.field_zoom = zoom;
                    entry.head_y = origin + dir * 64.0 * zoom;
                    entry.tail_y = origin + dir * 256.0 * zoom;
                    entry.start_body_offset = 0.0;
                    entry.stop_body_offset = offset;
                    entry.lane_reverse = reverse;
                    entry.flip_body_reverse = true;
                    let tip_y = entry.tail_y + dir * (offset + 32.0) * zoom;
                    let plan = hold_entry_plan(entry);
                    for legacy in [false, true] {
                        let mut draw = body_cap_request(
                            plan.body_slot,
                            plan.top_cap_slot,
                            plan.bottom_cap_slot,
                        );
                        draw.y_head = plan.y_head;
                        draw.y_tail = plan.y_tail;
                        draw.draw_span = plan.draw_span;
                        draw.body_flipped = plan.body_flipped;
                        draw.lane_reverse = reverse;
                        draw.target_arrow_px = 64.0 * zoom;
                        draw.use_legacy_sprites = legacy;
                        let mut draws = Vec::new();
                        compose_hold_body_caps(
                            &mut draws,
                            &mut HoldMeshScratch::default(),
                            draw,
                            &|y, _| HoldPathSample {
                                position_offset: [0.0; 3],
                                spline_derivative: [0.0; 3],
                                rotation_y_deg: None,
                                spline_step: 0.0,
                                cap_step: 0.0,
                                arrow_px: 64.0 * zoom,
                                ..straight_path(y)
                            },
                            &test_source,
                        );
                        let cap = draws.last().expect("tail cap should be visible");
                        let actual = match cap {
                            FlatDraw::Sprite(sprite) => {
                                sprite.center[1] + dir * sprite.size[1] * 0.5
                            }
                            FlatDraw::TexturedMesh(mesh) => {
                                let vertices = match &mesh.vertices {
                                    FlatMeshVertices::Shared(vertices) => vertices.as_ref(),
                                    FlatMeshVertices::Reusable(vertices) => vertices.as_slice(),
                                    FlatMeshVertices::Arena { .. } => unreachable!("unbound test draw"),
                                };
                                vertices
                                    .iter()
                                    .map(|v| dir * v.pos[1])
                                    .fold(f32::NEG_INFINITY, f32::max)
                                    * dir
                            }
                            _ => panic!("expected a cap sprite or mesh"),
                        };
                        // The shared renderer allows a one-pixel cap seam overlap.
                        assert!(
                            (actual - tip_y).abs() <= 1.0,
                            "offset={offset}, reverse={reverse}, zoom={zoom}, legacy={legacy}: tip {actual}, expected {tip_y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hold_entry_prefers_requested_state_then_falls_back() {
        let visuals = visuals();
        let inactive = hold_entry_plan(request(&visuals));
        assert_eq!(inactive.head_slot.copied(), Some(10));
        assert_eq!(inactive.body_slot.copied(), Some(20));
        assert_eq!(inactive.top_cap_slot.copied(), Some(30));
        assert_eq!(inactive.bottom_cap_slot.copied(), Some(40));

        let mut active_request = request(&visuals);
        active_request.use_active = true;
        let active = hold_entry_plan(active_request);
        assert_eq!(active.head_slot.copied(), Some(11));
        assert_eq!(active.body_slot.copied(), Some(21));
        assert_eq!(active.top_cap_slot.copied(), Some(31));
        assert_eq!(active.bottom_cap_slot.copied(), Some(41));

        let fallback_visuals = HoldVisuals {
            head_inactive: Some(10),
            body_inactive: Some(20),
            topcap_inactive: Some(30),
            bottomcap_inactive: Some(40),
            ..HoldVisuals::default()
        };
        let mut fallback_request = request(&fallback_visuals);
        fallback_request.use_active = true;
        let fallback = hold_entry_plan(fallback_request);
        assert_eq!(fallback.head_slot.copied(), Some(10));
        assert_eq!(fallback.body_slot.copied(), Some(20));
        assert_eq!(fallback.top_cap_slot.copied(), Some(30));
        assert_eq!(fallback.bottom_cap_slot.copied(), Some(40));

        let active_only_visuals = HoldVisuals {
            head_active: Some(11),
            body_active: Some(21),
            topcap_active: Some(31),
            bottomcap_active: Some(41),
            ..HoldVisuals::default()
        };
        let active_fallback = hold_entry_plan(request(&active_only_visuals));
        assert_eq!(active_fallback.head_slot.copied(), Some(11));
        assert_eq!(active_fallback.body_slot.copied(), Some(21));
        assert_eq!(active_fallback.top_cap_slot.copied(), Some(31));
        assert_eq!(active_fallback.bottom_cap_slot.copied(), Some(41));
    }

    #[test]
    fn hold_entry_layers_suppress_single_head_even_when_empty() {
        let layered_visuals = HoldVisuals {
            head_active: Some(11),
            head_active_layers: Some(Arc::from(Vec::<u8>::new())),
            ..visuals()
        };
        let mut layer_request = request(&layered_visuals);
        layer_request.use_active = true;
        let plan = hold_entry_plan(layer_request);
        assert!(
            plan.head_layers
                .expect("layers should remain selected")
                .is_empty()
        );
        assert_eq!(plan.head_slot, None);

        let fallback_visuals = HoldVisuals {
            head_active_layers: None,
            head_inactive_layers: Some(Arc::from([7, 8])),
            ..visuals()
        };
        let mut fallback_request = request(&fallback_visuals);
        fallback_request.use_active = true;
        let fallback = hold_entry_plan(fallback_request);
        assert_eq!(fallback.head_layers, Some([7, 8].as_slice()));
        assert_eq!(fallback.head_slot, None);

        let active_only_visuals = HoldVisuals {
            head_inactive_layers: None,
            head_active_layers: Some(Arc::from([9, 10])),
            ..visuals()
        };
        let active_fallback = hold_entry_plan(request(&active_only_visuals));
        assert_eq!(active_fallback.head_layers, Some([9, 10].as_slice()));
        assert_eq!(active_fallback.head_slot, None);
    }

    #[test]
    fn reverse_hold_swaps_geometry_caps_parts_and_phases() {
        let visuals = visuals();
        let mut request = request(&visuals);
        request.lane_reverse = true;
        request.flip_body_reverse = true;
        request.flip_head_tail_reverse = true;
        let plan = hold_entry_plan(request);

        assert!(plan.body_flipped);
        assert_eq!((plan.y_head, plan.y_tail), (213.0, 95.0));
        assert_eq!(plan.draw_span, Some((95.0, 213.0)));
        assert_eq!((plan.head_anchor_y, plan.head_anchor_travel), (100.0, 10.0));
        assert_eq!(plan.parts.topcap, NoteAnimPart::HoldBottomCap);
        assert_eq!(plan.parts.bottomcap, NoteAnimPart::HoldTopCap);
        assert_eq!((plan.top_cap_phase, plan.bottom_cap_phase), (4.0, 3.0));
        assert_eq!(plan.top_cap_slot.copied(), Some(40));
        assert_eq!(plan.bottom_cap_slot.copied(), Some(30));
    }

    #[test]
    fn engaged_hold_clamps_after_direction_swap() {
        let visuals = visuals();
        let mut normal_request = request(&visuals);
        normal_request.engaged = true;
        let normal = hold_entry_plan(normal_request);
        assert_eq!((normal.y_head, normal.y_tail), (85.0, 227.0));
        assert_eq!(
            (normal.head_anchor_y, normal.head_anchor_travel),
            (80.0, 0.0)
        );

        let mut reverse_request = request(&visuals);
        reverse_request.engaged = true;
        reverse_request.lane_reverse = true;
        let reverse = hold_entry_plan(reverse_request);
        assert_eq!((reverse.y_head, reverse.y_tail), (225.0, 87.0));
        assert_eq!(
            (reverse.head_anchor_y, reverse.head_anchor_travel),
            (220.0, 40.0)
        );
    }

    #[test]
    fn reverse_engaged_hold_keeps_body_and_head_flips_independent() {
        let visuals = visuals();
        let mut head_flip_request = request(&visuals);
        head_flip_request.lane_reverse = true;
        head_flip_request.engaged = true;
        head_flip_request.flip_head_tail_reverse = true;
        let head_flip = hold_entry_plan(head_flip_request);
        assert!(!head_flip.body_flipped);
        assert_eq!((head_flip.y_head, head_flip.y_tail), (225.0, 87.0));
        assert_eq!(
            (head_flip.head_anchor_y, head_flip.head_anchor_travel),
            (80.0, 0.0)
        );
        assert_eq!(head_flip.top_cap_slot.copied(), Some(30));
        assert_eq!(head_flip.bottom_cap_slot.copied(), Some(40));
        assert_eq!(
            (head_flip.top_cap_phase, head_flip.bottom_cap_phase),
            (3.0, 4.0)
        );

        let mut body_flip_request = request(&visuals);
        body_flip_request.lane_reverse = true;
        body_flip_request.engaged = true;
        body_flip_request.flip_body_reverse = true;
        let body_flip = hold_entry_plan(body_flip_request);
        assert!(body_flip.body_flipped);
        assert_eq!((body_flip.y_head, body_flip.y_tail), (213.0, 75.0));
        assert_eq!(
            (body_flip.head_anchor_y, body_flip.head_anchor_travel),
            (220.0, 40.0)
        );
        assert_eq!(body_flip.top_cap_slot.copied(), Some(40));
        assert_eq!(body_flip.bottom_cap_slot.copied(), Some(30));
        assert_eq!(
            (body_flip.top_cap_phase, body_flip.bottom_cap_phase),
            (4.0, 3.0)
        );
    }

    #[test]
    fn hold_entry_head_beat_preserves_static_and_dynamic_paths() {
        assert_eq!(
            hold_entry_head_beat(100.0, f32::NAN, f32::NAN, f32::NAN, false),
            100.0
        );
        assert_eq!(
            hold_entry_head_beat(100.0, 108.0, 102.0, 101.25, true),
            101.25
        );
        assert_eq!(
            hold_entry_head_beat(100.0, 108.0, 102.0, 103.0, true),
            102.0
        );
    }

    #[test]
    fn hold_entry_tint_uses_clamped_life_and_let_go_gray() {
        let visuals = visuals();
        let plan = hold_entry_plan(request(&visuals));
        assert_eq!(plan.diffuse, [0.625, 0.625, 0.625, 1.0]);

        let mut clamped_request = request(&visuals);
        clamped_request.let_go_gray = -2.0;
        clamped_request.life = 2.0;
        let clamped = hold_entry_plan(clamped_request);
        assert_eq!(clamped.diffuse, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn hold_entry_keeps_invalid_span_local_to_body_and_caps() {
        let partial_visuals = HoldVisuals {
            head_inactive: Some(10),
            topcap_inactive: Some(30),
            bottomcap_inactive: Some(40),
            ..HoldVisuals::default()
        };
        let mut offscreen_request = request(&partial_visuals);
        offscreen_request.head_y = f32::NAN;
        offscreen_request.tail_y = -450.0;
        let offscreen = hold_entry_plan(offscreen_request);
        assert_eq!(offscreen.draw_span, None);
        assert!(offscreen.y_head.is_nan());
        assert_eq!(offscreen.body_slot, None);
        assert_eq!(offscreen.head_slot.copied(), Some(10));
        assert_eq!(offscreen.top_cap_slot.copied(), Some(30));
        assert_eq!(offscreen.bottom_cap_slot.copied(), Some(40));
    }
}

#[cfg(feature = "reference-tests")]
#[cfg(test)]
mod confusion_strip_tests {
    use super::*;
    #[test]
    fn confusion_strip_matches_native_widths() {
        let native: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/itgmania-song-lua-micro/confusion-spin-strip.json"
        ))
        .expect("unchanged native NoteDisplay and quaternion blocks");
        let vectors = native["vectors"].as_array().expect("native strip rows");
        assert_eq!(vectors.len(), 672);
        for vector in vectors {
            let value = |key: &str| vector[key].as_f64().expect("native float") as f32;
            let cache = crate::lane_note_transform_cache(
                value("beat"),
                crate::VisualEffectParams {
                    confusion_y: value("strength_y"),
                    confusion_y_offset: value("offset_y"),
                    ..Default::default()
                },
            );
            let rotation = cache.confusion_rotation_y_deg
                + visual_note_rotation_y(value("travel"), value("twirl"));
            let row = hold_strip_row_3d([0.0; 3], 32.0, rotation, 0.0, 1.0, 0.0, [1.0; 4]);
            for (axis, key) in ["dx", "dy", "dz"].into_iter().enumerate() {
                let actual = row[0].pos[axis];
                assert!(
                    (actual - value(key)).abs() < 0.0001,
                    "{key}: {vector}; actual={actual}"
                );
            }
        }
    }
}
