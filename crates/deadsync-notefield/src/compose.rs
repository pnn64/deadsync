use crate::transforms::{LaneTransformGeometry, lane_amount};
use crate::{
    ErrorBarModes, FieldLayout, FieldLayoutRequest, FieldPlacement, HudLayoutOffsets,
    HudLayoutParams, LayoutMiniIndicatorPosition, MeasureLineMode, NoteDepthFrameCache,
    NoteXParams, NotefieldFramePlan, NotefieldFramePlanRequest, ProxyCaptureRequests, ScrollTravel,
    ScrollTravelRequest, TornadoBounds, TornadoLaneCache,
    ViewOverride, ZmodLayoutParams, compute_active_note_geometry, compute_tornado_lane_caches,
    effective_mini_value, field_effect_height, field_layout, fill_lane_col_offsets,
    fill_move_col_extras, fill_static_note_x_offsets, note_depth_frame_cache, notefield_frame_plan,
    scroll_travel, song_time_ns_to_seconds, tiny_spacing_scale,
};
use deadlib_math::Fma;
use deadsync_core::hud_style::NotefieldHudStyle;
use deadsync_core::{input::MAX_COLS, song_time::song_time_ns_invalid};
use deadsync_gameplay::{
    AccelEffects, AppearanceEffects, ChartNoteIndex, GameplayProfileData, GameplayRuntimeState,
    NotefieldPlayerOptions, PerspectiveEffects, ScrollEffects, SongLuaColumnOffsetWindowRuntime,
    SongLuaNoteHideWindows, SongLuaPositionSpline, VisibilityEffects, VisualEffects,
    draw_distance_after_targets, draw_distance_before_targets, song_lua_column_transforms,
    spacing_multiplier_for_percent,
};
#[cfg(test)]
use deadsync_gameplay::{SongLuaColumnTransformTarget, song_lua_column_offset_window_value};
use deadsync_noteskin::{NOTE_ANIM_PART_COUNT, NoteAnimPart, NoteskinRuntime, parts::NotePartPhase};
use deadsync_rules::note::{Note, NoteCountStat};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::{
    DelaySegment, ScrollSegment, StopSegment, TimeSignatureSegment, TimingData,
};

/// Screen and player geometry supplied by the gameplay presentation boundary.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldGeometry {
    pub player_idx: usize,
    pub stage_seed: u32,
    pub num_players: usize,
    pub cols_per_player: usize,
    pub total_cols: usize,
    pub single_style: bool,
    pub double_style: bool,
    /// Routine's two fields share the pads and are both centered.
    pub shared_sides: bool,
    pub center_one_player: bool,
    pub screen_width: f32,
    pub screen_height: f32,
    pub screen_center_x: f32,
    pub screen_center_y: f32,
    pub field_zoom: f32,
    pub scroll_speed: ScrollSpeedSetting,
    /// Unscaled theme draw metrics; the back distance is a positive magnitude.
    pub draw_distance_before_targets: f32,
    pub draw_distance_after_targets: f32,
    pub column_dirs: [f32; MAX_COLS],
    pub reverse_scroll: bool,
}

/// Per-frame gameplay visual values, already resolved from profile and attacks.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldVisualState {
    pub elapsed_screen_s: f32,
    pub expand_seconds: f32,
    pub current_display_beat: f32,
    pub accel: AccelEffects,
    pub scroll: ScrollEffects,
    pub perspective: PerspectiveEffects,
    pub visual: VisualEffects,
    pub appearance: AppearanceEffects,
    /// Use a constant-time horizon for active Sudden appearance effects.
    /// When fixed Sudden is also selected, this mode takes precedence.
    pub dynamic_sudden: bool,
    pub visibility: VisibilityEffects,
    pub mini_percent: f32,
    pub spacing_multiplier: f32,
}

/// Resolve chart motion against the live or base player options. Layout may
/// supply an explicit scroll mode for the Practice editor.
#[inline]
pub fn resolve_notefield_motion<P: GameplayProfileData, O, C, D>(
    game: &GameplayRuntimeState<P, O, C, D>,
    player: usize,
    center_one_player: bool,
    screen_size: [f32; 2],
    scroll_override: Option<ScrollEffects>,
    apply_attacks: bool,
) -> (NotefieldGeometry, NotefieldVisualState) {
    if apply_attacks
        && let Some(settled) = game.settled_notefield_player_options(player)
    {
        return build_notefield_motion(
            game,
            player,
            center_one_player,
            screen_size,
            scroll_override,
            true,
            settled,
        );
    }
    resolve_notefield_motion_fallback(
        game,
        player,
        center_one_player,
        screen_size,
        scroll_override,
        apply_attacks,
    )
}

#[cold]
#[inline(never)]
fn resolve_notefield_motion_fallback<P: GameplayProfileData, O, C, D>(
    game: &GameplayRuntimeState<P, O, C, D>,
    player: usize,
    center_one_player: bool,
    screen_size: [f32; 2],
    scroll_override: Option<ScrollEffects>,
    apply_attacks: bool,
) -> (NotefieldGeometry, NotefieldVisualState) {
    let profile = &game.profiles()[player];
    let options = if apply_attacks {
        game.notefield_player_options(player)
    } else {
        NotefieldPlayerOptions {
            accel: AccelEffects::from_mask_bits(profile.accel_mask_bits()),
            scroll: scroll_override.unwrap_or_else(|| profile.scroll_effects()),
            perspective: profile.perspective_effects(),
            visual: profile.visual_effects(),
            appearance: profile.appearance_effects(),
            visibility: VisibilityEffects::default(),
            mini_percent: profile.mini_percent(),
        }
    };
    build_notefield_motion(
        game,
        player,
        center_one_player,
        screen_size,
        scroll_override,
        apply_attacks,
        &options,
    )
}

#[inline(always)]
fn build_notefield_motion<P: GameplayProfileData, O, C, D>(
    game: &GameplayRuntimeState<P, O, C, D>,
    player: usize,
    center_one_player: bool,
    [screen_width, screen_height]: [f32; 2],
    scroll_override: Option<ScrollEffects>,
    apply_attacks: bool,
    options: &NotefieldPlayerOptions,
) -> (NotefieldGeometry, NotefieldVisualState) {
    let profile = &game.profiles()[player];
    let scroll = scroll_override.unwrap_or(options.scroll);
    let use_cached_scroll = apply_attacks && scroll_override.is_none();
    let cols_per_player = game.cols_per_player();
    let total_cols = game.num_cols();
    let player_col_start = player.saturating_mul(cols_per_player);
    let column_dirs = std::array::from_fn(|local_col| {
        let col = player_col_start + local_col;
        if local_col >= cols_per_player || col >= total_cols {
            1.0
        } else if use_cached_scroll {
            game.notefield_column_scroll_dir(col)
        } else {
            scroll.reverse_scale_for_column(local_col, cols_per_player)
        }
    });
    let play_style = game.setup.session.play_style;
    let viewport_height = game.setup.viewport.height();
    let geometry = NotefieldGeometry {
        player_idx: player,
        stage_seed: game.setup.song_seed as u32,
        num_players: game.num_players(),
        cols_per_player,
        total_cols,
        single_style: play_style.is_single(),
        double_style: play_style.is_double(),
        shared_sides: play_style.is_routine(),
        center_one_player,
        screen_width,
        screen_height,
        screen_center_x: 0.5 * screen_width,
        screen_center_y: 0.5 * screen_height,
        field_zoom: if apply_attacks {
            game.field_zoom_for_player(player)
        } else {
            profile
                .effective_mini_value_with_visual_mask(
                    profile.visual_mask_bits(),
                    options.mini_percent,
                )
                .fma(-0.5, 1.0)
        },
        scroll_speed: if apply_attacks {
            game.effective_scroll_speed_for_player(player)
        } else {
            game.scroll_speed_for_player(player)
        },
        draw_distance_before_targets: draw_distance_before_targets(viewport_height, 1.0),
        draw_distance_after_targets: draw_distance_after_targets(viewport_height, 1.0, 0.0),
        column_dirs,
        reverse_scroll: if use_cached_scroll {
            game.notefield_reverse_scroll(player)
        } else {
            scroll.reverse_percent_for_column(0, cols_per_player) > 0.5
        },
    };
    let visual = NotefieldVisualState {
        elapsed_screen_s: game.total_elapsed_in_screen(),
        expand_seconds: game.mods.expand_seconds[player],
        current_display_beat: game.current_beat_display(),
        accel: options.accel,
        scroll,
        perspective: options.perspective,
        visual: options.visual,
        appearance: options.appearance,
        dynamic_sudden: profile.dynamic_sudden(),
        visibility: options.visibility,
        mini_percent: options.mini_percent,
        spacing_multiplier: if player < game.num_players() {
            spacing_multiplier_for_percent(profile.spacing_percent())
        } else {
            1.0
        },
    };
    (geometry, visual)
}

/// Borrowed timing and chart inputs used to plan the visible notefield.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldChartView<'a> {
    pub timing: Option<&'a TimingData>,
    pub notes: &'a [Note],
    pub note_range: (usize, usize),
    pub lane_note_row_indices: &'a [Vec<ChartNoteIndex>],
    pub lane_hold_indices: &'a [Vec<ChartNoteIndex>],
    pub note_itg_rows: &'a [i32],
    /// Song-load timing caches aligned one-to-one with `notes`. Empty or short
    /// slices are valid and fall back to canonical timing queries.
    pub note_time_cache_ns: &'a [i64],
    pub hold_end_time_cache_ns: &'a [i64],
    pub note_displayed_beat_cache: &'a [[f32; 2]],
    pub decaying_hold_indices: &'a [usize],
    /// Packed gameplay row metadata. The upper two bits contain the row's
    /// hold/roll flags; the lower bits belong to the gameplay row index.
    pub note_row_metadata: &'a [u32],
    pub visible_music_time_ns: i64,
    pub visible_beat: f32,
    pub is_in_delay: bool,
    pub search_beat: f32,
    pub scroll_reference_bpm: f32,
    pub music_rate: f32,
    pub note_count_stats: &'a [NoteCountStat],
    pub time_signatures: &'a [TimeSignatureSegment],
    pub bpms: &'a [(f32, f32)],
    pub stops: &'a [StopSegment],
    pub delays: &'a [DelaySegment],
    pub scrolls: &'a [ScrollSegment],
    /// Song-load proof that displayed beat is safe to invert as one monotonic
    /// visible range. False keeps timing cues on the legacy full scan.
    pub displayed_beat_monotonic: bool,
}

impl<'a> NotefieldChartView<'a> {
    /// Borrow the active chart, its timing segments, and the stage's timing and
    /// lane caches for this player.
    #[inline]
    pub fn from_gameplay<P: GameplayProfileData, O, C, D>(
        game: &'a GameplayRuntimeState<P, O, C, D>,
        player: usize,
    ) -> Self {
        let (time_signatures, bpms, stops, delays, scrolls) = game
            .gameplay_chart(player)
            .map(|chart| {
                let timing = &chart.timing_segments;
                (
                    timing.time_signatures.as_slice(),
                    timing.bpms.as_slice(),
                    timing.stops.as_slice(),
                    timing.delays.as_slice(),
                    timing.scrolls.as_slice(),
                )
            })
            .unwrap_or((&[], &[], &[], &[], &[]));
        Self {
            timing: game.timing_for_player(player),
            notes: game.notes(),
            note_range: game.note_range_for_player(player),
            lane_note_row_indices: game.lane_note_row_index_lists(),
            lane_hold_indices: game.lane_hold_index_lists(),
            note_itg_rows: game.note_itg_rows(),
            note_time_cache_ns: game.note_time_cache_ns(),
            hold_end_time_cache_ns: game.hold_end_time_cache_ns(),
            note_displayed_beat_cache: game.note_displayed_beat_cache(),
            decaying_hold_indices: game.decaying_hold_indices(),
            note_row_metadata: &game.chart_runtime.row_indices.note_row_entry_indices,
            visible_music_time_ns: game.visible_music_time_ns(player),
            visible_beat: game.visible_beat(player),
            is_in_delay: game.is_in_delay(),
            search_beat: game.notefield_search_beat(player),
            scroll_reference_bpm: game.scroll_reference_bpm(),
            music_rate: game.music_rate(),
            note_count_stats: game.note_count_stats(player),
            time_signatures,
            bpms,
            stops,
            delays,
            scrolls,
            displayed_beat_monotonic: game.displayed_beat_monotonic(player),
        }
    }

    #[inline(always)]
    pub(crate) fn lane_note_rows(&self, col: usize) -> &[ChartNoteIndex] {
        self.lane_note_row_indices
            .get(col)
            .map_or(&[], Vec::as_slice)
    }

    #[inline(always)]
    pub(crate) fn lane_holds(&self, col: usize) -> &[ChartNoteIndex] {
        self.lane_hold_indices.get(col).map_or(&[], Vec::as_slice)
    }

    #[inline(always)]
    #[must_use]
    pub fn tap_row_flags(&self, note_index: usize) -> u8 {
        self.note_row_metadata
            .get(note_index)
            .map_or(0, |&metadata| (metadata >> 30) as u8)
    }

    #[inline(always)]
    pub(crate) fn itg_note_row(&self, note_index: usize, beat: f32) -> i32 {
        self.note_itg_rows
            .get(note_index)
            .copied()
            .unwrap_or_else(|| deadsync_core::timing::beat_to_note_row(beat))
    }

    #[inline(always)]
    pub(crate) fn cached_note_time_ns(&self, note_index: usize, use_hold_end: bool) -> Option<i64> {
        if use_hold_end {
            self.hold_end_time_cache_ns
                .get(note_index)
                .copied()
                .filter(|&time_ns| !song_time_ns_invalid(time_ns))
        } else {
            self.note_time_cache_ns.get(note_index).copied()
        }
    }

    #[inline(always)]
    pub(crate) fn cached_displayed_beat(
        &self,
        note_index: usize,
        use_hold_end: bool,
    ) -> Option<f32> {
        self.note_displayed_beat_cache
            .get(note_index)
            .map(|pair| pair[usize::from(use_hold_end)])
            .filter(|beat| beat.is_finite())
    }
}

/// Concrete noteskin storage viewed through the renderer-neutral slot contract.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldNoteskinView<'a, S> {
    pub base: Option<&'a NoteskinRuntime<S>>,
    pub mine: Option<&'a NoteskinRuntime<S>>,
    pub receptor: Option<&'a NoteskinRuntime<S>>,
    pub tap_explosion: Option<&'a NoteskinRuntime<S>>,
}

/// Song Lua note visibility and per-column placement inputs for one player.
#[derive(Clone, Copy, Debug)]
pub struct NotefieldSongLuaView<'a> {
    /// Absent while the game suppresses song-authored visuals.
    pub note_hides: Option<&'a SongLuaNoteHideWindows>,
    pub column_offsets: &'a [SongLuaColumnOffsetWindowRuntime],
    pub column_splines: &'a [deadsync_gameplay::SongLuaColumnSplineTrack],
    /// Local native Actor wrapper matrix, outside the NoteField's own tilt.
    pub wrapper: deadlib_math::Mat4,
    pub wrapper_visible: bool,
    /// A Lua-moved Player's own position. Player::PushPlayerMatrix centers
    /// the field's perspective there rather than at the layout.
    pub player_position: Option<SongLuaPlayerPosition>,
}

/// A Player's own `GetX`/`GetY` in screen space. `x` is `None` when the
/// layout overrides the Player's X (a forced centered field).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongLuaPlayerPosition {
    pub x: Option<f32>,
    pub y: f32,
}

/// The player's lane settings captured at the start of the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotefieldSettings {
    pub mine_size_scale: f32,
    pub measure_line_mode: MeasureLineMode,
    pub measure_cues: bool,
    pub column_cues: bool,
    pub crossover_cues: bool,
    pub crossover_countdown: bool,
    pub column_flash: bool,
    pub notefield_offset: [f32; 2],
    pub fallback_mini_percent: f32,
    pub hide_targets: bool,
    pub hold_explosion_enabled: bool,
    pub hide_tap_explosion_noteskin: bool,
}

impl Default for NotefieldSettings {
    fn default() -> Self {
        Self {
            mine_size_scale: 1.0,
            measure_line_mode: MeasureLineMode::Off,
            measure_cues: false,
            column_cues: false,
            crossover_cues: false,
            crossover_countdown: false,
            column_flash: false,
            notefield_offset: [0.0; 2],
            fallback_mini_percent: 0.0,
            hide_targets: false,
            hold_explosion_enabled: false,
            hide_tap_explosion_noteskin: false,
        }
    }
}

/// HUD presentation preferences and resolved asset availability.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NotefieldOptions {
    pub combo_visible: bool,
    pub error_bar: bool,
    pub error_bar_text: bool,
    pub judgment_offset: [f32; 2],
    pub combo_offset: [f32; 2],
    pub error_bar_offset: [f32; 2],
    pub zmod_layout: ZmodLayoutParams,
    pub has_judgment_texture: bool,
    pub error_bar_up: bool,
    pub column_flash_compact: bool,
    pub column_flash_dimmed: bool,
    pub hide_combo_explosions: bool,
    pub judgment_back: bool,
    pub show_fa_plus_window: bool,
    pub fa_plus_10ms_blue_window: bool,
    pub split_15_10ms: bool,
    pub custom_fantastic_window: bool,
    pub judgment_tilt_enabled: bool,
    pub judgment_animation: crate::TapJudgmentAnimation,
    pub judgment_tilt_min_ms: f32,
    pub judgment_tilt_max_ms: f32,
    pub judgment_tilt_multiplier: f32,
    pub blue_fantastic_window_s: f32,
    pub error_bar_modes: ErrorBarModes,
    pub error_bar_max_window_ix: usize,
    pub monochrome_background: bool,
    pub error_bar_multi_tick: bool,
    pub text_error_bar_centered: bool,
    pub short_average_error_bar: bool,
    pub center_tick: bool,
    pub error_ms_display: bool,
    pub long_error_bar_enabled: bool,
    pub long_error_bar_intensity: f32,
    pub measure_counter: Option<MeasureCounterOptions>,
    pub mini_indicator_position: LayoutMiniIndicatorPosition,
    pub mini_indicator_zoom: f32,
    pub counter_left: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureCounterOptions {
    pub lookahead: u8,
    pub multiplier: f32,
    pub vertical: bool,
    pub left: bool,
    pub broken_run: bool,
    pub run_timer: bool,
}

/// Canonical inputs for one player notefield composition pass.
pub struct NotefieldComposeRequest<'a, S> {
    pub hud_style: &'a NotefieldHudStyle,
    /// Empty in regular gameplay; Practice supplies annotations in both views.
    pub timing_labels: &'a [crate::TimingSegmentLabel],
    pub placement: FieldPlacement,
    pub view: ViewOverride,
    pub geometry: NotefieldGeometry,
    pub visual: NotefieldVisualState,
    pub chart: NotefieldChartView<'a>,
    pub noteskin: NotefieldNoteskinView<'a, S>,
    pub song_lua: NotefieldSongLuaView<'a>,
    pub settings: NotefieldSettings,
    pub options: NotefieldOptions,
    pub capture_requests: ProxyCaptureRequests,
    /// When enabled, genuine tap Models share depth across notes and the scene.
    pub fast_note_rendering: bool,
    pub edit_measure_text_slot_base: u8,
    /// Global game clock, kept in native double precision until selection.
    pub arrow_effect_time_s: f64,
    /// Optional raw game-clock input to native ArrowEffects::UpdateTipsy.
    /// Its cache is sampled before drawing, independently of other effects.
    pub arrow_tipsy_time_s: Option<f64>,
    /// Global music seconds, before player-specific visual delay/split timing.
    pub music_time_s: f32,
}

pub(crate) enum PreparedColumns<'a> {
    Borrowed(&'a NoteColumns),
    Owned(Box<NoteColumns>),
}

impl PreparedColumns<'_> {
    #[inline(always)]
    pub(crate) fn as_ref(&self) -> &NoteColumns {
        match self {
            Self::Borrowed(columns) => columns,
            Self::Owned(columns) => columns,
        }
    }
}

/// Noteskin-dependent values shared by all note, hold, receptor, and cue passes.
pub struct PreparedNotefieldNotes<'a, S> {
    pub base: &'a NoteskinRuntime<S>,
    pub mine: &'a NoteskinRuntime<S>,
    pub receptor: &'a NoteskinRuntime<S>,
    pub tap_explosion: Option<&'a NoteskinRuntime<S>>,
    pub target_arrow_px: f32,
    pub beat_factor: f32,
    pub(crate) beat_y_factor: f32,
    pub(crate) columns: PreparedColumns<'a>,
    pub(crate) note_x_params: NoteXParams,
    pub(crate) note_depth_frame_cache: NoteDepthFrameCache,
    pub(crate) part_phases: [NotePartPhase; NOTE_ANIM_PART_COUNT],
    pub note_display_time_scale: f32,
    pub travel: ScrollTravel<'a>,
}

impl<S> PreparedNotefieldNotes<'_, S> {
    #[inline(always)]
    pub(crate) fn columns(&self) -> &NoteColumns {
        self.columns.as_ref()
    }
}

/// Native NoteField limits are measured before its outer zoom and Reverse.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoteDrawRange {
    after: f32,
    before: f32,
    zoom: f32,
}

impl NoteDrawRange {
    pub(crate) fn new(
        geometry: &NotefieldGeometry,
        visual: &NotefieldVisualState,
        mini: f32,
        zoom: f32,
    ) -> Self {
        // NoteField::CalcPixelsBeforeAndAfterTargets: signed, unrestricted
        // amounts, a separately truncated Centered/Boomerang extension, and
        // whole-pixel truncation only after Tilt and Mini scale the range.
        let scale = (1.0 + 0.5 * visual.perspective.tilt.abs()) * (1.0 + mini.abs());
        let centered_boomerang = visual.scroll.centered * visual.accel.boomerang;
        let extension = (centered_boomerang * (-geometry.screen_height / 2.0)) as i32;
        let after = -(geometry.draw_distance_after_targets as i32 as f32)
            * (1.0 + visual.visual.draw_size_back)
            + extension as f32;
        let before =
            geometry.draw_distance_before_targets as i32 as f32 * (1.0 + visual.visual.draw_size);
        Self {
            after: (after * scale) as i32 as f32,
            before: (before * scale) as i32 as f32,
            zoom,
        }
    }

    pub(crate) fn contains(self, travel: f32) -> bool {
        let native_travel = travel / self.zoom;
        self.after <= native_travel && native_travel <= self.before
    }

    pub(crate) fn hold_visible(
        self,
        head: f32,
        tail: f32,
        head_peak: bool,
        tail_peak: bool,
    ) -> bool {
        self.contains(head)
            || self.contains(tail)
            || (head / self.zoom <= self.after && self.before <= tail / self.zoom)
            || (head_peak && !tail_peak)
    }

    pub(crate) fn bounds(self) -> Option<[f32; 2]> {
        if self.after > self.before || !self.zoom.is_finite() || self.zoom == 0.0 {
            return None;
        }
        let a = self.after * self.zoom;
        let b = self.before * self.zoom;
        Some([a.min(b), a.max(b)])
    }

    pub(crate) fn lane_bounds(self, receptor_y: f32, dir: f32, offset: f32) -> [f32; 2] {
        let a = receptor_y + self.after * self.zoom * dir + offset;
        let b = receptor_y + self.before * self.zoom * dir + offset;
        [a.min(b), a.max(b)]
    }
}

#[derive(Clone, Copy)]
struct CompiledSplineBlend<'a> {
    other: SongLuaPositionSpline<'a>,
    fraction: f32,
}

impl CompiledSplineBlend<'_> {
    fn sample(
        self,
        spline: SongLuaPositionSpline<'_>,
        current_beat: f32,
        note_beat: f32,
    ) -> ([f32; 3], [f32; 3]) {
        // Interpolate captured coefficients as CubicSplineN::weighted_average
        // does, then use NoteDisplay's draw beat. Evaluating both curves
        // at that same beat is algebraically equivalent and avoids allocating
        // an interpolated spline. Blending poses at two capture beats instead
        // replaces the curve with chords and changes its motion each sample.
        let a = spline.sample(current_beat, note_beat);
        let b = self.other.sample(current_beat, note_beat);
        (
            std::array::from_fn(|axis| a.0[axis] + (b.0[axis] - a.0[axis]) * self.fraction),
            std::array::from_fn(|axis| a.1[axis] + (b.1[axis] - a.1[axis]) * self.fraction),
        )
    }

    fn receptor(
        self,
        spline: SongLuaPositionSpline<'_>,
        current_beat: f32,
    ) -> [f32; 3] {
        let a = spline.receptor(current_beat);
        let b = self.other.receptor(current_beat);
        std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * self.fraction)
    }
}

/// Keep the existing uniform sizing path and apply independent axes at the
/// actor when a handler is anisotropic.
pub(crate) fn split_spline_zoom(zoom: [f32; 3]) -> (f32, [f32; 3]) {
    if zoom[0] == zoom[1] && zoom[1] == zoom[2] {
        (zoom[0], [1.0; 3])
    } else {
        (1.0, zoom)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PreparedColumnSplines<'a> {
    pub(crate) position: SongLuaPositionSpline<'a>,
    pub(crate) rotation: SongLuaPositionSpline<'a>,
    pub(crate) zoom: SongLuaPositionSpline<'a>,
    position_blend: Option<CompiledSplineBlend<'a>>,
    zoom_blend: Option<CompiledSplineBlend<'a>>,
    pub(crate) receptor: [f32; 3],
}

impl PreparedColumnSplines<'_> {
    #[inline]
    pub(crate) fn has_position(&self) -> bool {
        self.position.enabled || self.position_blend.is_some()
    }

    pub(crate) fn apply_rotation(
        &self,
        current_beat: f32,
        beat: Option<f32>,
        base: [f32; 3],
    ) -> [f32; 3] {
        let rotation = match beat {
            Some(beat) => self.rotation.sample(current_beat, beat).0,
            None => self.rotation.receptor(current_beat),
        };
        std::array::from_fn(|axis| {
            rotation[axis].to_degrees() + if self.rotation.absolute { 0.0 } else { base[axis] }
        })
    }
}

pub(crate) enum PreparedSplines<'a> {
    Borrowed(&'a [PreparedColumnSplines<'a>; MAX_COLS]),
    Owned(Box<[PreparedColumnSplines<'a>; MAX_COLS]>),
}

impl<'a> PreparedSplines<'a> {
    #[inline(always)]
    fn as_slice(&self) -> &[PreparedColumnSplines<'a>; MAX_COLS] {
        match self {
            Self::Borrowed(columns) => columns,
            Self::Owned(columns) => columns,
        }
    }

    #[cfg(test)]
    pub(crate) fn owned_default() -> Self {
        Self::Owned(Box::new([PreparedColumnSplines::default(); MAX_COLS]))
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [PreparedColumnSplines<'a>; MAX_COLS] {
        if let Self::Borrowed(columns) = *self {
            *self = Self::Owned(Box::new(*columns));
        }
        match self {
            Self::Owned(columns) => columns,
            Self::Borrowed(_) => unreachable!(),
        }
    }
}

/// Purely prepared composition state consumed by actor emission.
pub struct PreparedNotefield<'a, S> {
    pub frame_plan: NotefieldFramePlan,
    pub field: FieldLayout,
    pub field_zoom: f32,
    pub scroll_speed: ScrollSpeedSetting,
    pub arrow_effect_time_s: f32,
    pub tipsy_time_s: f32,
    pub current_time_s: f32,
    pub current_beat: f32,
    pub is_in_delay: bool,
    pub mini: f32,
    pub(crate) draw_range: NoteDrawRange,
    pub receptor_alphas: [f32; MAX_COLS],
    pub blind_active: bool,
    pub column_x_offsets: [f32; MAX_COLS],
    // Kept out-of-line so plain fields never pay 6 KB of stack storage or
    // stack-probe traffic; live spline charts borrow cold stack storage with
    // zero heap allocations.
    pub(crate) splines: Option<PreparedSplines<'a>>,
    pub spline_origin_y: f32,
    pub column_zooms: [f32; MAX_COLS],
    pub column_rotations_deg: [f32; MAX_COLS],
    pub notes: Option<PreparedNotefieldNotes<'a, S>>,
}

impl<S> PreparedNotefield<'_, S> {
    #[inline]
    pub(crate) fn column_splines(&self, col: usize) -> Option<&PreparedColumnSplines<'_>> {
        self.splines.as_ref().map(|columns| &columns.as_slice()[col])
    }

    #[cfg(test)]
    pub(crate) fn spline_sample(&self, col: usize, beat: f32) -> ([f32; 3], [f32; 3]) {
        self.column_splines(col)
            .map_or(([0.0; 3], [0.0; 3]), |splines| self.sample_position(splines, beat))
    }

    fn sample_position(
        &self,
        splines: &PreparedColumnSplines<'_>,
        beat: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let spline = splines.position;
        // SetPoint writes move the receptor immediately. Interpolating its
        // pinned point can invent a sweep across the field during a teleport.
        // Held heads and the first body row must retain that same anchor.
        if beat == self.current_beat {
            return spline.sample(self.current_beat, beat);
        }
        splines.position_blend.map_or_else(
            || spline.sample(self.current_beat, beat),
            |blend| blend.sample(spline, self.current_beat, beat),
        )
    }

    pub(crate) fn spline_position(&self, col: usize, beat: f32, base: [f32; 3]) -> [f32; 3] {
        self.spline_path(col, beat, base).0
    }

    /// Resolve hold position and direction from a single spline evaluation.
    pub(crate) fn spline_path(
        &self,
        col: usize,
        beat: f32,
        base: [f32; 3],
    ) -> ([f32; 3], [f32; 3]) {
        let Some(splines) = self.column_splines(col).filter(|lane| lane.has_position()) else {
            return (base, [0.0; 3]);
        };
        if splines.position.enabled && splines.position.absolute {
            let (position, derivative) = self.sample_position(splines, beat);
            (
                [
                    self.field.playfield_center_x + position[0] * self.field_zoom,
                    self.spline_origin_y + position[1] * self.field_zoom,
                    position[2] * self.field_zoom,
                ],
                derivative,
            )
        } else {
            let (offset, derivative) = self.sample_offsets(splines, beat);
            (
                std::array::from_fn(|axis| base[axis] + offset[axis]),
                derivative,
            )
        }
    }

    pub(crate) fn spline_zoom(&self, col: usize, beat: f32, base: f32) -> f32 {
        self.spline_zoom_xyz(col, beat, base)[0]
    }

    pub(crate) fn spline_zoom_xyz(&self, col: usize, beat: f32, base: f32) -> [f32; 3] {
        let Some(splines) = self.column_splines(col).filter(|lane| lane.zoom.enabled) else {
            return [base; 3];
        };
        let spline = splines.zoom;
        let zoom = if let Some(blend) = splines.zoom_blend {
            blend.sample(spline, self.current_beat, beat).0
        } else {
            spline.sample(self.current_beat, beat).0
        };
        zoom.map(|axis| axis + if spline.absolute { 0.0 } else { base })
    }

    pub(crate) fn spline_receptor_zoom_xyz(&self, col: usize, base: f32) -> [f32; 3] {
        let Some(splines) = self.column_splines(col).filter(|lane| lane.zoom.enabled) else {
            return [base; 3];
        };
        let spline = splines.zoom;
        let zoom = if let Some(blend) = splines.zoom_blend {
            blend.receptor(spline, self.current_beat)
        } else {
            spline.receptor(self.current_beat)
        };
        zoom.map(|axis| axis + if spline.absolute { 0.0 } else { base })
    }

    pub(crate) fn spline_rotation(&self, col: usize, beat: Option<f32>, base: [f32; 3]) -> [f32; 3] {
        self.column_splines(col)
            .filter(|lane| lane.rotation.enabled)
            .map_or(base, |lane| lane.apply_rotation(self.current_beat, beat, base))
    }

    pub(crate) fn spline_offsets(&self, col: usize, beat: f32) -> ([f32; 3], [f32; 3]) {
        self.column_splines(col)
            .filter(|lane| lane.has_position())
            .map_or(([0.0; 3], [0.0; 3]), |splines| self.sample_offsets(splines, beat))
    }

    fn sample_offsets(
        &self,
        splines: &PreparedColumnSplines<'_>,
        beat: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let (position, derivative) = self.sample_position(splines, beat);
        (
            std::array::from_fn(|axis| {
                (position[axis] - if axis < 2 { splines.receptor[axis] } else { 0.0 }) * self.field_zoom
            }),
            derivative,
        )
    }
}

/// Resolve canonical layout and travel inputs without reading clocks or globals.
#[must_use]
pub fn prepare_notefield<'a, S>(
    request: &'a NotefieldComposeRequest<'a, S>,
) -> Option<PreparedNotefield<'a, S>> {
    let mut prepared = None;
    prepare_notefield_with_cache(&mut prepared, request, None, None);
    prepared
}

/// Fills the caller's slot. Borrows cached lane tables from `cache` and cold
/// spline storage from `spline_storage` when supplied so the hot path avoids
/// both multi-kilobyte copies and heap allocations.
pub(crate) fn prepare_notefield_cached<'a, 'p, S>(
    out: &'p mut Option<PreparedNotefield<'a, S>>,
    request: &'a NotefieldComposeRequest<'a, S>,
    cache: Option<&'a mut NotefieldLayoutCache>,
) -> Option<&'p PreparedNotefield<'a, S>> {
    prepare_notefield_with_cache(out, request, cache, None)
}

pub(crate) fn prepare_notefield_with_cache<'a, 'p, S>(
    out: &'p mut Option<PreparedNotefield<'a, S>>,
    request: &'a NotefieldComposeRequest<'a, S>,
    mut cache: Option<&'a mut NotefieldLayoutCache>,
    spline_storage: Option<&'a mut [PreparedColumnSplines<'a>; MAX_COLS]>,
) -> Option<&'p PreparedNotefield<'a, S>> {
    *out = None;
    let frame_plan = notefield_frame_plan(NotefieldFramePlanRequest {
        placement: request.placement,
        num_players: request.geometry.num_players,
        cols_per_player: request.geometry.cols_per_player,
        total_cols: request.geometry.total_cols,
        settings: request.settings,
        view: request.view,
        combo_visible: request.options.combo_visible,
    })?;
    if frame_plan.player_idx != request.geometry.player_idx {
        return None;
    }
    let note_inputs = match request.noteskin.base {
        Some(base) => Some((base, request.chart.timing?)),
        None => None,
    };
    let field_zoom = request
        .view
        .field_zoom
        .unwrap_or(request.geometry.field_zoom);
    let scroll_speed = request
        .view
        .scroll_speed
        .unwrap_or(request.geometry.scroll_speed);
    let current_time_s = song_time_ns_to_seconds(request.chart.visible_music_time_ns);
    let has_splines = !request.song_lua.column_offsets.is_empty()
        || !request.song_lua.column_splines.is_empty();
    let (
        [
            column_x_offsets,
            column_y_offsets,
            column_zooms,
            column_rotations_deg,
        ],
        splines,
    ) = if has_splines {
        match spline_storage {
            Some(storage) => {
                let transforms = prepare_column_splines_into(
                    storage,
                    request,
                    frame_plan.num_cols,
                    current_time_s,
                    field_zoom,
                );
                (transforms, Some(PreparedSplines::Borrowed(&*storage)))
            }
            None => {
                let (transforms, columns) = prepare_column_splines_boxed(
                    request,
                    frame_plan.num_cols,
                    current_time_s,
                    field_zoom,
                );
                (transforms, Some(PreparedSplines::Owned(columns)))
            }
        }
    } else {
        (
            [
                [0.0; MAX_COLS],
                [0.0; MAX_COLS],
                [1.0; MAX_COLS],
                [0.0; MAX_COLS],
            ],
            None,
        )
    };
    let mut field = prepare_field(
        request,
        &frame_plan,
        field_zoom,
        &column_y_offsets,
        cache.as_deref_mut().map(|cache| &mut cache.field),
    );
    // Player::Load positions NoteField at the midpoint of the two native
    // receptor metrics. Absolute spline coordinates retain that local origin.
    let spline_origin_y = f32::midpoint(field.receptor_y_normal, field.receptor_y_reverse);
    if let Some(columns) = splines.as_ref() {
        for (col, splines) in columns.as_slice().iter().enumerate().take(frame_plan.num_cols) {
            if splines.position.enabled && splines.position.absolute {
                field.column_receptor_ys[col] = spline_origin_y + splines.receptor[1] * field_zoom;
            }
        }
    }
    let mini = effective_mini_value(
        request.visual.mini_percent,
        request.settings.fallback_mini_percent,
        request.visual.visual.big,
    );
    let effect_height = field_effect_height(
        request.geometry.screen_height,
        request.visual.perspective.tilt,
    );
    let draw_range = NoteDrawRange::new(&request.geometry, &request.visual, mini, field_zoom);
    let arrow_effect_time_s = mod_timer_time(
        &request.visual.visual,
        request.arrow_effect_time_s,
        request.visual.current_display_beat,
        request.music_time_s,
    );
    let tipsy_time_s = request
        .arrow_tipsy_time_s
        .map_or(arrow_effect_time_s, |time| {
            mod_timer_time(
                &request.visual.visual,
                time,
                request.visual.current_display_beat,
                request.music_time_s,
            )
        });
    *out = Some(PreparedNotefield {
        frame_plan,
        field,
        field_zoom,
        scroll_speed,
        current_time_s,
        arrow_effect_time_s,
        tipsy_time_s,
        current_beat: request.chart.visible_beat,
        is_in_delay: request.chart.is_in_delay,
        mini,
        draw_range,
        // ITGmania adds global and column Dark before clamping receptor opacity.
        receptor_alphas: request
            .visual
            .visibility
            .dark_cols
            .map(|dark| (1.0 - request.visual.visibility.dark - dark).clamp(0.0, 1.0)),
        blind_active: request.visual.visibility.blind > f32::EPSILON,
        column_x_offsets,
        splines,
        spline_origin_y,
        column_zooms,
        column_rotations_deg,
        notes: None,
    });
    let prepared = out.as_mut()?;
    if let Some((base, timing)) = note_inputs {
        prepare_notes(
            &mut prepared.notes,
            request,
            base,
            timing,
            frame_plan.num_cols,
            field_zoom,
            scroll_speed,
            effect_height,
            draw_range,
            arrow_effect_time_s,
            tipsy_time_s,
            cache,
        );
    }
    Some(prepared)
}

#[cold]
#[inline(never)]
fn prepare_column_splines_boxed<'a, S>(
    request: &NotefieldComposeRequest<'a, S>,
    num_cols: usize,
    current_time_s: f32,
    field_zoom: f32,
) -> ([[f32; MAX_COLS]; 4], Box<[PreparedColumnSplines<'a>; MAX_COLS]>) {
    let mut columns = Box::new([PreparedColumnSplines::default(); MAX_COLS]);
    let transforms = prepare_column_splines_into(
        &mut columns,
        request,
        num_cols,
        current_time_s,
        field_zoom,
    );
    (transforms, columns)
}

#[cold]
#[inline(never)]
fn prepare_column_splines_into<'a, S>(
    columns: &mut [PreparedColumnSplines<'a>; MAX_COLS],
    request: &NotefieldComposeRequest<'a, S>,
    num_cols: usize,
    current_time_s: f32,
    field_zoom: f32,
) -> [[f32; MAX_COLS]; 4] {
    let (
        [
            mut column_x_offsets,
            mut column_y_offsets,
            mut column_zooms,
            mut column_rotations_deg,
        ],
        legacy_splines,
    ) = song_lua_column_transforms(
        request.song_lua.column_offsets,
        num_cols,
        current_time_s,
    );
    for (column, position) in columns.iter_mut().zip(legacy_splines) {
        *column = PreparedColumnSplines {
            position,
            ..PreparedColumnSplines::default()
        };
    }
    for track in request.song_lua.column_splines {
        if track.column >= num_cols {
            continue;
        }
        let column = &mut columns[track.column];
        let index = track
            .frames
            .partition_point(|frame| frame.second + track.time_offset <= current_time_s + 1e-5);
        if let Some(frame) = index.checked_sub(1).map(|index| &track.frames[index]) {
            if let Some(position) = &frame.position {
                column.position = position.view();
                column_x_offsets[track.column] = 0.0;
                column_y_offsets[track.column] = 0.0;
            }
            if let Some(rotation) = &frame.rotation {
                column.rotation = rotation.view();
                column_rotations_deg[track.column] = 0.0;
            }
            if frame.zoom.is_some() {
                column_zooms[track.column] = 1.0;
            }
            column.zoom = frame
                .zoom
                .as_ref()
                .map_or_else(Default::default, |zoom| zoom.view());
            if let Some(next) = track.frames.get(index) {
                let span = next.second - frame.second;
                // Only adjacent reference samples describe continuous motion.
                // Sparse constant intervals and enable/disable boundaries keep
                // their authored step instead of anticipating a later change.
                // Offset paths can wrap abruptly while remaining enabled.
                if span > 0.0 && span <= request.chart.music_rate / 60.0 + 0.0001
                    && frame.position.as_ref().is_none_or(|spline| spline.absolute)
                    && next.position.as_ref().is_none_or(|spline| spline.absolute)
                {
                    let elapsed = (current_time_s - track.time_offset - frame.second).clamp(0.0, span);
                    let adjacent = |span: f32| {
                        span > 0.0 && span <= request.chart.music_rate / 60.0 + 0.0001
                    };
                    let previous = index
                        .checked_sub(2)
                        .map(|at| &track.frames[at])
                        .filter(|previous| adjacent(frame.second - previous.second));
                    let following = track
                        .frames
                        .get(index + 1)
                        .filter(|following| adjacent(following.second - next.second));
                    // A jump between two plateaus is a discrete point write,
                    // not continuous motion starting from rest. Keep the old
                    // plateau and the other components' prior slope until the
                    // new sample. Blending across the jump leaks the new bend
                    // into incoming notes and hold caps a frame early.
                    let point_step = previous.zip(following).is_some_and(|(previous, following)| {
                        let (Some(a), Some(b), Some(c), Some(d)) = (
                            &previous.position, &frame.position,
                            &next.position, &following.position,
                        ) else {
                            return false;
                        };
                        let compatible = |other: &deadsync_gameplay::SongLuaSplineData| {
                            b.absolute == other.absolute
                                && b.beats_per_t == other.beats_per_t
                                && b.receptor_t == other.receptor_t
                                && b.subtract_song_beat == other.subtract_song_beat
                                && b.looping == other.looping
                                && b.coefficients.len() == other.coefficients.len()
                        };
                        [a, c, d].into_iter().all(compatible)
                            && (0..3).any(|axis| {
                                a.coefficients.iter().zip(b.coefficients.iter())
                                    .all(|(a, b)| a[axis] == b[axis])
                                    && c.coefficients.iter().zip(d.coefficients.iter())
                                        .all(|(c, d)| c[axis] == d[axis])
                                    && b.coefficients.iter().zip(c.coefficients.iter())
                                        .any(|(b, c)| b[axis] != c[axis])
                            })
                    });
                    let (other, fraction) = if point_step {
                        let previous = previous.unwrap();
                        (previous, -elapsed / (frame.second - previous.second))
                    } else {
                        (next, elapsed / span)
                    };
                    for (spline, other_spline, blend) in [
                        (&frame.position, &other.position, &mut column.position_blend),
                        (&frame.zoom, &other.zoom, &mut column.zoom_blend),
                    ] {
                        if let (Some(spline), Some(other_spline)) = (spline, other_spline)
                            && spline.absolute && other_spline.absolute
                            && spline.beats_per_t == other_spline.beats_per_t
                            && spline.receptor_t == other_spline.receptor_t
                            && spline.subtract_song_beat == other_spline.subtract_song_beat
                            && spline.looping == other_spline.looping
                            && spline.coefficients.len() == other_spline.coefficients.len()
                        {
                            *blend = Some(CompiledSplineBlend {
                                other: other_spline.view(),
                                fraction,
                            });
                        }
                    }
                }
            }
        }
    }
    for (col, splines) in columns.iter_mut().enumerate().take(num_cols) {
        let spline = splines.position;
        if !spline.enabled {
            continue;
        }
        let receptor = spline.receptor(request.chart.visible_beat);
        splines.receptor = receptor;
        if !spline.absolute {
            column_x_offsets[col] += receptor[0] * field_zoom;
            column_y_offsets[col] += receptor[1];
        }
    }
    [column_x_offsets, column_y_offsets, column_zooms, column_rotations_deg]
}

// ArrowEffects::GetTime uses global GAMESTATE clocks, adds the offset first,
// computes in double precision, and rounds once on return to float.
fn mod_timer_time(visual: &VisualEffects, game: f64, beat: f32, song: f32) -> f32 {
    let time = match visual.mod_timer_type {
        deadsync_gameplay::ModTimerType::Game | deadsync_gameplay::ModTimerType::Default => game,
        deadsync_gameplay::ModTimerType::Beat => f64::from(beat),
        deadsync_gameplay::ModTimerType::Song => f64::from(song),
    };
    ((time + f64::from(visual.mod_timer_offset)) * (1.0 + f64::from(visual.mod_timer_mult))) as f32
}

fn prepare_field<S>(
    request: &NotefieldComposeRequest<'_, S>,
    frame_plan: &NotefieldFramePlan,
    field_zoom: f32,
    column_y_offsets: &[f32; MAX_COLS],
    cache: Option<&mut Option<(FieldLayoutKey, FieldLayout)>>,
) -> FieldLayout {
    let num_cols = frame_plan.num_cols;
    let mut layout = FieldLayoutRequest {
        hud_style: request.hud_style,
        placement: request.placement,
        num_players: request.geometry.num_players,
        single_style: request.geometry.single_style,
        double_style: request.geometry.double_style,
        shared_sides: request.geometry.shared_sides,
        center_one_player: request.geometry.center_one_player,
        screen_width: request.geometry.screen_width,
        screen_center_x: request.geometry.screen_center_x,
        screen_center_y: request.geometry.screen_center_y,
        num_cols,
        field_zoom,
        notefield_offset_x: request.settings.notefield_offset[0],
        notefield_offset_y: request.settings.notefield_offset[1],
        receptor_y_override: request.view.receptor_y,
        center_receptors_y: request.view.center_receptors_y,
        centered_scroll: request.visual.scroll.centered,
        column_reverse_percent: [0.0; MAX_COLS],
        column_dirs: request.geometry.column_dirs,
        song_lua_column_y_offsets: *column_y_offsets,
        judgment_offset_x: request.options.judgment_offset[0],
        combo_offset_x: request.options.combo_offset[0],
        error_bar_offset_x: request.options.error_bar_offset[0],
        hud_offsets: HudLayoutOffsets {
            judgment_extra_y: request.options.judgment_offset[1],
            combo_extra_y: request.options.combo_offset[1],
            error_bar_extra_y: request.options.error_bar_offset[1],
        },
        hud_params: HudLayoutParams {
            zmod: request.options.zmod_layout,
            has_judgment_texture: request.options.has_judgment_texture,
            error_bar_up: request.options.error_bar_up,
            error_bar_offset: request.hud_style.error_bar_offset_y,
        },
    };
    let scroll = request.visual.scroll;
    if let Some(cache) = cache
        && request.song_lua.column_offsets.is_empty()
        && request.song_lua.column_splines.is_empty()
    {
        let key = FieldLayoutKey::new(&layout, scroll);
        if let Some((previous, field)) = cache.as_ref()
            && *previous == key
        {
            return *field;
        }
        layout.column_reverse_percent = column_reverse_percents(scroll, num_cols);
        let field = field_layout(layout);
        *cache = Some((key, field));
        return field;
    }
    layout.column_reverse_percent = column_reverse_percents(scroll, num_cols);
    field_layout(layout)
}

/// Fixed per-player storage. The keys describe resolved geometry, independent
/// of the chart clock and of the address or lifetime of the selected noteskin.
#[derive(Default)]
pub(crate) struct NotefieldLayoutCache {
    field: Option<(FieldLayoutKey, FieldLayout)>,
    columns: Option<(NoteColumnsKey, NoteColumns)>,
    uncached_columns: Option<NoteColumns>,
}

#[derive(PartialEq)]
struct FieldLayoutKey {
    placement: FieldPlacement,
    num_players: usize,
    num_cols: usize,
    flags: [bool; 7],
    viewport: [u32; 3],
    notefield_offset: [u32; 2],
    zoom: u32,
    receptor_y_override: Option<u32>,
    scroll: [u32; 5],
    column_dirs: [u32; MAX_COLS],
    hud_positions: [u32; 12],
    zmod: ZmodLayoutParams,
    judgment_height: u32,
}

impl FieldLayoutKey {
    fn new(layout: &FieldLayoutRequest<'_>, scroll: ScrollEffects) -> Self {
        let style = layout.hud_style;
        let hud = &layout.hud_params;
        let offsets = &layout.hud_offsets;
        Self {
            placement: layout.placement,
            num_players: layout.num_players,
            num_cols: layout.num_cols,
            flags: [
                layout.single_style,
                layout.double_style,
                layout.shared_sides,
                layout.center_one_player,
                layout.center_receptors_y,
                hud.has_judgment_texture,
                hud.error_bar_up,
            ],
            viewport: [
                layout.screen_width,
                layout.screen_center_x,
                layout.screen_center_y,
            ]
            .map(f32::to_bits),
            notefield_offset: [layout.notefield_offset_x, layout.notefield_offset_y]
                .map(f32::to_bits),
            zoom: layout.field_zoom.to_bits(),
            receptor_y_override: layout.receptor_y_override.map(f32::to_bits),
            scroll: [
                scroll.reverse,
                scroll.split,
                scroll.alternate,
                scroll.cross,
                scroll.centered,
            ]
            .map(f32::to_bits),
            column_dirs: layout.column_dirs.map(f32::to_bits),
            hud_positions: [
                style.judgment_normal_y,
                style.judgment_reverse_y,
                style.combo_normal_y,
                style.combo_reverse_y,
                style.combo_centered_y,
                hud.error_bar_offset,
                layout.judgment_offset_x,
                layout.combo_offset_x,
                layout.error_bar_offset_x,
                offsets.judgment_extra_y,
                offsets.combo_extra_y,
                offsets.error_bar_extra_y,
            ]
            .map(f32::to_bits),
            zmod: hud.zmod,
            judgment_height: hud.zmod.judgment_height.to_bits(),
        }
    }
}

struct NoteColumnsKey {
    num_cols: usize,
    supplied_cols: usize,
    skin_columns: [i32; MAX_COLS],
    spacing_zoom_and_mods: [u32; 5],
    move_x: [u32; MAX_COLS],
    tiny_cols: [u32; MAX_COLS],
    tornado_z_active: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct NoteColumns {
    pub(crate) col_offsets: [f32; MAX_COLS],
    pub(crate) unzoomed_col_offsets: [f32; MAX_COLS],
    pub(crate) invert_distances: [f32; MAX_COLS],
    pub(crate) tornado_bounds: [TornadoBounds; MAX_COLS],
    pub(crate) tornado_z_bounds: [TornadoBounds; MAX_COLS],
    pub(crate) lane_transform_geometry: [LaneTransformGeometry; MAX_COLS],
    pub(crate) tornado_lane_caches: [TornadoLaneCache; MAX_COLS],
    pub(crate) move_x_offsets: [f32; MAX_COLS],
    pub(crate) static_note_x_offsets: Option<[f32; MAX_COLS]>,
    pub(crate) tiny_spacing_scale: f32,
    pub(crate) measure_column_xs: [f32; MAX_COLS],
}

impl NoteColumnsKey {
    fn new(
        skin_columns: &[i32],
        num_cols: usize,
        field_zoom: f32,
        spacing: f32,
        visual: &VisualEffects,
    ) -> Self {
        let supplied_cols = skin_columns.len().min(MAX_COLS);
        let mut columns = [0; MAX_COLS];
        columns[..supplied_cols].copy_from_slice(&skin_columns[..supplied_cols]);
        Self {
            num_cols,
            supplied_cols,
            skin_columns: columns,
            spacing_zoom_and_mods: Self::shared_bits(field_zoom, spacing, visual),
            move_x: visual.move_x_cols.map(f32::to_bits),
            tiny_cols: visual.tiny_cols.map(f32::to_bits),
            tornado_z_active: visual.tornado_z != 0.0,
        }
    }

    #[inline(always)]
    fn shared_bits(field_zoom: f32, spacing: f32, visual: &VisualEffects) -> [u32; 5] {
        [spacing, field_zoom, visual.flip, visual.invert, visual.tiny].map(f32::to_bits)
    }

    /// Whether `new` with the same inputs would return this key.
    #[inline(always)]
    fn matches(
        &self,
        skin_columns: &[i32],
        num_cols: usize,
        field_zoom: f32,
        spacing: f32,
        visual: &VisualEffects,
    ) -> bool {
        let supplied_cols = skin_columns.len().min(MAX_COLS);
        let lane_mods = (0..MAX_COLS).fold(0, |changed, lane| {
            changed
                | (self.move_x[lane] ^ visual.move_x_cols[lane].to_bits())
                | (self.tiny_cols[lane] ^ visual.tiny_cols[lane].to_bits())
        });
        lane_mods == 0
            && self.num_cols == num_cols
            && self.supplied_cols == supplied_cols
            && self.spacing_zoom_and_mods == Self::shared_bits(field_zoom, spacing, visual)
            && self.tornado_z_active == (visual.tornado_z != 0.0)
            && self.skin_columns[..supplied_cols]
                .iter()
                .zip(skin_columns)
                .all(|(previous, column)| previous == column)
    }
}

fn note_columns(
    skin_columns: &[i32],
    num_cols: usize,
    field_zoom: f32,
    spacing: f32,
    visual: &VisualEffects,
    params: &NoteXParams,
) -> NoteColumns {
    let mut unzoomed_col_offsets = [0.0; MAX_COLS];
    fill_lane_col_offsets(
        &mut unzoomed_col_offsets,
        Some(skin_columns),
        num_cols,
        spacing,
        1.0,
    );
    let col_offsets = unzoomed_col_offsets.map(|offset| offset * field_zoom);
    let mut invert_distances = [0.0; MAX_COLS];
    let mut tornado_bounds = [TornadoBounds::default(); MAX_COLS];
    compute_active_note_geometry(
        visual,
        &unzoomed_col_offsets[..num_cols],
        &mut invert_distances[..num_cols],
        &mut tornado_bounds[..num_cols],
    );
    let mut tornado_z_bounds = [TornadoBounds::default(); MAX_COLS];
    if visual.tornado_z != 0.0 {
        crate::transforms::compute_tornado_z_bounds(
            &unzoomed_col_offsets[..num_cols],
            &mut tornado_z_bounds[..num_cols],
        );
    }
    let lane_transform_geometry = std::array::from_fn(|col| {
        if col >= num_cols {
            return LaneTransformGeometry::IDENTITY;
        }
        LaneTransformGeometry::new(
            lane_amount(visual.tiny, &visual.tiny_cols, col),
            visual.tornado_z != 0.0,
            unzoomed_col_offsets[col],
            tornado_z_bounds[col],
        )
    });
    let mut tornado_lane_caches = [TornadoLaneCache::default(); MAX_COLS];
    compute_tornado_lane_caches(
        &unzoomed_col_offsets[..num_cols],
        &tornado_bounds[..num_cols],
        visual.tornado,
        &mut tornado_lane_caches[..num_cols],
    );
    let mut move_x_offsets = [0.0; MAX_COLS];
    fill_move_col_extras(&visual.move_x_cols, &mut move_x_offsets[..num_cols]);
    let tiny_spacing_scale = tiny_spacing_scale(visual.tiny);
    let mut static_x = [0.0; MAX_COLS];
    let static_note_x_offsets = fill_static_note_x_offsets(
        num_cols,
        &unzoomed_col_offsets[..num_cols],
        &invert_distances[..num_cols],
        &tornado_bounds[..num_cols],
        &move_x_offsets[..num_cols],
        params,
        tiny_spacing_scale,
        &mut static_x,
    )
    .then_some(static_x);
    NoteColumns {
        col_offsets,
        unzoomed_col_offsets,
        invert_distances,
        tornado_bounds,
        tornado_z_bounds,
        lane_transform_geometry,
        tornado_lane_caches,
        move_x_offsets,
        static_note_x_offsets,
        tiny_spacing_scale,
        measure_column_xs: std::array::from_fn(|i| {
            skin_columns.get(i).copied().unwrap_or_default() as f32
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_notes<'a, S>(
    out: &mut Option<PreparedNotefieldNotes<'a, S>>,
    request: &'a NotefieldComposeRequest<'a, S>,
    base: &'a NoteskinRuntime<S>,
    timing: &'a TimingData,
    num_cols: usize,
    field_zoom: f32,
    scroll_speed: ScrollSpeedSetting,
    effect_height: f32,
    draw_range: NoteDrawRange,
    arrow_effect_time_s: f32,
    tipsy_time_s: f32,
    cache: Option<&'a mut NotefieldLayoutCache>,
) {
    let note_x_params = NoteXParams::from_visual(
        &request.visual.visual,
        request.geometry.screen_height,
        matches!(request.placement, FieldPlacement::P2),
        request.geometry.double_style,
    );
    let spacing = request.visual.spacing_multiplier;
    let visual = &request.visual.visual;
    let resolve_columns = || {
        note_columns(
            &base.column_xs,
            num_cols,
            field_zoom,
            spacing,
            visual,
            &note_x_params,
        )
    };
    let columns = match cache {
        Some(cache) => {
            if note_x_params.has_static_offsets() {
                if !cache.columns.as_ref().is_some_and(|(key, _)| {
                    key.matches(&base.column_xs, num_cols, field_zoom, spacing, visual)
                }) {
                    cache.columns = Some((
                        NoteColumnsKey::new(&base.column_xs, num_cols, field_zoom, spacing, visual),
                        resolve_columns(),
                    ));
                }
                PreparedColumns::Borrowed(&cache.columns.as_ref().expect("populated above").1)
            } else {
                PreparedColumns::Borrowed(cache.uncached_columns.insert(resolve_columns()))
            }
        }
        None => PreparedColumns::Owned(Box::new(resolve_columns())),
    };
    let note_depth_frame_cache = note_depth_frame_cache(
        request.visual.visual.bumpy_offset,
        request.visual.visual.bumpy_period,
        arrow_effect_time_s,
        request.geometry.screen_height,
    );
    let mine = request.noteskin.mine.unwrap_or(base);
    let seconds = request.visual.elapsed_screen_s;
    let beat = request.chart.visible_beat;
    let mut part_phases = base.note_display_metrics.sample_animation_phases(seconds, beat);
    if !std::ptr::eq(base, mine) {
        part_phases[NoteAnimPart::Mine as usize] = mine
            .note_display_metrics
            .sample_part_animation_phase(NoteAnimPart::Mine, seconds, beat);
    }
    let [after, before] = draw_range.bounds().unwrap_or([0.0; 2]);
    let travel = scroll_travel(ScrollTravelRequest {
        timing,
        accel: crate::AccelYParams {
            boost: request.visual.accel.boost,
            brake: request.visual.accel.brake,
            wave: request.visual.accel.wave,
            wave_period: request.visual.accel.wave_period,
            parabola_y: request.visual.visual.parabola_y,
            boomerang: request.visual.accel.boomerang,
            expand: request.visual.accel.expand,
            expand_period: request.visual.accel.expand_period,
        },
        random_speed: request.visual.visual.random_speed,
        stage_seed: request.geometry.stage_seed,
        scroll_speed,
        current_time_ns: request.chart.visible_music_time_ns,
        visible_beat: request.chart.visible_beat,
        search_beat: request.chart.search_beat,
        scroll_reference_bpm: request.chart.scroll_reference_bpm,
        music_rate: request.chart.music_rate,
        edit_beat_spacing: request.view.edit_beat_bars,
        draw_distance_after_targets: -after,
        draw_distance_before_targets: before,
        field_zoom,
        expand_seconds: request.visual.expand_seconds,
        effect_height,
        screen_height: request.geometry.screen_height,
        note_count_stats: request.chart.note_count_stats,
        arrow_effect_time_s,
        tipsy_time_s: Some(tipsy_time_s),
        lane_tipsy: request.visual.visual.tipsy,
        lane_tipsy_offset: request.visual.visual.tipsy_offset,
        lane_tipsy_speed: request.visual.visual.tipsy_speed,
        lane_move_y: &request.visual.visual.move_y_cols,
    });
    *out = Some(PreparedNotefieldNotes {
        base,
        mine,
        receptor: request.noteskin.receptor.unwrap_or(base),
        tap_explosion: request.noteskin.tap_explosion,
        target_arrow_px: ScrollSpeedSetting::ARROW_SPACING * field_zoom,
        beat_factor: crate::transforms::active_beat_factor(
            request.visual.visual.beat,
            request.chart.visible_beat,
            request.visual.visual.beat_offset,
            request.visual.visual.beat_mult,
        ),
        beat_y_factor: crate::transforms::active_beat_factor(
            request.visual.visual.beat_y,
            request.chart.visible_beat,
            request.visual.visual.beat_y_offset,
            request.visual.visual.beat_y_mult,
        ),
        columns,
        note_x_params,
        note_depth_frame_cache,
        part_phases,
        note_display_time_scale: request.geometry.num_players as f32 + 1.0,
        travel,
    });
}

#[inline(always)]
fn column_reverse_percents(scroll: ScrollEffects, num_cols: usize) -> [f32; MAX_COLS] {
    let active_cols = num_cols.min(MAX_COLS);
    let mut out = [0.0; MAX_COLS];
    if active_cols == 0 {
        return out;
    }
    if scroll.split == 0.0 && scroll.alternate == 0.0 && scroll.cross == 0.0 {
        out[..active_cols].fill(scroll.reverse_percent_for_column(0, num_cols));
        return out;
    }
    for (local_col, percent) in out.iter_mut().take(active_cols).enumerate() {
        *percent = scroll.reverse_percent_for_column(local_col, num_cols);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_timer_matches_native_get_time_bits() {
        // Golden bits from the unmodified ArrowEffects::GetTime compiled with
        // MSVC /O2. Large game times detect premature float conversion.
        let cases: [(u8, f64, f32, f32, f32, f32, u32); 20] = [
            (0, 17.125, 3.25, -0.5, 0.0, 0.0, 0x41890000u32),
            (1, 17.125, 3.25, -0.5, 0.0, 0.0, 0x40500000u32),
            (2, 17.125, 3.25, -0.5, 0.0, 0.0, 0xbf000000u32),
            (3, 17.125, 3.25, -0.5, 0.0, 0.0, 0x41890000u32),
            (
                0,
                1234.1234567890001,
                17.123455,
                9.76543236,
                0.333333343,
                -0.125,
                0x44cdaa9au32,
            ),
            (
                1,
                1234.1234567890001,
                17.123455,
                9.76543236,
                0.333333343,
                -0.125,
                0x41b5511du32,
            ),
            (
                2,
                1234.1234567890001,
                17.123455,
                9.76543236,
                0.333333343,
                -0.125,
                0x414da99du32,
            ),
            (
                3,
                1234.1234567890001,
                17.123455,
                9.76543236,
                0.333333343,
                -0.125,
                0x44cdaa9au32,
            ),
            (
                0,
                16777217.25,
                12345.75,
                -3.5,
                -0.99999994,
                16777216.0,
                0x40000000u32,
            ),
            (
                1,
                16777217.25,
                12345.75,
                -3.5,
                -0.99999994,
                16777216.0,
                0x3f80181du32,
            ),
            (
                2,
                16777217.25,
                12345.75,
                -3.5,
                -0.99999994,
                16777216.0,
                0x3f7ffffcu32,
            ),
            (
                3,
                16777217.25,
                12345.75,
                -3.5,
                -0.99999994,
                16777216.0,
                0x40000000u32,
            ),
            (0, 987654321.125, -123.125, 1.25, -2.5, -0.75, 0xceb09b3au32),
            (1, 987654321.125, -123.125, 1.25, -2.5, -0.75, 0x4339d000u32),
            (2, 987654321.125, -123.125, 1.25, -2.5, -0.75, 0xbf400000u32),
            (3, 987654321.125, -123.125, 1.25, -2.5, -0.75, 0xceb09b3au32),
            (0, 99999.75, 0.0, -1.5, -1.0, 123.0, 0x00000000u32),
            (1, 99999.75, 0.0, -1.5, -1.0, 123.0, 0x00000000u32),
            (2, 99999.75, 0.0, -1.5, -1.0, 123.0, 0x00000000u32),
            (3, 99999.75, 0.0, -1.5, -1.0, 123.0, 0x00000000u32),
        ];
        for (mode, game, beat, song, mult, offset, bits) in cases {
            let visual = VisualEffects {
                mod_timer_type: deadsync_gameplay::ModTimerType::from_value(f32::from(mode))
                    .expect("valid native mode"),
                mod_timer_mult: mult,
                mod_timer_offset: offset,
                ..Default::default()
            };
            assert_eq!(
                mod_timer_time(&visual, game, beat, song).to_bits(),
                bits,
                "mode {mode}, game {game}"
            );
        }
    }

    #[test]
    fn borrowed_lane_storage_preserves_lane_views() {
        let index = |value| ChartNoteIndex::try_from_usize(value).expect("test index fits u32");
        let note_rows = [vec![index(2), index(9)], vec![index(4)], vec![]];
        let holds = [vec![], vec![index(7), index(11)]];
        let view = NotefieldChartView {
            timing: None,
            notes: &[],
            note_range: (0, 0),
            lane_note_row_indices: &note_rows,
            lane_hold_indices: &holds,
            note_itg_rows: &[],
            note_time_cache_ns: &[],
            hold_end_time_cache_ns: &[],
            note_displayed_beat_cache: &[],
            decaying_hold_indices: &[],
            note_row_metadata: &[],
            visible_music_time_ns: 0,
            visible_beat: 0.0,
            is_in_delay: false,
            search_beat: 0.0,
            scroll_reference_bpm: 120.0,
            music_rate: 1.0,
            note_count_stats: &[],
            time_signatures: &[],
            bpms: &[],
            stops: &[],
            delays: &[],
            scrolls: &[],
            displayed_beat_monotonic: true,
        };

        assert_eq!(view.lane_note_rows(0), &[2, 9]);
        assert_eq!(view.lane_note_rows(1), &[4]);
        assert!(view.lane_note_rows(3).is_empty());
        assert_eq!(view.lane_holds(1), &[7, 11]);
        assert!(view.lane_holds(2).is_empty());
    }

    #[test]
    fn song_lua_column_transforms_resolve_x_zoom_and_rotation() {
        let window = |target, from_y, to_y| {
            deadsync_gameplay::build_song_lua_column_offset_window_runtime(
                1, target, 1.0, 3.0, 3.0, from_y, to_y, None, None, None,
            )
        };
        let windows = [
            window(SongLuaColumnTransformTarget::OffsetX, 0.0, 64.0),
            window(SongLuaColumnTransformTarget::OffsetY, 0.0, 80.0),
            window(SongLuaColumnTransformTarget::Zoom, 1.0, 0.0),
            window(
                SongLuaColumnTransformTarget::RotationZ,
                0.0,
                std::f32::consts::TAU,
            ),
        ];

        let ([x_offsets, y_offsets, zooms, rotations], _) =
            song_lua_column_transforms(&windows, 4, 2.0);
        assert!((x_offsets[1] - 32.0).abs() <= f32::EPSILON);
        assert!((zooms[1] - 0.5).abs() <= f32::EPSILON);
        assert!((rotations[1] - 180.0).abs() <= 0.001);
        assert_eq!(y_offsets[1], 40.0);
    }

    #[test]
    fn column_transforms_preserve_last_active_window_per_target() {
        use SongLuaColumnTransformTarget::{OffsetX, OffsetY, RotationZ, Zoom};
        let targets = [OffsetX, OffsetY, Zoom, RotationZ];
        let mut windows = Vec::new();
        for column in [0, 1, MAX_COLS - 1, MAX_COLS] {
            for target in targets {
                for (start, end, sustain, from, to, easing) in [
                    (0.0, 2.0, 5.0, -2.0, 3.0, Some("inoutsine")),
                    (1.0, 3.0, 4.0, 9.0, -0.0, Some("outbounce")),
                    (2.0, 2.0, 2.5, 0.0, -4.0, None),
                ] {
                    windows.push(
                        deadsync_gameplay::build_song_lua_column_offset_window_runtime(
                            column, target, start, end, sustain, from, to, easing, None, None,
                        ),
                    );
                }
            }
        }
        for num_cols in [0, 1, 4, MAX_COLS, MAX_COLS + 1] {
            for time in [
                -1.0,
                0.0,
                0.5,
                1.0,
                1.75,
                2.0,
                2.5,
                3.0,
                4.0001,
                5.1,
                f32::NAN,
            ] {
                let (actual, _) = song_lua_column_transforms(&windows, num_cols, time);
                for (target_index, target) in targets.into_iter().enumerate() {
                    for column in 0..MAX_COLS {
                        let expected = windows
                            .iter()
                            .rev()
                            .filter(|window| {
                                column < num_cols.min(MAX_COLS)
                                    && window.column == column
                                    && window.target == target
                            })
                            .find_map(|window| song_lua_column_offset_window_value(window, time))
                            .map(|value| match target {
                                Zoom => value.max(0.0),
                                RotationZ => value.to_degrees(),
                                _ => value,
                            })
                            .unwrap_or(if target == Zoom { 1.0 } else { 0.0 });
                        let actual = actual[target_index][column];
                        assert!(
                            actual.to_bits() == expected.to_bits()
                                || (actual.is_nan() && expected.is_nan()),
                            "columns={num_cols}, time={time}, column={column}, target={target:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn active_note_geometry_matches_unconditional_calculation() {
        let cols = [-224.0, -160.0, -96.0, -32.0, 32.0, 96.0, 160.0, 224.0];
        let mut expected_invert = [0.0; MAX_COLS];
        crate::compute_invert_distances(&cols, &mut expected_invert);
        let mut expected_tornado = [TornadoBounds::default(); MAX_COLS];
        crate::compute_tornado_bounds(&cols, &mut expected_tornado);
        let mut actual_invert = [0.0; MAX_COLS];
        let mut actual_tornado = [TornadoBounds::default(); MAX_COLS];
        compute_active_note_geometry(
            &VisualEffects {
                invert: -0.5,
                tornado: 0.75,
                ..VisualEffects::default()
            },
            &cols,
            &mut actual_invert,
            &mut actual_tornado,
        );
        assert_eq!(actual_invert, expected_invert);
        assert_eq!(actual_tornado, expected_tornado);
    }

    #[test]
    fn inactive_note_geometry_does_not_change_note_positions() {
        let cols = [-224.0, -160.0, -96.0, -32.0, 32.0, 96.0, 160.0, 224.0];
        let mut populated_invert = [0.0; MAX_COLS];
        crate::compute_invert_distances(&cols, &mut populated_invert);
        let mut populated_tornado = [TornadoBounds::default(); MAX_COLS];
        crate::compute_tornado_bounds(&cols, &mut populated_tornado);
        let empty_invert = [0.0; MAX_COLS];
        let empty_tornado = [TornadoBounds::default(); MAX_COLS];
        let move_x = [0.0; MAX_COLS];
        for local_col in 0..MAX_COLS {
            let expected = crate::note_x_offset(
                local_col,
                180.0,
                0.25,
                4.0,
                &cols,
                &populated_invert,
                &populated_tornado,
                &move_x,
                &crate::NoteXParams::default(),
                0.0,
            );
            let actual = crate::note_x_offset(
                local_col,
                180.0,
                0.25,
                4.0,
                &cols,
                &empty_invert,
                &empty_tornado,
                &move_x,
                &crate::NoteXParams::default(),
                0.0,
            );
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }
}
