use crate::holds::StaticHoldBodyPosition;
#[cfg(test)]
use crate::lane_note_transform_cache;
use crate::lanes::Lanes;
use crate::note_layers::{NoteLayerPlan, TapLayers, select_tap_layers};
use crate::notes::{compose_flat_note_layers, isolate_note_depth};
use crate::noteskin_model::{
    SlotCacheIndex, compose_plain_model_note, rotated_model_note_offset, scaled_note_layer_size,
};
use crate::transforms::{
    attenuate_offset, beat_wave_offset, gameplay_lane_y_offsets, gameplay_visual_effect_base,
    lane_note_transform_with_geometry, move_col_extra, note_world_z_with_field_zoom,
    note_x_offset_with_field_zoom_cached, select_effect_lane, visual_note_rotation_x,
    visual_note_rotation_y,
};
use crate::{
    CapturedActorScratch, CapturedActorSource, HoldBodyCapRequest, HoldEmitterState,
    HoldEntryPlanRequest, HoldMeshScratch, HoldPathSample, LaneNoteTransformCache,
    MeasureComposeRequest, MineLayerRequest, ModelMeshCache, NoteAlphaParams, NoteLayerRequest,
    NotefieldCameraCache, NotefieldComposeRequest, NotefieldFeedbackFrameView, PreparedNotefield,
    PreparedNotefieldNotes, VisualEffectParams, appearance_note_alpha_glow_cached,
    compose_flat_mine_layers, compose_flat_note_layer, compose_hold_body_caps,
    compose_measure_lines, compose_notefield_feedback,
    for_each_lane_index, hold_entry_head_beat, hold_entry_plan, hold_overlaps_visible_window,
    hold_parts_for_note_type, lane_hold_window_bounds_by_note_row_from_cursor,
    lane_window_bounds_by_note_row_from_cursor,
    mine_hides_after_resolution, mine_part, note_appearance_cache,
    offset_center, scale_sprite_to_arrow, share_actor_range, song_lua_note_model_draw,
    visual_arrow_effect_zoom_cached,
    visual_hold_body_needs_z_buffer, visual_hold_head_rotation_z_cached,
    visual_note_rotation_z_cached, visual_use_legacy_hold_sprites,
};
use deadlib_math::Fma;
use deadlib_math::Mat4 as Matrix4;
use deadlib_present::actors::{
    Actor, ActorResourceArena, FlatDraw, FlatMeshVertices, SizeSpec, SpriteSource, TextAlign,
    TextAttributes, TextContent,
};
use deadlib_present::anim::EffectState;
use deadlib_present::texture::TextureContext;
use deadlib_render_core::BlendMode;
use deadsync_core::{input::MAX_COLS, note::NoteType};
use deadsync_gameplay::{
    AppearanceEffects, CompletedRowVisibility, GameplayProfileData, GameplayRuntimeState,
    VisualEffects, hold_head_render_flags,
    song_lua_note_hidden,
};
use deadsync_noteskin::{NUM_QUANTIZATIONS, NoteskinRuntime, NoteskinSlot};
use deadsync_rules::note::{HoldResult, Note};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::TimingData;
use std::ops::Range;

/// Borrowed runtime state needed by the canonical field presentation pass.
///
/// Canonical notefield code owns all draw selection, placement, and ordering.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldFieldFrameView<'a> {
    pub feedback: NotefieldFeedbackFrameView<'a>,
    pub completed_rows: CompletedRowVisibility<'a>,
}

/// Reusable notefield drawing state for one player, retained for the stage.
pub struct NotefieldFieldScratch {
    layout: Option<Box<crate::compose::NotefieldLayoutCache>>,
    model_cache: ModelMeshCache,
    hold_mesh: HoldMeshScratch,
    capture: CapturedActorScratch,
    hold_emitters: [HoldEmitterState; MAX_COLS],
    lane_effects: Lanes<PreparedLaneEffects>,
    appearance_caches: Lanes<crate::NoteAppearanceCache>,
}

impl NotefieldFieldScratch {
    pub fn new<S: NoteskinSlot>(
        columns: usize,
        [field_capacity, hud_capacity]: [usize; 2],
        skins: [Option<&NoteskinRuntime<S>>; 4],
    ) -> Self {
        Self {
            layout: Some(Box::default()),
            model_cache: if columns == 0 || skins.iter().all(Option::is_none) {
                ModelMeshCache::default()
            } else {
                ModelMeshCache::for_noteskins(skins)
            },
            hold_mesh: HoldMeshScratch::with_columns(columns),
            capture: CapturedActorScratch::with_capacities(field_capacity, hud_capacity),
            hold_emitters: [HoldEmitterState::default(); MAX_COLS],
            lane_effects: Lanes::empty(),
            appearance_caches: Lanes::empty(),
        }
    }

    /// Prepare the field into the caller's slot, reusing this stage's layout.
    pub fn prepare<'a, 'p, S>(
        &'a mut self,
        prepared: &'p mut Option<PreparedNotefield<'a, S>>,
        request: &'a NotefieldComposeRequest<'a, S>,
    ) -> Option<&'p PreparedNotefield<'a, S>> {
        crate::compose::prepare_notefield_cached(prepared, request, self.layout.as_deref_mut())
    }

    /// Prepare `request` borrowing cached lane tables from `self` and keeping
    /// cold spline storage off the hot path's stack, then invoke `f` with the
    /// prepared field and reusable compose scratch.
    #[inline]
    pub fn with_prepared<S, R>(
        &mut self,
        request: &NotefieldComposeRequest<'_, S>,
        f: impl FnOnce(&mut Self, &PreparedNotefield<'_, S>) -> R,
    ) -> Option<R> {
        if request.song_lua.column_offsets.is_empty() && request.song_lua.column_splines.is_empty()
        {
            let mut layout = self.layout.take().unwrap_or_default();
            let mut prepared = None;
            let result = crate::compose::prepare_notefield_with_cache(
                &mut prepared,
                request,
                Some(layout.as_mut()),
                None,
            )
            .map(|prepared| f(self, prepared));
            drop(prepared);
            self.layout = Some(layout);
            result
        } else {
            self.with_prepared_splines(request, f)
        }
    }

    #[cold]
    #[inline(never)]
    fn with_prepared_splines<S, R>(
        &mut self,
        request: &NotefieldComposeRequest<'_, S>,
        f: impl FnOnce(&mut Self, &PreparedNotefield<'_, S>) -> R,
    ) -> Option<R> {
        let mut spline_storage = [crate::compose::PreparedColumnSplines::default(); MAX_COLS];
        let mut layout = self.layout.take().unwrap_or_default();
        let mut prepared = None;
        let result = crate::compose::prepare_notefield_with_cache(
            &mut prepared,
            request,
            Some(layout.as_mut()),
            Some(&mut spline_storage),
        )
        .map(|prepared| f(self, prepared));
        drop(prepared);
        self.layout = Some(layout);
        result
    }

    pub fn hud_capture_scratch(&mut self) -> &mut CapturedActorScratch {
        &mut self.capture
    }

    /// Prewarm model geometries and static diffuse textures in `arena` before
    /// growth is locked.
    pub fn prewarm_actor_resources(&mut self, arena: &ActorResourceArena) {
        self.model_cache.prewarm_actor_resources(arena);
    }

    /// Bind arena-backed model geometries and diffuse textures for the next
    /// `compose` call so ordinary frames avoid per-arrow reference-count traffic.
    pub fn bind_frame_actor_resources(
        &mut self,
        actor_resources: &ActorResourceArena,
        textures: &dyn TextureContext,
        allow_arena: bool,
    ) {
        self.model_cache
            .bind_frame_resources(actor_resources, textures, allow_arena);
    }

    /// Release frame-bound model resources and fold texture hit stats back into
    /// the arena.
    pub fn finish_frame_actor_resources(&mut self, actor_resources: &ActorResourceArena) {
        let arena_hits = self.model_cache.unbind_frame_resources();
        if arena_hits != 0 {
            actor_resources.add_texture_hits(arena_hits);
        }
    }

    /// Sample the stage's feedback and render it with the same field and lane
    /// geometry used for notes. Call after preparing the visible field.
    pub fn compose<P, O, C, D, S, F>(
        &mut self,
        game: &GameplayRuntimeState<P, O, C, D>,
        actors: &mut Vec<Actor>,
        flat_draws: &mut Vec<FlatDraw>,
        cue_hud_draws: &mut Vec<FlatDraw>,
        camera_cache: &mut NotefieldCameraCache,
        request: &NotefieldComposeRequest<'_, S>,
        prepared: &PreparedNotefield<'_, S>,
        countdown_font: &'static str,
        countdown_text_slot: u8,
        sprite_source: &F,
    ) -> NotefieldFieldResult
    where
        P: GameplayProfileData,
        S: NoteskinSlot,
        F: Fn(&S) -> SpriteSource,
    {
        let frame = NotefieldFieldFrameView {
            feedback: NotefieldFeedbackFrameView::from_gameplay(
                game,
                request,
                prepared,
                &mut self.hold_emitters,
                countdown_font,
                countdown_text_slot,
            ),
            completed_rows: game.completed_row_visibility(request.geometry.player_idx),
        };
        compose_notefield_field_with_lanes(
            actors,
            flat_draws,
            cue_hud_draws,
            &mut self.model_cache,
            &mut self.hold_mesh,
            &mut self.capture,
            &mut self.lane_effects,
            &mut self.appearance_caches,
            camera_cache,
            request,
            prepared,
            &frame,
            sprite_source,
        )
    }
}

/// Optional shared field capture produced while preserving the live actor tree.
#[derive(Clone, Debug, Default)]
pub struct NotefieldFieldResult {
    pub captured_actors: Option<CapturedActorSource>,
    pub draw_range: Option<Range<usize>>,
    pub camera: Option<deadlib_math::Mat4>,
    pub camera_generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HoldLaneFrame {
    receptor_draw_y: f32,
    target_arrow_px: f32,
    use_legacy_sprites: bool,
    static_body_position: Option<StaticHoldBodyPosition>,
}

/// Shared by notes, holds, receptors, and their feedback for this field frame.
#[derive(Clone, Copy)]
pub(crate) struct PreparedLaneEffects {
    pub transform: LaneNoteTransformCache,
    pub tipsy_y: f32,
    pub move_y: f32,
    pub offset_y: f32,
    pub move_z: f32,
    bumpy: f32,
    confusion_y_offset: f32,
}

impl PreparedLaneEffects {
    #[inline(always)]
    fn new(
        params: &VisualEffectParams,
        transform: LaneNoteTransformCache,
        [tipsy_y, move_y]: [f32; 2],
        move_z: f32,
    ) -> Self {
        Self {
            transform,
            tipsy_y,
            move_y,
            offset_y: tipsy_y + move_y,
            move_z,
            bumpy: params.bumpy,
            confusion_y_offset: params.confusion_y_offset,
        }
    }
}

pub(crate) fn prepare_lane_effects<S>(
    lanes: &mut Lanes<PreparedLaneEffects>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    notes: &PreparedNotefieldNotes<'_, S>,
) {
    let visual = &request.visual.visual;
    let columns = notes.columns();
    let mut params = gameplay_visual_effect_base(visual);
    lanes.fill(prepared.frame_plan.num_cols, |col| {
        select_effect_lane(&mut params, visual, col);
        params.col_x = columns.unzoomed_col_offsets[col];
        params.tornado_z_bounds = columns.tornado_z_bounds[col];
        let transform = lane_note_transform_with_geometry(
            prepared.current_beat,
            &params,
            columns.lane_transform_geometry[col],
        );
        PreparedLaneEffects::new(
            &params,
            transform,
            gameplay_lane_y_offsets(visual, col, prepared.tipsy_time_s, prepared.field_zoom),
            move_col_extra(&visual.move_z_cols, col),
        )
    });
}

/// Compose the complete canonical playfield pass in display order:
/// measure lines/cues, receptor feedback, holds, taps/mines, then camera wrap.
pub fn compose_notefield_field<S, F>(
    actors: &mut Vec<Actor>,
    flat_draws: &mut Vec<FlatDraw>,
    cue_hud_draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    hold_mesh_scratch: &mut HoldMeshScratch,
    capture_scratch: &mut CapturedActorScratch,
    camera_cache: &mut NotefieldCameraCache,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &NotefieldFieldFrameView<'_>,
    sprite_source: &F,
) -> NotefieldFieldResult
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let mut lane_effects = Lanes::empty();
    let mut appearance_caches = Lanes::empty();
    compose_notefield_field_with_lanes(
        actors,
        flat_draws,
        cue_hud_draws,
        model_cache,
        hold_mesh_scratch,
        capture_scratch,
        &mut lane_effects,
        &mut appearance_caches,
        camera_cache,
        request,
        prepared,
        frame,
        sprite_source,
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_notefield_field_with_lanes<S, F>(
    actors: &mut Vec<Actor>,
    flat_draws: &mut Vec<FlatDraw>,
    cue_hud_draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    hold_mesh_scratch: &mut HoldMeshScratch,
    capture_scratch: &mut CapturedActorScratch,
    lane_effects: &mut Lanes<PreparedLaneEffects>,
    appearance_caches: &mut Lanes<crate::NoteAppearanceCache>,
    camera_cache: &mut NotefieldCameraCache,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    frame: &NotefieldFieldFrameView<'_>,
    sprite_source: &F,
) -> NotefieldFieldResult
where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    debug_assert!(
        !request.capture_requests.direct_note_field
            || (!request.capture_requests.note_field && !request.capture_requests.player),
        "direct NoteField capture cannot share an actor capture source"
    );
    model_cache.begin_frame();
    hold_mesh_scratch.begin_frame();
    flat_draws.clear();
    flat_draws.reserve(prepared.frame_plan.field_actor_reserve);
    let field_start = actors.len();
    let draw_start = flat_draws.len();
    actors.reserve(prepared.frame_plan.field_actor_reserve.saturating_add(2));
    let Some(notes) = prepared
        .notes
        .as_ref()
        .filter(|_| request.song_lua.wrapper_visible)
    else {
        return NotefieldFieldResult::default();
    };
    let field_camera = resolve_field_camera(camera_cache, request, prepared);
    // ActorProxy draws a NoteField directly, outside Player::PushPlayerMatrix,
    // so a NoteField-only capture must not retain the Player perspective
    // camera. Whole-Player captures do retain it because Player::Draw does.
    let actor_camera_scope = request.capture_requests.player;
    if actor_camera_scope && let Some(view_proj) = field_camera {
        actors.push(Actor::CameraPush { view_proj });
    }
    let field_content_start = actors.len();

    compose_field_contents(
        actors,
        flat_draws,
        cue_hud_draws,
        model_cache,
        hold_mesh_scratch,
        lane_effects,
        appearance_caches,
        request,
        prepared,
        notes,
        frame,
        sprite_source,
    );
    // Keep the affine eye camera for sphere mapping; perspective flattening
    // and clip-depth compression must never change the material's normals.
    if model_cache.frame_has_environment() {
        for draw in flat_draws.iter_mut() {
            if let FlatDraw::TexturedMesh(mesh) = draw
                && let Some(environment) = &mut mesh.environment
                && let Some(sphere) = environment.sphere.as_deref_mut()
            {
                sphere.camera = camera_cache.eye_camera();
            }
        }
    }
    if request.capture_requests.note_field {
        actors.extend(flat_draws.drain(..).map(actor_from_flat_draw));
    }
    finish_field_camera(
        actors,
        field_start,
        field_content_start,
        actor_camera_scope && field_camera.is_some(),
    );
    let camera_free_capture = request.capture_requests.note_field && !actor_camera_scope;
    if !actor_camera_scope
        && !camera_free_capture
        && !request.capture_requests.direct_note_field
        && actors.len() > field_start
        && let Some(view_proj) = field_camera
    {
        actors.insert(field_start, Actor::CameraPush { view_proj });
        actors.push(Actor::CameraPop);
    }
    debug_assert!(
        actors.len() == field_start
            || actor_camera_scope
            || request.capture_requests.note_field
            || request.view.edit_beat_bars
            || !request.timing_labels.is_empty()
            || request.capture_requests.direct_note_field,
        "ordinary uncaptured gameplay fields must stay on the direct draw stream",
    );

    let captured_actors = request
        .capture_requests
        .note_field
        .then(|| share_actor_range(actors, field_start, &mut capture_scratch.note_field))
        .flatten();
    if camera_free_capture
        && captured_actors.is_some()
        && let Some(view_proj) = field_camera
    {
        actors.insert(field_start, Actor::CameraPush { view_proj });
        actors.push(Actor::CameraPop);
    }
    let draw_range = request
        .capture_requests
        .direct_note_field
        .then_some(draw_start..flat_draws.len())
        .filter(|range| !range.is_empty());
    NotefieldFieldResult {
        captured_actors,
        draw_range,
        camera: field_camera,
        camera_generation: camera_cache.generation(),
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_field_contents<S, F>(
    actors: &mut Vec<Actor>,
    flat_draws: &mut Vec<FlatDraw>,
    cue_hud_draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    hold_mesh_scratch: &mut HoldMeshScratch,
    lane_effects: &mut Lanes<PreparedLaneEffects>,
    appearance_caches: &mut Lanes<crate::NoteAppearanceCache>,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    note_inputs: &PreparedNotefieldNotes<'_, S>,
    frame: &NotefieldFieldFrameView<'_>,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let style = request.hud_style;
    let settings = &request.settings;
    let elapsed_screen = request.visual.elapsed_screen_s;
    let visual = &request.visual.visual;
    let appearance = resolved_appearance(request, prepared);
    let spacing_mult = request.visual.spacing_multiplier;
    let frame_plan = &prepared.frame_plan;
    let col_start = frame_plan.col_start;
    let num_cols = frame_plan.num_cols;
    let col_end = col_start + num_cols;
    let field_zoom = prepared.field_zoom;
    let fade_travel_scale = if field_zoom.is_finite() && field_zoom.abs() > f32::EPSILON {
        field_zoom.recip()
    } else {
        0.0
    };
    let scroll_speed = prepared.scroll_speed;
    let draw_range = prepared.draw_range;
    let current_beat = prepared.current_beat;
    let field = &prepared.field;
    let playfield_center_x = field.playfield_center_x;
    let column_dirs = &field.column_dirs;
    let column_receptor_ys = &field.column_receptor_ys;
    let mini = prepared.mini;
    // Frame-local lane caches stored in player scratch to avoid blowing out
    // the caller's stack with 5.5 KB of uninitialized lane buffers.
    appearance_caches.fill(num_cols, |col| {
        note_appearance_cache(
            prepared.arrow_effect_time_s,
            mini,
            note_alpha_params(&appearance, col),
        )
    });
    let ns = note_inputs.base;
    let columns = note_inputs.columns();
    let layer_plan = model_cache.note_layer_plan(ns);
    let target_arrow_px = note_inputs.target_arrow_px;
    let column_x_offsets = &prepared.column_x_offsets;
    let column_zooms = &prepared.column_zooms;
    let column_rotations_deg = &prepared.column_rotations_deg;
    let scale_mine_slot = |slot: &S| -> [f32; 2] {
        // ActorFrame children retain native logical dimensions relative to
        // the 64-pixel field unit, including differently sized spark layers.
        if let Some(model) = slot.model() {
            let model_size = model.size();
            if model_size[0] > f32::EPSILON && model_size[1] > f32::EPSILON {
                return model_size;
            }
        }
        if slot.actor_frame_child() {
            slot.logical_size()
        } else {
            scale_sprite_to_arrow(slot.size(), 64.0)
        }
    };
    let prefer_sprite_note_path = false;
    let beat_push = note_inputs.beat_factor;
    let col_offsets = &columns.col_offsets;
    let invert_distances = &columns.invert_distances;
    let tornado_bounds = &columns.tornado_bounds;
    let travel = &note_inputs.travel;
    prepare_lane_effects(lane_effects, request, prepared, note_inputs);
    let note_x_params = &note_inputs.note_x_params;
    let static_note_x_offsets = columns
        .static_note_x_offsets
        .map(|offsets| offsets.map(|offset| offset * field_zoom));
    let (note_start, note_end) = request.chart.note_range;
    let lane_center_x_from_adjusted_travel = |local_col: usize, adjusted_travel: f32| -> f32 {
        playfield_center_x
            + column_x_offsets[local_col]
            + if let Some(offsets) = &static_note_x_offsets {
                offsets[local_col]
            } else {
                note_x_offset_with_field_zoom_cached(
                    local_col,
                    adjusted_travel,
                    field_zoom,
                    beat_push,
                    travel.arrow_effect_time_s(),
                    &columns.unzoomed_col_offsets[..num_cols],
                    &invert_distances[..num_cols],
                    &tornado_bounds[..num_cols],
                    &columns.tornado_lane_caches[..num_cols],
                    &columns.move_x_offsets[..num_cols],
                    note_x_params,
                    columns.tiny_spacing_scale,
                )
            }
    };
    let alpha_glow_for_adjusted_travel = |local_col: usize, adjusted: f32| -> (f32, f32) {
        let y_offset = adjusted * fade_travel_scale;
        appearance_note_alpha_glow_cached(
            y_offset + lane_effects[local_col].tipsy_y,
            y_offset,
            &appearance_caches[local_col],
        )
    };
    let world_z_for_adjusted_travel = |local_col: usize, travel_offset: f32| -> f32 {
        // ArrowEffects::GetXYZPos adds the lane move before GetZPos.
        let lane = &lane_effects[local_col];
        note_world_z_with_field_zoom(
            travel_offset,
            field_zoom,
            lane.move_z,
            note_inputs.note_depth_frame_cache,
            &lane.transform,
        )
    };
    let has_measure_cues = request.chart.scrolls.len() > 1
        || request.chart.bpms.len() > 1
        || !request.chart.delays.is_empty()
        || !request.chart.stops.is_empty();
    let cue_extra = (has_measure_cues
        && measure_cue_range_search_enabled(
            settings.measure_cues,
            scroll_speed,
            request.chart.displayed_beat_monotonic,
        ))
    .then_some(crate::style::MEASURE_LINE_OVERSCAN_Y);
    // Native NoteField uses the searched rows without padding. A later
    // note may re-enter the pixel window through reversed SCROLLS while
    // remaining outside that row range; pixel clipping alone admits it.
    let (visible_row_range, raw_cue_range) = travel.visible_row_ranges(field_zoom > 0.0, cue_extra);
    let cue_visible_row_range = crate::note_placement::expand_range(raw_cue_range);

    compose_measure_lines(
        actors,
        flat_draws,
        MeasureComposeRequest {
            mode: prepared.frame_plan.measure_line_mode,
            show_cues: settings.measure_cues,
            hud_style: style,
            column_xs: &columns.measure_column_xs,
            column_dirs,
            column_receptor_ys,
            lane_offset: lane_effects[0].offset_y,
            num_cols,
            spacing_multiplier: spacing_mult,
            field_zoom,
            playfield_center_x,
            screen_height: request.geometry.screen_height,
            current_beat,
            scroll_speed,
            scroll_reference_bpm: request.chart.scroll_reference_bpm,
            music_rate: request.chart.music_rate,
            time_signatures: request.chart.time_signatures,
            bpms: request.chart.bpms,
            stops: request.chart.stops,
            delays: request.chart.delays,
            scrolls: request.chart.scrolls,
            displayed_beat_monotonic: request.chart.displayed_beat_monotonic,
            cue_visible_row_range,
            edit_measure_text_slot_base: request.edit_measure_text_slot_base,
            travel,
        },
    );
    crate::timing_labels::compose_timing_labels(
        actors,
        request,
        prepared,
        &lane_effects[0].transform,
    );
    compose_notefield_feedback(
        flat_draws,
        cue_hud_draws,
        model_cache,
        request,
        prepared,
        &frame.feedback,
        &lane_effects,
        sprite_source,
    );

    // Receptors and feedback remain visible when a signed draw range is empty.
    if draw_range.bounds().is_none() {
        return;
    }
    let mut visible_note_bounds = [(0, 0); MAX_COLS];
    let mut visible_hold_bounds = [(0, 0); MAX_COLS];
    for local_col in 0..num_cols {
        let col = col_start + local_col;
        let note_indices = request.chart.lane_note_rows(col);
        let hold_indices = request.chart.lane_holds(col);
        visible_note_bounds[local_col] = match visible_row_range {
            Some(range) => lane_window_bounds_by_note_row_from_cursor(
                request.chart.note_itg_rows,
                note_indices,
                Some(range),
                model_cache.note_window_cursor(local_col),
            )
            .unwrap_or_default(),
            None => (0, note_indices.len()),
        };
        visible_hold_bounds[local_col] = match visible_row_range {
            Some(range) => lane_hold_window_bounds_by_note_row_from_cursor(
                request.chart.notes,
                request.chart.note_itg_rows,
                hold_indices,
                Some(range),
                model_cache.hold_window_cursor(local_col),
            )
            .unwrap_or_default(),
            None => (0, hold_indices.len()),
        };
    }

    let hold_depth_test = hold_body_needs_z_buffer(visual);
    let mut hold_lane_frames = [None; MAX_COLS];
    let mut render_hold = |note_index: usize| {
        let note = &request.chart.notes[note_index];
        if note.column < col_start || note.column >= col_end {
            return;
        }
        let local_col = note.column - col_start;
        let column_zoom = column_zooms[local_col];
        if !matches!(note.note_type, NoteType::Hold | NoteType::Roll) {
            return;
        }
        let Some(hold) = &note.hold else {
            return;
        };
        if matches!(hold.result, Some(HoldResult::Held)) {
            return;
        }

        let is_head_dynamic = hold.let_go_started_at.is_some()
            || matches!(hold.result, Some(HoldResult::LetGo | HoldResult::Missed));
        let head_beat = hold_entry_head_beat(
            note.beat,
            hold.end_beat,
            hold.last_held_beat,
            current_beat,
            is_head_dynamic,
        );
        let col_dir = column_dirs[local_col];
        let dir = col_dir;
        let lane_receptor_y = column_receptor_ys[local_col];
        let lane = &lane_effects[local_col];
        let lane_offset = lane.offset_y;
        let lane_frame = *hold_lane_frames[local_col].get_or_insert_with(|| {
            let mut frame = hold_lane_frame(lane_receptor_y, target_arrow_px * column_zoom, visual, lane);
            if frame.use_legacy_sprites
                && static_note_x_offsets.is_some()
                && lane.transform.depth_is_static()
                && appearance_caches[local_col].identity
            {
                frame.static_body_position = Some(StaticHoldBodyPosition {
                    center_x: lane_center_x_from_adjusted_travel(local_col, 0.0),
                    world_z: world_z_for_adjusted_travel(local_col, 0.0),
                });
            }
            frame
        });
        let receptor_draw_y = lane_frame.receptor_draw_y
            + beat_wave_offset(
                0.0,
                note_inputs.beat_y_factor,
                visual.beat_y,
                visual.beat_y_period,
            );
        let head_travel_offset = if is_head_dynamic {
            travel.raw_beat(head_beat)
        } else {
            travel.raw_note_endpoint(&request.chart, note_index, note.beat, false)
        };
        let tail_travel_offset =
            travel.raw_note_endpoint(&request.chart, note_index, hold.end_beat, true);
        let (head_adjusted_travel, head_before_peak) = travel.adjusted_note_with_peak_for_row(
            head_travel_offset,
            || {
                if is_head_dynamic {
                    deadsync_core::timing::beat_to_note_row(head_beat)
                } else {
                    request.chart.itg_note_row(note_index, head_beat)
                }
            },
            local_col,
        );
        let (tail_adjusted_travel, tail_before_peak) = travel.adjusted_note_with_peak_for_row(
            tail_travel_offset,
            || deadsync_core::timing::beat_to_note_row(hold.end_beat),
            local_col,
        );
        // NoteDisplay::DrawHoldsInRange includes holds crossing the range or
        // the Boomerang peak even when neither endpoint is visible.
        if !draw_range.hold_visible(
            head_adjusted_travel,
            tail_adjusted_travel,
            head_before_peak,
            tail_before_peak,
        ) {
            return;
        }
        let draw_bounds = draw_range.lane_bounds(lane_receptor_y, dir, lane_offset);
        let head_y = dir.fma(head_adjusted_travel, lane_receptor_y)
            + lane_offset
            + attenuate_offset(
                head_adjusted_travel,
                col_offsets[local_col],
                visual.attenuate_y,
            )
            + beat_wave_offset(
                head_adjusted_travel,
                note_inputs.beat_y_factor,
                visual.beat_y,
                visual.beat_y_period,
            );
        let tail_y = dir.fma(tail_adjusted_travel, lane_receptor_y)
            + lane_offset
            + attenuate_offset(
                tail_adjusted_travel,
                col_offsets[local_col],
                visual.attenuate_y,
            )
            + beat_wave_offset(
                tail_adjusted_travel,
                note_inputs.beat_y_factor,
                visual.beat_y,
                visual.beat_y_period,
            );
        let note_display = &ns.note_display_metrics;
        let lane_reverse = col_dir < 0.0;
        let active_state = frame.feedback.lanes[local_col]
            .active_hold
            .filter(|active| active.note_index == note_index);
        let (engaged, use_active) = hold_head_render_flags(active_state, current_beat, note.beat);
        let visuals = ns.hold_visuals_for_col(local_col, matches!(note.note_type, NoteType::Roll));
        let hold_parts = hold_parts_for_note_type(note.note_type);
        let hold_part_phase =
            note_inputs.part_phases[hold_parts.head as usize].phase_for_note(note.beat);
        let hold_body_phase =
            note_inputs.part_phases[hold_parts.body as usize].phase_for_note(note.beat);
        let hold_topcap_phase =
            note_inputs.part_phases[hold_parts.topcap as usize].phase_for_note(note.beat);
        let hold_bottomcap_phase =
            note_inputs.part_phases[hold_parts.bottomcap as usize].phase_for_note(note.beat);
        let hold_plan = hold_entry_plan(HoldEntryPlanRequest {
            note_type: note.note_type,
            head_travel: head_travel_offset,
            tail_travel: tail_travel_offset,
            head_y,
            tail_y,
            receptor_y: receptor_draw_y,
            draw_bounds,
            field_zoom,
            lane_reverse,
            engaged,
            use_active,
            flip_body_reverse: note_display.flip_hold_body_when_reverse,
            flip_head_tail_reverse: note_display.flip_head_and_tail_when_reverse,
            start_body_offset: note_display.start_drawing_hold_body_offset_from_head,
            stop_body_offset: note_display.stop_drawing_hold_body_offset_from_tail,
            let_go_gray: ns.hold_let_go_gray_percent,
            life: hold.life,
            head_phase: hold_part_phase,
            body_phase: hold_body_phase,
            top_cap_phase: hold_topcap_phase,
            bottom_cap_phase: hold_bottomcap_phase,
            visuals,
        });
        let body_flipped = hold_plan.body_flipped;
        let y_head = hold_plan.y_head;
        let y_tail = hold_plan.y_tail;
        let mut hold_diffuse = hold_plan.diffuse;
        if let Some(owner) = note.participant {
            let tint = routine_note_tint(owner, 1.0);
            for channel in 0..3 {
                hold_diffuse[channel] *= tint[channel];
            }
        }
        let head_anchor_y = hold_plan.head_anchor_y;
        let head_anchor_travel = hold_plan.head_anchor_travel;
        let head_anchor_adjusted_travel = travel.adjusted_hold_anchor(
            head_anchor_travel,
            head_travel_offset,
            head_adjusted_travel,
            tail_travel_offset,
            tail_adjusted_travel,
        );
        let hold_parts = hold_plan.parts;
        let transform_cache = &lane.transform;
        let spline_head_beat = if engaged { current_beat } else { note.beat };
        let [note_rotation_x, note_rotation_y, hold_head_rot] = prepared.spline_rotation(
            local_col,
            Some(spline_head_beat),
            [
                transform_cache.confusion_rotation_x_deg,
                transform_cache.confusion_rotation_y_deg
                    + visual_note_rotation_y(head_anchor_adjusted_travel, visual.twirl),
                column_rotations_deg[local_col]
                    + visual_hold_head_rotation_z_cached(note.beat, transform_cache),
            ],
        );
        let flat_tap_face_rotation_y = note_rotation_y;
        let head_layers = hold_plan.head_layers;
        let head_slot = hold_plan.head_slot;

        let splines = prepared.column_splines(local_col);
        let position_spline = splines.filter(|lane| lane.position.enabled).map(|lane| &lane.position);
        let rotation_spline = splines.filter(|lane| lane.rotation.enabled).map(|lane| &lane.rotation);
        let zoom_spline_enabled = splines.is_some_and(|lane| lane.zoom.enabled);
        let has_body_spline = splines.is_some_and(|lane| lane.has_position())
            || rotation_spline.is_some()
            || zoom_spline_enabled;
        let note_hides = request
            .song_lua
            .note_hides
            .filter(|hides| !zoom_spline_enabled && hides.has_column_hides(local_col));
        let needs_body_beat = has_body_spline || note_hides.is_some();
        // NoteDisplay interpolates the beat along the body's original endpoints.
        let body_head_beat = if engaged { current_beat } else { note.beat };
        let body_beat_at_y = |y: f32| {
            if (y_tail - y_head).abs() <= f32::EPSILON {
                body_head_beat
            } else {
                body_head_beat
                    + (hold.end_beat - body_head_beat) * ((y - y_head) / (y_tail - y_head))
            }
        };
        let hold_target_arrow_px = lane_frame.target_arrow_px;
        let (hold_head_zoom, spline_zoom) = crate::compose::split_spline_zoom(prepared.spline_zoom_xyz(
            local_col,
            if engaged { current_beat } else { note.beat },
            column_zoom
                * (visual_arrow_effect_zoom_cached(
                    head_anchor_adjusted_travel / field_zoom,
                    transform_cache,
                    1.0,
                ) + note_hides.map_or(0.0, |hides| hides.zoom_offset(local_col, note.beat))),
        ));
        let hold_head_target_arrow_px = target_arrow_px * hold_head_zoom;
        let hold_note_scale = field_zoom * hold_head_zoom;
        let use_legacy_hold_sprites = lane_frame.use_legacy_sprites
            && note_hides.is_none()
            && !has_body_spline;
        let sample_hold_path = |screen_y: f32, spline_y: f32| {
            // Native GetYOffsetFromYPos inverts Reverse/Tipsy, not AttenuateY/BeatY.
            // NoteDisplay uses that same offset to sample the hold strip.
            let adjusted_travel = travel.adjusted_from_screen_y_with_lane_offset(
                lane_receptor_y,
                dir,
                screen_y,
                lane_offset,
            );
            let center_x = lane_center_x_from_adjusted_travel(local_col, adjusted_travel);
            let world_z = world_z_for_adjusted_travel(local_col, adjusted_travel);
            let beat = if needs_body_beat {
                body_beat_at_y(spline_y)
            } else {
                body_head_beat
            };
            let base_zoom = column_zoom
                * (visual_arrow_effect_zoom_cached(
                    adjusted_travel / field_zoom,
                    transform_cache,
                    1.0,
                ) + note_hides.map_or(0.0, |hides| hides.zoom_offset(local_col, beat)));
            if !has_body_spline {
                return HoldPathSample {
                    adjusted_travel,
                    center_x,
                    world_z,
                    arrow_px: target_arrow_px * base_zoom,
                    ..HoldPathSample::default()
                };
            }
            let base = [center_x, screen_y, world_z];
            let (position, derivative) = prepared.spline_path(local_col, beat, base);
            let offset = std::array::from_fn(|axis| position[axis] - base[axis]);
            HoldPathSample {
                adjusted_travel,
                center_x,
                world_z,
                position_offset: offset,
                spline_derivative: derivative,
                rotation_y_deg: rotation_spline.map(|rotation_spline| {
                    // Native strips twist by the sampled Y rotation about the path tangent.
                    let angle = rotation_spline.sample(current_beat, beat).0[1].to_degrees();
                    let arrow = transform_cache.confusion_rotation_y_deg
                        + visual_note_rotation_y(adjusted_travel, visual.twirl);
                    if rotation_spline.absolute { -angle } else { arrow - angle }
                }),
                spline_absolute: position_spline.is_some_and(|spline| spline.absolute),
                spline_step: if position_spline.is_some() {
                    field_zoom
                } else {
                    0.0
                },
                cap_step: 0.0,
                arrow_px: target_arrow_px * prepared.spline_zoom(local_col, beat, base_zoom),
            }
        };
        // Native normalization of an identical-point Offset spline produces
        // no finite hold strip. Keep the head, and omit its body/caps.
        let degenerate_position_spline = position_spline.is_some_and(|spline| {
            if spline.coefficients.is_empty() {
                spline.points[0] == spline.points[1]
            } else {
                spline.constant
            }
        });
        if !degenerate_position_spline {
            compose_hold_body_caps(
                flat_draws,
                hold_mesh_scratch,
                HoldBodyCapRequest {
                    animation: Some(&model_cache.note_animation),
                    body_slot: hold_plan.body_slot,
                    top_cap_slot: hold_plan.top_cap_slot,
                    bottom_cap_slot: hold_plan.bottom_cap_slot,
                    y_head,
                    y_tail,
                    draw_span: hold_plan.draw_span,
                    body_flipped,
                    lane_reverse,
                    top_anchor_reverse: note_display.top_hold_anchor_when_reverse,
                    body_phase: hold_plan.body_phase,
                    top_cap_phase: hold_plan.top_cap_phase,
                    bottom_cap_phase: hold_plan.bottom_cap_phase,
                    body_uv_translation: note_display.part_uv_translation_for_quantization(
                        hold_parts.body,
                        note.beat,
                        note.quantization_idx,
                        false,
                    ),
                    top_cap_uv_translation: note_display.part_uv_translation_for_quantization(
                        hold_parts.topcap,
                        note.beat,
                        note.quantization_idx,
                        false,
                    ),
                    bottom_cap_uv_translation: note_display.part_uv_translation_for_quantization(
                        hold_parts.bottomcap,
                        note.beat,
                        note.quantization_idx,
                        false,
                    ),
                    target_arrow_px: hold_target_arrow_px,
                    diffuse: hold_diffuse,
                    elapsed_s: elapsed_screen,
                    lane_offset: lane.tipsy_y,
                    fade_travel_scale,
                    appearance: note_alpha_params(&appearance, local_col),
                    appearance_cache: &appearance_caches[local_col],
                    use_legacy_sprites: use_legacy_hold_sprites,
                    static_body_position: lane_frame
                        .static_body_position
                        .filter(|_| use_legacy_hold_sprites),
                    rotation_y_deg: transform_cache.confusion_rotation_y_deg,
                    twirl: visual.twirl,
                    depth_test: hold_depth_test,
                    draw_bounds,
                    body_z: crate::style::HOLD_BODY_Z,
                    cap_z: crate::style::HOLD_CAP_Z,
                    glow_z: crate::style::HOLD_GLOW_Z,
                },
                &sample_hold_path,
                sprite_source,
            );
        }

        if hold_head_zoom.abs() <= f32::EPSILON {
            return;
        }
        let head_draw_y = head_anchor_y;
        if !draw_range.contains(head_anchor_adjusted_travel) {
            return;
        }
        let (head_alpha, head_glow) =
            alpha_glow_for_adjusted_travel(local_col, head_anchor_adjusted_travel);
        if head_alpha <= f32::EPSILON && head_glow <= f32::EPSILON {
            return;
        }
        let note_idx = local_col * NUM_QUANTIZATIONS + note.quantization_idx as usize;
        let head_center_x =
            lane_center_x_from_adjusted_travel(local_col, head_anchor_adjusted_travel);
        let position = prepared.spline_position(
            local_col,
            if engaged { current_beat } else { note.beat },
            [
                head_center_x,
                head_draw_y,
                world_z_for_adjusted_travel(local_col, head_anchor_adjusted_travel),
            ],
        );
        let head_center = [position[0], position[1]];
        let head_world_z = position[2];
        let elapsed = elapsed_screen;
        let head_part = if head_slot.is_none() && head_layers.is_none() {
            ns.head_fallback_part(matches!(note.note_type, NoteType::Roll), use_active)
        } else {
            hold_parts.head
        };
        let hold_part_phase = if head_part == hold_parts.head {
            hold_plan.head_phase
        } else {
            note_inputs.part_phases[head_part as usize].phase_for_note(note.beat)
        };
        let hold_head_translation = note_display.part_uv_translation_for_quantization(
            head_part,
            note.beat,
            note.quantization_idx,
            false,
        );
        let head_slot = head_slot.and_then(|slot| {
            let (draw, slot_index) = model_cache.sample_slot(slot, None, elapsed, current_beat);
            let draw = song_lua_note_model_draw(draw, [note_rotation_x, note_rotation_y]);
            if !draw.visible {
                return None;
            }
            let note_scale = hold_note_scale;
            let (base_size, is_model) = model_cache.note_layer_geometry(slot, slot_index);
            let base_size = base_size.map(|size| size * note_scale);
            ((base_size[0] * draw.zoom[0].max(0.0)).abs() > f32::EPSILON
                && (base_size[1] * draw.zoom[1].max(0.0)).abs() > f32::EPSILON)
                .then_some((slot, slot_index, draw, note_scale, base_size, is_model))
        });
        if let Some((head_slot, slot_index, draw, note_scale, base_size, is_model)) = head_slot {
            let uv = model_cache.note_animation.note_uv(
                head_slot,
                hold_part_phase,
                elapsed,
                hold_head_translation,
            );
            let local_offset = [draw.pos[0] * note_scale, draw.pos[1] * note_scale];
            let local_offset_rot_sin_cos = head_slot.base_rot_sin_cos();
            let model_center =
                model_center(is_model, head_center, local_offset, local_offset_rot_sin_cos);
            let size = [
                base_size[0] * draw.zoom[0].max(0.0),
                base_size[1] * draw.zoom[1].max(0.0),
            ];
            if !size[0].is_finite()
                || !size[1].is_finite()
                || size[0].abs() <= f32::EPSILON
                || size[1].abs() <= f32::EPSILON
            {
                return;
            }
            let color = [
                draw.tint[0] * hold_diffuse[0],
                draw.tint[1] * hold_diffuse[1],
                draw.tint[2] * hold_diffuse[2],
                draw.tint[3] * hold_diffuse[3] * head_alpha,
            ];
            let blend = if draw.blend_add {
                BlendMode::Add
            } else {
                BlendMode::Alpha
            };
            let rotation = -head_slot.sprite_def().rotation_deg as f32;
            compose_flat_note_layer(
                flat_draws,
                model_cache,
                NoteLayerRequest {
                    slot: head_slot,
                    slot_index,
                    slot_pose_is_unmodified: [note_rotation_x, note_rotation_y] == [0.0; 2],
                    draw: deadsync_noteskin::ModelDrawState {
                        texture_seconds: if head_slot.actor_frame_child() {
                            draw.texture_seconds
                        } else {
                            head_slot.model_seconds_from_phase(hold_part_phase)
                        },
                        ..draw
                    },
                    model_center,
                    sprite_center: offset_center(
                        head_center,
                        local_offset,
                        local_offset_rot_sin_cos,
                    ),
                    size,
                    uv,
                    rotation_y_deg: flat_tap_face_rotation_y,
                    model_rotation_z_deg: rotation + hold_head_rot,
                    sprite_rotation_z_deg: draw.rot[2] + rotation + hold_head_rot,
                    tint: color,
                    glow_alpha: head_glow,
                    blend,
                    z: crate::style::NOTE_Z,
                    world_z: head_world_z,
                    spline_zoom,
                    prefer_sprite: prefer_sprite_note_path,
                },
                sprite_source,
            );
        } else if let Some(note_slots) = head_layers.or_else(|| {
            ns.note_layers
                .get(note_idx)
                .map(std::convert::AsRef::as_ref)
        }) {
            let note_scale = hold_note_scale;
            let bindings = layer_plan.as_deref().and_then(|plan| plan.bindings_for(note_slots));
            let groups = bindings.map(|binding| binding.groups);
            compose_flat_note_layers(flat_draws, note_slots, groups, |index, note_slot, flat_draws| {
                compose_flat_noteskin_layer(
                    flat_draws,
                    model_cache,
                    note_slot,
                    bindings.and_then(|binding| binding.slot(index)),
                    head_center,
                    spline_zoom,
                    note_scale,
                    hold_part_phase,
                    hold_head_translation,
                    elapsed,
                    current_beat,
                    note_rotation_x,
                    note_rotation_y,
                    flat_tap_face_rotation_y,
                    hold_head_rot,
                    [
                        hold_diffuse[0],
                        hold_diffuse[1],
                        hold_diffuse[2],
                        hold_diffuse[3] * head_alpha,
                    ],
                    head_glow,
                    crate::style::NOTE_Z,
                    head_world_z,
                    prefer_sprite_note_path,
                    sprite_source,
                );
            });
        } else if let Some(note_slot) = ns.notes.get(note_idx) {
            let uv = model_cache.note_animation.note_uv(
                note_slot,
                hold_part_phase,
                elapsed,
                hold_head_translation,
            );
            let size = scale_sprite_to_arrow(note_slot.size(), hold_head_target_arrow_px);
            let (draw, slot_index) = model_cache.sample_slot(note_slot, None, elapsed, current_beat);
            let draw = song_lua_note_model_draw(draw, [note_rotation_x, note_rotation_y]);
            let rotation = -note_slot.sprite_def().rotation_deg as f32;
            compose_flat_note_layer(
                flat_draws,
                model_cache,
                NoteLayerRequest {
                    slot: note_slot,
                    slot_index,
                    slot_pose_is_unmodified: [note_rotation_x, note_rotation_y] == [0.0; 2],
                    draw: deadsync_noteskin::ModelDrawState {
                        texture_seconds: if note_slot.actor_frame_child() {
                            draw.texture_seconds
                        } else {
                            note_slot.model_seconds_from_phase(hold_part_phase)
                        },
                        ..draw
                    },
                    model_center: head_center,
                    sprite_center: head_center,
                    size,
                    uv,
                    rotation_y_deg: flat_tap_face_rotation_y,
                    model_rotation_z_deg: rotation + hold_head_rot,
                    sprite_rotation_z_deg: rotation + hold_head_rot,
                    tint: [
                        hold_diffuse[0],
                        hold_diffuse[1],
                        hold_diffuse[2],
                        hold_diffuse[3] * head_alpha,
                    ],
                    glow_alpha: head_glow,
                    blend: BlendMode::Alpha,
                    z: crate::style::NOTE_Z,
                    world_z: head_world_z,
                    spline_zoom,
                    prefer_sprite: prefer_sprite_note_path,
                },
                sprite_source,
            );
        }
    };

    for local_col in 0..num_cols {
        let col = col_start + local_col;
        for_each_lane_index(
            request.chart.lane_holds(col),
            visible_hold_bounds[local_col],
            &mut render_hold,
        );
    }
    for note_index in frame
        .feedback
        .lanes
        .iter()
        .take(num_cols)
        .filter_map(|lane| lane.active_hold.map(|hold| hold.note_index))
        .chain(request.chart.decaying_hold_indices.iter().copied())
        .filter(|&idx| {
            idx >= note_start
                && idx < note_end
                && !hold_overlaps_visible_window(idx, request.chart.notes, visible_row_range)
        })
    {
        render_hold(note_index);
    }
    compose_visible_notes(
        flat_draws,
        model_cache,
        request,
        prepared,
        note_inputs,
        layer_plan.as_deref(),
        frame.completed_rows,
        &visible_note_bounds[..num_cols],
        &lane_effects,
        fade_travel_scale,
        static_note_x_offsets.as_ref(),
        &appearance_caches,
        &scale_mine_slot,
        sprite_source,
    );
}

#[inline(always)]
#[must_use]
pub const fn measure_cue_range_search_enabled(
    show_cues: bool,
    scroll_speed: ScrollSpeedSetting,
    displayed_beat_monotonic: bool,
) -> bool {
    show_cues
        && displayed_beat_monotonic
        && matches!(
            scroll_speed,
            ScrollSpeedSetting::XMod(_) | ScrollSpeedSetting::MMod(_)
        )
}

struct NoteHeadPose {
    center: [f32; 2],
    world_z: f32,
    effect_zoom: f32,
    spline_zoom: [f32; 3],
    rotation: [f32; 3],
    alpha: f32,
    glow_alpha: f32,
}

#[allow(clippy::too_many_arguments)]
fn compose_visible_notes<S, F>(
    flat_draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
    notes: &PreparedNotefieldNotes<'_, S>,
    layer_plan: Option<&NoteLayerPlan>,
    completed_rows: CompletedRowVisibility<'_>,
    visible_note_bounds: &[(usize, usize)],
    lane_effects: &[PreparedLaneEffects],
    fade_travel_scale: f32,
    static_note_x_offsets: Option<&[f32; MAX_COLS]>,
    appearance_caches: &[crate::NoteAppearanceCache],
    scale_mine_slot: &impl Fn(&S) -> [f32; 2],
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let elapsed = request.visual.elapsed_screen_s;
    let visual = &request.visual.visual;
    let field_zoom = prepared.field_zoom;
    let current_beat = prepared.current_beat;
    let col_start = prepared.frame_plan.col_start;
    let num_cols = prepared.frame_plan.num_cols;
    let travel = &notes.travel;
    let ns = notes.base;
    let mine_ns = notes.mine;
    let uses_base_mines = std::ptr::eq(ns, mine_ns);
    let custom_mine_plan = (!uses_base_mines)
        .then(|| model_cache.note_layer_plan(mine_ns))
        .flatten();
    let mine_plan = if uses_base_mines {
        layer_plan
    } else {
        custom_mine_plan.as_deref()
    };
    let note_display_time = elapsed * notes.note_display_time_scale;
    let mine_fill_phase = crate::hud::fast_rem_euclid_1(current_beat);
    let skin_uses_row_flags = ns.note_display_metrics.draw_hold_head_for_taps_on_same_row
        || ns.note_display_metrics.draw_roll_head_for_taps_on_same_row;
    let prefer_sprite_note_path = false;

    for local_col in 0..num_cols {
        let column_plan = layer_plan.and_then(|plan| plan.column(local_col));
        let uses_row_flags = column_plan.map_or(skin_uses_row_flags, |plan| plan.uses_row_flags());
        let mine_layers = mine_ns
            .mine_layers
            .get(local_col)
            .map_or(&[][..], AsRef::as_ref);
        let fill_gradient_slot = mine_ns
            .mine_fill_slots
            .get(local_col)
            .and_then(|slot| slot.as_ref());
        let col = col_start + local_col;
        let direction = prepared.field.column_dirs[local_col];
        let receptor_y = prepared.field.column_receptor_ys[local_col];
        let lane = &lane_effects[local_col];
        let lane_offset = lane.offset_y;
        let splines = prepared.column_splines(local_col);
        let has_position_spline = splines.is_some_and(|lane| lane.has_position());
        let absolute_position = splines.is_some_and(|lane| lane.position.absolute);
        let zoom_spline_enabled = splines.is_some_and(|lane| lane.zoom.enabled);
        let rotation_spline = splines.filter(|lane| lane.rotation.enabled);
        let transform_cache = &lane.transform;
        let move_z = lane.move_z;
        let static_world_z = transform_cache.depth_is_static().then(|| {
            if field_zoom == 0.0 {
                0.0
            } else {
                (move_z + 0.0) * field_zoom
            }
        });
        let static_center_x =
            static_note_x_offsets
                .filter(|_| !has_position_spline)
                .map(|offsets| {
                    prepared.field.playfield_center_x
                        + 0.0
                        + prepared.column_x_offsets[local_col]
                        + offsets[local_col]
                });
        let static_zoom = transform_cache
            .static_zoom()
            .filter(|_| !zoom_spline_enabled)
            .map(|zoom| {
                crate::compose::split_spline_zoom([prepared.column_zooms[local_col] * zoom; 3])
            });
        let can_use_plain_model_notes = !prefer_sprite_note_path
            && layer_plan.is_some_and(|plan| plan.has_fixed_model_notes)
            && static_zoom.is_some_and(|(_, spline_zoom)| spline_zoom == [1.0; 3]);
        let lane_hides = request
            .song_lua
            .note_hides
            .filter(|hides| !zoom_spline_enabled && hides.has_column_hides(local_col));
        let note_is_visible = |note_index, note: &Note| {
            if matches!(note.note_type, NoteType::Hold | NoteType::Roll)
                || lane_hides.is_some_and(|hides| song_lua_note_hidden(hides, local_col, note.beat))
            {
                return false;
            }
            if note.is_fake {
                return true;
            }
            if matches!(note.note_type, NoteType::Mine) {
                !mine_hides_after_resolution(note.mine_result)
            } else {
                note.result.is_none() || !completed_rows.hides_note(note_index)
            }
        };
        let appearance_cache = &appearance_caches[local_col];
        let columns = notes.columns();
        let sample_pose = |note_beat: f32, adjusted_travel| {
            let y_offset = adjusted_travel * fade_travel_scale;
            let (note_alpha, glow_alpha) = appearance_note_alpha_glow_cached(
                y_offset + lane.tipsy_y,
                y_offset,
                appearance_cache,
            );
            if note_alpha <= f32::EPSILON && glow_alpha <= f32::EPSILON {
                return None;
            }
            let spline_offset = if has_position_spline {
                prepared.spline_offsets(local_col, note_beat).0
            } else {
                [0.0; 3]
            };
            let mut column_center_x = static_center_x.unwrap_or_else(|| {
                prepared.field.playfield_center_x
                    + spline_offset[0]
                    + prepared.column_x_offsets[local_col]
                    + if let Some(offsets) = static_note_x_offsets {
                        offsets[local_col]
                    } else {
                        note_x_offset_with_field_zoom_cached(
                            local_col,
                            adjusted_travel,
                            field_zoom,
                            notes.beat_factor,
                            travel.arrow_effect_time_s(),
                            &columns.unzoomed_col_offsets[..num_cols],
                            &columns.invert_distances[..num_cols],
                            &columns.tornado_bounds[..num_cols],
                            &columns.tornado_lane_caches[..num_cols],
                            &columns.move_x_offsets[..num_cols],
                            &notes.note_x_params,
                            columns.tiny_spacing_scale,
                        )
                    }
            });
            let mut y_pos = direction.fma(adjusted_travel, receptor_y)
                + lane_offset
                + spline_offset[1]
                + attenuate_offset(
                    adjusted_travel,
                    columns.col_offsets[local_col],
                    visual.attenuate_y,
                )
                + beat_wave_offset(
                    adjusted_travel,
                    notes.beat_y_factor,
                    visual.beat_y,
                    visual.beat_y_period,
                );
            let mut world_z = static_world_z.unwrap_or_else(|| {
                note_world_z_with_field_zoom(
                    adjusted_travel,
                    field_zoom,
                    move_z,
                    notes.note_depth_frame_cache,
                    transform_cache,
                )
            }) + spline_offset[2];
            if absolute_position {
                [column_center_x, y_pos, world_z] = prepared.spline_position(
                    local_col,
                    note_beat,
                    [column_center_x, y_pos, world_z],
                );
            }
            let (effect_zoom, spline_zoom) = static_zoom.unwrap_or_else(|| {
                crate::compose::split_spline_zoom(prepared.spline_zoom_xyz(
                    local_col,
                    note_beat,
                    prepared.column_zooms[local_col]
                        * visual_arrow_effect_zoom_cached(
                            adjusted_travel / field_zoom,
                            transform_cache,
                            1.0,
                        ),
                ))
            });
            let rotation = [
                transform_cache.confusion_rotation_x_deg
                    + visual_note_rotation_x(adjusted_travel, visual.roll),
                transform_cache.confusion_rotation_y_deg
                    + visual_note_rotation_y(adjusted_travel, visual.twirl),
                prepared.column_rotations_deg[local_col]
                    + calc_note_rotation_z(note_beat, transform_cache),
            ];
            let rotation = rotation_spline.map_or(rotation, |lane| {
                lane.apply_rotation(current_beat, Some(note_beat), rotation)
            });
            Some(NoteHeadPose {
                center: [column_center_x, y_pos],
                world_z,
                effect_zoom,
                spline_zoom,
                rotation,
                alpha: note_alpha,
                glow_alpha,
            })
        };
        let mut draw_note = |note_index, note: &Note, pose: NoteHeadPose| {
            let NoteHeadPose {
                center,
                world_z,
                effect_zoom,
                spline_zoom,
                rotation: [note_rotation_x, note_rotation_y, note_rotation_z],
                alpha: note_alpha,
                glow_alpha,
            } = pose;
            let note_scale = field_zoom * effect_zoom;
            let target_arrow_px = notes.target_arrow_px * effect_zoom;
            let scale_mine_for_note = |slot: &S| -> [f32; 2] {
                let size = scale_mine_slot(slot);
                let scale = field_zoom * effect_zoom * request.settings.mine_size_scale;
                [size[0] * scale, size[1] * scale]
            };
            if matches!(note.note_type, NoteType::Mine) {
                if mine_layers.is_empty() {
                    return;
                }
                let mine_part = mine_part();
                let mine_uv_phase = notes.part_phases[mine_part as usize].phase_for_note(note.beat);
                let mine_translation = mine_ns
                    .note_display_metrics
                    .part_uv_translation_for_quantization(
                        mine_part,
                        note.beat,
                        note.quantization_idx,
                        false,
                    );
                let [mine_bindings, mine_bindings_after_gradient] =
                    mine_plan.map_or([None; 2], |plan| plan.mine_bindings(local_col));
                compose_flat_mine_layers(
                    flat_draws,
                    model_cache,
                    MineLayerRequest {
                        fast_note_rendering: request.fast_note_rendering,
                        layers: mine_layers,
                        bindings: mine_bindings,
                        bindings_after_gradient: mine_bindings_after_gradient,
                        gradient_slot: fill_gradient_slot,
                        gradient_size_ratio: crate::style::MINE_CORE_SIZE_RATIO,
                        center,
                        mine_uv_phase,
                        mine_fill_phase,
                        elapsed_s: elapsed,
                        display_time_s: note_display_time,
                        current_beat,
                        uv_translation: mine_translation,
                        rotation_x_deg: note_rotation_x,
                        rotation_y_deg: note_rotation_y,
                        note_rotation_z_deg: note_rotation_z,
                        alpha: note_alpha,
                        glow_alpha,
                        note_z: crate::style::NOTE_Z,
                        world_z,
                        spline_zoom,
                        prefer_sprite: prefer_sprite_note_path,
                    },
                    &scale_mine_for_note,
                    sprite_source,
                );
                return;
            }

            let note_start = flat_draws.len();
            let row_flags = if uses_row_flags && note.note_type != NoteType::Fake {
                request.chart.tap_row_flags(note_index)
            } else {
                0
            };
            let Some(selected) = select_tap_layers(
                ns,
                layer_plan,
                column_plan,
                local_col,
                note.note_type,
                note.quantization_idx,
                row_flags,
            ) else {
                return;
            };
            let phase = notes.part_phases[selected.part as usize].phase_for_note(note.beat);
            let translation = ns
                .note_display_metrics
                .part_uv_translation_for_quantization(
                    selected.part,
                    note.beat,
                    note.quantization_idx,
                    false,
                );
            let tint = note
                .participant
                .map_or([1.0, 1.0, 1.0, note_alpha], |owner| {
                    routine_note_tint(owner, note_alpha)
                });
            match selected.layers {
                TapLayers::Layers(slots) => {
                    let bindings = selected.bindings;
                    let groups = bindings.map(|binding| binding.groups);
                    let plain_pose = can_use_plain_model_notes
                        && note_rotation_x == 0.0
                        && note_rotation_y == 0.0
                        && note_rotation_z.to_bits() == 0
                        && tint == [1.0; 4]
                        && glow_alpha == 0.0;
                    compose_flat_note_layers(
                        flat_draws,
                        slots,
                        groups,
                        |index, slot, flat_draws| {
                            let slot_index = bindings.and_then(|binding| binding.slot(index));
                            if plain_pose
                                && let Some(binding) = slot_index
                                && compose_plain_model_note(
                                    flat_draws,
                                    model_cache,
                                    slot,
                                    binding,
                                    center,
                                    note_scale,
                                    phase,
                                    translation,
                                    elapsed,
                                    crate::style::NOTE_Z,
                                    world_z,
                                )
                            {
                                return;
                            }
                            compose_flat_noteskin_layer(
                                flat_draws,
                                model_cache,
                                slot,
                                slot_index,
                                center,
                                spline_zoom,
                                note_scale,
                                phase,
                                translation,
                                elapsed,
                                current_beat,
                                note_rotation_x,
                                note_rotation_y,
                                note_rotation_y,
                                note_rotation_z,
                                tint,
                                glow_alpha,
                                crate::style::NOTE_Z,
                                world_z,
                                prefer_sprite_note_path,
                                sprite_source,
                            );
                        },
                    );
                }
                TapLayers::HeadSlot(slot) => {
                    compose_flat_single_slot(
                        flat_draws,
                        model_cache,
                        slot,
                        selected.slot_index,
                        center,
                        spline_zoom,
                        note_scale,
                        phase,
                        translation,
                        elapsed,
                        current_beat,
                        note_rotation_x,
                        note_rotation_y,
                        note_rotation_y,
                        note_rotation_z,
                        tint,
                        glow_alpha,
                        crate::style::NOTE_Z,
                        world_z,
                        prefer_sprite_note_path,
                        sprite_source,
                    );
                }
                TapLayers::Slot(note_slot) => {
                    let uv =
                        model_cache
                            .note_animation
                            .note_uv(note_slot, phase, elapsed, translation);
                    let size = scale_sprite_to_arrow(note_slot.size(), target_arrow_px);
                    let (draw, slot_index) = model_cache.sample_slot(
                        note_slot,
                        selected.slot_index,
                        elapsed,
                        current_beat,
                    );
                    let draw = song_lua_note_model_draw(draw, [note_rotation_x, note_rotation_y]);
                    let rotation = -note_slot.sprite_def().rotation_deg as f32;
                    compose_flat_note_layer(
                        flat_draws,
                        model_cache,
                        NoteLayerRequest {
                            slot: note_slot,
                            slot_index,
                            slot_pose_is_unmodified: [note_rotation_x, note_rotation_y] == [0.0; 2],
                            draw: deadsync_noteskin::ModelDrawState {
                                texture_seconds: if note_slot.actor_frame_child() {
                                    draw.texture_seconds
                                } else {
                                    note_slot.model_seconds_from_phase(phase)
                                },
                                ..draw
                            },
                            model_center: center,
                            sprite_center: center,
                            size,
                            uv,
                            rotation_y_deg: note_rotation_y,
                            model_rotation_z_deg: rotation + note_rotation_z,
                            sprite_rotation_z_deg: rotation + note_rotation_z,
                            tint,
                            glow_alpha,
                            blend: BlendMode::Alpha,
                            z: crate::style::NOTE_Z,
                            world_z,
                            spline_zoom,
                            prefer_sprite: prefer_sprite_note_path,
                        },
                        sprite_source,
                    );
                }
            }
            // Depth is shared by a note's own materials, not by nearby notes.
            if !request.fast_note_rendering {
                isolate_note_depth(&mut flat_draws[note_start..]);
            }
        };

        // Select once per lane so the note loop only needs the live Y position.
        if splines.is_none()
            && lane_hides.is_none()
            && appearance_cache.identity
            && visual.attenuate_y == 0.0
            && visual.beat_y == 0.0
            && visual.roll == 0.0
            && visual.twirl == 0.0
            && transform_cache.note_z_rotation_is_identity()
            && let (Some(center_x), Some(world_z), Some((effect_zoom, spline_zoom))) =
                (static_center_x, static_world_z, static_zoom)
        {
            let world_z = world_z + 0.0;
            let rotation = [
                transform_cache.confusion_rotation_x_deg + 0.0,
                transform_cache.confusion_rotation_y_deg + 0.0,
                prepared.column_rotations_deg[local_col] + 0.0,
            ];
            travel.visit_note_heads(
                &request.chart,
                col,
                local_col,
                visible_note_bounds[local_col],
                note_is_visible,
                |note_index, note, adjusted_travel| {
                    if prepared.draw_range.contains(adjusted_travel) {
                        // Match the generic path's addition of the zero Y effects.
                        let y = direction.fma(adjusted_travel, receptor_y) + lane_offset + 0.0;
                        draw_note(
                            note_index,
                            note,
                            NoteHeadPose {
                                center: [center_x, y],
                                world_z,
                                effect_zoom,
                                spline_zoom,
                                rotation,
                                alpha: 1.0,
                                glow_alpha: 0.0,
                            },
                        );
                    }
                },
            );
        } else {
            travel.visit_note_heads(
                &request.chart,
                col,
                local_col,
                visible_note_bounds[local_col],
                note_is_visible,
                |note_index, note, adjusted_travel| {
                    if prepared.draw_range.contains(adjusted_travel)
                        && let Some(pose) = sample_pose(note.beat, adjusted_travel)
                    {
                        draw_note(note_index, note, pose);
                    }
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_flat_noteskin_layer<S, F>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    slot: &S,
    slot_index: Option<SlotCacheIndex>,
    center: [f32; 2],
    spline_zoom: [f32; 3],
    scale: f32,
    phase: f32,
    translation: [f32; 2],
    elapsed: f32,
    current_beat: f32,
    rotation_x_deg: f32,
    rotation_y_deg: f32,
    face_rotation_y_deg: f32,
    rotation_z_deg: f32,
    tint_scale: [f32; 4],
    glow_alpha: f32,
    z: i16,
    world_z: f32,
    prefer_sprite: bool,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let (draw, slot_index) = model_cache.sample_slot(slot, slot_index, elapsed, current_beat);
    let draw = song_lua_note_model_draw(draw, [rotation_x_deg, rotation_y_deg]);
    if !draw.visible {
        return;
    }
    let (base_size, is_model) = model_cache.note_layer_geometry(slot, slot_index);
    let Some(size) = scaled_note_layer_size(base_size, scale, draw) else {
        return;
    };
    let uv = model_cache.note_animation.note_uv(slot, phase, elapsed, translation);
    let local_offset = [draw.pos[0] * scale, draw.pos[1] * scale];
    let rotation_sin_cos = slot.base_rot_sin_cos();
    let blend = if draw.blend_add {
        BlendMode::Add
    } else {
        BlendMode::Alpha
    };
    let tint = [
        draw.tint[0] * tint_scale[0],
        draw.tint[1] * tint_scale[1],
        draw.tint[2] * tint_scale[2],
        draw.tint[3] * tint_scale[3],
    ];
    let rotation = -slot.sprite_def().rotation_deg as f32;
    compose_flat_note_layer(
        draws,
        model_cache,
        NoteLayerRequest {
            slot,
            slot_index,
            slot_pose_is_unmodified: [rotation_x_deg, rotation_y_deg] == [0.0; 2],
            draw: deadsync_noteskin::ModelDrawState {
                texture_seconds: if slot.actor_frame_child() {
                    draw.texture_seconds
                } else {
                    slot.model_seconds_from_phase(phase)
                },
                ..draw
            },
            model_center: model_center(is_model, center, local_offset, rotation_sin_cos),
            sprite_center: offset_center(center, local_offset, rotation_sin_cos),
            size,
            uv,
            rotation_y_deg: face_rotation_y_deg,
            model_rotation_z_deg: rotation + rotation_z_deg,
            sprite_rotation_z_deg: draw.rot[2] + rotation + rotation_z_deg,
            tint,
            glow_alpha,
            blend,
            z,
            world_z,
            spline_zoom,
            prefer_sprite,
        },
        sprite_source,
    );
}

#[allow(clippy::too_many_arguments)]
fn compose_flat_single_slot<S, F>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    slot: &S,
    slot_index: Option<SlotCacheIndex>,
    center: [f32; 2],
    spline_zoom: [f32; 3],
    scale: f32,
    phase: f32,
    translation: [f32; 2],
    elapsed: f32,
    current_beat: f32,
    rotation_x_deg: f32,
    rotation_y_deg: f32,
    face_rotation_y_deg: f32,
    rotation_z_deg: f32,
    tint: [f32; 4],
    glow_alpha: f32,
    z: i16,
    world_z: f32,
    prefer_sprite: bool,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    let uv = model_cache.note_animation.note_uv(slot, phase, elapsed, translation);
    let (draw, slot_index) = model_cache.sample_slot(slot, slot_index, elapsed, current_beat);
    let (base_size, _) = model_cache.note_layer_geometry(slot, slot_index);
    let size = base_size.map(|size| size * scale);
    let draw = song_lua_note_model_draw(draw, [rotation_x_deg, rotation_y_deg]);
    let rotation = -slot.sprite_def().rotation_deg as f32;
    compose_flat_note_layer(
        draws,
        model_cache,
        NoteLayerRequest {
            slot,
            slot_index,
            slot_pose_is_unmodified: [rotation_x_deg, rotation_y_deg] == [0.0; 2],
            draw: deadsync_noteskin::ModelDrawState {
                texture_seconds: if slot.actor_frame_child() {
                    draw.texture_seconds
                } else {
                    slot.model_seconds_from_phase(phase)
                },
                ..draw
            },
            model_center: center,
            sprite_center: center,
            size,
            uv,
            rotation_y_deg: face_rotation_y_deg,
            model_rotation_z_deg: rotation + rotation_z_deg,
            sprite_rotation_z_deg: rotation + rotation_z_deg,
            tint,
            glow_alpha,
            blend: BlendMode::Alpha,
            z,
            world_z,
            spline_zoom,
            prefer_sprite,
        },
        sprite_source,
    );
}

#[inline(always)]
fn model_center(
    is_model: bool,
    center: [f32; 2],
    local_offset: [f32; 2],
    rotation_sin_cos: [f32; 2],
) -> [f32; 2] {
    if !is_model {
        return center;
    }
    let offset = rotated_model_note_offset(local_offset, rotation_sin_cos);
    [center[0] + offset[0], center[1] + offset[1]]
}

#[inline(always)]
const fn note_alpha_params(appearance: &AppearanceEffects, local_col: usize) -> NoteAlphaParams {
    NoteAlphaParams {
        hidden: appearance.hidden,
        hidden_offset: appearance.hidden_offset,
        sudden: appearance.sudden,
        sudden_offset: appearance.sudden_offset,
        stealth: appearance.stealth,
        stealth_col: appearance.stealth_cols[local_col],
        stealth_type: appearance.stealth_type,
        stealth_past_receptors: appearance.stealth_past_receptors,
        blink: appearance.blink,
        random_vanish: appearance.random_vanish,
    }
}

#[derive(Clone, Copy)]
struct DynamicSuddenParams<'a> {
    timing: &'a TimingData,
    music_time_s: f32,
    current_beat: f32,
    scroll_speed: ScrollSpeedSetting,
    reference_bpm: f32,
    music_rate: f32,
    total_y_distance: f32,
    mini: f32,
}

/// Dynamic Sudden v0.3 algorithm adapted from
/// <https://github.com/telperion/ITGmania-modules>.
///
/// Copyright (c) 2024 Telperion. Permission to use, copy, modify, and/or
/// distribute this software for any purpose with or without fee is granted,
/// provided that the copyright and permission notice appear in all copies.
/// The software is provided "as is", without warranty of any kind.
fn dynamic_sudden_offset(params: DynamicSuddenParams<'_>) -> Option<f32> {
    let rate = params.music_rate;
    let display_bpm = params.reference_bpm * rate;
    if !rate.is_finite()
        || rate <= 0.0
        || !display_bpm.is_finite()
        || display_bpm <= 0.0
        || !params.total_y_distance.is_finite()
        || params.total_y_distance <= 0.0
    {
        return None;
    }
    let speed_multiplier = match params.scroll_speed {
        ScrollSpeedSetting::XMod(multiplier) => multiplier,
        ScrollSpeedSetting::MMod(target_bpm) => target_bpm / display_bpm,
        ScrollSpeedSetting::CMod(_) => return None,
    };
    let mini_zoom = params.mini.fma(-0.5, 1.0);
    let arrow_height = ScrollSpeedSetting::ARROW_SPACING * speed_multiplier * mini_zoom;
    if !arrow_height.is_finite() || arrow_height <= 0.0 {
        return None;
    }

    let effective_time_s = params.total_y_distance / arrow_height * (60.0 / display_bpm);
    let horizon_beat = params
        .timing
        .get_beat_for_time(params.music_time_s + effective_time_s);
    let vertical_in_centerline_units =
        (horizon_beat - params.current_beat) * (arrow_height / 160.0) * rate;
    (vertical_in_centerline_units.is_finite() && vertical_in_centerline_units >= 0.0)
        .then_some(vertical_in_centerline_units - 1.0)
}

fn resolved_appearance<S>(
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
) -> AppearanceEffects {
    let mut appearance = request.visual.appearance;
    if !request.visual.dynamic_sudden {
        return appearance;
    }
    if matches!(prepared.scroll_speed, ScrollSpeedSetting::CMod(_)) {
        appearance.sudden = 0.0;
        return appearance;
    }
    let Some(timing) = request.chart.timing else {
        return appearance;
    };
    let receptor_y = if request.geometry.reverse_scroll {
        prepared.field.receptor_y_reverse
    } else {
        prepared.field.receptor_y_normal
    };
    let total_y_distance = if request.geometry.reverse_scroll {
        receptor_y
    } else {
        request.geometry.screen_height - receptor_y
    };
    if let Some(offset) = dynamic_sudden_offset(DynamicSuddenParams {
        timing,
        music_time_s: prepared.current_time_s,
        current_beat: prepared.current_beat,
        scroll_speed: prepared.scroll_speed,
        reference_bpm: request.chart.scroll_reference_bpm,
        music_rate: request.chart.music_rate,
        total_y_distance,
        mini: prepared.mini,
    }) {
        appearance.sudden_offset = offset;
    }
    appearance
}

#[inline(always)]
fn hold_body_needs_z_buffer(visual: &VisualEffects) -> bool {
    visual.z_buffer
        || visual_hold_body_needs_z_buffer(&VisualEffectParams {
            bumpy: visual.bumpy,
            parabola_z: visual.parabola_z,
            attenuate_z: visual.attenuate_z,
            beat_z: visual.beat_z,
            bounce_z: visual.bounce_z,
            digital_z: visual.digital_z,
            sawtooth_z: visual.sawtooth_z,
            square_z: visual.square_z,
            zigzag_z: visual.zigzag_z,
            twirl: visual.twirl,
            ..VisualEffectParams::default()
        })
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn hold_lane_frame(
    receptor_y: f32,
    target_arrow_px: f32,
    visual: &VisualEffects,
    lane: &PreparedLaneEffects,
) -> HoldLaneFrame {
    HoldLaneFrame {
        receptor_draw_y: receptor_y + lane.move_y + lane.tipsy_y,
        target_arrow_px: target_arrow_px
            * visual_arrow_effect_zoom_cached(0.0, &lane.transform, 1.0),
        static_body_position: None,
        use_legacy_sprites: !visual.z_buffer
            && visual.twirl == 0.0
            && visual.confusion_y == 0.0
            && lane.confusion_y_offset == 0.0
            && visual.shrink_linear == 0.0
            && visual.shrink_mult == 0.0
            && visual.parabola_x == 0.0
            && visual.attenuate_x == 0.0
            && visual.attenuate_y == 0.0
            && visual.beat == 0.0
            && visual.beat_y == 0.0
            && visual.xmode == 0.0
            && visual.parabola_z == 0.0
            && visual.attenuate_z == 0.0
            && visual.beat_z == 0.0
            && visual.bounce_z == 0.0
            && visual.digital_z == 0.0
            && visual.tornado_z == 0.0
            && visual.sawtooth_z == 0.0
            && visual.sawtooth == 0.0
            && visual.digital == 0.0
            && visual.zigzag == 0.0
            && visual.zigzag_z == 0.0
            && visual.square == 0.0
            && visual.square_z == 0.0
            && visual.drunk_z == 0.0
            && visual.tan_drunk == 0.0
            && visual.tan_drunk_z == 0.0
            && visual.bumpy_x == 0.0
            && visual.tan_bumpy_x == 0.0
            && visual.tan_bumpy == 0.0
            && visual_use_legacy_hold_sprites(
                lane.bumpy,
                visual.drunk,
                visual.tornado,
                visual.beat,
                visual.pulse_outer,
            ),
    }
}

#[cfg(test)]
mod hold_lane_frame_cache_tests {
    use super::*;

    #[test]
    fn travel_mods_select_hold_meshes_even_below_epsilon() {
        for (amount, axis) in [-2.5, 2.5, 0.000000025]
            .into_iter()
            .flat_map(|amount| (0..12).map(move |axis| (amount, axis)))
        {
            let visual = VisualEffects {
                xmode: if axis == 0 { amount } else { 0.0 },
                square: if axis == 1 { amount } else { 0.0 },
                square_z: if axis == 2 { amount } else { 0.0 },
                drunk_z: if axis == 3 { amount } else { 0.0 },
                tan_drunk: if axis == 4 { amount } else { 0.0 },
                tan_drunk_z: if axis == 5 { amount } else { 0.0 },
                bumpy_x: if axis == 6 { amount } else { 0.0 },
                tan_bumpy_x: if axis == 7 { amount } else { 0.0 },
                tan_bumpy: if axis == 8 { amount } else { 0.0 },
                beat: if axis == 9 { amount } else { 0.0 },
                beat_y: if axis == 10 { amount } else { 0.0 },
                beat_z: if axis == 11 { amount } else { 0.0 },
                ..VisualEffects::default()
            };
            let params = VisualEffectParams::default();
            let lane = PreparedLaneEffects::new(
                &params,
                lane_note_transform_cache(0.0, params),
                [0.0; 2],
                0.0,
            );
            let frame = hold_lane_frame(240.0, 64.0, &visual, &lane);
            assert!(!frame.use_legacy_sprites);
            assert_eq!(hold_body_needs_z_buffer(&visual), axis == 2 || axis == 11);
        }
    }

    #[test]
    fn prepared_lane_offset_preserves_hold_receptor_position() {
        let local_col = 3;
        let elapsed = 2.25;
        let mut visual = VisualEffects {
            tipsy: 0.75,
            ..VisualEffects::default()
        };
        visual.move_y_cols[local_col] = -0.2;
        let move_y_offset = crate::move_col_extra(&visual.move_y_cols, local_col);
        let tipsy_y_offset = crate::tipsy_y_extra(
            local_col,
            elapsed,
            visual.tipsy,
            visual.tipsy_offset,
            visual.tipsy_speed,
        );
        let effect_params = VisualEffectParams::default();
        let lane = PreparedLaneEffects::new(
            &effect_params,
            lane_note_transform_cache(0.0, effect_params),
            [tipsy_y_offset, move_y_offset],
            0.0,
        );
        let frame = hold_lane_frame(240.0, 64.0, &visual, &lane);

        assert_eq!(
            frame.receptor_draw_y.to_bits(),
            (240.0 + move_y_offset + tipsy_y_offset).to_bits(),
        );
    }
}

#[inline(always)]
fn calc_note_rotation_z(note_beat: f32, transform_cache: &LaneNoteTransformCache) -> f32 {
    visual_note_rotation_z_cached(note_beat, transform_cache)
}

fn resolve_field_camera<S>(
    cache: &mut NotefieldCameraCache,
    request: &NotefieldComposeRequest<'_, S>,
    prepared: &PreparedNotefield<'_, S>,
) -> Option<deadlib_math::Mat4> {
    let field = prepared.field;
    let center_y = f32::midpoint(field.receptor_y_normal, field.receptor_y_reverse);
    let perspective = request.visual.perspective;
    cache.set_wrapper(request.song_lua.wrapper);
    // The receptor midline follows the Player's Y; the layout Player sits at
    // the screen's vertical center.
    cache.set_vanish_center(request.song_lua.player_position.map(|position| {
        [
            position
                .x
                .map_or(field.playfield_center_x, |x| field.playfield_center_x + x - field.layout_center_x),
            center_y + position.y - 0.5 * request.geometry.screen_height,
        ]
    }));
    cache.resolve(
        request.geometry.screen_width,
        request.geometry.screen_height,
        field.playfield_center_x,
        center_y,
        perspective.tilt,
        perspective.skew,
        request.geometry.reverse_scroll,
    )
}

/// Cold `SongLua` proxy adapter. Ordinary gameplay keeps flat draws in their
/// compact stream; only an explicit field/player capture reconstructs actors.
/// Cold compatibility adapter for capture consumers that still require an
/// Actor tree. Ordinary notefield presentation must borrow `FlatDraws` directly.
#[must_use]
pub fn actor_from_flat_draw(draw: FlatDraw) -> Actor {
    match draw {
        FlatDraw::Sprite(sprite) => Actor::Sprite {
            align: [0.5, 0.5],
            offset: sprite.center,
            world_z: sprite.world_z,
            size: [SizeSpec::Px(sprite.size[0]), SizeSpec::Px(sprite.size[1])],
            source: sprite.source,
            tint: sprite.tint,
            vertex_color_encoding: sprite.vertex_color_encoding,
            glow: sprite.glow,
            z: sprite.z,
            cell: None,
            grid: None,
            uv_rect: Some(sprite.uv_rect),
            visible: true,
            flip_x: sprite.flip_x,
            flip_y: sprite.flip_y,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: sprite.fade[0],
            faderight: sprite.fade[1],
            fadetop: sprite.fade[2],
            fadebottom: sprite.fade[3],
            blend: sprite.blend,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: sprite.rot_x_deg,
            rot_y_deg: sprite.rot_y_deg,
            rot_z_deg: sprite.rot_z_deg,
            skew: [0.0, 0.0],
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        },
        FlatDraw::TexturedMesh(mesh) => match mesh.vertices {
            FlatMeshVertices::Shared(vertices) => Actor::TexturedMesh {
                environment: mesh.environment,
                align: [0.0, 0.0],
                offset: mesh.offset,
                world_z: mesh.world_z,
                size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
                local_transform: mesh.local_transform,
                texture: mesh.texture,
                tint: mesh.tint,
                vertex_color_encoding: mesh.vertex_color_encoding,
                glow: mesh.glow,
                vertices,
                geom_cache_key: mesh.geom_cache_key,
                uv_scale: mesh.uv_scale,
                uv_offset: mesh.uv_offset,
                uv_tex_shift: mesh.uv_tex_shift,
                depth_test: mesh.depth_test,
                depth_write: mesh.depth_write,
                depth_test_on_fail: mesh.depth_test_on_fail,
                clear_depth: mesh.clear_depth,
                clear_depth_after: mesh.clear_depth_after,
                cull_mode: deadlib_render_core::CullMode::None,
                visible: true,
                blend: mesh.blend,
                z: mesh.z,
            },
            FlatMeshVertices::Reusable(vertices) => Actor::ReusableTexturedMesh {
                environment: mesh.environment,
                align: [0.0, 0.0],
                offset: mesh.offset,
                world_z: mesh.world_z,
                size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
                local_transform: mesh.local_transform,
                texture: mesh.texture,
                tint: mesh.tint,
                vertex_color_encoding: mesh.vertex_color_encoding,
                glow: mesh.glow,
                vertices,
                geom_cache_key: mesh.geom_cache_key,
                uv_scale: mesh.uv_scale,
                uv_offset: mesh.uv_offset,
                uv_tex_shift: mesh.uv_tex_shift,
                depth_test: mesh.depth_test,
                depth_write: mesh.depth_write,
                depth_test_on_fail: mesh.depth_test_on_fail,
                clear_depth: mesh.clear_depth,
                clear_depth_after: mesh.clear_depth_after,
                cull_mode: deadlib_render_core::CullMode::None,
                visible: true,
                blend: mesh.blend,
                z: mesh.z,
            },
            FlatMeshVertices::Arena { .. } => {
                unreachable!("captured flat draws disable arena mesh handles")
            }
        },
        FlatDraw::PreparedU32(text) => prepared_text_actor(
            text.align,
            text.offset,
            text.color,
            text.font,
            TextContent::PreparedU32 {
                text: text.text,
                slot: text.slot,
            },
            text.align_text,
            text.z,
            text.scale,
            text.blend,
            text.shadow_len,
            text.shadow_color,
        ),
        FlatDraw::PreparedInline(text) => prepared_text_actor(
            text.align,
            text.offset,
            text.color,
            text.font,
            TextContent::FrameInline {
                text: text.text,
                slot: text.slot,
            },
            text.align_text,
            text.z,
            text.scale,
            text.blend,
            text.shadow_len,
            text.shadow_color,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn prepared_text_actor(
    align: [f32; 2],
    offset: [f32; 2],
    color: [f32; 4],
    font: &'static str,
    content: TextContent,
    align_text: TextAlign,
    z: i16,
    scale: [f32; 2],
    blend: BlendMode,
    shadow_len: [f32; 2],
    shadow_color: [f32; 4],
) -> Actor {
    Actor::Text {
        align,
        offset,
        local_transform: Matrix4::IDENTITY,
        color,
        stroke_color: None,
        glow: [1.0, 1.0, 1.0, 0.0],
        font,
        content,
        attributes: TextAttributes::default(),
        align_text,
        z,
        scale,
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
        blend,
        shadow_len,
        shadow_color,
        effect: EffectState::default(),
    }
}

fn finish_field_camera(
    actors: &mut Vec<Actor>,
    field_start: usize,
    field_content_start: usize,
    camera_pushed: bool,
) {
    if actors.len() == field_content_start {
        actors.truncate(field_start);
    } else if camera_pushed {
        actors.push(Actor::CameraPop);
    }
}

#[cfg(test)]
mod note_layer_tests {
    use super::*;
    use crate::note_animation::NoteFrameClock;
    use deadsync_noteskin::{ModelDrawState, ModelMesh, SpriteDefinition};
    use std::cell::Cell;
    use std::sync::Arc;

    struct TestSlot {
        def: SpriteDefinition,
        draw: ModelDrawState,
        model: Option<ModelMesh>,
        frame_samples: Cell<usize>,
        uv_samples: Cell<usize>,
    }

    impl NoteskinSlot for TestSlot {
        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }
        fn source_size(&self) -> [i32; 2] {
            [64, 64]
        }
        fn texture_key_shared(&self) -> Arc<str> {
            Arc::from("layer")
        }
        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }
        fn uv_uses_phase(&self) -> bool {
            false
        }
        fn base_rot_sin_cos(&self) -> [f32; 2] {
            [0.0, 1.0]
        }
        fn frame_index(&self, time: f32, beat: f32) -> usize {
            self.frame_samples.set(self.frame_samples.get() + 1);
            ((time + beat) * 4.0) as usize
        }
        fn frame_index_from_phase(&self, phase: f32) -> usize {
            self.frame_samples.set(self.frame_samples.get() + 1);
            (phase * 8.0) as usize
        }
        fn uv_for_frame_at(&self, frame: usize, elapsed: f32) -> [f32; 4] {
            self.uv_samples.set(self.uv_samples.get() + 1);
            [frame as f32 * 0.0625, elapsed / 12.0, 0.5, 0.75]
        }
        fn model_draw_at(&self, _time: f32, _beat: f32) -> ModelDrawState {
            self.draw
        }
        fn model_glow_with_draw(
            &self,
            _draw: ModelDrawState,
            _time: f32,
            _beat: f32,
            _alpha: f32,
        ) -> Option<[f32; 4]> {
            None
        }
        fn model_uv_params(&self, uv: [f32; 4]) -> ([f32; 2], [f32; 2], [f32; 2]) {
            ([uv[2] - uv[0], uv[3] - uv[1]], [uv[0], uv[1]], [0.0; 2])
        }
    }

    #[test]
    fn visible_note_samples_match_direct_uvs_and_expire_with_the_frame() {
        let make_slot = || TestSlot {
            def: SpriteDefinition::default(),
            draw: ModelDrawState::default(),
            model: None,
            frame_samples: Cell::new(0),
            uv_samples: Cell::new(0),
        };
        let slot = make_slot();
        let other_slot = make_slot();
        let mut cache = ModelMeshCache::default();
        cache.note_animation = crate::note_animation::NoteAnimationSamples::new();
        cache.begin_frame();
        let phase = NoteFrameClock::Phase(0.25);
        let other_phase = NoteFrameClock::Phase(0.5);
        let base_offset = Some([0.0, 0.0]);
        for clock in [phase, other_phase, phase, other_phase] {
            cache.note_animation.uv(&slot, clock, 3.0, base_offset);
        }
        assert_eq!(slot.uv_samples.get(), 2);
        cache.begin_frame();
        let cases = [
            (&slot, phase, 3.0, base_offset),
            (&slot, other_phase, 3.0, base_offset),
            (&slot, phase, 4.0, base_offset),
            (&slot, phase, 3.0, Some([0.125, -0.25])),
            (&slot, phase, 3.0, Some([-0.0, 0.0])),
            (&slot, phase, 3.0, None),
            (
                &slot,
                NoteFrameClock::Actor { seconds: 0.25, beat: 0.0 },
                3.0,
                None,
            ),
            (
                &slot,
                NoteFrameClock::Actor { seconds: 0.25, beat: 1.0 },
                3.0,
                None,
            ),
            (&other_slot, phase, 3.0, base_offset),
        ];
        for (slot, clock, elapsed, translation) in cases {
            let before = slot.uv_samples.get();
            let expected = clock.sample_uv(slot, elapsed, translation).map(f32::to_bits);
            for _ in 0..2 {
                let uv = cache.note_animation.uv(slot, clock, elapsed, translation);
                assert_eq!(uv.map(f32::to_bits), expected);
            }
            assert_eq!(slot.uv_samples.get(), before + 2);
            assert_eq!(slot.frame_samples.get(), before + 2);
        }
        cache.begin_frame();
        cache.note_animation.uv(&other_slot, phase, 3.0, base_offset);
        assert_eq!(other_slot.uv_samples.get(), 3);
    }

    #[test]
    fn note_layer_size_rejection_preserves_visible_draws() {
        for (visible, zoom, scale, emits) in [
            (true, [1.0, 0.5, 1.0], 0.75, true),
            (true, [0.0, 1.0, 1.0], 1.0, false),
            (true, [1.0, -1.0, 1.0], 1.0, false),
            (true, [f32::NAN, 1.0, 1.0], 1.0, false),
            (true, [1.0; 3], 0.0, false),
            (true, [1.0; 3], -0.5, true),
            (true, [1.0; 3], f32::EPSILON / 64.0, false),
            (true, [1.0; 3], f32::EPSILON / 32.0, true),
            (true, [1.0; 3], f32::NAN, false),
            (false, [1.0; 3], 1.0, false),
        ] {
            let slot = TestSlot {
                def: SpriteDefinition {
                    size: [64, 64],
                    mirror_h: true,
                    ..SpriteDefinition::default()
                },
                draw: ModelDrawState {
                    visible,
                    zoom,
                    pos: [2.0, -3.0, 0.0],
                    rot: [0.0, 0.0, 17.0],
                    tint: [0.25, 0.5, 0.75, 0.5],
                    blend_add: true,
                    ..ModelDrawState::default()
                },
                model: None,
                frame_samples: Cell::new(0),
                uv_samples: Cell::new(0),
            };
            let mut draws = Vec::new();
            compose_flat_noteskin_layer(
                &mut draws,
                &mut ModelMeshCache::default(),
                &slot,
                None,
                [120.0, 180.0],
                [1.0; 3],
                scale,
                0.25,
                [-0.125, 0.125],
                3.0,
                4.0,
                0.0,
                0.0,
                13.0,
                5.0,
                [1.0; 4],
                0.3,
                140,
                2.0,
                false,
                &|slot| SpriteSource::Texture(slot.texture_key_shared()),
            );
            assert_eq!(draws.len(), if emits { 2 } else { 0 });
            assert_eq!(slot.frame_samples.get(), usize::from(emits));
            assert_eq!(slot.uv_samples.get(), usize::from(emits));
            for (pass, draw) in draws.iter().enumerate() {
                let FlatDraw::Sprite(sprite) = draw else {
                    panic!("expected layer sprite")
                };
                assert_eq!(sprite.uv_rect, [0.0, 0.375, 0.375, 0.875]);
                assert_eq!(
                    sprite.tint,
                    if pass == 0 {
                        slot.draw.tint
                    } else {
                        [1.0, 1.0, 1.0, 0.0]
                    }
                );
                assert_eq!(
                    sprite.glow,
                    [1.0, 1.0, 1.0, if pass == 0 { 0.0 } else { 0.3 }]
                );
                assert_eq!(sprite.blend, BlendMode::Add);
                assert_eq!(
                    (sprite.rot_y_deg, sprite.rot_z_deg, sprite.world_z, sprite.z),
                    (13.0, 22.0, 2.0, 140)
                );
                // Presentation keeps positive dimensions and encodes signed
                // parent scale in UV flips, composed with the authored mirror.
                let signed_size = [
                    if sprite.flip_x ^ slot.def.mirror_h {
                        -sprite.size[0]
                    } else {
                        sprite.size[0]
                    },
                    if sprite.flip_y ^ slot.def.mirror_v {
                        -sprite.size[1]
                    } else {
                        sprite.size[1]
                    },
                ];
                assert!(sprite.size.into_iter().all(|size| size > 0.0));
                if scale.is_finite() {
                    assert_eq!(
                        sprite.center.map(f32::to_bits),
                        [120.0 + 2.0 * scale, 180.0 - 3.0 * scale].map(f32::to_bits)
                    );
                    assert_eq!(
                        signed_size.map(f32::to_bits),
                        [64.0 * scale * zoom[0], 64.0 * scale * zoom[1]].map(f32::to_bits)
                    );
                }
            }
        }
    }

    #[test]
    fn sprite_cutout_mesh_keeps_elapsed_uv_clock() {
        let slot = TestSlot {
            def: SpriteDefinition {
                size: [64; 2],
                ..SpriteDefinition::default()
            },
            draw: ModelDrawState::default(),
            model: Some(ModelMesh {
                material: None,
                bounds: [-32.0, -32.0, 0.0, 32.0, 32.0, 0.0],
                vertices: [[-32.0, 32.0, 0.0], [-32.0, -32.0, 0.0], [32.0, -32.0, 0.0]]
                    .map(|pos| deadsync_noteskin::ModelVertex {
                        normal: [0.0, 0.0, 1.0],
                        pos,
                        uv: [0.0; 2],
                        tex_matrix_scale: [1.0; 2],
                    })
                    .into(),
            }),
            frame_samples: Cell::new(0),
            uv_samples: Cell::new(0),
        };
        let mut cache = ModelMeshCache::with_capacity(1);
        assert!(cache.prewarm_slot(&slot));
        cache.seal();
        let mut draws = Vec::new();
        compose_flat_noteskin_layer(
            &mut draws,
            &mut cache,
            &slot,
            None,
            [120.0, 180.0],
            [1.0; 3],
            1.0,
            0.25,
            [0.5, 0.0],
            3.0,
            4.0,
            0.0,
            0.0,
            0.0,
            0.0,
            [1.0; 4],
            0.0,
            140,
            0.0,
            false,
            &|slot| SpriteSource::Texture(slot.texture_key_shared()),
        );
        let [FlatDraw::TexturedMesh(mesh)] = draws.as_slice() else {
            panic!("expected clipped mesh");
        };
        assert_eq!(mesh.uv_offset, [0.625, 0.25]);
        assert_eq!(mesh.uv_scale, [0.375, 0.5]);
        assert_eq!(slot.uv_samples.get(), 1);
        assert_eq!(cache.stats().saturated_misses, 0);
    }
}

#[cfg(test)]
mod camera_wrap_tests {
    use super::{actor_from_flat_draw, finish_field_camera, measure_cue_range_search_enabled};
    use deadlib_present::actors::{
        Actor, FlatDraw, FlatMeshVertices, FlatPreparedInline, FlatPreparedU32, FlatSprite,
        FlatTexturedMesh, InlineText, InlineU32Text, SizeSpec, SpriteSource, TextAlign,
        TextContent,
    };
    use deadlib_render_core::{BlendMode, TexturedMeshVertex};
    use deadsync_rules::scroll::ScrollSpeedSetting;
    use deadlib_math::Mat4;
    use std::sync::Arc;

    #[test]
    fn camera_finish_preserves_wrapped_order_and_removes_empty_wrapper() {
        let mut populated = vec![
            Actor::CameraPush {
                view_proj: Mat4::IDENTITY,
            },
            Actor::CameraPush {
                view_proj: Mat4::from_scale(deadlib_math::Vec3::splat(2.0)),
            },
        ];
        finish_field_camera(&mut populated, 0, 1, true);
        assert!(matches!(populated.first(), Some(Actor::CameraPush { .. })));
        assert!(matches!(populated.get(1), Some(Actor::CameraPush { .. })));
        assert!(matches!(populated.last(), Some(Actor::CameraPop)));

        let mut empty = vec![Actor::CameraPush {
            view_proj: Mat4::IDENTITY,
        }];
        finish_field_camera(&mut empty, 0, 1, true);
        assert!(empty.is_empty());
    }

    #[test]
    fn capture_materializes_flat_tail_inside_field_camera() {
        let mut actors = vec![Actor::CameraPush {
            view_proj: Mat4::IDENTITY,
        }];
        actors.push(actor_from_flat_draw(FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::RageVColor,
            center: [12.0, 34.0],
            world_z: 5.0,
            size: [64.0, 48.0],
            source: SpriteSource::static_texture("capture-note"),
            tint: [0.8, 0.7, 0.6, 0.5],
            glow: [1.0, 1.0, 1.0, 0.25],
            uv_rect: [0.1, 0.2, 0.8, 0.9],
            flip_x: true,
            flip_y: false,
            fade: [0.1, 0.2, 0.3, 0.4],
            blend: BlendMode::Add,
            rot_x_deg: 0.0,
            rot_y_deg: 11.0,
            rot_z_deg: 22.0,
            z: 140,
        })));
        finish_field_camera(&mut actors, 0, 1, true);

        assert_eq!(actors.len(), 3);
        let Actor::Sprite {
            align,
            offset,
            world_z,
            size,
            tint,
            vertex_color_encoding,
            glow,
            uv_rect,
            flip_x,
            fadeleft,
            faderight,
            fadetop,
            fadebottom,
            blend,
            rot_y_deg,
            rot_z_deg,
            z,
            ..
        } = &actors[1]
        else {
            panic!("capture tail should materialize the resolved sprite");
        };
        assert_eq!(*align, [0.5, 0.5]);
        assert_eq!(*offset, [12.0, 34.0]);
        assert_eq!(*world_z, 5.0);
        assert!(matches!(size, [SizeSpec::Px(64.0), SizeSpec::Px(48.0)]));
        assert_eq!(*tint, [0.8, 0.7, 0.6, 0.5]);
        assert_eq!(
            *vertex_color_encoding,
            deadlib_present::actors::VertexColorEncoding::RageVColor
        );
        assert_eq!(*glow, [1.0, 1.0, 1.0, 0.25]);
        assert_eq!(*uv_rect, Some([0.1, 0.2, 0.8, 0.9]));
        assert!(*flip_x);
        assert_eq!(
            [*fadeleft, *faderight, *fadetop, *fadebottom],
            [0.1, 0.2, 0.3, 0.4]
        );
        assert_eq!(*blend, BlendMode::Add);
        assert_eq!(*rot_y_deg, 11.0);
        assert_eq!(*rot_z_deg, 22.0);
        assert_eq!(*z, 140);
        assert!(matches!(actors[2], Actor::CameraPop));
    }

    #[test]
    fn capture_preserves_reusable_hold_mesh_storage() {
        let vertices = Arc::new(vec![TexturedMeshVertex::default(); 6]);
        let actor = actor_from_flat_draw(FlatDraw::TexturedMesh(FlatTexturedMesh {
            vertex_color_encoding: deadlib_present::actors::VertexColorEncoding::RageVColor,
            environment: Some(deadlib_present::actors::MeshEnvironment::sphere_map(
                None,
                deadlib_present::actors::MeshSphereMap {
                    camera: None,
                    transform: Mat4::from_rotation_y(0.5),
                    additive_texture: Some(Arc::from("reflection")),
                    additive_uv: [0.0, 0.0, 1.0, 1.0],
                },
            )),
            offset: [12.0, 34.0],
            world_z: 5.0,
            local_transform: Mat4::IDENTITY,
            direct_affine_placement: true,
            texture: "capture-hold".into(),
            tint: [0.8, 0.7, 0.6, 0.5],
            glow: [1.0, 1.0, 1.0, 0.25],
            vertices: FlatMeshVertices::Reusable(Arc::clone(&vertices)),
            geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            uv_tex_shift: [0.0; 2],
            depth_test: true,
            depth_write: true,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            blend: BlendMode::Alpha,
            z: 140,
        }));

        let Actor::ReusableTexturedMesh {
            vertices: captured,
            environment,
            depth_test,
            vertex_color_encoding,
            ..
        } = actor
        else {
            panic!("hold capture should retain reusable mesh ownership");
        };
        assert!(depth_test);
        assert_eq!(
            vertex_color_encoding,
            deadlib_present::actors::VertexColorEncoding::RageVColor
        );
        assert_eq!(
            environment
                .expect("capture must preserve material")
                .sphere
                .as_deref()
                .expect("capture must preserve sphere map")
                .additive_texture
                .as_deref(),
            Some("reflection")
        );
        assert!(Arc::ptr_eq(&captured, &vertices));
    }

    #[test]
    fn capture_materializes_prepared_numeric_text() {
        let actor = actor_from_flat_draw(FlatDraw::PreparedU32(FlatPreparedU32 {
            align: [0.5, 0.5],
            offset: [320.0, 265.0],
            color: [0.2, 0.4, 0.8, 0.9],
            font: "combo-font",
            text: InlineU32Text::new(1_234),
            slot: 3,
            align_text: TextAlign::Center,
            z: 90,
            scale: [0.75, 0.75],
            blend: BlendMode::Alpha,
            shadow_len: [1.0, -1.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
        }));

        let Actor::Text {
            align,
            offset,
            color,
            font,
            content,
            align_text,
            z,
            scale,
            shadow_len,
            ..
        } = actor
        else {
            panic!("combo capture should materialize prepared text");
        };
        assert_eq!(align, [0.5, 0.5]);
        assert_eq!(offset, [320.0, 265.0]);
        assert_eq!(color, [0.2, 0.4, 0.8, 0.9]);
        assert_eq!(font, "combo-font");
        assert_eq!(content.as_str(), "1234");
        assert_eq!(align_text, TextAlign::Center);
        assert_eq!(z, 90);
        assert_eq!(scale, [0.75, 0.75]);
        assert_eq!(shadow_len, [1.0, -1.0]);
    }

    #[test]
    fn capture_materializes_prepared_inline_text() {
        let value = InlineText::copy_from("12/34").expect("test HUD value fits inline");
        let actor = actor_from_flat_draw(FlatDraw::PreparedInline(FlatPreparedInline {
            align: [0.0, 0.5],
            offset: [317.0, 200.0],
            color: [0.5, 0.5, 0.5, 0.8],
            font: "hud-font",
            text: value,
            slot: 11,
            align_text: TextAlign::Center,
            z: 85,
            scale: [0.4, 0.4],
            blend: BlendMode::Alpha,
            shadow_len: [1.0, -1.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
        }));

        let Actor::Text {
            align,
            offset,
            color,
            font,
            content,
            align_text,
            z,
            scale,
            shadow_len,
            ..
        } = actor
        else {
            panic!("HUD capture should materialize prepared inline text");
        };
        assert_eq!(align, [0.0, 0.5]);
        assert_eq!(offset, [317.0, 200.0]);
        assert_eq!(color, [0.5, 0.5, 0.5, 0.8]);
        assert_eq!(font, "hud-font");
        assert!(matches!(
            &content,
            TextContent::FrameInline { slot: 11, .. }
        ));
        assert_eq!(content.as_str(), "12/34");
        assert_eq!(align_text, TextAlign::Center);
        assert_eq!(z, 85);
        assert_eq!(scale, [0.4, 0.4]);
        assert_eq!(shadow_len, [1.0, -1.0]);
    }

    #[test]
    fn cue_range_search_only_runs_for_invertible_beat_scroll() {
        for speed in [
            ScrollSpeedSetting::XMod(1.0),
            ScrollSpeedSetting::MMod(600.0),
        ] {
            assert!(measure_cue_range_search_enabled(true, speed, true));
            assert!(!measure_cue_range_search_enabled(false, speed, true));
            assert!(!measure_cue_range_search_enabled(true, speed, false));
        }
        assert!(!measure_cue_range_search_enabled(
            true,
            ScrollSpeedSetting::CMod(600.0),
            true,
        ));
    }
}

#[cfg(test)]
mod dynamic_sudden_tests {
    use super::{DynamicSuddenParams, dynamic_sudden_offset};
    use deadsync_rules::scroll::ScrollSpeedSetting;
    use deadsync_rules::timing::{TimingData, TimingSegments};

    fn timing(bpm: f32) -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, bpm)],
                ..TimingSegments::default()
            },
            &[],
        )
    }

    fn params(timing: &TimingData, scroll_speed: ScrollSpeedSetting) -> DynamicSuddenParams<'_> {
        DynamicSuddenParams {
            timing,
            music_time_s: 0.0,
            current_beat: 0.0,
            scroll_speed,
            reference_bpm: 120.0,
            music_rate: 1.0,
            total_y_distance: 368.0,
            mini: 0.0,
        }
    }

    #[test]
    fn dynamic_sudden_places_the_max_bpm_horizon_at_the_screen_edge() {
        let timing = timing(120.0);
        let offset = dynamic_sudden_offset(params(&timing, ScrollSpeedSetting::XMod(1.0)))
            .expect("XMod supports Dynamic Sudden");

        assert!((offset - 1.3).abs() <= 0.000_1, "offset={offset}");
    }

    #[test]
    fn dynamic_sudden_keeps_its_real_time_horizon_across_music_rates() {
        let timing = timing(120.0);
        let mut rated = params(&timing, ScrollSpeedSetting::XMod(1.0));
        rated.music_rate = 1.5;
        let offset = dynamic_sudden_offset(rated).expect("XMod supports Dynamic Sudden");

        assert!((offset - 1.3).abs() <= 0.000_1, "offset={offset}");
    }

    #[test]
    fn dynamic_sudden_supports_mmod_and_mini() {
        let timing = timing(120.0);
        let mut mmod = params(&timing, ScrollSpeedSetting::MMod(240.0));
        mmod.mini = 0.5;
        let offset = dynamic_sudden_offset(mmod).expect("MMod supports Dynamic Sudden");

        assert!((offset - 1.3).abs() <= 0.000_1, "offset={offset}");
    }

    #[test]
    fn dynamic_sudden_is_disabled_for_cmod() {
        let timing = timing(120.0);
        assert!(dynamic_sudden_offset(params(&timing, ScrollSpeedSetting::CMod(600.0))).is_none());
    }
}


// Ownership is independent of pad position: Routine partners may cross sides.
fn routine_note_tint(owner: u8, alpha: f32) -> [f32; 4] {
    if owner == 0 {
        [0.45, 0.75, 1.0, alpha]
    } else {
        [1.0, 0.5, 0.65, alpha]
    }
}
