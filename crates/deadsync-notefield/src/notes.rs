use crate::compose::NotefieldChartView;
use crate::draw_list::push_draw;
use crate::holds::song_time_ns_delta_seconds;
use crate::measure_lines::{beat_scroll_travel, edit_beat_scroll_travel};
use crate::transforms::{
    AccelYCache, AccelYParams, accel_y_cache, accel_y_is_identity, apply_accel_y_cached,
    apply_accel_y_with_peak_cached, move_col_extra, tipsy_y_extra,
};
use crate::note_animation::NoteFrameClock;
use crate::note_layers::{CachedLayerSlice, model_layer_group_end};
use crate::noteskin_model::SlotCacheIndex;
use crate::{
    ModelMeshCache, itg_actor_glow_alpha, model_tint, push_cached_model_draw,
    song_lua_note_model_draw,
};
use deadlib_math::Fma;
use deadlib_present::actors::{FlatDraw, FlatSprite, SpriteSource};
use deadlib_render_core::BlendMode;
use deadsync_core::input::MAX_COLS;
use deadsync_core::song_time::{SongTimeNs, song_time_ns_invalid};
use deadsync_core::timing::{beat_to_note_row, note_row_to_beat};
use deadsync_gameplay::ChartNoteIndex;
use deadsync_noteskin::{ModelDrawState, NoteskinSlot};
use deadsync_rules::note::{MineResult, Note, NoteCountStat};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::{BeatTimeCache, TimingData};
/// Canonical inputs for one complete noteskin layer, including its diffuse and
/// white ITG Actor glow passes.
pub(crate) struct NoteLayerRequest<'a, S> {
    pub slot: &'a S,
    pub slot_index: Option<SlotCacheIndex>,
    /// The sampled slot pose is intact, apart from the material clock.
    pub slot_pose_is_unmodified: bool,
    pub draw: ModelDrawState,
    pub model_center: [f32; 2],
    pub sprite_center: [f32; 2],
    pub size: [f32; 2],
    pub spline_zoom: [f32; 3],
    pub uv: [f32; 4],
    pub rotation_y_deg: f32,
    pub model_rotation_z_deg: f32,
    pub sprite_rotation_z_deg: f32,
    pub tint: [f32; 4],
    pub glow_alpha: f32,
    pub blend: BlendMode,
    pub z: i16,
    pub world_z: f32,
    pub prefer_sprite: bool,
}

/// Renderer-neutral inputs for one mine's authored layers and optional fallback gradient.
/// Slot lookup and size calculation remain owned by the concrete theme adapter.
pub(crate) struct MineLayerRequest<'a, S> {
    pub fast_note_rendering: bool,
    pub layers: &'a [S],
    pub bindings: Option<CachedLayerSlice<'a>>,
    pub bindings_after_gradient: Option<CachedLayerSlice<'a>>,
    pub gradient_slot: Option<&'a S>,
    pub gradient_size_ratio: f32,
    pub center: [f32; 2],
    pub mine_uv_phase: f32,
    pub mine_fill_phase: f32,
    pub elapsed_s: f32,
    pub display_time_s: f32,
    pub current_beat: f32,
    pub uv_translation: [f32; 2],
    pub rotation_x_deg: f32,
    pub rotation_y_deg: f32,
    pub note_rotation_z_deg: f32,
    pub alpha: f32,
    pub glow_alpha: f32,
    pub note_z: i16,
    pub world_z: f32,
    pub spline_zoom: [f32; 3],
    pub prefer_sprite: bool,
}

#[inline(always)]
fn flat_sprite<S: NoteskinSlot>(
    slot: &S,
    request: &NoteLayerRequest<'_, S>,
    source: SpriteSource,
) -> FlatDraw {
    let [scale_x, scale_y, _] = request.spline_zoom;
    let size = [request.size[0] * scale_x, request.size[1] * scale_y];
    FlatDraw::Sprite(FlatSprite {
        vertex_color_encoding: Default::default(),
        center: request.sprite_center,
        world_z: request.world_z,
        size: size.map(f32::abs),
        source,
        tint: request.tint,
        glow: [1.0, 1.0, 1.0, 0.0],
        uv_rect: request.uv,
        flip_x: slot.sprite_def().mirror_h ^ (size[0] < 0.0),
        flip_y: slot.sprite_def().mirror_v ^ (size[1] < 0.0),
        fade: request.draw.fade,
        blend: request.blend,
        rot_x_deg: request.draw.rot[0],
        rot_y_deg: request.rotation_y_deg,
        rot_z_deg: request.sprite_rotation_z_deg,
        z: request.z,
    })
}

/// Writes one pre-resolved tap, mine, or hold-head layer into the narrow flat
/// presentation stream.
pub(crate) fn compose_flat_note_layer<S, F>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    mut request: NoteLayerRequest<'_, S>,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    // Only the diffuse mesh reads the draw's zoom, so it can be scaled in place.
    for (zoom, spline) in request.draw.zoom.iter_mut().zip(request.spline_zoom) {
        *zoom *= spline;
    }
    if request.prefer_sprite
        || !push_cached_model_draw(
            draws,
            request.slot,
            request.draw,
            request.model_center,
            request.size,
            request.uv,
            request.model_rotation_z_deg,
            request.tint,
            request.blend,
            request.z,
            request.world_z,
            model_cache,
            request.slot_index,
            request.slot_pose_is_unmodified && request.spline_zoom == [1.0; 3],
        )
    {
        let source = sprite_source(request.slot);
        push_draw(draws, || flat_sprite(request.slot, &request, source));
    }

    let glow_alpha = itg_actor_glow_alpha(request.glow_alpha);
    if glow_alpha <= f32::EPSILON {
        return;
    }
    let glow = [1.0, 1.0, 1.0, glow_alpha];
    let glow_blend = if request.draw.blend_add {
        BlendMode::Add
    } else {
        BlendMode::Alpha
    };
    if let Some(FlatDraw::TexturedMesh(mesh)) = draws.last() {
        let mut mesh = mesh.clone();
        mesh.tint = model_tint([1.0, 1.0, 1.0, 0.0], request.draw);
        mesh.glow = glow;
        push_draw(draws, || FlatDraw::TexturedMesh(mesh));
    } else if let Some(FlatDraw::Sprite(sprite)) = draws.last() {
        let mut sprite = sprite.clone();
        sprite.tint = [1.0, 1.0, 1.0, 0.0];
        sprite.glow = glow;
        sprite.blend = glow_blend;
        push_draw(draws, || FlatDraw::Sprite(sprite));
    } else {
        unreachable!("note layer always emits a mesh or sprite above");
    }
}

/// Appends authored actors in order, collecting each Model's diffuse passes
/// before its glow passes while keeping adjacent actor boundaries intact.
pub(crate) fn compose_flat_note_layers<S: NoteskinSlot>(
    draws: &mut Vec<FlatDraw>,
    slots: &[S],
    group_ends: Option<&[usize]>,
    mut compose: impl FnMut(usize, &S, &mut Vec<FlatDraw>),
) {
    if group_ends == Some(&[]) {
        for (index, slot) in slots.iter().enumerate() {
            compose(index, slot, draws);
        }
        return;
    }
    let mut emit_group = |start, end, draws: &mut Vec<FlatDraw>| {
        let draw_start = draws.len();
        for (index, slot) in slots[start..end].iter().enumerate() {
            compose(start + index, slot, draws);
        }
        if end - start > 1 {
            partition_model_diffuse_before_glow(&mut draws[draw_start..]);
        }
    };
    let mut start = 0;
    if let Some(ends) = group_ends {
        for &end in ends {
            emit_group(start, end, draws);
            start = end;
        }
        return;
    }
    while start < slots.len() {
        let end = model_layer_group_end(slots, start);
        emit_group(start, end, draws);
        start = end;
    }
}

/// Model::DrawPrimitives draws every material's diffuse pass, then every glow
/// pass. Stable in-place partitioning keeps mesh order without allocating a
/// per-note draw buffer, and never moves a pass across another actor boundary.
fn partition_model_diffuse_before_glow(draws: &mut [FlatDraw]) -> usize {
    if draws.len() < 2 {
        return usize::from(draws.first().is_some_and(|draw| match draw {
            FlatDraw::TexturedMesh(mesh) => !(mesh.tint[3] <= 0.0 && mesh.glow[3] > 0.0),
            FlatDraw::Sprite(sprite) => !(sprite.tint[3] <= 0.0 && sprite.glow[3] > 0.0),
            _ => true,
        }));
    }
    let middle = draws.len() / 2;
    let (left, right) = draws.split_at_mut(middle);
    let left_diffuse = partition_model_diffuse_before_glow(left);
    let right_diffuse = partition_model_diffuse_before_glow(right);
    draws[left_diffuse..middle + right_diffuse].rotate_left(middle - left_diffuse);
    left_diffuse + right_diffuse
}

/// Appends every authored mine layer in order, substituting a gradient only
/// for the legacy texture fallback's first layer.
pub(crate) fn compose_flat_mine_layers<S, F, Z>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    request: MineLayerRequest<'_, S>,
    size_for_slot: &Z,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    Z: Fn(&S) -> [f32; 2],
{
    let mine_start = draws.len();
    let frame_size = request.layers.get(1).map(size_for_slot);
    let use_gradient = if let (Some(frame_size), Some(fill_slot), Some(gradient_slot)) =
        (frame_size, request.layers.first(), request.gradient_slot)
        && fill_slot.model().is_none()
        && fill_slot.frame_count() <= 1
    {
        compose_flat_mine_gradient(
            draws,
            model_cache,
            gradient_slot,
            &request,
            [
                frame_size[0] * request.gradient_size_ratio,
                frame_size[1] * request.gradient_size_ratio,
            ],
            sprite_source,
        );
        true
    } else {
        false
    };
    let layer_start = usize::from(use_gradient);
    let slots = &request.layers[layer_start..];
    let bindings = if use_gradient {
        request.bindings_after_gradient
    } else {
        request.bindings
    };
    let groups = bindings.map(|binding| binding.groups);
    compose_flat_note_layers(draws, slots, groups, |index, slot, draws| {
        let slot_index = bindings.and_then(|binding| binding.slot(index));
        let index = index + layer_start;
        compose_flat_mine_slot(
            draws,
            model_cache,
            slot,
            slot_index,
            &request,
            &|slot| match (index, frame_size) {
                (1, Some(size)) => size,
                _ => size_for_slot(slot),
            },
            sprite_source,
        );
    });
    // ITGmania draws mines through DrawTap, with the same conditional Z clear.
    if !request.fast_note_rendering {
        isolate_note_depth(&mut draws[mine_start..]);
    }
}

/// Keep the depth of all materials and glow passes within a single note,
/// without intersecting other notes or leaking depth into later draws.
pub(crate) fn isolate_note_depth(draws: &mut [FlatDraw]) {
    let mut meshes = draws.iter_mut().filter_map(|draw| match draw {
        FlatDraw::TexturedMesh(mesh)
            if mesh.depth_test && (mesh.tint[3] > 0.0 || mesh.glow[3] > 0.0001) =>
        {
            Some(mesh)
        }
        _ => None,
    });
    let Some(first) = meshes.next() else {
        return;
    };
    first.clear_depth = true;
    meshes.next_back().unwrap_or(first).clear_depth_after = true;
}

fn compose_flat_mine_gradient<S, F>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    slot: &S,
    request: &MineLayerRequest<'_, S>,
    size: [f32; 2],
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
{
    if request.gradient_size_ratio <= 0.0
        || !(size[0].is_finite()
            && size[1].is_finite()
            && size[0].abs() > 0.0
            && size[1].abs() > 0.0)
    {
        return;
    }
    let uv = model_cache.note_animation.uv(
        slot,
        NoteFrameClock::Phase(request.mine_fill_phase),
        request.elapsed_s,
        None,
    );
    compose_flat_note_layer(
        draws,
        model_cache,
        NoteLayerRequest {
            slot,
            slot_index: None,
            slot_pose_is_unmodified: false,
            draw: ModelDrawState {
                rot: [request.rotation_x_deg, 0.0, 0.0],
                ..ModelDrawState::default()
            },
            model_center: request.center,
            sprite_center: request.center,
            size,
            uv,
            rotation_y_deg: 0.0,
            model_rotation_z_deg: 0.0,
            sprite_rotation_z_deg: 0.0,
            tint: [1.0, 1.0, 1.0, request.alpha],
            glow_alpha: request.glow_alpha,
            blend: BlendMode::Alpha,
            z: request.note_z.saturating_sub(2),
            world_z: request.world_z,
            spline_zoom: request.spline_zoom,
            prefer_sprite: true,
        },
        sprite_source,
    );
}

fn compose_flat_mine_slot<S, F, Z>(
    draws: &mut Vec<FlatDraw>,
    model_cache: &mut ModelMeshCache,
    slot: &S,
    slot_index: Option<SlotCacheIndex>,
    request: &MineLayerRequest<'_, S>,
    size_for_slot: &Z,
    sprite_source: &F,
) where
    S: NoteskinSlot,
    F: Fn(&S) -> SpriteSource,
    Z: Fn(&S) -> [f32; 2],
{
    let (draw, slot_index) =
        model_cache.sample_slot(slot, slot_index, request.display_time_s, request.current_beat);
    let draw = song_lua_note_model_draw(draw, [request.rotation_x_deg, request.rotation_y_deg]);
    if !draw.visible {
        return;
    }
    let frame_clock = if slot.actor_frame_child() {
        NoteFrameClock::Actor {
            seconds: request.elapsed_s,
            beat: request.current_beat,
        }
    } else {
        NoteFrameClock::Phase(request.mine_uv_phase)
    };
    let is_model = slot.model().is_some();
    let uv_elapsed = if slot.uv_uses_phase() {
        request.mine_uv_phase
    } else {
        request.elapsed_s
    };
    let uv = model_cache.note_animation.uv(
        slot,
        frame_clock,
        uv_elapsed,
        Some(request.uv_translation),
    );
    let base_rotation = -slot.sprite_def().rotation_deg as f32;
    let mut size = size_for_slot(slot);
    let mut tint = [1.0, 1.0, 1.0, request.alpha];
    if !is_model {
        size[0] *= draw.zoom[0];
        size[1] *= draw.zoom[1];
        tint = model_tint(tint, draw);
    }
    let layer_start = draws.len();
    compose_flat_note_layer(
        draws,
        model_cache,
        NoteLayerRequest {
            slot,
            slot_index,
            slot_pose_is_unmodified: [request.rotation_x_deg, request.rotation_y_deg] == [0.0; 2],
            draw: deadsync_noteskin::ModelDrawState {
                texture_seconds: if slot.actor_frame_child() {
                    draw.texture_seconds
                } else {
                    slot.model_seconds_from_phase(request.mine_uv_phase)
                },
                ..draw
            },
            model_center: request.center,
            sprite_center: request.center,
            size,
            uv,
            rotation_y_deg: request.rotation_y_deg,
            model_rotation_z_deg: base_rotation + request.note_rotation_z_deg,
            // ITG sums both rotations in y-down space; flat sprites use y-up.
            sprite_rotation_z_deg: base_rotation - draw.rot[2] + request.note_rotation_z_deg,
            tint,
            glow_alpha: request.glow_alpha,
            blend: BlendMode::Alpha,
            z: request.note_z,
            world_z: request.world_z,
            spline_zoom: request.spline_zoom,
            prefer_sprite: request.prefer_sprite,
        },
        sprite_source,
    );
    if slot.model_cull_back()
        && let Some(model) = slot.model()
    {
        for draw in &mut draws[layer_start..] {
            if let FlatDraw::TexturedMesh(mesh) = draw {
                crate::noteskin_model::noteskin_model_depth(model, &mut mesh.local_transform);
                mesh.direct_affine_placement = false;
                mesh.depth_test = true;
                mesh.depth_write = true;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollTravelRequest<'a> {
    pub timing: &'a TimingData,
    pub accel: AccelYParams,
    pub random_speed: f32,
    pub stage_seed: u32,
    pub scroll_speed: ScrollSpeedSetting,
    pub current_time_ns: SongTimeNs,
    pub visible_beat: f32,
    pub search_beat: f32,
    pub scroll_reference_bpm: f32,
    pub music_rate: f32,
    pub edit_beat_spacing: bool,
    pub draw_distance_after_targets: f32,
    pub draw_distance_before_targets: f32,
    pub field_zoom: f32,
    pub expand_seconds: f32,
    pub effect_height: f32,
    pub screen_height: f32,
    pub note_count_stats: &'a [NoteCountStat],
    pub arrow_effect_time_s: f32,
    pub tipsy_time_s: Option<f32>,
    pub lane_tipsy: f32,
    pub lane_tipsy_offset: f32,
    pub lane_tipsy_speed: f32,
    pub lane_move_y: &'a [f32],
}

#[derive(Clone, Copy, Debug)]
enum RawTravel {
    Edit {
        current_beat: f32,
    },
    ConstantOneRate {
        current_time_ns: SongTimeNs,
        beats_per_second: f32,
    },
    Constant {
        current_time_ns: SongTimeNs,
        rate: f32,
        beats_per_second: f32,
    },
    Beat {
        current_displayed_beat: f32,
        displayed_speed_percent: f32,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollTravel<'a> {
    request: ScrollTravelRequest<'a>,
    raw: RawTravel,
    displayed_speed_percent: f32,
    post_accel_scale: f32,
    accel_is_identity: bool,
    accel_cache: AccelYCache,
    random_speed_lane_seeds: [u32; MAX_COLS],
}

pub(crate) fn scroll_travel(request: ScrollTravelRequest<'_>) -> ScrollTravel<'_> {
    let displayed_speed_percent = request
        .timing
        .get_speed_multiplier_ns(request.visible_beat, request.current_time_ns);
    let (raw, post_accel_scale) = if request.edit_beat_spacing {
        let player_multiplier = request
            .scroll_speed
            .beat_multiplier(request.scroll_reference_bpm, request.music_rate);
        (
            RawTravel::Edit {
                current_beat: request.visible_beat,
            },
            request.field_zoom * player_multiplier,
        )
    } else {
        match request.scroll_speed {
            ScrollSpeedSetting::CMod(c_bpm) => {
                let rate = if request.music_rate.is_finite() && request.music_rate > 0.0 {
                    request.music_rate
                } else {
                    1.0
                };
                let raw = if rate == 1.0 {
                    RawTravel::ConstantOneRate {
                        current_time_ns: request.current_time_ns,
                        beats_per_second: c_bpm / 60.0,
                    }
                } else {
                    RawTravel::Constant {
                        current_time_ns: request.current_time_ns,
                        rate,
                        beats_per_second: c_bpm / 60.0,
                    }
                };
                (raw, request.field_zoom)
            }
            ScrollSpeedSetting::XMod(_) | ScrollSpeedSetting::MMod(_) => {
                let player_multiplier = request
                    .scroll_speed
                    .beat_multiplier(request.scroll_reference_bpm, request.music_rate);
                (
                    RawTravel::Beat {
                        current_displayed_beat: request
                            .timing
                            .get_displayed_beat(request.visible_beat),
                        displayed_speed_percent,
                    },
                    request.field_zoom * player_multiplier,
                )
            }
        }
    };
    let random_speed_lane_seeds = if request.random_speed <= 0.0 {
        [0; MAX_COLS]
    } else {
        std::array::from_fn(|local_col| random_speed_lane_seed(request.stage_seed, local_col))
    };
    ScrollTravel {
        request,
        raw,
        displayed_speed_percent,
        post_accel_scale,
        accel_is_identity: accel_y_is_identity(request.accel),
        accel_cache: accel_y_cache(request.expand_seconds, request.effect_height, request.accel),
        random_speed_lane_seeds,
    }
}

impl<'a> ScrollTravel<'a> {
    #[inline(always)]
    pub(crate) const fn supports_sparse_measure_line_candidates(
        &self,
        displayed_beat_monotonic: bool,
    ) -> bool {
        self.accel_is_identity
            && match self.raw {
                RawTravel::Beat { .. } => displayed_beat_monotonic,
                RawTravel::Edit { .. }
                | RawTravel::ConstantOneRate { .. }
                | RawTravel::Constant { .. } => true,
            }
    }

    #[inline(always)]
    pub(crate) const fn timing(&self) -> &'a TimingData {
        self.request.timing
    }

    #[must_use]
    pub fn raw_beat(&self, beat: f32) -> f32 {
        match self.raw {
            RawTravel::Edit { current_beat } => edit_beat_scroll_travel(beat, current_beat),
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => {
                let note_time_ns = self.request.timing.get_time_for_beat_ns(beat);
                constant_travel(note_time_ns, current_time_ns, beats_per_second)
            }
            RawTravel::Constant {
                current_time_ns,
                rate,
                beats_per_second,
            } => {
                let note_time_ns = self.request.timing.get_time_for_beat_ns(beat);
                rated_constant_travel(note_time_ns, current_time_ns, beats_per_second, rate)
            }
            RawTravel::Beat {
                current_displayed_beat,
                displayed_speed_percent,
            } => beat_scroll_travel(
                self.request.timing.get_displayed_beat(beat),
                current_displayed_beat,
                displayed_speed_percent,
            ),
        }
    }

    #[inline(always)]
    #[must_use]
    pub(crate) fn raw_beat_cached(&self, beat: f32, cache: &mut BeatTimeCache) -> f32 {
        match self.raw {
            RawTravel::Edit { current_beat } => edit_beat_scroll_travel(beat, current_beat),
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => {
                let note_time_ns = self.request.timing.get_time_for_beat_ns_cached(beat, cache);
                constant_travel(note_time_ns, current_time_ns, beats_per_second)
            }
            RawTravel::Constant {
                current_time_ns,
                rate,
                beats_per_second,
            } => {
                let note_time_ns = self.request.timing.get_time_for_beat_ns_cached(beat, cache);
                rated_constant_travel(note_time_ns, current_time_ns, beats_per_second, rate)
            }
            RawTravel::Beat {
                current_displayed_beat,
                displayed_speed_percent,
            } => beat_scroll_travel(
                self.request.timing.get_displayed_beat(beat),
                current_displayed_beat,
                displayed_speed_percent,
            ),
        }
    }

    pub(crate) fn raw_note_endpoint(
        &self,
        chart: &NotefieldChartView<'_>,
        note_index: usize,
        beat: f32,
        use_hold_end: bool,
    ) -> f32 {
        match self.raw {
            RawTravel::Edit { current_beat } => edit_beat_scroll_travel(beat, current_beat),
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => constant_travel(
                chart
                    .cached_note_time_ns(note_index, use_hold_end)
                    .unwrap_or_else(|| self.request.timing.get_time_for_beat_ns(beat)),
                current_time_ns,
                beats_per_second,
            ),
            RawTravel::Constant {
                current_time_ns,
                rate,
                beats_per_second,
            } => rated_constant_travel(
                chart
                    .cached_note_time_ns(note_index, use_hold_end)
                    .unwrap_or_else(|| self.request.timing.get_time_for_beat_ns(beat)),
                current_time_ns,
                beats_per_second,
                rate,
            ),
            RawTravel::Beat {
                current_displayed_beat,
                displayed_speed_percent,
            } => beat_scroll_travel(
                chart
                    .cached_displayed_beat(note_index, use_hold_end)
                    .unwrap_or_else(|| self.request.timing.get_displayed_beat(beat)),
                current_displayed_beat,
                displayed_speed_percent,
            ),
        }
    }

    /// Dispatch before walking the lane so its notes read only the timing
    /// data used by the field's current scroll mode.
    pub(crate) fn visit_note_heads<'chart>(
        &self,
        chart: &NotefieldChartView<'chart>,
        column: usize,
        local_col: usize,
        bounds: (usize, usize),
        visible: impl FnMut(usize, &'chart Note) -> bool,
        compose: impl FnMut(usize, &'chart Note, f32),
    ) {
        let lane = NoteTravelLane {
            travel: self,
            chart,
            column,
            local_col,
            bounds,
        };
        let timing = self.request.timing;
        match self.raw {
            RawTravel::Edit { current_beat } => lane.visit(visible, compose, |_, note| {
                edit_beat_scroll_travel(note.beat, current_beat)
            }),
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => {
                lane.visit(visible, compose, |index, note| {
                    let note_time = chart
                        .note_time_cache_ns
                        .get(index)
                        .copied()
                        .unwrap_or_else(|| timing.get_time_for_beat_ns(note.beat));
                    constant_travel(note_time, current_time_ns, beats_per_second)
                });
            }
            RawTravel::Constant {
                current_time_ns,
                rate,
                beats_per_second,
            } => lane.visit(visible, compose, |index, note| {
                let note_time = chart
                    .note_time_cache_ns
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| timing.get_time_for_beat_ns(note.beat));
                rated_constant_travel(note_time, current_time_ns, beats_per_second, rate)
            }),
            RawTravel::Beat {
                current_displayed_beat,
                displayed_speed_percent,
            } => lane.visit(visible, compose, |index, note| {
                let displayed = chart
                    .cached_displayed_beat(index, false)
                    .unwrap_or_else(|| timing.get_displayed_beat(note.beat));
                beat_scroll_travel(displayed, current_displayed_beat, displayed_speed_percent)
            }),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn adjusted_with_peak(&self, raw_travel: f32) -> (f32, bool) {
        if self.accel_is_identity {
            return (raw_travel * self.post_accel_scale, true);
        }
        let (travel, before_peak) = apply_accel_y_with_peak_cached(
            raw_travel,
            self.request.effect_height,
            self.request.screen_height,
            self.request.accel,
            self.accel_cache,
        );
        (travel * self.post_accel_scale, before_peak)
    }

    #[inline(always)]
    #[must_use]
    pub fn adjusted(&self, raw_travel: f32) -> f32 {
        if self.accel_is_identity {
            return raw_travel * self.post_accel_scale;
        }
        apply_accel_y_cached(
            raw_travel,
            self.request.effect_height,
            self.request.screen_height,
            self.request.accel,
            self.accel_cache,
        ) * self.post_accel_scale
    }

    #[inline(always)]
    pub(crate) fn adjusted_note_with_peak_for_row(
        &self,
        raw_travel: f32,
        note_row: impl FnOnce() -> i32,
        local_col: usize,
    ) -> (f32, bool) {
        let (adjusted, before_peak) = self.adjusted_with_peak(raw_travel);
        (
            self.apply_note_random_speed(raw_travel, adjusted, note_row, local_col),
            before_peak,
        )
    }

    #[inline(always)]
    pub(crate) fn adjusted_note_for_row(
        &self,
        raw_travel: f32,
        note_row: impl FnOnce() -> i32,
        local_col: usize,
    ) -> f32 {
        self.apply_note_random_speed(raw_travel, self.adjusted(raw_travel), note_row, local_col)
    }

    #[inline(always)]
    fn apply_note_random_speed(
        &self,
        raw_travel: f32,
        adjusted: f32,
        note_row: impl FnOnce() -> i32,
        local_col: usize,
    ) -> f32 {
        if raw_travel < 0.0 || self.request.random_speed <= 0.0 {
            return adjusted;
        }
        debug_assert!(local_col < MAX_COLS);
        adjusted
            * random_speed_mult_from_lane_seed(
                self.random_speed_lane_seeds[local_col],
                note_row(),
                self.request.random_speed,
            )
    }

    #[inline(always)]
    pub(crate) fn adjusted_hold_anchor(
        &self,
        raw_travel: f32,
        head_raw_travel: f32,
        head_adjusted_travel: f32,
        tail_raw_travel: f32,
        tail_adjusted_travel: f32,
    ) -> f32 {
        if raw_travel.to_bits() == head_raw_travel.to_bits() {
            head_adjusted_travel
        } else if raw_travel.to_bits() == tail_raw_travel.to_bits() {
            tail_adjusted_travel
        } else {
            self.adjusted(raw_travel)
        }
    }

    #[must_use]
    pub fn lane_offset(&self, local_col: usize) -> f32 {
        tipsy_y_extra(
            local_col,
            self.request
                .tipsy_time_s
                .unwrap_or(self.request.arrow_effect_time_s),
            self.request.lane_tipsy,
            self.request.lane_tipsy_offset,
            self.request.lane_tipsy_speed,
        ) + move_col_extra(self.request.lane_move_y, local_col) * self.request.field_zoom
    }

    #[must_use]
    pub fn lane_y(
        &self,
        local_col: usize,
        receptor_y: f32,
        direction: f32,
        raw_travel: f32,
    ) -> f32 {
        direction.fma(self.adjusted(raw_travel), receptor_y) + self.lane_offset(local_col)
    }

    #[must_use]
    pub fn lane_y_for_beat(
        &self,
        local_col: usize,
        beat: f32,
        receptor_y: f32,
        direction: f32,
    ) -> f32 {
        self.lane_y(local_col, receptor_y, direction, self.raw_beat(beat))
    }

    #[must_use]
    pub fn adjusted_from_screen_y(
        &self,
        local_col: usize,
        receptor_y: f32,
        direction: f32,
        screen_y: f32,
    ) -> f32 {
        self.adjusted_from_screen_y_with_lane_offset(
            receptor_y,
            direction,
            screen_y,
            self.lane_offset(local_col),
        )
    }

    pub(crate) fn adjusted_from_screen_y_with_lane_offset(
        &self,
        receptor_y: f32,
        direction: f32,
        screen_y: f32,
        lane_offset: f32,
    ) -> f32 {
        let direction = if direction.abs() <= 0.000_1 {
            if direction < 0.0 { -0.000_1 } else { 0.000_1 }
        } else {
            direction
        };
        (screen_y - receptor_y - lane_offset) / direction
    }

    #[must_use]
    pub fn visible_row_range(&self) -> Option<(i32, i32)> {
        self.visible_row_range_for_distances_with_bounds(
            self.request.draw_distance_after_targets,
            self.request.draw_distance_before_targets,
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn visible_row_range_with_extra(&self, extra_distance: f32) -> Option<(i32, i32)> {
        let extra_distance = if extra_distance.is_finite() {
            extra_distance.max(0.0)
        } else {
            0.0
        };
        self.visible_row_range_for_distances_with_bounds(
            self.request.draw_distance_after_targets + extra_distance,
            self.request.draw_distance_before_targets + extra_distance,
            None,
        )
    }

    /// Compute the note row range and, when requested, the widened cue row range
    /// while sharing the `NoteCountStat` bounds lookup across both queries.
    pub(crate) fn visible_row_ranges(
        &self,
        want_notes: bool,
        cue_extra_distance: Option<f32>,
    ) -> (Option<(i32, i32)>, Option<(i32, i32)>) {
        if !want_notes && cue_extra_distance.is_none() {
            return (None, None);
        }
        let shared_bounds = (want_notes && cue_extra_distance.is_some())
            .then(|| first_displayed_beat_bounds(self.request.search_beat, self.request.note_count_stats));
        let notes = want_notes.then(|| {
            self.visible_row_range_for_distances_with_bounds(
                self.request.draw_distance_after_targets,
                self.request.draw_distance_before_targets,
                shared_bounds,
            )
        }).flatten();
        let cues = cue_extra_distance.and_then(|extra| {
            let extra = if extra.is_finite() { extra.max(0.0) } else { 0.0 };
            self.visible_row_range_for_distances_with_bounds(
                self.request.draw_distance_after_targets + extra,
                self.request.draw_distance_before_targets + extra,
                shared_bounds,
            )
        });
        (notes, cues)
    }

    /// Return a proven superset beat range `[low, high]` covering every beat whose
    /// CMod adjusted travel can land within `[travel_min, travel_max]`.
    pub(crate) fn constant_cue_beat_range(
        &self,
        travel_min: f32,
        travel_max: f32,
    ) -> Option<(f32, f32)> {
        let (time_ns, beats_per_second, rate) = match self.raw {
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => (current_time_ns, beats_per_second, 1.0),
            RawTravel::Constant {
                current_time_ns,
                beats_per_second,
                rate,
            } => (current_time_ns, beats_per_second, rate),
            _ => return None,
        };
        if !self.accel_is_identity
            || !self.request.timing.row_times_are_monotonic()
            || song_time_ns_invalid(time_ns)
            || !(beats_per_second.is_finite() && beats_per_second > 0.0)
            || !(self.post_accel_scale.is_finite() && self.post_accel_scale > 0.0)
            || !(rate.is_finite() && rate > 0.0)
            || !(travel_min.is_finite() && travel_max.is_finite() && travel_min <= travel_max)
        {
            return None;
        }
        let ns_per_pixel = 1_000_000_000.0 * f64::from(rate)
            / (f64::from(beats_per_second)
                * f64::from(ScrollSpeedSetting::ARROW_SPACING)
                * f64::from(self.post_accel_scale));
        let delta_low = f64::from(travel_min) * ns_per_pixel;
        let delta_high = f64::from(travel_max) * ns_per_pixel;
        if !(delta_low.abs() < (SongTimeNs::MAX / 2) as f64
            && delta_high.abs() < (SongTimeNs::MAX / 2) as f64)
        {
            return None;
        }
        // Pad by 100 ms in both directions so warps, stops, and float rounding
        // cannot place a visible cue outside the estimated beat endpoints.
        const PAD_NS: SongTimeNs = 100_000_000;
        let t_low_ns = time_ns.checked_add(delta_low.floor() as SongTimeNs)?;
        let t_high_ns = time_ns.checked_add(delta_high.ceil() as SongTimeNs)?;
        let b_low = self
            .request
            .timing
            .get_beat_for_time_ns(t_low_ns.saturating_sub(PAD_NS))
            - 1.0;
        let b_high = self
            .request
            .timing
            .get_beat_for_time_ns(t_high_ns.saturating_add(PAD_NS))
            + 1.0;
        if !(b_low.is_finite() && b_high.is_finite() && b_low <= b_high) {
            return None;
        }
        // Directly certify both endpoints against the exact adjusted travel formula.
        // Because `row_times_are_monotonic()` holds and `accel_is_identity` is true,
        // no beat `< b_low` or `> b_high` can fall inside `[travel_min, travel_max]`.
        let low_travel = self.raw_beat(b_low) * self.post_accel_scale;
        let high_travel = self.raw_beat(b_high) * self.post_accel_scale;
        (low_travel.is_finite()
            && high_travel.is_finite()
            && low_travel < travel_min
            && high_travel > travel_max)
            .then_some((b_low, b_high))
    }

    #[cfg(test)]
    fn visible_row_range_for_distances(
        &self,
        draw_distance_after_targets: f32,
        draw_distance_before_targets: f32,
    ) -> Option<(i32, i32)> {
        self.visible_row_range_for_distances_with_bounds(
            draw_distance_after_targets,
            draw_distance_before_targets,
            None,
        )
    }

    fn visible_row_range_for_distances_with_bounds(
        &self,
        draw_distance_after_targets: f32,
        draw_distance_before_targets: f32,
        shared_bounds: Option<(f32, f32, f32)>,
    ) -> Option<(i32, i32)> {
        let stop_at_row_precision = matches!(
            self.raw,
            RawTravel::ConstantOneRate { .. } | RawTravel::Constant { .. }
        );
        let ([first, last], [first_cutoff, last_cutoff]) = if stop_at_row_precision {
            (
                [None; 2],
                self.constant_visible_row_cutoffs(
                    draw_distance_after_targets,
                    draw_distance_before_targets,
                ),
            )
        } else {
            (
                self.linear_visible_rows_with_bounds(
                    draw_distance_after_targets,
                    draw_distance_before_targets,
                    shared_bounds,
                ),
                [None; 2],
            )
        };
        let first_row = first.or_else(|| {
            if !self.request.search_beat.is_finite() || !draw_distance_after_targets.is_finite() {
                return None;
            }
            let bounds = shared_bounds.unwrap_or_else(|| {
                first_displayed_beat_bounds(self.request.search_beat, self.request.note_count_stats)
            });
            if let Some(row) = first_cutoff
                && let Some(thresh) = row_threshold_beat(row)
            {
                if let Some(direct) = resolve_first_row_from_threshold(bounds, thresh) {
                    return Some(direct);
                }
                return find_first_displayed_beat_with_bounds(
                    bounds,
                    |beat| beat < thresh,
                    false,
                )
                .map(beat_to_note_row);
            }
            find_first_displayed_beat_with_bounds(
                bounds,
                |beat| self.adjusted(self.raw_beat(beat)) < -draw_distance_after_targets,
                stop_at_row_precision,
            )
            .map(beat_to_note_row)
        });
        let boomerang = self.request.accel.boomerang != 0.0;
        let last_row = last.or_else(|| {
            if let Some(row) = last_cutoff
                && let Some(thresh) = row_threshold_beat(row)
            {
                if !self.request.search_beat.is_finite() || !draw_distance_before_targets.is_finite()
                {
                    return None;
                }
                return Some(find_last_row_from_threshold(
                    self.request.search_beat,
                    self.displayed_speed_percent,
                    thresh,
                ));
            }
            find_last_displayed_beat_inner(
                self.request.search_beat,
                draw_distance_before_targets,
                self.displayed_speed_percent,
                |beat| {
                    let (travel, before_peak) = self.adjusted_with_peak(self.raw_beat(beat));
                    (!boomerang || before_peak) && travel > draw_distance_before_targets
                },
                stop_at_row_precision,
            )
            .map(beat_to_note_row)
        });
        first_row
            .zip(last_row)
            .map(|(first, last)| (first, last.max(first)))
    }

    fn constant_visible_row_cutoffs(&self, after: f32, before: f32) -> [Option<i32>; 2] {
        let (time_ns, beats_per_second, rate) = match self.raw {
            RawTravel::ConstantOneRate {
                current_time_ns,
                beats_per_second,
            } => (current_time_ns, beats_per_second, 1.0),
            RawTravel::Constant {
                current_time_ns,
                beats_per_second,
                rate,
            } => (current_time_ns, beats_per_second, rate),
            _ => return [None; 2],
        };
        if !self.accel_is_identity
            || !self.request.timing.row_times_are_monotonic()
            || !(self.request.search_beat.abs() <= 65_536.0)
            || song_time_ns_invalid(time_ns)
            || !(beats_per_second.is_finite() && beats_per_second > 0.0)
            || !(self.post_accel_scale.is_finite() && self.post_accel_scale > 0.0)
        {
            return [None; 2];
        }

        let ns_per_pixel = 1_000_000_000.0 * f64::from(rate)
            / (f64::from(beats_per_second)
                * f64::from(ScrollSpeedSetting::ARROW_SPACING)
                * f64::from(self.post_accel_scale));
        // Travel is constant within each rounded row. Verify the two rows on
        // either side of the crossing, then the native searches can compare
        // row numbers while keeping their step sizes, rounding and clamps.
        let cutoff = |distance: f32, qualifies: fn(f32, f32) -> bool| {
            let delta_ns = f64::from(distance) * ns_per_pixel;
            if !(delta_ns.abs() < SongTimeNs::MAX as f64) {
                return None;
            }
            let estimated_time_ns = time_ns.checked_add(delta_ns.round() as SongTimeNs)?;
            let beat = self.request.timing.get_beat_for_time_ns(estimated_time_ns);
            if !(beat.abs() <= 65_536.0) {
                return None;
            }
            let row = beat_to_note_row(beat);
            let is_past = |row| {
                let beat = note_row_to_beat(row);
                if beat_to_note_row(beat) != row {
                    return None;
                }
                let travel = self.raw_beat(beat) * self.post_accel_scale;
                travel.is_finite().then(|| qualifies(travel, distance))
            };
            if is_past(row)? {
                if !is_past(row - 1)? {
                    Some(row)
                } else {
                    (!is_past(row - 2)?).then_some(row - 1)
                }
            } else if is_past(row + 1)? {
                Some(row + 1)
            } else {
                is_past(row + 2)?.then_some(row + 2)
            }
        };
        [
            cutoff(-after, |travel, distance| travel >= distance),
            cutoff(before, |travel, distance| travel > distance),
        ]
    }

    #[cfg(test)]
    fn linear_visible_rows(&self, after: f32, before: f32) -> [Option<i32>; 2] {
        self.linear_visible_rows_with_bounds(after, before, None)
    }

    fn linear_visible_rows_with_bounds(
        &self,
        after: f32,
        before: f32,
        shared_bounds: Option<(f32, f32, f32)>,
    ) -> [Option<i32>; 2] {
        let RawTravel::Beat {
            current_displayed_beat,
            displayed_speed_percent,
        } = self.raw else {
            return [None; 2];
        };
        let search_beat = self.request.search_beat;
        // Keep the original search for unusual timing or speeds. The finite
        // beat bound also keeps the sum of step rounding errors below a beat.
        if !self.accel_is_identity
            || !self.request.timing.displayed_beat_is_identity()
            || !(search_beat.abs() <= 65_536.0 && current_displayed_beat.is_finite())
            || !(displayed_speed_percent.is_finite() && displayed_speed_percent > 0.0)
            || !(self.post_accel_scale.is_finite() && self.post_accel_scale > 0.0)
            || !(after.is_finite() && before.is_finite())
        {
            return [None; 2];
        }

        let beats_per_pixel = (f64::from(ScrollSpeedSetting::ARROW_SPACING)
            * f64::from(displayed_speed_percent)
            * f64::from(self.post_accel_scale)).recip();
        let estimate = |distance| {
            f64::from(current_displayed_beat) + f64::from(distance) * beats_per_pixel
        };
        let y = |beat| {
            beat_scroll_travel(beat, current_displayed_beat, displayed_speed_percent)
                * self.post_accel_scale
        };
        let (low, high, cutoff) = shared_bounds
            .unwrap_or_else(|| first_displayed_beat_bounds(search_beat, self.request.note_count_stats));
        let [low, high] = [f64::from(low), f64::from(high)];
        // Bisection returns the low edge of its final bracket. Each midpoint
        // rounds by at most half an ULP, and each later step halves its effect.
        let first_uncertainty = (high - low) / f64::from(1u32 << FIRST_DISPLAY_SEARCH_STEPS)
            + f64::from(f32::EPSILON) * low.abs().max(high.abs()).max(1.0);
        let first = verify_linear_row(
            estimate(-after).max(f64::from(cutoff)),
            [low, high],
            [-first_uncertainty, 0.0],
            f32::INFINITY,
            |beat| beat < cutoff || y(beat) < -after,
        );

        let center = f64::from(search_beat + LAST_DISPLAY_SEARCH_STEP);
        let span = f64::from(LAST_DISPLAY_SEARCH_STEP) * 2.0;
        let cap = last_displayed_beat_cap(search_beat, displayed_speed_percent);
        // After crossing the cutoff, the unrounded steps leave at most the
        // geometric tail. Every addition can move the result by half an ULP.
        // The beat bound above keeps all accumulated rounding within the extra beat.
        let last_uncertainty = span / f64::from(1u32 << LAST_DISPLAY_SEARCH_STEPS)
            + 0.5 * f64::from(f32::EPSILON) * (center.abs() + span + 1.0)
                * f64::from(LAST_DISPLAY_SEARCH_STEPS);
        let last = verify_linear_row(
            estimate(before),
            [center - span, center + span],
            [-last_uncertainty, last_uncertainty],
            cap,
            |beat| y(beat) <= before,
        );
        [first, last]
    }

    #[must_use]
    pub const fn arrow_effect_time_s(&self) -> f32 {
        self.request.arrow_effect_time_s
    }
}

#[inline(always)]
fn constant_travel(note_time_ns: SongTimeNs, now_ns: SongTimeNs, beats_per_second: f32) -> f32 {
    song_time_ns_delta_seconds(note_time_ns, now_ns)
        * beats_per_second
        * ScrollSpeedSetting::ARROW_SPACING
}

#[inline(always)]
fn rated_constant_travel(
    note_time_ns: SongTimeNs,
    now_ns: SongTimeNs,
    beats_per_second: f32,
    rate: f32,
) -> f32 {
    let real_seconds = song_time_ns_delta_seconds(note_time_ns, now_ns) / rate;
    real_seconds * beats_per_second * ScrollSpeedSetting::ARROW_SPACING
}

struct NoteTravelLane<'a, 'chart> {
    travel: &'a ScrollTravel<'a>,
    chart: &'a NotefieldChartView<'chart>,
    column: usize,
    local_col: usize,
    bounds: (usize, usize),
}

impl<'chart> NoteTravelLane<'_, 'chart> {
    fn visit(
        self,
        mut visible: impl FnMut(usize, &'chart Note) -> bool,
        mut compose: impl FnMut(usize, &'chart Note, f32),
        raw_travel: impl Fn(usize, &Note) -> f32,
    ) {
        for_each_lane_index(
            self.chart.lane_note_rows(self.column),
            self.bounds,
            |index| {
                let note = &self.chart.notes[index];
                if visible(index, note) {
                    let raw = raw_travel(index, note);
                    let adjusted = self.travel.adjusted_note_for_row(
                        raw,
                        || self.chart.itg_note_row(index, note.beat),
                        self.local_col,
                    );
                    compose(index, note, adjusted);
                }
            },
        );
    }
}

const RANDOM_SPEED_LCG_MULTIPLIER: u32 = 1_664_525;
const RANDOM_SPEED_LCG_INCREMENT: u32 = 1_013_904_223;
const RANDOM_SPEED_LCG_MULTIPLIER_3: u32 = RANDOM_SPEED_LCG_MULTIPLIER
    .wrapping_mul(RANDOM_SPEED_LCG_MULTIPLIER)
    .wrapping_mul(RANDOM_SPEED_LCG_MULTIPLIER);
const RANDOM_SPEED_LCG_INCREMENT_3: u32 = RANDOM_SPEED_LCG_INCREMENT.wrapping_mul(
    RANDOM_SPEED_LCG_MULTIPLIER
        .wrapping_mul(RANDOM_SPEED_LCG_MULTIPLIER)
        .wrapping_add(RANDOM_SPEED_LCG_MULTIPLIER)
        .wrapping_add(1),
);

// Three LCG rounds are one affine transform modulo 2^32. Keeping the composed
// coefficients removes two dependent multiply-add pairs from every random-speed note.
#[inline(always)]
const fn random_speed_seed(seed: u32) -> u32 {
    seed.wrapping_mul(RANDOM_SPEED_LCG_MULTIPLIER_3)
        .wrapping_add(RANDOM_SPEED_LCG_INCREMENT_3)
}

#[inline(always)]
fn random_speed_lane_seed(stage_seed: u32, local_col: usize) -> u32 {
    random_speed_seed(stage_seed.wrapping_add((local_col as u32).wrapping_mul(100)))
}

// The affine transform distributes over the row contribution, so each lane's
// stage/column component can be prepared once when the frame travel is built.
#[inline(always)]
fn random_speed_seed_from_lane_seed(lane_seed: u32, note_row: i32) -> u32 {
    lane_seed.wrapping_add(
        (note_row as u32)
            .wrapping_shl(8)
            .wrapping_mul(RANDOM_SPEED_LCG_MULTIPLIER_3),
    )
}

#[inline(always)]
fn random_speed_mult_from_lane_seed(lane_seed: u32, note_row: i32, amount: f32) -> f32 {
    let seed = random_speed_seed_from_lane_seed(lane_seed, note_row);
    (seed as f32 / 4_294_967_296.0).fma(amount, 1.0)
}

pub(crate) fn note_itg_row(note: &Note) -> i32 {
    beat_to_note_row(note.beat)
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LaneWindowCursor {
    pub start: usize,
    pub end: usize,
}

pub(crate) fn lane_window_bounds_by_note_row_from_cursor<I: Copy + Into<usize>>(
    note_itg_rows: &[i32],
    indices: &[I],
    range: Option<(i32, i32)>,
    cursor: &mut LaneWindowCursor,
) -> Option<(usize, usize)> {
    let (low, high) = range?;
    if high < 0 {
        *cursor = LaneWindowCursor::default();
        return Some((0, 0));
    }
    let low = low.max(0);
    cursor.start =
        deadsync_gameplay::partition_point_from_hint(indices, cursor.start, |&note_index| {
            note_itg_rows[note_index.into()] < low
        });
    cursor.end = deadsync_gameplay::partition_point_from_hint(indices, cursor.end, |&note_index| {
        note_itg_rows[note_index.into()] <= high
    });
    Some((cursor.start, cursor.end))
}
pub(crate) fn lane_hold_window_bounds_by_note_row_from_cursor<I: Copy + Into<usize>>(
    notes: &[Note],
    note_itg_rows: &[i32],
    indices: &[I],
    range: Option<(i32, i32)>,
    cursor: &mut LaneWindowCursor,
) -> Option<(usize, usize)> {
    let (low, _) = range?;
    let (mut start, end) =
        lane_window_bounds_by_note_row_from_cursor(note_itg_rows, indices, range, cursor)?;
    let low = low.max(0);
    while start > 0 {
        let prev_note_index = indices[start - 1].into();
        let prev_end_row = notes[prev_note_index].hold.as_ref().map_or_else(
            || note_itg_row(&notes[prev_note_index]),
            |hold| beat_to_note_row(hold.end_beat),
        );
        if prev_end_row < low {
            break;
        }
        start -= 1;
    }
    Some((start, end))
}

#[inline(always)]
pub(crate) fn for_each_lane_index<F: FnMut(usize)>(
    indices: &[ChartNoteIndex],
    bounds: (usize, usize),
    mut f: F,
) {
    let start = bounds.0.min(indices.len());
    let end = bounds.1.min(indices.len()).max(start);
    for &index in &indices[start..end] {
        f(index.get());
    }
}
pub(crate) fn hold_overlaps_visible_window(
    note_index: usize,
    notes: &[Note],
    range: Option<(i32, i32)>,
) -> bool {
    let Some(note) = notes.get(note_index) else {
        return false;
    };
    let Some((low, high)) = range else {
        return true;
    };
    let start = note_itg_row(note);
    let end = note
        .hold
        .as_ref()
        .map(|h| beat_to_note_row(h.end_beat))
        .unwrap_or(start);
    high >= 0 && end >= low.max(0) && start <= high
}

fn note_count_at(stats: &[NoteCountStat], beat: f32) -> NoteCountStat {
    let ix = stats
        .partition_point(|stat| stat.beat <= beat)
        .saturating_sub(1);
    stats.get(ix).copied().unwrap_or(NoteCountStat {
        beat: 0.0,
        notes_lower: 0,
        notes_upper: 0,
    })
}

fn note_count_cutoff_beat(stats: &[NoteCountStat], high: NoteCountStat) -> Option<f32> {
    if high.notes_upper <= MAX_NOTES_AFTER {
        return None;
    }
    let min_notes_lower = high.notes_upper - MAX_NOTES_AFTER;
    let index = stats.partition_point(|stat| stat.notes_lower < min_notes_lower);
    match index {
        0 => None,
        index if index == stats.len() => Some(f32::INFINITY),
        index => Some(stats[index].beat),
    }
}

const FIRST_DISPLAY_SEARCH_STEPS: u32 = 24;
const LAST_DISPLAY_SEARCH_STEPS: u32 = 20;
const LAST_DISPLAY_SEARCH_STEP: f32 = 10.0;

fn first_displayed_beat_bounds(current_beat: f32, stats: &[NoteCountStat]) -> (f32, f32, f32) {
    let high = current_beat.max(0.0);
    let low = if stats.is_empty() { high - 4.0 } else { 0.0 };
    let cutoff = (!stats.is_empty())
        .then(|| note_count_at(stats, current_beat))
        .and_then(|count| note_count_cutoff_beat(stats, count))
        .unwrap_or(f32::NEG_INFINITY);
    (low, high, cutoff)
}

fn last_displayed_beat_cap(current_beat: f32, speed: f32) -> f32 {
    if speed < 0.75 {
        current_beat + 16.0
    } else {
        f32::INFINITY
    }
}

/// Test the estimated cutoff against the same f32 travel comparisons as the
/// native search. Accept it only when every possible native result rounds to
/// one row. At an ambiguous row boundary, let the full search decide.
fn verify_linear_row(
    estimate: f64,
    domain: [f64; 2],
    search_error: [f64; 2],
    cap: f32,
    mut below_cutoff: impl FnMut(f32) -> bool,
) -> Option<i32> {
    let estimate = estimate.clamp(domain[0], domain[1]);
    let low = (estimate - search_error[0].abs()) as f32;
    let high = (estimate + search_error[0].abs()) as f32;
    let min = (f64::from(low).max(domain[0]) + search_error[0]) as f32;
    let max = (f64::from(high).min(domain[1]) + search_error[1]) as f32;
    let row = beat_to_note_row(min.next_down().min(cap));
    (row == beat_to_note_row(max.next_up().min(cap))
        && (f64::from(low) <= domain[0] || below_cutoff(low))
        && (f64::from(high) >= domain[1] || !below_cutoff(high)))
        .then_some(row)
}

#[cfg(test)]
pub(crate) fn find_first_displayed_beat<F: FnMut(f32) -> f32>(
    current_beat: f32,
    draw_distance: f32,
    stats: &[NoteCountStat],
    mut y_for_beat: F,
) -> Option<f32> {
    find_first_displayed_beat_inner(
        current_beat,
        draw_distance,
        stats,
        |beat| y_for_beat(beat) < -draw_distance,
        false,
    )
}

/// Smallest finite `f32` beat such that `beat_to_note_row(beat) >= row`.
/// For all finite `x`, `beat_to_note_row(x) < row` iff `x < thresh`.
#[inline(always)]
fn row_threshold_beat(row: i32) -> Option<f32> {
    if row <= i32::MIN + 1 || row >= i32::MAX - 1 {
        return None;
    }
    let mut b = ((f64::from(row) - 0.5) / 48.0) as f32;
    while beat_to_note_row(b) < row {
        b = b.next_up();
        if !b.is_finite() {
            return None;
        }
    }
    while beat_to_note_row(b.next_down()) >= row {
        b = b.next_down();
        if !b.is_finite() {
            return None;
        }
    }
    Some(b)
}

/// Resolve `find_first_displayed_beat_with_bounds` in O(1) when the bisection's
/// final `low` is guaranteed to fall inside a single note row.
#[inline(always)]
fn resolve_first_row_from_threshold(bounds: (f32, f32, f32), thresh: f32) -> Option<i32> {
    let (low, high, cutoff) = bounds;
    let effective = cutoff.max(thresh);
    if low >= effective {
        return Some(beat_to_note_row(low));
    }
    let low_f64 = f64::from(low);
    let high_f64 = f64::from(high);
    let uncertainty = (high_f64 - low_f64) / f64::from(1u32 << FIRST_DISPLAY_SEARCH_STEPS)
        + f64::from(f32::EPSILON) * low_f64.abs().max(high_f64.abs()).max(1.0);
    if high < effective {
        let r_high = beat_to_note_row(high);
        let min_low = (high_f64 - uncertainty).max(low_f64) as f32;
        return (beat_to_note_row(min_low.next_down()) == r_high).then_some(r_high);
    }
    // `low < effective <= high`: `low` stays strictly below `effective` and
    // finishes within `uncertainty` of `effective`.
    let upper = effective.next_down();
    let r_upper = beat_to_note_row(upper);
    let lower = (f64::from(effective) - uncertainty).max(low_f64) as f32;
    (beat_to_note_row(lower.next_down()) == r_upper).then_some(r_upper)
}

#[inline(always)]
fn find_last_row_from_threshold(
    current_beat: f32,
    displayed_speed_percent: f32,
    thresh: f32,
) -> i32 {
    let mut search_distance = LAST_DISPLAY_SEARCH_STEP;
    let mut last = current_beat + search_distance;
    let cap = last_displayed_beat_cap(current_beat, displayed_speed_percent);
    for _ in 0..LAST_DISPLAY_SEARCH_STEPS {
        if last >= thresh {
            last -= search_distance;
        } else {
            last += search_distance;
        }
        search_distance *= 0.5;
    }
    beat_to_note_row(last.min(cap))
}

#[inline(always)]
fn find_first_displayed_beat_with_bounds(
    bounds: (f32, f32, f32),
    mut before_draw_range: impl FnMut(f32) -> bool,
    stop_at_row_precision: bool,
) -> Option<f32> {
    let (mut low, mut high, note_count_cutoff) = bounds;
    for _ in 0..FIRST_DISPLAY_SEARCH_STEPS {
        let mid = f32::midpoint(low, high);
        if mid < note_count_cutoff || before_draw_range(mid) {
            low = mid;
        } else {
            high = mid;
        }
        if stop_at_row_precision && beat_to_note_row(low) == beat_to_note_row(high) {
            break;
        }
    }
    Some(low)
}

#[cfg(test)]
fn find_first_displayed_beat_inner(
    current_beat: f32,
    draw_distance: f32,
    stats: &[NoteCountStat],
    before_draw_range: impl FnMut(f32) -> bool,
    stop_at_row_precision: bool,
) -> Option<f32> {
    if !current_beat.is_finite() || !draw_distance.is_finite() {
        return None;
    }
    let bounds = first_displayed_beat_bounds(current_beat, stats);
    find_first_displayed_beat_with_bounds(bounds, before_draw_range, stop_at_row_precision)
}

#[cfg(test)]
pub(crate) fn find_last_displayed_beat<F: FnMut(f32) -> (f32, bool)>(
    current_beat: f32,
    draw_distance: f32,
    displayed_speed_percent: f32,
    boomerang: bool,
    mut y_for_beat: F,
) -> Option<f32> {
    find_last_displayed_beat_inner(
        current_beat,
        draw_distance,
        displayed_speed_percent,
        |beat| {
            let (travel, before_peak) = y_for_beat(beat);
            (!boomerang || before_peak) && travel > draw_distance
        },
        false,
    )
}

fn find_last_displayed_beat_inner(
    current_beat: f32,
    draw_distance: f32,
    displayed_speed_percent: f32,
    mut after_draw_range: impl FnMut(f32) -> bool,
    stop_at_row_precision: bool,
) -> Option<f32> {
    if !current_beat.is_finite() || !draw_distance.is_finite() {
        return None;
    }
    let mut search_distance = LAST_DISPLAY_SEARCH_STEP;
    let mut last = current_beat + search_distance;
    let cap = last_displayed_beat_cap(current_beat, displayed_speed_percent);
    for _ in 0..LAST_DISPLAY_SEARCH_STEPS {
        if after_draw_range(last) {
            last -= search_distance;
        } else {
            last += search_distance;
        }
        search_distance *= 0.5;
        if stop_at_row_precision {
            let rounding_guard = f32::EPSILON * last.abs() * 32.0;
            let remaining = search_distance.fma(2.0, rounding_guard);
            let low_row = beat_to_note_row((last - remaining).min(cap));
            let high_row = beat_to_note_row((last + remaining).min(cap));
            if low_row == high_row {
                break;
            }
        }
    }
    Some(last.min(cap))
}

pub(crate) const fn mine_hides_after_resolution(mine_result: Option<MineResult>) -> bool {
    mine_result.is_some()
}

use crate::style::MAX_NOTES_AFTER;

#[cfg(test)]
mod tests {
    use super::{
        LaneWindowCursor, MineLayerRequest, NoteLayerRequest, RawTravel, ScrollTravel, ScrollTravelRequest,
        compose_flat_mine_layers, compose_flat_note_layer, compose_flat_note_layers,
        find_first_displayed_beat_inner, find_first_displayed_beat_with_bounds,
        find_last_displayed_beat_inner, find_last_row_from_threshold, first_displayed_beat_bounds,
        hold_overlaps_visible_window, resolve_first_row_from_threshold, row_threshold_beat,
        lane_hold_window_bounds_by_note_row_from_cursor,
        lane_window_bounds_by_note_row_from_cursor, random_speed_lane_seed, random_speed_seed,
        random_speed_seed_from_lane_seed, scroll_travel, song_time_ns_delta_seconds,
    };
    use crate::{AccelYParams, ModelMeshCache, ModelMeshCacheStats, move_col_extra};
    use deadlib_present::actors::{FlatDraw, SpriteSource};
    use deadlib_render_core::BlendMode;
    use deadsync_core::input::MAX_COLS;
    use deadsync_core::note::NoteType;
    use deadsync_core::timing::beat_to_note_row;
    use deadsync_noteskin::{
        ModelDrawState, ModelMesh, ModelVertex, NoteskinSlot, SpriteDefinition,
    };
    use deadsync_rules::note::{HoldData, Note, NoteCountStat};
    use deadsync_rules::scroll::ScrollSpeedSetting;
    use deadsync_rules::timing::{
        DelaySegment, ScrollSegment, SpeedSegment, SpeedUnit, StopSegment, TimingData,
        TimingSegments, WarpSegment,
    };
    use std::cell::Cell;
    use std::sync::Arc;

    struct GlowSlot {
        def: SpriteDefinition,
        model: Option<ModelMesh>,
        model_actor: Option<Arc<()>>,
        sprite_mesh: bool,
        cull_back: bool,
        texture: Arc<str>,
        draw: ModelDrawState,
        frame_count: usize,
        actor_frame_child: bool,
    }

    impl GlowSlot {
        fn sprite() -> Self {
            Self {
                def: SpriteDefinition {
                    size: [64, 64],
                    ..SpriteDefinition::default()
                },
                model: None,
                model_actor: None,
                sprite_mesh: false,
                cull_back: true,
                texture: Arc::from("glow-slot"),
                draw: ModelDrawState::default(),
                frame_count: 1,
                actor_frame_child: false,
            }
        }

        fn model() -> Self {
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
                ..Self::sprite()
            }
        }
    }

    impl NoteskinSlot for GlowSlot {
        fn sprite_def(&self) -> &SpriteDefinition {
            &self.def
        }

        fn source_size(&self) -> [i32; 2] {
            [64, 64]
        }

        fn texture_key_shared(&self) -> Arc<str> {
            self.texture.clone()
        }

        fn model(&self) -> Option<&ModelMesh> {
            self.model.as_ref()
        }

        fn model_actor_id(&self) -> Option<usize> {
            self.model_actor.as_ref().map(|actor| Arc::as_ptr(actor) as usize)
        }

        fn model_is_sprite_mesh(&self) -> bool {
            self.sprite_mesh
        }

        fn model_cull_back(&self) -> bool {
            self.cull_back
        }

        fn base_rot_sin_cos(&self) -> [f32; 2] {
            [0.0, 1.0]
        }

        fn actor_frame_child(&self) -> bool {
            self.actor_frame_child
        }

        fn frame_index(&self, time: f32, _beat: f32) -> usize {
            (13 + (time * 20.0).floor() as usize) % self.frame_count
        }

        fn frame_count(&self) -> usize {
            self.frame_count
        }

        fn frame_index_from_phase(&self, _phase: f32) -> usize {
            0
        }

        fn uv_for_frame_at(&self, frame: usize, _elapsed: f32) -> [f32; 4] {
            [
                frame as f32 / self.frame_count as f32,
                0.0,
                (frame + 1) as f32 / self.frame_count as f32,
                1.0,
            ]
        }

        fn model_draw_at(&self, _time: f32, _beat: f32) -> ModelDrawState {
            self.draw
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

    fn layer_request(slot: &GlowSlot) -> NoteLayerRequest<'_, GlowSlot> {
        NoteLayerRequest {
            slot_index: None,
            slot_pose_is_unmodified: false,
            slot,
            draw: ModelDrawState::default(),
            model_center: [10.0, 20.0],
            sprite_center: [30.0, 40.0],
            size: [48.0, 56.0],
            uv: [0.1, 0.2, 0.7, 0.8],
            rotation_y_deg: 12.0,
            model_rotation_z_deg: 23.0,
            sprite_rotation_z_deg: 34.0,
            tint: [0.2, 0.3, 0.4, 0.5],
            glow_alpha: 0.75,
            blend: BlendMode::Alpha,
            z: 140,
            world_z: 9.0,
            spline_zoom: [1.0; 3],
            prefer_sprite: false,
        }
    }

    fn timing() -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                ..TimingSegments::default()
            },
            &[],
        )
    }

    fn request(
        timing: &TimingData,
        scroll_speed: ScrollSpeedSetting,
        visible_beat: f32,
    ) -> ScrollTravelRequest<'_> {
        ScrollTravelRequest {
            timing,
            accel: AccelYParams::default(),
            random_speed: 0.0,
            stage_seed: 0,
            scroll_speed,
            current_time_ns: timing.get_time_for_beat_ns(visible_beat),
            visible_beat,
            search_beat: visible_beat,
            scroll_reference_bpm: 120.0,
            music_rate: 1.0,
            edit_beat_spacing: false,
            draw_distance_after_targets: 64.0,
            draw_distance_before_targets: 64.0,
            field_zoom: 1.0,
            expand_seconds: 0.0,
            effect_height: 640.0,
            screen_height: 720.0,
            note_count_stats: &[],
            arrow_effect_time_s: 0.0,
            tipsy_time_s: None,
            lane_tipsy: 0.0,
            lane_tipsy_offset: 0.0,
            lane_tipsy_speed: 0.0,
            lane_move_y: &[],
        }
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= 0.001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn flat_note_layer_emits_diffuse_then_glow() {
        let mut slot = GlowSlot::sprite();
        slot.def.mirror_h = true;
        slot.def.mirror_v = true;
        let mut request = layer_request(&slot);
        request.draw.blend_add = true;
        request.draw.fade = [0.1, 0.2, 0.3, 0.4];
        let source_calls = Cell::new(0);
        let source = |_: &GlowSlot| {
            source_calls.set(source_calls.get() + 1);
            SpriteSource::static_texture("flat-layer")
        };
        let mut draws = Vec::new();

        compose_flat_note_layer(&mut draws, &mut ModelMeshCache::default(), request, &source);

        assert_eq!(source_calls.get(), 1);
        let [FlatDraw::Sprite(diffuse), FlatDraw::Sprite(glow)] = draws.as_slice() else {
            panic!("sprite note layer should emit diffuse and glow sprites");
        };
        assert_eq!(diffuse.center, [30.0, 40.0]);
        assert_eq!(diffuse.world_z, 9.0);
        assert_eq!(diffuse.size, [48.0, 56.0]);
        assert_eq!(diffuse.source.texture_key(), Some("flat-layer"));
        assert_eq!(diffuse.tint, [0.2, 0.3, 0.4, 0.5]);
        assert_eq!(diffuse.glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(diffuse.uv_rect, [0.1, 0.2, 0.7, 0.8]);
        assert!(diffuse.flip_x);
        assert!(diffuse.flip_y);
        assert_eq!(diffuse.fade, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(diffuse.blend, BlendMode::Alpha);
        assert_eq!(diffuse.rot_y_deg, 12.0);
        assert_eq!(diffuse.rot_z_deg, 34.0);
        assert_eq!(diffuse.z, 140);
        assert_eq!(glow.tint, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(glow.glow, [1.0, 1.0, 1.0, 0.75]);
        assert_eq!(glow.blend, BlendMode::Add);
        assert_eq!(glow.center, diffuse.center);
        assert_eq!(glow.world_z.to_bits(), diffuse.world_z.to_bits());
        assert_eq!(glow.size, diffuse.size);
        assert_eq!(glow.source.texture_key(), diffuse.source.texture_key());
        assert_eq!(glow.uv_rect, diffuse.uv_rect);
        assert_eq!((glow.flip_x, glow.flip_y), (diffuse.flip_x, diffuse.flip_y));
        assert_eq!(glow.fade, diffuse.fade);
        assert_eq!(glow.rot_y_deg, diffuse.rot_y_deg);
        assert_eq!(glow.rot_z_deg, diffuse.rot_z_deg);
        assert_eq!(glow.z, diffuse.z);
    }

    #[test]
    fn flat_note_sprite_preserves_small_signed_mini_scale() {
        let mut slot = GlowSlot::sprite();
        slot.def.mirror_h = true;
        for zoom in [0.0, 0.005, -0.005] {
            let mut request = layer_request(&slot);
            request.size = [64.0 * zoom; 2];
            let mut draws = Vec::new();
            compose_flat_note_layer(
                &mut draws,
                &mut ModelMeshCache::default(),
                request,
                &|_| SpriteSource::static_texture("flat-layer"),
            );
            assert_eq!(draws.len(), 2, "diffuse and glow share the signed scale");
            for draw in draws {
                let FlatDraw::Sprite(sprite) = draw else {
                    panic!("sprite notes retain their presentation path")
                };
                assert_eq!(sprite.size, [64.0 * zoom.abs(); 2]);
                assert_eq!(sprite.flip_x, !(zoom < 0.0));
                assert_eq!(sprite.flip_y, zoom < 0.0);
                assert_eq!(sprite.center, [30.0, 40.0]);
            }
        }
    }

    fn assert_shared_model_geometry(
        slot: &GlowSlot,
        cache: &mut ModelMeshCache,
        draws: &[FlatDraw],
    ) {
        use deadlib_present::actors::FlatMeshVertices;

        let (key, vertices) = cache.model_geometry(slot).expect("cached model");
        assert_ne!(key, deadlib_render_core::INVALID_TMESH_CACHE_KEY);
        for draw in draws {
            let FlatDraw::TexturedMesh(mesh) = draw else {
                panic!("expected a model draw");
            };
            let FlatMeshVertices::Shared(shared) = &mesh.vertices else {
                panic!("model passes must share the cached geometry");
            };
            assert_eq!(mesh.geom_cache_key, key);
            assert!(Arc::ptr_eq(shared, &vertices));
        }
    }

    #[test]
    fn note_layer_model_reuses_cached_geometry_for_diffuse_and_glow() {
        let slot = GlowSlot::model();
        let mut draws = Vec::new();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.begin_hit_stats(true);

        for _ in 0..2 {
            let mut request = layer_request(&slot);
            request.draw.tint = [0.5, -0.25, 0.75, -0.0];
            request.draw.rot = [13.0, 27.0, 31.0];
            request.draw.zoom = [0.8, 1.2, 0.6];
            request.draw.pos = [1.0, 2.0, 3.0];
            compose_flat_note_layer(&mut draws, &mut cache, request, &|_| {
                panic!("model-backed note layer must not resolve a sprite source")
            });
        }

        assert_eq!(draws.len(), 4);
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 1,
                saturated_misses: 0,
            }
        );
        let FlatDraw::TexturedMesh(mesh) = &draws[0] else {
            panic!("model-backed diffuse pass should emit a textured mesh");
        };
        assert_eq!(mesh.offset, [10.0, 20.0]);
        assert_eq!(
            mesh.tint.map(f32::to_bits),
            [0.1_f32, -0.075, 0.3, -0.0].map(f32::to_bits)
        );
        assert_eq!(mesh.glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(mesh.blend, BlendMode::Alpha);
        assert_eq!(mesh.world_z, 9.0);
        assert_eq!(mesh.z, 140);

        let FlatDraw::TexturedMesh(glow) = &draws[1] else {
            panic!("model-backed glow pass should follow the diffuse pass");
        };
        assert_eq!(
            glow.tint.map(f32::to_bits),
            [0.5_f32, -0.25, 0.75, -0.0].map(f32::to_bits)
        );
        assert_eq!(glow.glow, [1.0, 1.0, 1.0, 0.75]);
        assert_eq!(
            glow.local_transform.to_cols_array().map(f32::to_bits),
            mesh.local_transform.to_cols_array().map(f32::to_bits)
        );
        assert_eq!(glow.offset, mesh.offset);
        assert_eq!(glow.world_z.to_bits(), mesh.world_z.to_bits());
        assert_eq!(glow.uv_scale, mesh.uv_scale);
        assert_eq!(glow.uv_offset, mesh.uv_offset);
        assert_eq!(glow.uv_tex_shift, mesh.uv_tex_shift);
        assert_shared_model_geometry(&slot, &mut cache, &draws);
        assert_eq!(glow.texture, mesh.texture);
        assert_eq!(glow.blend, mesh.blend);
        assert_eq!(glow.depth_test, mesh.depth_test);
        assert_eq!(glow.z, mesh.z);
    }

    #[test]
    fn note_model_meshes_emit_all_diffuse_before_all_glow() {
        let actor = Arc::new(());
        let layers = ["cells", "scroller"].map(|texture| {
            let mut slot = named_slot(GlowSlot::model(), texture);
            slot.model_actor = Some(Arc::clone(&actor));
            slot
        });
        let mut draws = Vec::new();
        let mut cache = ModelMeshCache::default();
        compose_flat_note_layers(&mut draws, &layers, None, |_, slot, draws| {
            compose_flat_note_layer(draws, &mut cache, layer_request(slot), &|_| {
                panic!("model-backed note layers must retain their geometry")
            });
        });

        let passes: Vec<_> = draws
            .iter()
            .map(|draw| {
                let FlatDraw::TexturedMesh(mesh) = draw else {
                    panic!("Model material must emit a mesh")
                };
                let glow = mesh.glow[3] > 0.0;
                assert_eq!(mesh.tint[3], if glow { 0.0 } else { 0.5 });
                assert_eq!(mesh.glow[3], if glow { 0.75 } else { 0.0 });
                assert!(mesh.depth_test && mesh.depth_write);
                (mesh.texture.texture_key().unwrap(), glow)
            })
            .collect();
        // Model::DrawPrimitives visits every mesh in each material pass.
        assert_eq!(
            passes,
            [
                ("cells", false),
                ("scroller", false),
                ("cells", true),
                ("scroller", true),
            ]
        );
    }

    #[test]
    fn note_model_passes_preserve_adjacent_actors_sharing_assets() {
        let actors = [Arc::new(()), Arc::new(())];
        let shared_model = GlowSlot::model().model.unwrap();
        let shared_texture: Arc<str> = Arc::from("shared-model-texture");
        let mut layers = [
            GlowSlot::sprite(),
            GlowSlot::model(),
            GlowSlot::model(),
            GlowSlot::model(),
            GlowSlot::model(),
            GlowSlot::sprite(),
        ];
        for (index, slot) in layers.iter_mut().enumerate() {
            slot.texture = Arc::clone(&shared_texture);
            slot.actor_frame_child = true;
            if slot.model.is_some() {
                // Both adjacent Models use the same retained asset; only their
                // per-actor identities distinguish their draw boundaries.
                slot.model = Some(shared_model.clone());
                slot.model_actor = Some(Arc::clone(&actors[(index - 1) / 2]));
            }
        }
        let mut draws = Vec::new();
        let mut cache = ModelMeshCache::default();
        compose_flat_note_layers(&mut draws, &layers, Some(&[1, 3, 5, 6]), |index, slot, draws| {
            let mut request = layer_request(slot);
            request.model_center[0] = index as f32;
            request.sprite_center[0] = index as f32;
            compose_flat_note_layer(draws, &mut cache, request, &|slot| {
                SpriteSource::Texture(Arc::clone(&slot.texture))
            });
        });
        let passes: Vec<_> = draws
            .iter()
            .map(|draw| match draw {
                FlatDraw::TexturedMesh(mesh) => (mesh.offset[0] as usize, mesh.glow[3] > 0.0),
                FlatDraw::Sprite(sprite) => (sprite.center[0] as usize, sprite.glow[3] > 0.0),
                draw => panic!("unexpected note layer {draw:?}"),
            })
            .collect();
        assert_eq!(
            passes,
            [
                (0, false),
                (0, true),
                (1, false),
                (2, false),
                (1, true),
                (2, true),
                (3, false),
                (4, false),
                (3, true),
                (4, true),
                (5, false),
                (5, true),
            ]
        );
    }

    #[test]
    fn tap_models_preserve_depth_and_xyz_while_sprite_masks_stay_flat() {
        for sprite_mesh in [false, true] {
            let mut slot = GlowSlot::model();
            slot.sprite_mesh = sprite_mesh;
            // A two-sided native Model still uses depth; culling is independent.
            slot.cull_back = false;
            let mut draws = Vec::new();
            let mut cache = ModelMeshCache::with_capacity(1);
            for _ in 0..2 {
                let mut request = layer_request(&slot);
                request.size = [64.0; 2];
                request.model_rotation_z_deg = 0.0;
                request.draw.pos = [3.0, -5.0, 7.0];
                request.draw.zoom = [2.0, 3.0, 4.0];
                compose_flat_note_layer(&mut draws, &mut cache, request, &|_| {
                    panic!("retained mesh must not resolve a sprite source")
                });
            }
            assert_eq!(draws.len(), 4, "two taps with diffuse and glow passes");
            for draw in draws {
                let FlatDraw::TexturedMesh(mesh) = draw else {
                    panic!("retained note geometry must remain a mesh")
                };
                assert_eq!(mesh.depth_test, !sprite_mesh);
                assert_eq!(mesh.depth_write, !sprite_mesh);
                assert!(
                    !mesh.clear_depth && !mesh.clear_depth_after,
                    "individual material passes leave depth isolation to the whole-note composer"
                );
                assert_eq!(mesh.cull_mode, deadlib_render_core::CullMode::None);
                assert_eq!(mesh.offset, [10.0, 20.0]);
                assert_eq!(mesh.world_z, 9.0);
                assert_eq!(
                    mesh.local_transform * deadlib_math::Vec4::new(1.0, 2.0, 3.0, 1.0),
                    deadlib_math::Vec4::new(5.0, -11.0, 19.0, 1.0),
                    "native Model Y flip precedes actor translation and shared camera projection",
                );
            }
        }
    }

    fn named_slot(mut slot: GlowSlot, key: &'static str) -> GlowSlot {
        slot.texture = Arc::from(key);
        slot
    }

    fn mine_request<'a>(
        layers: &'a [GlowSlot],
        gradient_slot: Option<&'a GlowSlot>,
    ) -> MineLayerRequest<'a, GlowSlot> {
        MineLayerRequest {
            fast_note_rendering: false,
            layers,
            bindings: None,
            bindings_after_gradient: None,
            gradient_slot,
            gradient_size_ratio: 0.25,
            center: [30.0, 40.0],
            mine_uv_phase: 0.25,
            mine_fill_phase: 0.5,
            elapsed_s: 2.0,
            display_time_s: 3.0,
            current_beat: 4.0,
            uv_translation: [0.1, 0.2],
            rotation_x_deg: 0.0,
            rotation_y_deg: 12.0,
            note_rotation_z_deg: 5.0,
            alpha: 0.8,
            glow_alpha: 0.6,
            note_z: 140,
            world_z: 9.0,
            spline_zoom: [1.0; 3],
            prefer_sprite: false,
        }
    }

    #[test]
    fn mine_sprite_rotation_matches_itg_actor_sum() {
        // Actor::BeginDraw adds BaseRotationZ and rotationz in y-down space.
        // Flat sprites use y-up space, so both contributions change sign.
        for base in [90, 0, 180, -90] {
            for actor in [-36.0, 0.0, 36.0, 90.0] {
                let mut slot = GlowSlot::sprite();
                slot.def.rotation_deg = base;
                slot.draw.rot[2] = actor;
                let mut request = mine_request(std::slice::from_ref(&slot), None);
                request.note_rotation_z_deg = 5.0;
                let mut draws = Vec::new();
                compose_flat_mine_layers(
                    &mut draws,
                    &mut ModelMeshCache::default(),
                    request,
                    &|_| [64.0; 2],
                    &|slot| SpriteSource::Texture(slot.texture.clone()),
                );
                for draw in draws {
                    let FlatDraw::Sprite(sprite) = draw else {
                        panic!("mine sprite")
                    };
                    assert_eq!(sprite.rot_z_deg, -(base as f32 + actor) + 5.0);
                }
            }
        }
    }

    #[test]
    fn mine_layers_order_gradient_before_frame_sprite_passes() {
        let fill = named_slot(GlowSlot::sprite(), "mine-fill");
        let gradient = named_slot(GlowSlot::sprite(), "mine-gradient");
        let mut frame = named_slot(GlowSlot::sprite(), "mine-frame");
        frame.def.rotation_deg = 10;
        frame.draw.rot[2] = 3.0;
        let mut draws = Vec::new();
        let mut cache = ModelMeshCache::default();
        let size_calls = Cell::new(0);

        compose_flat_mine_layers(
            &mut draws,
            &mut cache,
            mine_request(&[fill, frame], Some(&gradient)),
            &|slot| {
                size_calls.set(size_calls.get() + 1);
                assert_eq!(slot.texture.as_ref(), "mine-frame");
                [70.0, 72.0]
            },
            &|slot| SpriteSource::Texture(slot.texture.clone()),
        );

        assert_eq!(draws.len(), 4);
        assert_eq!(size_calls.get(), 1);
        assert_eq!(cache.stats(), ModelMeshCacheStats::default());
        let keys = draws
            .iter()
            .map(|draw| match draw {
                FlatDraw::Sprite(sprite) => sprite.source.texture_key().unwrap_or_default(),
                draw => panic!("mine sprite path emitted {draw:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            ["mine-gradient", "mine-gradient", "mine-frame", "mine-frame"]
        );

        let FlatDraw::Sprite(sprite) = &draws[0] else {
            unreachable!();
        };
        let deadlib_present::actors::FlatSprite {
            size,
            tint,
            glow,
            z,
            world_z,
            rot_y_deg,
            rot_z_deg,
            ..
        } = sprite;
        assert_eq!(*size, [17.5, 18.0]);
        assert_eq!(*tint, [1.0, 1.0, 1.0, 0.8]);
        assert_eq!(*glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(*z, 138);
        assert_eq!(*world_z, 9.0);
        assert_eq!(*rot_y_deg, 0.0);
        assert_eq!(*rot_z_deg, 0.0);

        let FlatDraw::Sprite(sprite) = &draws[2] else {
            unreachable!();
        };
        let deadlib_present::actors::FlatSprite {
            size,
            tint,
            glow,
            z,
            world_z,
            rot_y_deg,
            rot_z_deg,
            ..
        } = sprite;
        assert_eq!(*size, [70.0, 72.0]);
        assert_eq!(*tint, [1.0, 1.0, 1.0, 0.8]);
        assert_eq!(*glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(*z, 140);
        assert_eq!(*world_z, 9.0);
        assert_eq!(*rot_y_deg, 12.0);
        assert_eq!(*rot_z_deg, -8.0);
        let FlatDraw::Sprite(sprite) = &draws[3] else {
            unreachable!();
        };
        assert_eq!(sprite.tint, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(sprite.glow, [1.0, 1.0, 1.0, 0.6]);
    }

    #[test]
    fn mine_sprite_layers_keep_child_clock_size_and_opacity() {
        let mut arrow = named_slot(GlowSlot::sprite(), "arrow");
        arrow.actor_frame_child = true;
        let mut spark = named_slot(GlowSlot::sprite(), "spark");
        spark.actor_frame_child = true;
        spark.frame_count = 16;
        spark.draw.zoom = [1.2, 1.2, 1.0];
        spark.draw.rot[2] = 90.0;
        let layers = [arrow, spark];
        for (time, frame) in [(0.001, 13), (0.201, 1)] {
            let mut request = mine_request(&layers, None);
            request.elapsed_s = time;
            request.mine_uv_phase = 0.75;
            request.uv_translation = [0.0, 0.0];
            request.note_rotation_z_deg = 0.0;
            request.glow_alpha = 0.0;
            let mut draws = Vec::new();
            compose_flat_mine_layers(
                &mut draws,
                &mut ModelMeshCache::default(),
                request,
                &|slot| {
                    if slot.texture.as_ref() == "spark" {
                        [80.0, 64.0]
                    } else {
                        [64.0, 64.0]
                    }
                },
                &|slot| SpriteSource::Texture(slot.texture.clone()),
            );
            let [FlatDraw::Sprite(arrow), FlatDraw::Sprite(spark)] = draws.as_slice() else {
                panic!("expected the authored arrow and spark");
            };
            assert_eq!(arrow.source.texture_key(), Some("arrow"));
            assert_eq!(arrow.size, [64.0, 64.0]);
            assert_eq!(arrow.tint, [1.0, 1.0, 1.0, 0.8]);
            assert_eq!(spark.source.texture_key(), Some("spark"));
            assert_eq!(spark.size, [96.0, 76.8]);
            assert_eq!(spark.rot_z_deg, -90.0);
            assert_eq!(
                spark.uv_rect,
                [frame as f32 / 16.0, 0.0, (frame + 1) as f32 / 16.0, 1.0]
            );
        }
    }

    #[test]
    fn mine_sizing_preserves_gradient_selection_and_dimensions() {
        // kind: 0 = absent, 1 = sprite, 2 = animated sprite, 3 = model, 4 = hidden sprite.
        let cases: &[(u8, u8, bool, &[&str])] = &[
            (1, 1, true, &["gradient", "frame"]),
            (1, 3, true, &["gradient", "frame"]),
            (1, 1, false, &["fill", "frame"]),
            (1, 0, true, &["fill"]),
            (0, 1, true, &["frame"]),
            (2, 1, true, &["fill", "frame"]),
            (3, 1, true, &["fill", "frame"]),
            (4, 1, true, &["gradient", "frame"]),
            (1, 4, true, &["gradient"]),
            (4, 1, false, &["frame"]),
            (1, 4, false, &["fill"]),
            (0, 0, true, &[]),
        ];
        let slot_for_kind = |kind, key| {
            let mut slot = named_slot(
                if kind == 3 {
                    GlowSlot::model()
                } else {
                    GlowSlot::sprite()
                },
                key,
            );
            slot.frame_count = if kind == 2 { 2 } else { 1 };
            slot.draw.visible = kind != 4;
            slot
        };
        for &(fill_kind, frame_kind, has_gradient, expected_layers) in cases {
            let gradient = named_slot(GlowSlot::sprite(), "gradient");
            for frame_size in [
                [72.3, 80.7],
                [0.0, -0.0],
                [f32::NAN, 80.7],
                [f32::INFINITY, 80.7],
            ] {
                for ratio in [0.37, 0.0, -0.0, -1.0, f32::NAN, f32::INFINITY] {
                    let fill_sizes = Cell::new(0);
                    let frame_sizes = Cell::new(0);
                    let size_for_slot = |slot: &GlowSlot| match slot.texture.as_ref() {
                        "fill" => {
                            fill_sizes.set(fill_sizes.get() + 1);
                            [61.3, 65.7]
                        }
                        "frame" => {
                            frame_sizes.set(frame_sizes.get() + 1);
                            frame_size
                        }
                        _ => panic!("gradient must use frame dimensions"),
                    };
                    let layers: Vec<_> = [
                        (fill_kind != 0).then(|| slot_for_kind(fill_kind, "fill")),
                        (frame_kind != 0).then(|| slot_for_kind(frame_kind, "frame")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    let mut request = mine_request(&layers, has_gradient.then_some(&gradient));
                    request.gradient_size_ratio = ratio;
                    let mut draws = Vec::new();
                    compose_flat_mine_layers(
                        &mut draws,
                        &mut ModelMeshCache::default(),
                        request,
                        &size_for_slot,
                        &|slot| SpriteSource::Texture(slot.texture.clone()),
                    );
                    let gradient_size = [frame_size[0] * ratio, frame_size[1] * ratio];
                    let gradient_visible = ratio > 0.0
                        && gradient_size
                            .iter()
                            .all(|size| size.is_finite() && size.abs() > 0.0);
                    let expected = expected_layers
                        .iter()
                        .copied()
                        .filter(|key| *key != "gradient" || gradient_visible)
                        .flat_map(|key| [key, key])
                        .collect::<Vec<_>>();
                    let actual = draws
                        .iter()
                        .map(|draw| match draw {
                            FlatDraw::Sprite(sprite) => sprite.source.texture_key().unwrap(),
                            FlatDraw::TexturedMesh(mesh) => {
                                mesh.texture.texture_key().expect("asset mesh")
                            }
                            _ => panic!("unexpected mine draw"),
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        actual, expected,
                        "case={fill_kind}/{frame_kind}/{has_gradient}, ratio={ratio}"
                    );
                    assert_eq!(frame_sizes.get(), usize::from(frame_kind != 0));
                    assert_eq!(
                        fill_sizes.get(),
                        usize::from(expected_layers.contains(&"fill"))
                    );
                    for (index, draw) in draws.iter().enumerate() {
                        let FlatDraw::Sprite(sprite) = draw else {
                            continue;
                        };
                        let key = sprite.source.texture_key().unwrap();
                        let (size, z, alpha) = match key {
                            "gradient" => (gradient_size, 138, 0.8),
                            "fill" => ([61.3, 65.7], 140, 0.8),
                            "frame" => (frame_size, 140, 0.8),
                            _ => unreachable!(),
                        };
                        let signed_size = [
                            if sprite.flip_x { -sprite.size[0] } else { sprite.size[0] },
                            if sprite.flip_y { -sprite.size[1] } else { sprite.size[1] },
                        ];
                        // Zero-area draws may normalize -0.0 to +0.0. Keep
                        // finite, nonzero and invalid-size propagation exact.
                        let geometry_bits = |value: f32| {
                            if value == 0.0 { 0 } else { value.to_bits() }
                        };
                        assert_eq!(signed_size.map(geometry_bits), size.map(geometry_bits));
                        assert_eq!(sprite.z, z);
                        assert_eq!(sprite.center, [30.0, 40.0]);
                        assert_eq!(sprite.world_z, 9.0);
                        assert_eq!(sprite.blend, BlendMode::Alpha);
                        assert_eq!(
                            sprite.tint,
                            [1.0, 1.0, 1.0, if index % 2 == 0 { alpha } else { 0.0 }]
                        );
                        assert_eq!(
                            sprite.glow,
                            [1.0, 1.0, 1.0, if index % 2 == 0 { 0.0 } else { 0.6 }]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fast_note_rendering_preserves_depth_across_mine_models() {
        let layers = [GlowSlot::model()];
        let mut request = mine_request(&layers, None);
        request.fast_note_rendering = true;
        let mut draws = Vec::new();
        compose_flat_mine_layers(
            &mut draws,
            &mut ModelMeshCache::default(),
            request,
            &|_| [64.0; 2],
            &|slot| SpriteSource::Texture(slot.texture.clone()),
        );
        assert!(!draws.is_empty());
        for draw in draws {
            let FlatDraw::TexturedMesh(mesh) = draw else {
                panic!("mine mesh")
            };
            assert!(mesh.depth_test && !mesh.clear_depth && !mesh.clear_depth_after);
        }
    }

    #[test]
    fn mine_models_draw_every_mesh_in_authored_order() {
        let mut layers = ["core", "inner", "ornament", "decoration", "shine"]
            .map(|key| named_slot(GlowSlot::model(), key));
        for slot in &mut layers {
            slot.draw.zoom = [0.75; 3];
            slot.draw.rot[2] = 30.0;
            slot.draw.tint[3] = 0.5;
        }
        for hidden in [None, Some(0), Some(2)] {
            for (i, slot) in layers.iter_mut().enumerate() {
                slot.draw.visible = hidden != Some(i);
            }
            let mut draws = Vec::new();
            compose_flat_mine_layers(
                &mut draws,
                &mut ModelMeshCache::default(),
                mine_request(&layers, None),
                &|_| [64.0; 2],
                &|slot| SpriteSource::Texture(slot.texture.clone()),
            );
            let expected: Vec<_> = layers
                .iter()
                .enumerate()
                .filter(|(index, _)| Some(*index) != hidden)
                .flat_map(|(_, slot)| [slot.texture.as_ref(); 2])
                .collect();
            let actual: Vec<_> = draws
                .iter()
                .map(|draw| {
                    let FlatDraw::TexturedMesh(mesh) = draw else {
                        panic!("mine mesh")
                    };
                    assert_eq!(mesh.z, 140);
                    assert_eq!(mesh.world_z, 9.0);
                    mesh.texture.texture_key().expect("asset mesh")
                })
                .collect();
            assert_eq!(actual, expected);
            for (i, draw) in draws.iter().enumerate() {
                let FlatDraw::TexturedMesh(mesh) = draw else {
                    unreachable!()
                };
                assert!(mesh.depth_test);
                assert_eq!(mesh.clear_depth, i == 0);
                assert_eq!(mesh.clear_depth_after, i + 1 == draws.len());
                // The depth projection must retain front/back separation.
                let front = mesh
                    .local_transform
                    .project_point3(deadlib_math::Vec3::new(0.0, 0.0, 1.0));
                let back = mesh
                    .local_transform
                    .project_point3(deadlib_math::Vec3::new(0.0, 0.0, -1.0));
                assert!(front.z > back.z);
            }
            let next_start = draws.len();
            compose_flat_mine_layers(
                &mut draws,
                &mut ModelMeshCache::default(),
                mine_request(&layers, None),
                &|_| [64.0; 2],
                &|slot| SpriteSource::Texture(slot.texture.clone()),
            );
            let FlatDraw::TexturedMesh(next) = &draws[next_start] else {
                unreachable!()
            };
            assert!(next.clear_depth, "each mine starts a fresh depth buffer");
            for passes in draws.chunks_exact(2) {
                let [
                    FlatDraw::TexturedMesh(diffuse),
                    FlatDraw::TexturedMesh(glow),
                ] = passes
                else {
                    panic!("diffuse and glow mesh passes")
                };
                assert_eq!(diffuse.tint[3], 0.4);
                assert_eq!(glow.glow[3], 0.6);
            }
        }
    }

    #[test]
    fn mine_layers_model_fill_reuses_geometry_for_glow() {
        let mut fill = named_slot(GlowSlot::model(), "mine-model-fill");
        fill.def.rotation_deg = 10;
        fill.draw.rot[2] = 3.0;
        let mut draws = Vec::new();
        let mut cache = ModelMeshCache::with_capacity(1);
        cache.begin_hit_stats(true);
        let source_calls = Cell::new(0);

        compose_flat_mine_layers(
            &mut draws,
            &mut cache,
            mine_request(std::slice::from_ref(&fill), None),
            &|_| [64.0, 66.0],
            &|_| {
                source_calls.set(source_calls.get() + 1);
                SpriteSource::static_texture("unused")
            },
        );

        assert_eq!(draws.len(), 2);
        assert_eq!(source_calls.get(), 0);
        assert_eq!(
            cache.stats(),
            ModelMeshCacheStats {
                hits: 1,
                misses: 1,
                saturated_misses: 0,
            }
        );
        let FlatDraw::TexturedMesh(mesh) = &draws[0] else {
            panic!("model-backed mine fill should emit a textured mesh");
        };
        assert_eq!(mesh.tint[..3], [1.0, 1.0, 1.0]);
        assert_near(mesh.tint[3], 0.8);
        assert_eq!(mesh.glow, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(mesh.z, 140);
        assert_eq!(mesh.world_z, 9.0);
        let FlatDraw::TexturedMesh(mesh) = &draws[1] else {
            unreachable!();
        };
        assert_eq!(mesh.tint, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(mesh.glow, [1.0, 1.0, 1.0, 0.6]);
        assert_shared_model_geometry(&fill, &mut cache, &draws);
    }

    fn note(beat: f32) -> Note {
        Note {
            participant: None,
            beat,
            quantization_idx: 0,
            column: 0,
            note_type: NoteType::Tap,
            row_index: beat_to_note_row(beat).max(0) as usize,
            result: None,
            early_result: None,
            hold: None,
            mine_result: None,
            is_fake: false,
            can_be_judged: true,
        }
    }

    fn hold(beat: f32, end_beat: f32) -> Note {
        let mut note = note(beat);
        note.note_type = NoteType::Hold;
        note.hold = Some(HoldData {
            end_row_index: beat_to_note_row(end_beat).max(0) as usize,
            end_beat,
            result: None,
            life: 1.0,
            let_go_started_at: None,
            let_go_starting_life: 1.0,
            last_held_row_index: note.row_index,
            last_held_beat: beat,
        });
        note
    }

    #[test]
    fn projects_cmod_xmod_mmod_and_edit_spacing() {
        let timing = timing();

        let mut cmod_request = request(&timing, ScrollSpeedSetting::CMod(600.0), 4.0);
        cmod_request.music_rate = 2.0;
        let cmod = scroll_travel(cmod_request);
        assert_near(cmod.raw_beat(5.0), 160.0);
        assert_near(cmod.adjusted(cmod.raw_beat(5.0)), 160.0);

        let xmod = scroll_travel(request(&timing, ScrollSpeedSetting::XMod(2.0), 4.0));
        assert_near(xmod.raw_beat(5.0), 64.0);
        assert_near(xmod.adjusted(xmod.raw_beat(5.0)), 128.0);

        let mmod = scroll_travel(request(&timing, ScrollSpeedSetting::MMod(600.0), 4.0));
        assert_near(mmod.raw_beat(5.0), 64.0);
        assert_near(mmod.adjusted(mmod.raw_beat(5.0)), 320.0);

        let scrolled_timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                scrolls: vec![ScrollSegment {
                    beat: 0.0,
                    ratio: 0.25,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let displayed = scroll_travel(request(
            &scrolled_timing,
            ScrollSpeedSetting::XMod(2.0),
            4.0,
        ));
        let mut edit_request = request(&scrolled_timing, ScrollSpeedSetting::XMod(2.0), 4.0);
        edit_request.edit_beat_spacing = true;
        let edit = scroll_travel(edit_request);
        assert_near(displayed.raw_beat(5.0), 16.0);
        assert_near(edit.raw_beat(5.0), 64.0);
        assert_near(edit.adjusted(edit.raw_beat(5.0)), 128.0);
    }

    #[test]
    fn collapsed_and_lane_cached_random_speed_keep_stable_seeds() {
        for (input, expected) in [
            (0, 3_519_870_697),
            (1, 2_165_703_038),
            (0x1234_5678, 635_173_569),
            (u32::MAX, 579_071_060),
        ] {
            assert_eq!(random_speed_seed(input), expected);
        }

        for stage_seed in [0, 1, 0x1234_5678, u32::MAX] {
            for note_row in [i32::MIN, -192, -1, 0, 1, 192, i32::MAX] {
                for local_col in 0..MAX_COLS {
                    let input = stage_seed
                        .wrapping_add((note_row as u32).wrapping_shl(8))
                        .wrapping_add((local_col as u32).wrapping_mul(100));
                    let collapsed = random_speed_seed(input);
                    assert_eq!(
                        random_speed_seed_from_lane_seed(
                            random_speed_lane_seed(stage_seed, local_col),
                            note_row,
                        ),
                        collapsed,
                    );
                }
            }
        }
    }

    #[test]
    fn random_speed_matches_itg_per_note_scroll_scaling() {
        let timing = timing();
        let mut travel_request = request(&timing, ScrollSpeedSetting::XMod(1.0), 4.0);
        travel_request.random_speed = 0.5;
        travel_request.stage_seed = 0x1234_5678;
        let travel = scroll_travel(travel_request);
        let raw = travel.raw_beat(5.0);
        let base = travel.adjusted(raw);
        let first = travel.adjusted_note_for_row(raw, || beat_to_note_row(5.0), 0);
        let second = travel.adjusted_note_for_row(raw, || beat_to_note_row(5.0), 1);

        assert_eq!(
            travel
                .adjusted_note_with_peak_for_row(raw, || beat_to_note_row(5.0), 0),
            (first, true),
        );

        assert!((base..=base * 1.5).contains(&first));
        assert!((base..=base * 1.5).contains(&second));
        assert_ne!(first.to_bits(), second.to_bits());
        assert_eq!(
            travel
                .adjusted_note_for_row(-raw, || panic!("a passed note needs no row"), 0)
                .to_bits(),
            travel.adjusted(-raw).to_bits()
        );

        travel_request.random_speed = 0.0;
        let travel = scroll_travel(travel_request);
        assert_eq!(
            travel
                .adjusted_note_for_row(raw, || panic!("random speed is disabled"), 0)
                .to_bits(),
            travel.adjusted(raw).to_bits(),
        );
    }

    #[test]
    fn constant_scroll_rate_variants_are_bit_exact() {
        let timing = timing();
        for rate in [0.5_f32, 0.75, 1.0, 1.25, 2.0] {
            let mut request = request(&timing, ScrollSpeedSetting::CMod(725.0), 4.0);
            request.music_rate = rate;
            let travel = scroll_travel(request);
            let note_beat = 7.375_f32;
            let note_time_ns = timing.get_time_for_beat_ns(note_beat);
            let expected = (song_time_ns_delta_seconds(note_time_ns, request.current_time_ns)
                / rate)
                * (725.0 / 60.0)
                * ScrollSpeedSetting::ARROW_SPACING;
            assert_eq!(
                travel.raw_beat(note_beat).to_bits(),
                expected.to_bits(),
                "rate {rate}",
            );
        }
    }

    #[test]
    fn invalid_rate_and_reference_bpm_keep_existing_fallbacks() {
        let timing = timing();
        let mut cmod_request = request(&timing, ScrollSpeedSetting::CMod(600.0), 4.0);
        cmod_request.music_rate = f32::NAN;
        assert_near(scroll_travel(cmod_request).raw_beat(5.0), 320.0);

        let mut mmod_request = request(&timing, ScrollSpeedSetting::MMod(600.0), 4.0);
        mmod_request.music_rate = 0.0;
        mmod_request.scroll_reference_bpm = f32::NAN;
        let mmod = scroll_travel(mmod_request);
        assert_near(mmod.raw_beat(5.0), 64.0);
        assert_near(mmod.adjusted(mmod.raw_beat(5.0)), 64.0);
    }

    #[test]
    fn applies_brake_and_boomerang_before_post_scroll_scale() {
        let timing = timing();
        let mut brake_request = request(&timing, ScrollSpeedSetting::XMod(2.0), 0.0);
        brake_request.accel.brake = 1.0;
        let brake = scroll_travel(brake_request);
        let raw = brake.raw_beat(1.0);
        let expected = raw * (raw / brake_request.effect_height) * 2.0;
        let pre_scaled = raw * 2.0 * (raw * 2.0 / brake_request.effect_height);
        assert_near(brake.adjusted(raw), expected);
        assert_ne!(brake.adjusted(raw), pre_scaled);

        let mut boomerang_request = request(&timing, ScrollSpeedSetting::XMod(2.0), 0.0);
        boomerang_request.accel.boomerang = 1.0;
        let boomerang = scroll_travel(boomerang_request);
        let raw = boomerang.raw_beat(10.0);
        let (adjusted, before_peak) = boomerang.adjusted_with_peak(raw);
        let expected = 1.5f32.mul_add(raw, -raw * raw / boomerang_request.screen_height);
        assert!(!before_peak);
        assert_near(adjusted, expected * 2.0);
    }

    #[test]
    fn hold_endpoint_peak_is_sampled_before_random_scroll_scaling() {
        let timing = timing();
        let mut travel_request = request(&timing, ScrollSpeedSetting::XMod(2.0), 4.0);
        travel_request.accel.boomerang = 1.0;
        travel_request.accel.wave = 0.6;
        travel_request.accel.expand = 0.4;
        travel_request.random_speed = 0.5;
        let travel = scroll_travel(travel_request);
        let peak = travel_request.screen_height * 0.75;
        for raw in [-32.0, -0.0, 0.0, peak / 2.0, peak * 1.5] {
            let row = || beat_to_note_row(5.0);
            let (adjusted, before_peak) = travel.adjusted_note_with_peak_for_row(raw, row, 0);
            assert_eq!(
                adjusted.to_bits(),
                travel.adjusted_note_for_row(raw, row, 0).to_bits()
            );
            assert_eq!(before_peak, travel.adjusted_with_peak(raw).1);
        }
        assert!(
            travel
                .adjusted_note_with_peak_for_row(peak / 2.0, || 240, 0)
                .1
        );
        assert!(
            !travel
                .adjusted_note_with_peak_for_row(peak * 1.5, || 240, 0)
                .1
        );
    }

    #[test]
    fn hold_anchor_reuses_only_bit_identical_adjusted_endpoints() {
        let timing = timing();
        let mut travel_request = request(&timing, ScrollSpeedSetting::XMod(2.0), 4.0);
        travel_request.accel = AccelYParams {
            boost: 0.35,
            brake: 0.45,
            wave: 0.8,
            wave_period: 0.0,
            parabola_y: 0.0,
            expand: 0.6,
            expand_period: 0.0,
            boomerang: 0.2,
        };
        let travel = scroll_travel(travel_request);
        let head_raw = 96.0;
        let tail_raw = 384.0;
        let head_adjusted = travel.adjusted(head_raw);
        let tail_adjusted = travel.adjusted(tail_raw);
        for anchor_raw in [head_raw, tail_raw, 0.0, 240.0] {
            assert_eq!(
                travel
                    .adjusted_hold_anchor(
                        anchor_raw,
                        head_raw,
                        head_adjusted,
                        tail_raw,
                        tail_adjusted,
                    )
                    .to_bits(),
                travel.adjusted(anchor_raw).to_bits(),
            );
        }

        let identity = scroll_travel(request(&timing, ScrollSpeedSetting::XMod(2.0), 4.0));
        let negative_zero = -0.0_f32;
        let positive_zero = 0.0_f32;
        assert_eq!(
            identity
                .adjusted_hold_anchor(
                    positive_zero,
                    negative_zero,
                    identity.adjusted(negative_zero),
                    tail_raw,
                    identity.adjusted(tail_raw),
                )
                .to_bits(),
            identity.adjusted(positive_zero).to_bits(),
        );
    }

    #[test]
    fn zero_acceleration_options_select_identity_path() {
        let timing = timing();
        let mut travel_request = request(&timing, ScrollSpeedSetting::XMod(2.0), 4.0);
        travel_request.field_zoom = 0.75;
        travel_request.accel = AccelYParams {
            boost: 0.0,
            brake: -0.0,
            wave: 0.0,
            wave_period: 3.0,
            parabola_y: 0.0,
            expand: 0.0,
            expand_period: 0.0,
            boomerang: -0.0,
        };
        let travel = scroll_travel(travel_request);
        assert!(travel.accel_is_identity);
        for raw in [-128.0, -0.0, 0.0, 160.0, 640.0] {
            let expected = raw * travel.post_accel_scale;
            assert_eq!(travel.adjusted(raw).to_bits(), expected.to_bits());
            let (actual, actual_before_peak) = travel.adjusted_with_peak(raw);
            assert_eq!(actual.to_bits(), expected.to_bits());
            assert!(actual_before_peak);
        }

        travel_request.accel.wave = f32::EPSILON * 2.0;
        assert!(!scroll_travel(travel_request).accel_is_identity);
    }

    #[test]
    fn linear_visible_rows_match_the_native_search() {
        let slow = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (64.0, 196.0)],
                scrolls: vec![ScrollSegment {
                    beat: 0.0,
                    ratio: 1.0,
                }],
                speeds: vec![SpeedSegment {
                    beat: 24.0,
                    ratio: 0.6,
                    delay: 4.0,
                    unit: SpeedUnit::Beats,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let stats: Vec<_> = (0..8192)
            .map(|index| NoteCountStat {
                beat: index as f32 / 16.0,
                notes_lower: index * 3,
                notes_upper: index * 3 + 3,
            })
            .collect();
        let mut fast_ranges = 0;
        let mut ranges = 0;
        for timing in [&timing(), &slow] {
            for speed in [ScrollSpeedSetting::XMod(2.5), ScrollSpeedSetting::MMod(440.0)] {
                for frame in 0..4096 {
                    let beat = -12.0 + frame as f32 * 0.097_623;
                    let mut request = request(timing, speed, beat);
                    request.search_beat += (frame % 5) as f32 * 0.025;
                    request.music_rate = if frame % 2 == 0 { 1.0 } else { 1.25 };
                    request.field_zoom = if frame % 3 == 0 { 0.65 } else { 1.0 };
                    request.note_count_stats = if frame % 7 == 0 { &[] } else { &stats };
                    request.draw_distance_after_targets = (frame % 185) as f32 - 12.0;
                    request.draw_distance_before_targets = (frame % 620) as f32 + 40.0;
                    let travel = scroll_travel(request);
                    for extra in [0.0, crate::style::MEASURE_LINE_OVERSCAN_Y] {
                        let after = request.draw_distance_after_targets + extra;
                        let before = request.draw_distance_before_targets + extra;
                        let candidates = travel.linear_visible_rows(after, before);
                        fast_ranges += usize::from(candidates.iter().all(Option::is_some));
                        ranges += 1;
                        assert_eq!(
                            travel.visible_row_range_with_extra(extra),
                            native_visible_rows(&travel, after, before),
                            "beat={beat}, speed={speed:?}, extra={extra}, candidates={candidates:?}",
                        );
                    }
                }
            }
        }
        assert!(fast_ranges > ranges * 9 / 10, "fast ranges {fast_ranges}/{ranges}");
    }

    #[test]
    fn cmod_visible_rows_match_direct_timing_probes() {
        let changes = TimingData::from_segments(
            0.125,
            -0.041,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (4.0, 196.0), (28.0, 87.7)],
                stops: vec![StopSegment {
                    beat: 3.0,
                    duration: 0.5,
                }],
                delays: vec![DelaySegment {
                    beat: 11.0,
                    duration: 0.25,
                }],
                speeds: vec![SpeedSegment {
                    beat: 21.0,
                    ratio: 0.6,
                    delay: 0.0,
                    unit: SpeedUnit::Beats,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let stats: Vec<_> = (0..4096)
            .map(|index| NoteCountStat {
                beat: index as f32 / 16.0,
                notes_lower: index * 3,
                notes_upper: index * 3 + 3,
            })
            .collect();
        for timing in [&timing(), &changes] {
            let mut fast_ranges = 0;
            for frame in 0..4096 {
                let song_time = -2_501_034_862 + i64::from(frame) * 7_312_641;
                let beat = timing.get_beat_for_time_ns(song_time);
                let mut request = request(
                    timing,
                    ScrollSpeedSetting::CMod(350.0 + (frame % 490) as f32),
                    beat,
                );
                request.current_time_ns = song_time;
                request.search_beat += (frame % 5) as f32 * 0.025;
                request.music_rate = [1.0, 1.35, 0.75][frame as usize % 3];
                request.field_zoom = if frame % 7 == 0 { 0.65 } else { 1.0 };
                request.note_count_stats = if frame % 11 == 0 { &[] } else { &stats };
                let travel = scroll_travel(request);
                let after = (frame % 210) as f32 - 15.0;
                let before = (frame % 625) as f32 + 160.0;
                let cutoffs = travel.constant_visible_row_cutoffs(after, before);
                fast_ranges += usize::from(cutoffs.iter().all(Option::is_some));
                assert_eq!(
                    travel.visible_row_range_for_distances(after, before),
                    native_visible_rows(&travel, after, before),
                    "frame={frame}, beat={beat}, cutoffs={cutoffs:?}",
                );
            }
            assert!(
                fast_ranges > 4050,
                "verified both cutoffs on {fast_ranges}/4096 frames"
            );
        }
    }

    #[test]
    fn cmod_visible_rows_preserve_ties_and_fallbacks() {
        let timing = timing();
        let warped = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                warps: vec![WarpSegment {
                    beat: 4.0,
                    length: 2.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let speed = ScrollSpeedSetting::CMod(420.0);
        for timing in [&timing, &warped] {
            for wave in [0.0, 0.25] {
                for center in [-4.0, 0.0, 4.0, 5.0, 6.0, 1024.0, 65_536.0] {
                    let mut request = request(timing, speed, center);
                    request.accel.wave = wave;
                    let travel = scroll_travel(request);
                    let tail = travel.adjusted(travel.raw_beat(center + 4.5));
                    let head = -travel.adjusted(travel.raw_beat(center - 1.5));
                    for (after, before) in [
                        (head.next_down(), tail.next_down()),
                        (head, tail),
                        (head.next_up(), tail.next_up()),
                    ] {
                        if wave != 0.0 || std::ptr::eq(timing, &warped) {
                            assert_eq!(
                                travel.constant_visible_row_cutoffs(after, before),
                                [None; 2]
                            );
                        }
                        assert_eq!(
                            travel.visible_row_range_for_distances(after, before),
                            native_visible_rows(&travel, after, before),
                            "wave={wave}, center={center}, after={after}, before={before}",
                        );
                    }
                }
            }
        }
    }

    fn native_visible_rows(
        travel: &ScrollTravel<'_>,
        after: f32,
        before: f32,
    ) -> Option<(i32, i32)> {
        let stop_at_row_precision = matches!(
            travel.raw,
            RawTravel::ConstantOneRate { .. } | RawTravel::Constant { .. }
        );
        let first = find_first_displayed_beat_inner(
            travel.request.search_beat,
            after,
            travel.request.note_count_stats,
            |beat| travel.adjusted(travel.raw_beat(beat)) < -after,
            stop_at_row_precision,
        )
        .map(beat_to_note_row)?;
        let last = find_last_displayed_beat_inner(
            travel.request.search_beat,
            before,
            travel.displayed_speed_percent,
            |beat| {
                let (y, before_peak) = travel.adjusted_with_peak(travel.raw_beat(beat));
                let boomerang = travel.request.accel.boomerang != 0.0;
                (!boomerang || before_peak) && y > before
            },
            stop_at_row_precision,
        )
        .map(beat_to_note_row)?;
        Some((first, last.max(first)))
    }

    #[test]
    fn linear_row_boundaries_fall_back_to_native_rounding() {
        let timing = timing();
        for center in [0.0, -4.0, 192.0, 1024.0, 32_768.0, 65_536.0] {
            let travel = scroll_travel(request(&timing, ScrollSpeedSetting::XMod(1.0), center));
            let cutoff = center + 120.5 / 48.0;
            let distance = travel.adjusted(travel.raw_beat(cutoff));
            for before in [distance.next_down(), distance, distance.next_up()] {
                assert_eq!(travel.linear_visible_rows(64.0, before)[1], None);
                assert_eq!(
                    travel.visible_row_range_for_distances(64.0, before),
                    native_visible_rows(&travel, 64.0, before),
                );
            }
        }
    }

    #[test]
    fn zero_scroll_lead_in_preserves_visible_future_rows() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                speeds: vec![SpeedSegment {
                    beat: 0.0,
                    ratio: 0.1,
                    delay: 0.0,
                    unit: SpeedUnit::Beats,
                }],
                scrolls: vec![
                    ScrollSegment {
                        beat: 0.0,
                        ratio: 0.0,
                    },
                    ScrollSegment {
                        beat: 4.0,
                        ratio: 1.0,
                    },
                ],
                ..TimingSegments::default()
            },
            &[],
        );
        let mut request = request(&timing, ScrollSpeedSetting::XMod(1.0), -12.0);
        request.draw_distance_before_targets = 120.0;
        let travel = scroll_travel(request);
        assert_eq!(travel.linear_visible_rows(64.0, 120.0), [None; 2]);
        let range = travel
            .visible_row_range()
            .expect("finite lead-in range");
        assert!(range.1 >= beat_to_note_row(4.0), "range={range:?}");
    }

    #[test]
    fn slow_speed_range_limits_heads_and_preserves_crossing_holds() {
        for ratio in [0.1, 0.75] {
            let timing = TimingData::from_segments(
                0.0,
                0.0,
                &TimingSegments {
                    bpms: vec![(0.0, 120.0)],
                    speeds: vec![SpeedSegment {
                        beat: 0.0,
                        ratio,
                        delay: 0.0,
                        unit: SpeedUnit::Beats,
                    }],
                    ..TimingSegments::default()
                },
                &[],
            );
            let mut request = request(&timing, ScrollSpeedSetting::XMod(1.0), 96.35323);
            request.draw_distance_before_targets = 6000.0;
            let travel = scroll_travel(request);
            let range = travel
                .visible_row_range()
                .expect("finite native row range");
            let notes = vec![note(112.0), hold(112.25, 113.0), hold(113.5, 114.0)];
            let note_itg_rows: Vec<_> = notes
                .iter()
                .map(|note| beat_to_note_row(note.beat))
                .collect();
            let note_indices = [0usize, 1, 2];
            let note_bounds = lane_window_bounds_by_note_row_from_cursor(
                &note_itg_rows,
                &note_indices,
                Some(range),
                &mut LaneWindowCursor::default(),
            )
            .expect("finite row range");
            let hold_indices = [1usize, 2];
            let hold_bounds = lane_hold_window_bounds_by_note_row_from_cursor(
                &notes,
                &note_itg_rows,
                &hold_indices,
                Some(range),
                &mut LaneWindowCursor::default(),
            )
            .expect("finite row range");
            if ratio < 0.75 {
                assert_eq!(&note_indices[note_bounds.0..note_bounds.1], &[0, 1]);
                assert_eq!(&hold_indices[hold_bounds.0..hold_bounds.1], &[1]);
            } else {
                assert_eq!(&note_indices[note_bounds.0..note_bounds.1], &[0, 1, 2]);
                assert_eq!(&hold_indices[hold_bounds.0..hold_bounds.1], &[1, 2]);
            }
        }
    }

    #[test]
    fn planned_rows_bound_notes_and_keep_overlapping_holds() {
        let timing = timing();
        let travel = scroll_travel(request(&timing, ScrollSpeedSetting::XMod(1.0), 4.0));
        let range = travel.visible_row_range().expect("finite row range");
        let notes = vec![hold(2.0, 4.0), note(4.0), note(10.0)];
        let note_itg_rows = notes
            .iter()
            .map(|note| beat_to_note_row(note.beat))
            .collect::<Vec<_>>();

        let note_indices = [0usize, 1, 2];
        let note_bounds = lane_window_bounds_by_note_row_from_cursor(
            &note_itg_rows,
            &note_indices,
            Some(range),
            &mut LaneWindowCursor::default(),
        )
        .expect("finite row range");
        assert_eq!(&note_indices[note_bounds.0..note_bounds.1], &[1]);

        let hold_indices = [0usize];
        let hold_bounds = lane_hold_window_bounds_by_note_row_from_cursor(
            &notes,
            &note_itg_rows,
            &hold_indices,
            Some(range),
            &mut LaneWindowCursor::default(),
        )
        .expect("finite row range");
        assert_eq!(&hold_indices[hold_bounds.0..hold_bounds.1], &[0]);
        assert!(hold_overlaps_visible_window(0, &notes, Some(range)));
        let hold_end = notes[0].hold.as_ref().expect("hold fixture").end_beat;
        assert_near(travel.raw_beat(hold_end), 0.0);
    }

    #[test]
    fn lane_projection_scales_move_y_with_the_native_field_zoom() {
        let timing = timing();
        let move_y = [-0.25, 0.5];
        for mini in [-0.1, 0.0, 1.0, 2.0, 3.0] {
            let field_zoom = 1.0 - mini * 0.5;
            let mut request = request(&timing, ScrollSpeedSetting::XMod(1.0), 4.0);
            request.field_zoom = field_zoom;
            request.lane_move_y = &move_y;
            let travel = scroll_travel(request);
            for (column, local_offset) in [-16.0, 32.0].into_iter().enumerate() {
                let expected_offset = local_offset * field_zoom;
                assert_near(travel.lane_offset(column), expected_offset);
                for direction in [-1.0, 1.0] {
                    let raw = travel.raw_beat(5.0);
                    let expected = 100.0 + direction * travel.adjusted(raw) + expected_offset;
                    let y = travel.lane_y(column, 100.0, direction, raw);
                    assert_near(y, expected);
                    assert_near(
                        travel.adjusted_from_screen_y(column, 100.0, direction, y),
                        travel.adjusted(raw),
                    );
                }
            }
        }
    }

    #[test]
    fn lane_projection_uses_supplied_arrow_effect_time() {
        let timing = timing();
        let move_y = [0.0, 5.0];
        let mut request = request(&timing, ScrollSpeedSetting::XMod(1.0), 4.0);
        request.arrow_effect_time_s = 2.25;
        request.lane_tipsy = 0.75;
        request.lane_tipsy_offset = 2.5;
        request.lane_tipsy_speed = -0.5;
        request.lane_move_y = &move_y;
        let travel = scroll_travel(request);
        // Native UpdateTipsy output, plus the authored MoveY offset.
        let expected_offset = 3.88934255 + move_col_extra(&move_y, 1);
        assert_near(travel.lane_offset(1), expected_offset);

        let raw = travel.raw_beat(5.0);
        let y = travel.lane_y(1, 100.0, -1.0, raw);
        assert_near(y, 100.0 - travel.adjusted(raw) + expected_offset);
        assert_near(
            travel.adjusted_from_screen_y(1, 100.0, -1.0, y),
            travel.adjusted(raw),
        );
        assert_near(travel.arrow_effect_time_s(), 2.25);
    }

    #[test]
    fn cutoff_threshold_shortcuts_match_exact_bisection() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            seed
        };
        let stats = [
            NoteCountStat {
                beat: 0.0,
                notes_lower: 0,
                notes_upper: 0,
            },
            NoteCountStat {
                beat: 64.0,
                notes_lower: 300,
                notes_upper: 300,
            },
            NoteCountStat {
                beat: 128.0,
                notes_lower: 1200,
                notes_upper: 1200,
            },
            NoteCountStat {
                beat: 512.0,
                notes_lower: 3500,
                notes_upper: 3500,
            },
        ];
        for _ in 0..4096 {
            let current_beat = ((next() >> 40) as i32 - 500) as f32 * 0.125;
            let row_offset = ((next() >> 42) as i32 % 40_000) - 20_000;
            let row = beat_to_note_row(current_beat).saturating_add(row_offset);
            let Some(thresh) = row_threshold_beat(row) else {
                continue;
            };
            assert!(beat_to_note_row(thresh) >= row);
            assert!(beat_to_note_row(thresh.next_down()) < row);

            let bounds = first_displayed_beat_bounds(current_beat, &stats);
            let expected_first = find_first_displayed_beat_inner(
                current_beat,
                100.0,
                &stats,
                |beat| beat_to_note_row(beat) < row,
                true,
            )
            .map(beat_to_note_row)
            .unwrap();
            let actual_first = resolve_first_row_from_threshold(bounds, thresh).unwrap_or_else(
                || {
                    find_first_displayed_beat_with_bounds(bounds, |beat| beat < thresh, false)
                        .map(beat_to_note_row)
                        .unwrap()
                },
            );
            assert_eq!(
                actual_first, expected_first,
                "first mismatch beat={current_beat} row={row} bounds={bounds:?}"
            );

            let speed = 0.25 + ((next() >> 48) as f32 / 65536.0) * 6.0;
            let expected_last = find_last_displayed_beat_inner(
                current_beat,
                500.0,
                speed,
                |beat| beat_to_note_row(beat) >= row,
                true,
            )
            .map(beat_to_note_row)
            .unwrap();
            let actual_last = find_last_row_from_threshold(current_beat, speed, thresh);
            assert_eq!(
                actual_last, expected_last,
                "last mismatch beat={current_beat} row={row} speed={speed}"
            );
        }
    }
}
