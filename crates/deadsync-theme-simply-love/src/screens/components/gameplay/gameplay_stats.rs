use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::i18n::{LookupKey, lookup_key, tr};
use crate::screens::components::gameplay::score_counter::{
    ScoreCounterCache, ScoreCounterParams, prewarm_score_counter_layout,
};
use crate::screens::components::gameplay::step_stats_gifs;
use crate::screens::components::shared::heart_rate;
use crate::screens::gameplay::GameplayCoreState;
use crate::screens::gameplay::{
    self as gameplay_screen, DensityGraphRenderState, GameplayPresentation, GameplayScreenView,
};
use crate::step_stats as step_stats_theme;
use crate::step_stats::{
    STEP_STATS_BANNER_H, STEP_STATS_BANNER_W, StepStatsFramePlacement, StepStatsGraphRect,
    StepStatsPaneLayout, StepStatsPaneParams, StepStatsPaneRect, StepStatsSongInfoSlide,
    StepStatsSpritePlacement,
};
use deadlib_assets::AssetView;
use deadlib_math::Mat4;
use deadlib_present::actors::{Actor, InlineText, SizeSpec, TextAlign, TextContent};
use deadlib_present::compose::{
    ComposeScratch, TextLayoutCache, prewarm_prepared_inline_text_slot,
};
use deadlib_present::font;
use deadlib_present::line::LinePointChange;
use deadlib_present::mesh_window::MeshWindow;
use deadlib_present::space::*;
use deadlib_render_core::BlendMode;
use deadsync_core::input::MAX_PLAYERS;
use deadsync_profile as profile_data;
use deadsync_profile_gameplay::score_display_mode_from_profile;
use deadsync_rules::judgment::JudgeGrade;
use deadsync_rules::timing::LiveTimingSnapshot;
use deadsync_theme::FontRole;
use deadsync_theme::color::{JudgmentColorRole, JudgmentPalette};
use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

use super::fragment::{CameraScope, Derived, Fragment};
use super::{
    FRAME_TEXT_LIVE_TIMING_BASE, FRAME_TEXT_STATS_COUNT_LEFT_BASE,
    FRAME_TEXT_STATS_COUNT_RIGHT_BASE, FRAME_TEXT_STATS_COUNT_ROWS, FRAME_TEXT_TIME_BASE,
    FRAME_TEXT_VERTEX_BUFFERS,
};

const PEAK_NPS_GRAPH_PAD: f32 = 4.0;
const PEAK_NPS_ALPHA: f32 = 0.75;
const VERSUS_Z: i16 = 110;
const DISABLED_WINDOW_RGBA: [f32; 4] = color::JUDGMENT_FA_PLUS_WHITE_EVAL_DIM_RGBA;
const GAME_TIME_WIDTH_BASELINE_SLOT: usize = 4;
const PADDED_NUM_SLOT_COUNT: usize = FRAME_TEXT_STATS_COUNT_ROWS as usize * 3;

static EMPTY_STATS_TEXT: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

struct FixedTextCache<K, V, const N: usize> {
    entries: [Option<(K, V)>; N],
    last: Option<(K, V)>,
    next: usize,
}

impl<K: Copy + Eq, V: Copy, const N: usize> FixedTextCache<K, V, N> {
    const fn new() -> Self {
        Self {
            entries: [None; N],
            last: None,
            next: 0,
        }
    }

    #[inline(always)]
    fn get_or_insert(&mut self, key: K, build: impl FnOnce() -> V) -> V {
        if let Some((cached, value)) = self.last
            && cached == key
        {
            return value;
        }
        if let Some(entry) = self
            .entries
            .iter()
            .flatten()
            .find(|(cached, _)| *cached == key)
            .copied()
        {
            self.last = Some(entry);
            return entry.1;
        }
        let value = build();
        self.entries[self.next] = Some((key, value));
        self.last = Some((key, value));
        self.next = (self.next + 1) % N;
        value
    }
}

struct SlotTextCache<K, V, const N: usize> {
    entries: [Option<(K, V)>; N],
}

impl<K: Copy + Eq, V: Copy, const N: usize> SlotTextCache<K, V, N> {
    const fn new() -> Self {
        Self { entries: [None; N] }
    }

    #[inline(always)]
    fn get_or_insert(&mut self, slot: usize, key: K, build: impl FnOnce() -> V) -> V {
        let entry = &mut self.entries[slot];
        if let Some((cached, value)) = *entry
            && cached == key
        {
            return value;
        }
        let value = build();
        *entry = Some((key, value));
        value
    }
}

// Gameplay-thread-only, session-lifetime inline memo tables. They have fixed
// entry caps, are populated during song-load text prewarm and first use, and
// never allocate, scan-prune, or destroy heap resources. Stable HUD actors use
// their prepared text slot directly: disabled full-width counts use 21 compact
// actor slots, clocks use four row slots, live timing uses six stat
// slots, and clock widths use four clock-row slots plus one baseline slot. A
// miss performs one key comparison plus <=14 bytes of stack formatting, with
// no eviction work beyond overwriting that actor's own value. Destruction
// occurs at thread shutdown. The remaining 32-entry table serves only
// non-slotted panes. Split judgment counts bypass a cache entirely by combining
// a static zero run with inline decimal text. The worst frame performs one
// bounded rebuild per changed actor.
thread_local! {
    static PADDED_NUM_INLINE_CACHE: RefCell<FixedTextCache<(u32, u8), InlineText, 32>> = const {
        RefCell::new(FixedTextCache::new())
    };
    static PADDED_NUM_SLOT_CACHE: RefCell<SlotTextCache<(u32, u8), InlineText, PADDED_NUM_SLOT_COUNT>> = const {
        RefCell::new(SlotTextCache::new())
    };
    static GAME_TIME_SLOT_CACHE: RefCell<SlotTextCache<(u32, u8), InlineText, 4>> = const {
        RefCell::new(SlotTextCache::new())
    };
    static GAME_TIME_WIDTH_SLOT_CACHE: RefCell<SlotTextCache<(u32, u8), f32, 5>> = const {
        RefCell::new(SlotTextCache::new())
    };
    static LIVE_TIMING_INLINE_CACHE: RefCell<SlotTextCache<(i32, i32), InlineText, 6>> = const {
        RefCell::new(SlotTextCache::new())
    };
}

static DIGIT_TEXT: LazyLock<[Arc<str>; 10]> =
    LazyLock::new(|| ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"].map(Arc::<str>::from));
const ZERO_RUNS: [&str; 10] = [
    "",
    "0",
    "00",
    "000",
    "0000",
    "00000",
    "000000",
    "0000000",
    "00000000",
    "000000000",
];
static SLASH_TEXT: LazyLock<Arc<str>> = LazyLock::new(|| Arc::<str>::from("/"));
static LIVE_TIMING_LABELS: LazyLock<[Arc<str>; 3]> = LazyLock::new(|| {
    [
        Arc::<str>::from("Mean (64n/All [ms])"),
        Arc::<str>::from("Mean Abs (64n/All [ms])"),
        Arc::<str>::from("Max (64n/All [ms])"),
    ]
});

#[inline(always)]
fn gameplay_font_key(state: &impl GameplayScreenView, role: FontRole) -> &'static str {
    machine_font_key(state.presentation().machine_font(), role)
}

const JUDGMENT_LABELS: [LookupKey; 6] = [
    lookup_key("Gameplay", "JudgmentFantastic"),
    lookup_key("Gameplay", "JudgmentExcellent"),
    lookup_key("Gameplay", "JudgmentGreat"),
    lookup_key("Gameplay", "JudgmentDecent"),
    lookup_key("Gameplay", "JudgmentWayOff"),
    lookup_key("Gameplay", "JudgmentMiss"),
];

const STEP_INFO_LABELS: [LookupKey; 4] = [
    lookup_key("Gameplay", "SongInfoSong"),
    lookup_key("Gameplay", "SongInfoArtist"),
    lookup_key("Gameplay", "SongInfoPack"),
    lookup_key("Gameplay", "SongInfoDesc"),
];
const STEP_INFO_COURSE_LABELS: [LookupKey; 4] = [
    lookup_key("Gameplay", "SongInfoSong"),
    lookup_key("Gameplay", "SongInfoArtist"),
    lookup_key("Gameplay", "SongInfoCourse"),
    lookup_key("Gameplay", "SongInfoDesc"),
];

const HOLDS_MINES_ROLLS_LABELS: [LookupKey; 3] = [
    lookup_key("Gameplay", "HoldsLabel"),
    lookup_key("Gameplay", "MinesLabel"),
    lookup_key("Gameplay", "RollsLabel"),
];

#[inline(always)]
fn time_remaining_text(state: &impl GameplayScreenView) -> Arc<str> {
    Arc::clone(&state.presentation().gameplay_stats_text.time_remaining)
}

fn time_total_text(state: &impl GameplayScreenView) -> Arc<str> {
    Arc::clone(&state.presentation().gameplay_stats_text.time_total)
}

/// Song-lifetime text identities used by Step Statistics composition.
///
/// The gameplay thread owns one song-lifetime plan. Localization and owned
/// chart strings are resolved at screen entry; live frames only clone `Arc`
/// handles and index fixed arrays. Practice refreshes peak NPS only on its
/// explicit rate-change boundary. There is no cache lookup, growth, eviction,
/// or miss path during ordinary frames, and all strings die with the screen.
pub(crate) struct GameplayStatsTextPlan {
    step_info: [Arc<str>; 4],
    holds_mines_rolls: [Arc<str>; 3],
    judgments: [Arc<str>; 6],
    time_remaining: Arc<str>,
    time_total: Arc<str>,
    song_artist: Arc<str>,
    descriptions: [[Arc<str>; 2]; MAX_PLAYERS],
    description_counts: [u8; MAX_PLAYERS],
    peak_nps: [Arc<str>; MAX_PLAYERS],
    /// Counts the changes of `peak_nps`; everything else is fixed for the song.
    peak_nps_revision: u32,
    blue_window: [Arc<str>; MAX_PLAYERS],
    blue_window_ms: [f32; MAX_PLAYERS],
}

impl GameplayStatsTextPlan {
    pub(crate) fn from_gameplay(gameplay: &GameplayCoreState, course: bool) -> Self {
        let descriptions = std::array::from_fn(|player| {
            let chart = &gameplay.charts()[player];
            (chart.description.as_str(), chart.step_artist.as_str())
        });
        let rate = gameplay.music_rate();
        let peak_nps = std::array::from_fn(|player| {
            peak_nps_text((gameplay.charts()[player].max_nps as f32 * rate).max(0.0))
        });
        let blue_window_ms = std::array::from_fn(|player| gameplay.player_blue_window_ms(player));
        let blue_window = blue_window_ms.map(|ms| blue_window_label(ms.round() as i32));
        Self::from_parts_with_derived(
            gameplay.song().artist.as_str(),
            descriptions,
            course,
            peak_nps,
            blue_window,
            blue_window_ms,
        )
    }

    fn from_parts_with_derived(
        song_artist: &str,
        chart_text: [(&str, &str); MAX_PLAYERS],
        course: bool,
        peak_nps: [Arc<str>; MAX_PLAYERS],
        blue_window: [Arc<str>; MAX_PLAYERS],
        blue_window_ms: [f32; MAX_PLAYERS],
    ) -> Self {
        let labels = if course {
            &STEP_INFO_COURSE_LABELS
        } else {
            &STEP_INFO_LABELS
        };
        let mut description_counts = [0u8; MAX_PLAYERS];
        let descriptions = std::array::from_fn(|player| {
            let desc = chart_text[player].0.trim();
            let credit = chart_text[player].1.trim();
            let mut values = [Arc::clone(&EMPTY_STATS_TEXT), Arc::clone(&EMPTY_STATS_TEXT)];
            if !desc.is_empty() {
                values[usize::from(description_counts[player])] = Arc::from(desc);
                description_counts[player] += 1;
            }
            if !credit.is_empty() && credit != desc && description_counts[player] < 2 {
                values[usize::from(description_counts[player])] = Arc::from(credit);
                description_counts[player] += 1;
            }
            values
        });
        Self {
            step_info: std::array::from_fn(|index| labels[index].get()),
            holds_mines_rolls: std::array::from_fn(|index| HOLDS_MINES_ROLLS_LABELS[index].get()),
            judgments: std::array::from_fn(|index| JUDGMENT_LABELS[index].get()),
            time_remaining: tr("Gameplay", "TimeRemaining"),
            time_total: tr("Gameplay", ["TimeSong", "TimeCourse"][usize::from(course)]),
            song_artist: Arc::from(song_artist),
            descriptions,
            description_counts,
            peak_nps,
            peak_nps_revision: 0,
            blue_window,
            blue_window_ms,
        }
    }

    #[inline(always)]
    fn step_info(&self, index: usize) -> Arc<str> {
        self.step_info
            .get(index)
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    #[inline(always)]
    fn holds_mines_rolls(&self, index: usize) -> Arc<str> {
        self.holds_mines_rolls
            .get(index)
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    #[inline(always)]
    fn judgment(&self, index: usize) -> Arc<str> {
        self.judgments
            .get(index)
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    /// Which of the player's descriptions is shown. They take turns every two seconds.
    #[inline(always)]
    fn description_index(&self, player: usize, elapsed: f32) -> usize {
        match self.description_counts.get(player) {
            Some(&count) if count > 1 => (elapsed / 2.0) as usize % usize::from(count),
            _ => 0,
        }
    }

    fn description(&self, player: usize, index: usize) -> Arc<str> {
        self.descriptions
            .get(player)
            .and_then(|values| values.get(index))
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    #[inline(always)]
    fn peak_nps(&self, player: usize) -> Arc<str> {
        self.peak_nps
            .get(player)
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    #[inline(always)]
    fn blue_window(&self, player: usize) -> Arc<str> {
        self.blue_window
            .get(player)
            .map_or_else(|| Arc::clone(&EMPTY_STATS_TEXT), Arc::clone)
    }

    #[inline(always)]
    fn blue_window_ms(&self, player: usize) -> f32 {
        self.blue_window_ms.get(player).copied().unwrap_or_default()
    }

    pub(crate) fn sync_music_rate(&mut self, max_nps: [f32; MAX_PLAYERS], rate: f32) {
        self.peak_nps = max_nps.map(|peak| peak_nps_text((peak * rate).max(0.0)));
        self.peak_nps_revision += 1;
    }
}

#[cfg(test)]
mod gameplay_stats_text_plan_tests {
    use super::*;

    #[test]
    fn prewarmed_text_preserves_labels_and_description_cycle() {
        let plan = GameplayStatsTextPlan::from_parts_with_derived(
            "Artist",
            [("Description", "Credit"), ("Same", "Same")],
            true,
            [peak_nps_text(14.25), peak_nps_text(18.5)],
            [blue_window_label(12), blue_window_label(10)],
            [12.0, 10.0],
        );

        assert_eq!(
            plan.step_info(2).as_ref(),
            tr("Gameplay", "SongInfoCourse").as_ref()
        );
        assert_eq!(
            plan.holds_mines_rolls(1).as_ref(),
            tr("Gameplay", "MinesLabel").as_ref()
        );
        assert_eq!(plan.judgment(0).as_ref(), JUDGMENT_LABELS[0].get().as_ref());
        assert_eq!(
            plan.time_total.as_ref(),
            tr("Gameplay", "TimeCourse").as_ref()
        );
        assert_eq!(plan.song_artist.as_ref(), "Artist");
        let shown = |player, elapsed| {
            let index = plan.description_index(player, elapsed);
            plan.description(player, index)
        };
        assert_eq!(shown(0, 0.0).as_ref(), "Description");
        assert_eq!(shown(0, 1.99).as_ref(), "Description");
        assert_eq!(shown(0, 2.0).as_ref(), "Credit");
        assert_eq!(shown(0, 4.0).as_ref(), "Description");
        assert_eq!(shown(0, -1.0).as_ref(), "Description");
        assert_eq!(shown(1, 2.0).as_ref(), "Same");
        assert_eq!(plan.step_info(usize::MAX).as_ref(), "");
        assert_eq!(plan.peak_nps(0).as_ref(), peak_nps_text(14.25).as_ref());
        assert_eq!(plan.blue_window(0).as_ref(), blue_window_label(12).as_ref());
        assert_eq!(plan.blue_window_ms(0), 12.0);
        let mut plan = plan;
        plan.sync_music_rate([10.0, 20.0], 1.5);
        assert_eq!(plan.peak_nps(0).as_ref(), peak_nps_text(15.0).as_ref());
        assert_eq!(plan.peak_nps(1).as_ref(), peak_nps_text(30.0).as_ref());
    }
}

#[inline(always)]
fn step_stats_player_idx(state: &impl GameplayScreenView, player_side: profile_data::PlayerSide) -> usize {
    match (state.num_players(), player_side) {
        (2, profile_data::PlayerSide::P2) => 1,
        _ => 0,
    }
}

#[inline(always)]
fn step_stats_mask(
    state: &impl GameplayScreenView,
    player_side: profile_data::PlayerSide,
) -> profile_data::StepStatisticsMask {
    let player_idx = step_stats_player_idx(state, player_side);
    state
        .profiles()
        .get(player_idx)
        .map_or(profile_data::StepStatisticsMask::empty(), |p| {
            p.step_statistics
        })
}

#[inline(always)]
fn any_step_stats_enabled(state: &impl GameplayScreenView, bit: profile_data::StepStatisticsMask) -> bool {
    state
        .profiles()
        .iter()
        .take(state.num_players())
        .any(|p| p.step_statistics.contains(bit))
}

#[derive(Clone, Copy)]
struct StepStatsTimeDisplay {
    total_seconds: f32,
    elapsed_seconds: f32,
}

#[inline(always)]
fn step_stats_music_rate(state: &impl GameplayScreenView) -> f32 {
    let music_rate = state.music_rate();
    if music_rate.is_finite() && music_rate > 0.0 {
        music_rate
    } else {
        1.0
    }
}

fn step_stats_time_display(state: &impl GameplayScreenView, player_idx: usize) -> StepStatsTimeDisplay {
    let rate = step_stats_music_rate(state);
    let (base_elapsed, total) = state.course_display_timing().map_or_else(
        || (0.0, state.song().precise_last_second().max(0.0)),
        |timing| {
            (
                timing.elapsed_seconds.max(0.0),
                timing.total_seconds.max(0.0),
            )
        },
    );
    let current_music_seconds =
        deadsync_core::song_time::song_time_ns_to_seconds(state.current_music_time_ns());
    let stage_elapsed = state
        .players()
        .get(player_idx)
        .and_then(|player| player.fail_time)
        .unwrap_or(current_music_seconds)
        .max(0.0);
    let elapsed = (base_elapsed + stage_elapsed).clamp(0.0, total);
    StepStatsTimeDisplay {
        total_seconds: total / rate,
        elapsed_seconds: elapsed / rate,
    }
}

/// Achieved and possible holds, mines, and rolls.
fn step_stats_hmr_counts(state: &impl GameplayScreenView, player_idx: usize) -> [(u32, u32); 3] {
    if player_idx >= state.num_players() || player_idx >= MAX_PLAYERS {
        return [(0, 0); 3];
    }
    let p = &state.players()[player_idx];
    let carry = state.display_carry_for_player(player_idx);
    let totals = state.display_totals_for_player(player_idx);
    [
        (
            p.holds_held.saturating_add(carry.holds_held),
            totals.holds_total,
        ),
        (
            p.mines_avoided.saturating_add(carry.mines_avoided),
            totals.mines_total,
        ),
        (
            p.rolls_held.saturating_add(carry.rolls_held),
            totals.rolls_total,
        ),
    ]
}

// A 240-second graph sampled no faster than every 0.25 seconds retains at most
// 961 visible points. Compact before the 63-point stale prefix can overflow the
// 1,024-point gameplay reservation.
const DENSITY_LIFE_COMPACT_THRESHOLD: usize = 63;
const DENSITY_LIFE_LINE_WIDTH: f32 = 2.0;

fn density_life_edge_feather(
    pixel_width: u32,
    pixel_height: u32,
    logical_width: f32,
    logical_height: f32,
) -> f32 {
    if pixel_width == 0
        || pixel_height == 0
        || !logical_width.is_finite()
        || !logical_height.is_finite()
        || logical_width <= 0.0
        || logical_height <= 0.0
    {
        return 0.5;
    }
    let pixel_scale = f32::midpoint(
        pixel_width as f32 / logical_width,
        pixel_height as f32 / logical_height,
    );
    pixel_scale.recip() * 0.5
}

fn clip_density_life_points_impl(
    points: &mut Vec<[f32; 2]>,
    offset: f32,
    compact_threshold: usize,
) -> usize {
    let first_visible = points.partition_point(|p| p[0] < offset);
    if first_visible == 0 {
        return 0;
    }
    if first_visible >= points.len() {
        points.clear();
        return 0;
    }

    let a = points[first_visible - 1];
    let b = points[first_visible];
    let dx = (b[0] - a[0]).max(0.000_001_f32);
    let t = ((offset - a[0]) / dx).clamp(0.0_f32, 1.0_f32);
    points[first_visible - 1] = [offset, (b[1] - a[1]).mul_add(t, a[1])];
    let stale = first_visible - 1;
    if stale < compact_threshold.max(1) {
        return 0;
    }

    points.drain(0..stale);
    points.len()
}

fn clip_density_life_points(points: &mut Vec<[f32; 2]>, offset: f32) {
    clip_density_life_points_impl(points, offset, DENSITY_LIFE_COMPACT_THRESHOLD);
}

#[cfg(test)]
mod density_life_clip_tests {
    use super::{
        DENSITY_LIFE_COMPACT_THRESHOLD, clip_density_life_points_impl, density_life_edge_feather,
    };
    use deadlib_present::line::{LinePointChange, ScrollingLineMesh, update_line_mesh_reusable};
    use std::sync::Arc;

    fn visible_points(points: &[[f32; 2]], offset: f32) -> &[[f32; 2]] {
        let start = points.partition_point(|point| point[0] < offset);
        &points[start..]
    }

    #[test]
    fn batched_compaction_preserves_the_interpolated_visible_history() {
        const VISIBLE_POINTS: usize = 961;
        let initial = (0..VISIBLE_POINTS)
            .map(|index| [index as f32, (index % 7) as f32])
            .collect::<Vec<_>>();
        let mut incremental = initial.clone();
        let mut batched = initial;
        batched.reserve_exact(DENSITY_LIFE_COMPACT_THRESHOLD);
        let capacity = batched.capacity();
        let mut incremental_moves = 0usize;
        let mut batched_moves = 0usize;

        for step in 1..=DENSITY_LIFE_COMPACT_THRESHOLD * 3 {
            let x = (VISIBLE_POINTS + step - 1) as f32;
            let point = [x, (step % 11) as f32];
            incremental.push(point);
            batched.push(point);
            let offset = step as f32 + 0.25;

            incremental_moves += clip_density_life_points_impl(&mut incremental, offset, 1);
            batched_moves +=
                clip_density_life_points_impl(&mut batched, offset, DENSITY_LIFE_COMPACT_THRESHOLD);

            assert_eq!(
                visible_points(&batched, offset),
                visible_points(&incremental, offset)
            );
            assert!(batched.len() < incremental.len() + DENSITY_LIFE_COMPACT_THRESHOLD);
            assert_eq!(batched.capacity(), capacity);
        }

        assert!(batched_moves * 20 < incremental_moves);
    }

    #[test]
    fn batched_compaction_clears_a_fully_expired_history() {
        let mut points = vec![[1.0, 0.25], [2.0, 0.75]];

        clip_density_life_points_impl(&mut points, 3.0, DENSITY_LIFE_COMPACT_THRESHOLD);

        assert!(points.is_empty());
    }

    #[test]
    fn edge_feather_tracks_half_a_physical_pixel() {
        let feather = density_life_edge_feather(1600, 900, 854.0, 480.0);

        assert!((feather - 0.266_75).abs() < 0.001);
        assert_eq!(density_life_edge_feather(854, 480, 854.0, 480.0), 0.5);
    }

    #[test]
    fn scrolling_life_mesh_matches_rebuilds_across_samples_compaction_and_rewinds() {
        let mut points: Vec<_> = (0..12)
            .map(|i| [i as f32 * 5.125, (i % 7) as f32])
            .collect();
        let mut line = ScrollingLineMesh::default();
        let mut reference = None;
        let mut previous_offset = 0.0;
        let mut previous_vertices = None;
        for frame in 0..48 {
            let offset = if frame == 47 {
                15.25
            } else {
                frame as f32 * 1.3
            };
            let mut change = LinePointChange::Unchanged;
            if frame % 5 == 0 {
                let [x, _] = *points.last().unwrap();
                points.push([x + 2.125, (frame % 11) as f32]);
                change = LinePointChange::Tail;
            } else if frame % 7 == 0 {
                points.last_mut().unwrap()[1] += 0.75;
                change = LinePointChange::Tail;
            }
            if (offset > previous_offset
                && clip_density_life_points_impl(&mut points, offset, 3) > 0)
                || offset < previous_offset
            {
                change = LinePointChange::Reset;
            }
            previous_offset = offset;

            line.update(&points, offset, 40.0, 2.0, 0.4, [1.0; 4], change);
            update_line_mesh_reusable(&mut reference, &points, offset, 40.0, 2.0, 0.4, [1.0; 4]);
            let mut actual = Vec::new();
            let mut interior = None;
            for section in line.mesh.sections() {
                let vertices = if let Some(range) = section.range {
                    interior = Some(Arc::clone(section.vertices));
                    &section.vertices[range]
                } else {
                    section.vertices.as_slice()
                };
                actual.extend(vertices.iter().copied().map(|mut vertex| {
                    vertex.pos[0] -= section.offset;
                    vertex
                }));
            }
            if change == LinePointChange::Unchanged
                && let (Some(prev), Some(next)) = (&previous_vertices, &interior)
            {
                assert!(Arc::ptr_eq(prev, next));
            }
            previous_vertices = interior;

            let expected = reference
                .as_ref()
                .map_or(&[][..], |vertices| vertices.as_slice());
            assert_eq!(actual.len(), expected.len(), "frame {frame}");
            for (actual, expected) in actual.iter().zip(expected) {
                assert!(
                    (actual.pos[0] - expected.pos[0]).abs() < 0.000_02,
                    "frame {frame}"
                );
                assert_eq!(actual.pos[1], expected.pos[1], "frame {frame}");
                assert_eq!(actual.color, expected.color, "frame {frame}");
            }
        }
    }
}

fn refresh_density_graph_meshes_for_player(
    game: &mut GameplayCoreState,
    render: &mut DensityGraphRenderState,
    player_idx: usize,
) {
    let graph = game.density_graph_view();
    let num_players = game.num_players();
    let graph_w = graph.graph_w;
    let graph_h = graph.graph_h;
    let scaled_width = graph.scaled_width;
    if player_idx >= num_players
        || graph_w <= 0.0_f32
        || graph_h <= 0.0_f32
        || scaled_width <= 0.0_f32
    {
        render.histogram[player_idx] = None;
        render.life_mesh[player_idx] = Default::default();
        render.life_mesh_offset[player_idx] = 0.0;
        game.set_density_graph_life_dirty(player_idx, false);
        return;
    }

    let offset = (graph.u0 * scaled_width).clamp(0.0_f32, scaled_width);
    if let Some(histogram) = &mut render.histogram[player_idx] {
        histogram.scroll_to(offset);
    }

    let prev_offset = render.life_mesh_offset[player_idx];
    let new_sample = game.density_graph_life_dirty(player_idx);
    if offset == prev_offset && !new_sample {
        return;
    }

    render.life_mesh_offset[player_idx] = offset;
    game.set_density_graph_life_dirty(player_idx, false);
    let mut compacted = false;
    if offset > prev_offset
        && let Some(points) = game.density_graph_life_points_mut(player_idx)
    {
        let count = points.len();
        clip_density_life_points(points, offset);
        compacted = points.len() != count;
    }
    let Some(points) = game.density_graph_life_points(player_idx) else {
        return;
    };
    let change = if compacted || offset < prev_offset {
        LinePointChange::Reset
    } else if new_sample {
        LinePointChange::Tail
    } else {
        LinePointChange::Unchanged
    };
    let (pixel_width, pixel_height) = current_window_px();
    let edge_feather =
        density_life_edge_feather(pixel_width, pixel_height, screen_width(), screen_height());
    render.life_mesh[player_idx].update(
        points,
        offset,
        graph_w,
        DENSITY_LIFE_LINE_WIDTH,
        edge_feather,
        [1.0; 4],
        change,
    );
}

pub(crate) fn refresh_density_graph_meshes(
    game: &mut GameplayCoreState,
    render: &mut DensityGraphRenderState,
) {
    for player_idx in 0..game.num_players() {
        refresh_density_graph_meshes_for_player(game, render, player_idx);
    }
}

fn push_density_graph_at(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    player_idx: usize,
    x0: f32,
    y0: f32,
) {
    if player_idx >= state.num_players() {
        return;
    }

    const BG_RGB: [f32; 3] = [
        30.0 / 255.0, // 0x1E
        40.0 / 255.0, // 0x28
        47.0 / 255.0, // 0x2F
    ];

    let graph = state.gameplay.density_graph_view();
    let graph_w = graph.graph_w;
    let graph_h = graph.graph_h;
    if graph_w <= 0.0_f32 || graph_h <= 0.0_f32 {
        return;
    }

    let bg_alpha = if state.profiles()[player_idx].transparent_density_graph_bg {
        0.5
    } else {
        1.0
    };

    actors.push(act!(quad:
        align(0.0, 0.0): xy(x0, y0):
        zoomto(graph_w, graph_h):
        diffuse(BG_RGB[0], BG_RGB[1], BG_RGB[2], bg_alpha):
        z(59)
    ));

    let render = &state.presentation().density_graph;
    if let Some(histogram) = &render.histogram[player_idx] {
        push_density_mesh(
            actors,
            &histogram.mesh,
            [DENSITY_LIFE_LINE_WIDTH.mul_add(0.5, x0), y0],
            [graph_w, graph_h],
            60,
        );
    }
    push_density_mesh(
        actors,
        &render.life_mesh[player_idx].mesh,
        [x0, y0],
        [graph_w, graph_h],
        61,
    );
}

fn push_density_mesh(
    actors: &mut Vec<Actor>,
    mesh: &MeshWindow,
    [x, y]: [f32; 2],
    [width, height]: [f32; 2],
    z: i16,
) {
    for section in mesh.sections() {
        actors.push(Actor::ReusableMesh {
            align: [0.0, 0.0],
            offset: [x - section.offset, y],
            size: [SizeSpec::Px(width), SizeSpec::Px(height)],
            tint: [1.0; 4],
            vertices: Arc::clone(section.vertices),
            vertex_range: section.range,
            vertex_color_encoding: Default::default(),
            visible: true,
            blend: BlendMode::Alpha,
            z,
        });
    }
}

#[inline(always)]
fn format_padded_num_inline(count: u32, digits: usize) -> InlineText {
    InlineText::format(format_args!("{count:0digits$}"))
        .expect("a padded u32 within the inline capacity fits")
}

#[inline(always)]
fn padded_num_text(count: u32, digits: usize) -> TextContent {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= InlineText::CAPACITY {
        let key = (count, digits as u8);
        let text = PADDED_NUM_INLINE_CACHE.with(|cache| {
            cache
                .borrow_mut()
                .get_or_insert(key, || format_padded_num_inline(count, digits))
        });
        TextContent::Inline(text)
    } else {
        TextContent::Owned(format!("{count:0digits$}"))
    }
}

#[inline(always)]
fn padded_num_text_in_slot(count: u32, digits: usize, slot: u8) -> TextContent {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= InlineText::CAPACITY {
        let key = (count, digits as u8);
        let text = PADDED_NUM_SLOT_CACHE.with(|cache| {
            let cache_slot = usize::from(slot.saturating_sub(FRAME_TEXT_STATS_COUNT_LEFT_BASE))
                .min(PADDED_NUM_SLOT_COUNT - 1);
            cache
                .borrow_mut()
                .get_or_insert(cache_slot, key, || format_padded_num_inline(count, digits))
        });
        TextContent::frame_inline_slot(text, slot)
    } else {
        TextContent::Owned(format!("{count:0digits$}"))
    }
}

#[inline(always)]
fn padded_dim_len(full: &str, count: u32, digits: usize) -> usize {
    if count == 0 {
        digits.saturating_sub(1).min(full.len())
    } else {
        full.find(|c: char| c != '0').unwrap_or(full.len())
    }
}

#[inline(always)]
fn padded_runs(count: u32, digits: usize) -> (TextContent, TextContent) {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= ZERO_RUNS.len() {
        let count_digits = if count == 0 {
            1
        } else {
            count.ilog10() as usize + 1
        };
        let dim_len = digits.saturating_sub(count_digits);
        (
            TextContent::Static(ZERO_RUNS[dim_len]),
            TextContent::inline_u32(count),
        )
    } else {
        let full = padded_num_text(count, digits);
        let split = padded_dim_len(full.as_str(), count, digits);
        (
            TextContent::Owned(full.as_str()[..split].to_owned()),
            TextContent::Owned(full.as_str()[split..].to_owned()),
        )
    }
}

fn blue_window_label(ms: i32) -> Arc<str> {
    use crate::i18n::tr_fmt;
    Arc::from(tr_fmt(
        "Gameplay",
        "BlueWindowLabel",
        &[("ms", &ms.to_string())],
    ))
}

#[inline(always)]
fn padded_runs_for_window(
    count: u32,
    digits: usize,
    disabled: bool,
    slot: u8,
) -> (TextContent, TextContent) {
    if disabled {
        (
            padded_num_text_in_slot(count, digits, slot),
            TextContent::default(),
        )
    } else {
        let (dim, bright) = padded_runs(count, digits);
        (dim, bright.with_frame_inline_slot(slot))
    }
}

#[inline(always)]
fn count_text_slot(player: usize, row: usize, right_aligned: bool) -> u8 {
    if right_aligned {
        FRAME_TEXT_STATS_COUNT_RIGHT_BASE + row.min(FRAME_TEXT_STATS_COUNT_ROWS as usize - 1) as u8
    } else {
        FRAME_TEXT_STATS_COUNT_LEFT_BASE
            + (player.min(MAX_PLAYERS - 1) * FRAME_TEXT_STATS_COUNT_ROWS as usize
                + row.min(FRAME_TEXT_STATS_COUNT_ROWS as usize - 1)) as u8
    }
}

fn peak_nps_text(peak: f32) -> Arc<str> {
    use crate::i18n::tr_fmt;
    Arc::from(tr_fmt(
        "Gameplay",
        "PeakNps",
        &[("peak_nps", &format!("{:.2}", peak.max(0.0)))],
    ))
}

#[inline(always)]
fn format_game_time(seconds: u32, mode: u8) -> InlineText {
    let seconds = u64::from(seconds);
    let minutes = seconds / 60;
    let secs = seconds % 60;
    match mode {
        0 => {
            let hours = seconds / 3600;
            let mins = (seconds % 3600) / 60;
            InlineText::format(format_args!("{hours}:{mins:02}:{secs:02}"))
        }
        1 => InlineText::format(format_args!("{minutes:02}:{secs:02}")),
        _ => InlineText::format(format_args!("{minutes}:{secs:02}")),
    }
    .expect("a u32 game time always fits the inline text payload")
}

#[inline(always)]
fn game_time_text(seconds: u32, mode: u8, slot: usize) -> TextContent {
    let slot = slot.min(3);
    let key = (seconds, mode);
    let text = GAME_TIME_SLOT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_or_insert(slot, key, || format_game_time(seconds, mode))
    });
    TextContent::frame_inline_slot(text, FRAME_TEXT_TIME_BASE + slot as u8)
}

#[inline(always)]
fn timing_tenths(ms: f32) -> i32 {
    if ms.is_finite() {
        (ms * 10.0).round() as i32
    } else {
        0
    }
}

#[inline(always)]
fn live_timing_pair_text_in_slot(recent_ms: f32, all_ms: f32, slot: usize) -> TextContent {
    let key = (timing_tenths(recent_ms), timing_tenths(all_ms));
    if key.0.unsigned_abs() > 9_999 || key.1.unsigned_abs() > 9_999 {
        return TextContent::Owned(format!(
            "{:.1}/{:.1}",
            key.0 as f32 * 0.1,
            key.1 as f32 * 0.1
        ));
    }
    let text = LIVE_TIMING_INLINE_CACHE.with(|cache| {
        cache.borrow_mut().get_or_insert(slot, key, || {
            InlineText::format(format_args!(
                "{:.1}/{:.1}",
                key.0 as f32 * 0.1,
                key.1 as f32 * 0.1
            ))
            .expect("two rounded f32 timing values always fit the inline text payload")
        })
    });
    TextContent::frame_inline_slot(text, FRAME_TEXT_LIVE_TIMING_BASE + slot.min(5) as u8)
}

#[inline(always)]
const fn live_timing_stat_mask(index: usize) -> profile_data::LiveTimingStatsMask {
    match index {
        0 => profile_data::LiveTimingStatsMask::MEAN,
        1 => profile_data::LiveTimingStatsMask::MEAN_ABS,
        _ => profile_data::LiveTimingStatsMask::MAX,
    }
}

#[inline(always)]
fn live_timing_enabled_count(mask: profile_data::LiveTimingStatsMask) -> usize {
    usize::from(mask.contains(profile_data::LiveTimingStatsMask::MEAN))
        + usize::from(mask.contains(profile_data::LiveTimingStatsMask::MEAN_ABS))
        + usize::from(mask.contains(profile_data::LiveTimingStatsMask::MAX))
}

#[inline(always)]
fn game_time_mode(total_seconds: f32) -> u8 {
    if total_seconds >= 3600.0 {
        0
    } else if total_seconds >= 600.0 {
        1
    } else {
        2
    }
}

#[inline(always)]
fn game_time_key(seconds: f32, total_seconds: f32) -> (u32, u8) {
    (seconds.max(0.0) as u32, game_time_mode(total_seconds))
}

#[cfg(test)]
mod dynamic_hud_text_tests {
    use super::{
        count_text_slot, game_time_text, live_timing_pair_text_in_slot, padded_num_text,
        padded_runs_for_window,
    };
    use deadlib_present::actors::{InlineText, TextContent};

    #[test]
    fn padded_counts_preserve_zero_padding_and_disabled_window_behavior() {
        for (count, digits, expected) in [
            (0, 4, "0000"),
            (7, 4, "0007"),
            (42, 4, "0042"),
            (12_345, 4, "12345"),
            (u32::MAX, 10, "4294967295"),
        ] {
            let text = padded_num_text(count, digits);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(text, TextContent::Inline(_)));
        }

        let slot = count_text_slot(1, 3, false);
        let (dim, bright) = padded_runs_for_window(42, 4, false, slot);
        assert_eq!((dim.as_str(), bright.as_str()), ("00", "42"));
        assert!(matches!(bright, TextContent::FrameInline { slot: found, .. } if found == slot));
        let (disabled, empty) = padded_runs_for_window(42, 4, true, slot);
        assert_eq!((disabled.as_str(), empty.as_str()), ("0042", ""));
        assert!(matches!(disabled, TextContent::FrameInline { slot: found, .. } if found == slot));
        assert!(matches!(empty, TextContent::Static("")));

        let oversized = padded_num_text(7, InlineText::CAPACITY + 1);
        assert_eq!(
            oversized.as_str(),
            format!("{:0width$}", 7, width = InlineText::CAPACITY + 1)
        );
        assert!(matches!(oversized, TextContent::Owned(_)));

        for count in 0..=4_096 {
            let expected = format!("{count:04}");
            let slot = count_text_slot(count as usize % 2, count as usize % 7, false);
            let (dim, bright) = padded_runs_for_window(count, 4, false, slot);
            assert_eq!(format!("{}{}", dim.as_str(), bright.as_str()), expected);
            let (disabled, empty) = padded_runs_for_window(count, 4, true, slot);
            assert_eq!(disabled.as_str(), expected);
            assert!(empty.is_empty());
        }

        for count in [0, 1, 9, 10, 99, 100, 9_999, 10_000, u32::MAX] {
            for digits in 1..=InlineText::CAPACITY {
                let slot = count_text_slot(count as usize % 2, digits % 7, false);
                let text = super::padded_num_text_in_slot(count, digits, slot);
                assert_eq!(text.as_str(), format!("{count:0digits$}"));
                assert!(matches!(
                    text,
                    TextContent::FrameInline { slot: found, .. } if found == slot
                ));
            }
        }

        let mut slots = [false; u8::MAX as usize + 1];
        for player in 0..2 {
            for row in 0..7 {
                let slot = count_text_slot(player, row, false) as usize;
                assert!(!slots[slot], "duplicate left count slot {slot}");
                slots[slot] = true;
            }
        }
        for row in 0..7 {
            let slot = count_text_slot(1, row, true) as usize;
            assert!(!slots[slot], "duplicate right count slot {slot}");
            slots[slot] = true;
        }
    }

    #[test]
    fn game_clock_preserves_every_display_mode_without_owned_text() {
        for (seconds, mode, expected) in [
            (0, 2, "0:00"),
            (59, 2, "0:59"),
            (600, 1, "10:00"),
            (3_599, 1, "59:59"),
            (3_600, 0, "1:00:00"),
            (u32::MAX, 0, "1193046:28:15"),
        ] {
            let text = game_time_text(seconds, mode, 0);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(
                text,
                TextContent::FrameInline {
                    slot: super::FRAME_TEXT_TIME_BASE,
                    ..
                }
            ));
        }

        for mode in 0..=2 {
            for seconds in 0..=7_200 {
                let minutes = seconds / 60;
                let secs = seconds % 60;
                let expected = match mode {
                    0 => format!("{}:{:02}:{secs:02}", seconds / 3600, (seconds % 3600) / 60),
                    1 => format!("{minutes:02}:{secs:02}"),
                    _ => format!("{minutes}:{secs:02}"),
                };
                assert_eq!(
                    game_time_text(seconds, mode, (seconds % 4) as usize).as_str(),
                    expected
                );
            }
        }
    }

    #[test]
    fn live_timing_preserves_tenth_rounding_and_nonfinite_fallback() {
        for (recent, all, expected) in [
            (0.0, 0.0, "0.0/0.0"),
            (12.34, -5.66, "12.3/-5.7"),
            (f32::NAN, f32::INFINITY, "0.0/0.0"),
        ] {
            let text = live_timing_pair_text_in_slot(recent, all, 0);
            assert_eq!(text.as_str(), expected);
            assert!(matches!(
                text,
                TextContent::FrameInline {
                    slot: super::FRAME_TEXT_LIVE_TIMING_BASE,
                    ..
                }
            ));
        }

        let recent = f32::MAX;
        let all = f32::MIN;
        let recent_tenths = super::timing_tenths(recent);
        let all_tenths = super::timing_tenths(all);
        let expected = format!(
            "{:.1}/{:.1}",
            recent_tenths as f32 * 0.1,
            all_tenths as f32 * 0.1
        );
        let text = live_timing_pair_text_in_slot(recent, all, 0);
        assert_eq!(text.as_str(), expected);
        assert!(matches!(text, TextContent::Owned(_)));
    }
}

#[inline(always)]
fn glyph_width_scaled(
    metrics_font: &font::Font,
    all_fonts: &font::FontMap,
    ch: char,
    zoom: f32,
) -> f32 {
    font::find_glyph(metrics_font, ch, all_fonts).map_or(0, |glyph| glyph.advance_i32) as f32 * zoom
}

#[inline(always)]
fn push_versus_count_texts(
    actors: &mut Vec<Actor>,
    font: &'static str,
    is_p1: bool,
    anchor_x: f32,
    y: f32,
    digit_w: f32,
    numbers_zoom_x: f32,
    numbers_zoom_y: f32,
    dim_text: TextContent,
    bright_text: TextContent,
    dim: [f32; 4],
    bright: [f32; 4],
    z: i16,
) {
    let dim_len = dim_text.len() as f32;
    let bright_len = bright_text.len() as f32;
    if is_p1 {
        if !dim_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(dim_text):
                align(0.0, 0.5): xy(anchor_x, y):
                zoom(numbers_zoom_y):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(z):
                horizalign(left)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
        if !bright_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(bright_text):
                align(0.0, 0.5): xy(dim_len.mul_add(digit_w, anchor_x), y):
                zoom(numbers_zoom_y):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(z):
                horizalign(left)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
    } else {
        if !bright_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(bright_text):
                align(1.0, 0.5): xy(anchor_x, y):
                zoom(numbers_zoom_y):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(z):
                horizalign(right)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
        if !dim_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(dim_text):
                align(1.0, 0.5): xy(bright_len.mul_add(-digit_w, anchor_x), y):
                zoom(numbers_zoom_y):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(z):
                horizalign(right)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
    }
}

#[inline(always)]
fn cached_game_time_width_for_key(
    key: (u32, u8),
    slot: usize,
    asset_manager: &dyn AssetView,
) -> f32 {
    GAME_TIME_WIDTH_SLOT_CACHE.with(|cache| {
        cache.borrow_mut().get_or_insert(slot, key, || {
            let text = format_game_time(key.0, key.1);
            asset_manager
                .with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |f| {
                        font::measure_line_width_logical(f, text.as_str(), all_fonts) as f32
                    })
                })
                .unwrap_or(0.0)
        })
    })
}

#[inline(always)]
fn digit_text(digit: u8) -> Arc<str> {
    if digit.is_ascii_digit() {
        DIGIT_TEXT[(digit - b'0') as usize].clone()
    } else {
        Arc::<str>::from("")
    }
}

fn prewarm_count_static_text(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    font_name: &'static str,
    digits: usize,
) {
    for zeroes in ZERO_RUNS.iter().take(digits.min(ZERO_RUNS.len())) {
        cache.prewarm_text(fonts, font_name, zeroes, None);
    }
    for digit in DIGIT_TEXT.iter() {
        cache.prewarm_text(fonts, font_name, digit.as_ref(), None);
    }
}

pub fn prewarm_text_layout(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    asset_manager: &dyn AssetView,
    state: &impl GameplayScreenView,
) {
    prewarm_score_counter_layout(cache, fonts, gameplay_font_key(state, FontRole::Numbers));
    let mut max_count = 0u32;
    for player in 0..state.num_players() {
        let totals = state.display_totals_for_player(player);
        max_count = max_count
            .max(totals.total_steps)
            .max(totals.holds_total)
            .max(totals.rolls_total)
            .max(totals.mines_total);
        for (achieved, total) in step_stats_hmr_counts(state, player) {
            max_count = max_count.max(achieved).max(total);
        }
    }
    let digits = if max_count > 0 {
        (max_count.ilog10() as usize + 1).max(4)
    } else {
        4
    };
    let count_font = gameplay_font_key(state, FontRole::ScreenEval);
    prewarm_count_static_text(cache, fonts, count_font, digits);
    // Seed the fixed inline formatter for the disabled full-width counter. The
    // changing value itself is handled by a prepared row slot.
    let _ = padded_num_text(0, digits);
    let end_seconds = deadsync_core::song_time::song_time_ns_to_seconds(
        state.music_end_time_ns().max(state.notes_end_time_ns()),
    )
    .ceil()
    .max(0.0) as u32;
    let display_end_seconds = step_stats_time_display(state, 0)
        .total_seconds
        .ceil()
        .max(0.0) as u32;
    let end_seconds = end_seconds.max(display_end_seconds);
    let mode = game_time_mode(end_seconds as f32);
    let _ = cached_game_time_width_for_key((end_seconds, mode), 0, asset_manager);
    let _ = cached_game_time_width_for_key((end_seconds, mode), 2, asset_manager);
    let _ = cached_game_time_width_for_key(
        (9 * 60 + 59, 2),
        GAME_TIME_WIDTH_BASELINE_SLOT,
        asset_manager,
    );
    for player in 0..state.num_players() {
        let display = step_stats_time_display(state, player);
        let remaining = (display.total_seconds - display.elapsed_seconds).max(0.0);
        let key = game_time_key(remaining, display.total_seconds);
        let _ = cached_game_time_width_for_key(key, player * 2 + 1, asset_manager);
    }
    cache.prewarm_text(fonts, "miso", time_total_text(state).as_ref(), None);
    cache.prewarm_text(fonts, "miso", &tr("Gameplay", "TimeSong"), None);
    cache.prewarm_text(fonts, "miso", &tr("Gameplay", "TimeCourse"), None);
    cache.prewarm_text(fonts, "miso", &time_remaining_text(state), None);
    cache.prewarm_text(fonts, "miso", SLASH_TEXT.as_ref(), None);
    for label in LIVE_TIMING_LABELS.iter() {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.step_info {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.holds_mines_rolls {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.judgments {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for player in 0..state.num_players() {
        cache.prewarm_text(fonts, "miso", state.presentation().song_full_title.as_ref(), None);
        cache.prewarm_text(
            fonts,
            "miso",
            state.presentation().gameplay_stats_text.song_artist.as_ref(),
            None,
        );
        cache.prewarm_text(fonts, "miso", state.presentation().pack_label.as_ref(), None);
        for description in &state.presentation().gameplay_stats_text.descriptions[player] {
            cache.prewarm_text(fonts, "miso", description.as_ref(), None);
        }
        let peak = state.presentation().gameplay_stats_text.peak_nps(player);
        cache.prewarm_text(fonts, "miso", peak.as_ref(), None);
    }
}

fn prewarm_clock_slots(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
) {
    let numeric_glyphs =
        InlineText::copy_from(":0123456789").expect("the clock glyph domain fits inline");
    for side in 0..2 {
        let align = if side == 0 {
            TextAlign::Left
        } else {
            TextAlign::Right
        };
        for row in 0..2 {
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                "miso",
                numeric_glyphs,
                FRAME_TEXT_TIME_BASE + (side * 2 + row) as u8,
                align,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

fn prewarm_count_slots(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    num_players: usize,
) {
    let count_glyphs =
        InlineText::copy_from("0123456789").expect("the count glyph domain fits inline");
    for player in 0..num_players.min(MAX_PLAYERS) {
        for row in 0..FRAME_TEXT_STATS_COUNT_ROWS {
            let slot =
                FRAME_TEXT_STATS_COUNT_LEFT_BASE + player as u8 * FRAME_TEXT_STATS_COUNT_ROWS + row;
            let _ = padded_num_text_in_slot(0, 4, slot);
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                font_name,
                count_glyphs,
                slot,
                TextAlign::Left,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
    if num_players > 1 {
        for row in 0..FRAME_TEXT_STATS_COUNT_ROWS {
            let slot = FRAME_TEXT_STATS_COUNT_RIGHT_BASE + row;
            let _ = padded_num_text_in_slot(0, 4, slot);
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                font_name,
                count_glyphs,
                slot,
                TextAlign::Right,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

/// Prepares the fixed clock, step-count, and live-timing glyph slots used by a
/// gameplay screen. Each slot owns one actor's alignment and reusable geometry.
/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn prewarm_frame_text_scratch(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    state: &impl GameplayScreenView,
) {
    prewarm_clock_slots(cache, scratch, fonts);
    prewarm_count_slots(
        cache,
        scratch,
        fonts,
        gameplay_font_key(state, FontRole::ScreenEval),
        state.num_players(),
    );

    let glyph_domain =
        InlineText::copy_from("-./0123456789").expect("the live-timing glyph domain fits inline");
    for player in 0..state.num_players() {
        let profile = &state.profiles()[player];
        if !profile.live_timing_stats {
            continue;
        }
        for index in 0..LIVE_TIMING_LABELS.len() {
            if !profile
                .live_timing_stats_mask
                .contains(live_timing_stat_mask(index))
            {
                continue;
            }
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                "miso",
                glyph_domain,
                FRAME_TEXT_LIVE_TIMING_BASE + (player * LIVE_TIMING_LABELS.len() + index) as u8,
                if player == 0 {
                    TextAlign::Left
                } else {
                    TextAlign::Right
                },
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

/// Step Statistics parts kept between frames.
///
/// The game thread owns them for one song. Each part names its complete input,
/// so a frame costs one comparison per part, and only a part whose input changed
/// is laid out and composed again. Parts reuse their storage and hold no history;
/// destruction occurs with the gameplay screen.
#[derive(Default)]
pub struct StepStatsParts {
    side_place: Derived<SidePlaceInput, SidePlace>,
    split_place: Derived<SplitPlaceInput, Option<SplitPlace>>,
    pane: CameraScope,
    art: Fragment<PaneArt>,
    side_rows: Fragment<SideRows>,
    split_rows: Fragment<SplitRows>,
    split_clock: Fragment<SplitClock>,
    versus_rows: [Fragment<VersusRows>; MAX_PLAYERS],
    totals: Fragment<TotalsPane>,
    scorebox: Fragment<SteadyScorebox>,
    peak_nps: Fragment<PeakNps>,
    heart_rates: [CameraScope; MAX_PLAYERS],
}

/// One player's judgment counts as a pane lists them.
#[derive(Clone, Copy, PartialEq)]
struct JudgmentCounts {
    player: usize,
    /// Both Fantastic windows and the other grades when `split`, else six grades.
    counts: [u32; 7],
    split: bool,
    disabled_windows: [bool; 5],
}

struct JudgmentRow {
    count: u32,
    label: usize,
    disabled: bool,
    dim: [f32; 4],
    bright: [f32; 4],
}

impl JudgmentCounts {
    fn read(state: &impl GameplayScreenView, player: usize, split: bool) -> Self {
        let counts = if split {
            let blue_window_ms = state
                .presentation()
                .gameplay_stats_text
                .blue_window_ms(player);
            let wc = state.display_window_counts(player, Some(blue_window_ms), blue_window_ms);
            [wc.w0, wc.w1, wc.w2, wc.w3, wc.w4, wc.w5, wc.miss]
        } else {
            let mut counts = [0; 7];
            for (count, grade) in counts.iter_mut().zip(JUDGMENT_ORDER) {
                *count = state.display_judgment_count(player, grade);
            }
            counts
        };
        Self {
            player,
            counts,
            split,
            disabled_windows: state.profiles()[player].timing_windows.disabled_windows(),
        }
    }

    const fn rows(&self) -> usize {
        if self.split { 7 } else { 6 }
    }

    fn row(&self, palette: &JudgmentPalette, row: usize) -> JudgmentRow {
        // Both Fantastic windows share a label. Without the split, the white
        // window has no row, but its color still has a place in the palette.
        let (label, color) = if self.split {
            (row.saturating_sub(1), row)
        } else {
            (row, if row == 0 { 0 } else { row + 1 })
        };
        let disabled = self
            .disabled_windows
            .get(label)
            .is_some_and(|&disabled| disabled);
        let [dim, bright] = if disabled {
            [DISABLED_WINDOW_RGBA; 2]
        } else {
            [palette.gameplay_dim[color], palette.colors[color]]
        };
        JudgmentRow {
            count: self.counts[row],
            label,
            disabled,
            dim,
            bright,
        }
    }
}

/// Whether the player sees the two Fantastic windows apart.
fn shows_fa_split(profile: &profile_data::Profile) -> bool {
    profile.show_fa_plus_window || profile.custom_fantastic_window
}

fn shows_blue_window_label(profile: &profile_data::Profile) -> bool {
    profile.custom_fantastic_window
        || (profile.show_fa_plus_window && profile.fa_plus_10ms_blue_window)
}

fn count_digits(total_steps: u32) -> usize {
    let total = total_steps as f32;
    if total > 0.0 {
        (total.log10().floor() as usize + 1).max(4)
    } else {
        4
    }
}

/// The song clock as shown, in whole seconds with its display mode.
#[derive(Clone, Copy, PartialEq)]
struct SongClock {
    total: (u32, u8),
    remaining: (u32, u8),
}

impl SongClock {
    fn read(state: &impl GameplayScreenView, player: usize) -> Self {
        let time = step_stats_time_display(state, player);
        let remaining_seconds = (time.total_seconds - time.elapsed_seconds).max(0.0);
        Self {
            total: game_time_key(time.total_seconds, time.total_seconds),
            remaining: game_time_key(remaining_seconds, time.total_seconds),
        }
    }
}

/// The live timing rows a player enabled. Bits make every value equal to itself.
#[derive(Clone, Copy, PartialEq)]
struct LiveTiming {
    player: usize,
    mask: profile_data::LiveTimingStatsMask,
    /// Recent and overall milliseconds per row.
    values: [[u32; 2]; 3],
}

impl LiveTiming {
    fn read(state: &impl GameplayScreenView, player: usize) -> Option<Self> {
        if player >= state.num_players() {
            return None;
        }
        let profile = &state.profiles()[player];
        let mask = profile.live_timing_stats_mask;
        if !profile.live_timing_stats || live_timing_enabled_count(mask) == 0 {
            return None;
        }
        let LiveTimingSnapshot { recent, all } = state.display_live_timing_stats(player);
        Some(Self {
            player,
            mask,
            values: [
                [recent.mean_ms, all.mean_ms],
                [recent.mean_abs_ms, all.mean_abs_ms],
                [recent.max_abs_ms, all.max_abs_ms],
            ]
            .map(|pair| pair.map(f32::to_bits)),
        })
    }
}

/// The part of the pane that only a new description or layout changes.
#[derive(Clone, Copy, PartialEq)]
struct PaneArt {
    panels: Option<SplitPanels>,
    song_banner: Option<StepStatsSpritePlacement>,
    pack_banner: Option<StepStatsSpritePlacement>,
    info: Option<SongInfo>,
}

/// Dark panels on both sides of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
struct SplitPanels {
    inner_x: [f32; 2],
    center_y: f32,
    size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq)]
struct SongInfo {
    player: usize,
    description: usize,
    show_labels: bool,
    zoom: f32,
    slide: StepStatsSongInfoSlide,
}

fn build_pane_art(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    art: &PaneArt,
) {
    if let Some(panels) = art.panels {
        for (align_x, x) in [1.0, 0.0].into_iter().zip(panels.inner_x) {
            actors.push(act!(quad:
                align(align_x, 0.5):
                xy(x, panels.center_y):
                zoomto(panels.size[0], panels.size[1]):
                diffuse(0.0, 0.0, 0.0, 0.95):
                z(-80)
            ));
        }
    }
    let banners = [
        (art.song_banner, &song.song_banner_key, -50),
        (art.pack_banner, &song.pack_banner_key, -49),
    ];
    for (placement, key, z) in banners {
        if let Some(placement) = placement
            && let Some(key) = key
        {
            actors.push(act!(sprite(key):
                align(0.5, 0.5): xy(placement.x, placement.y):
                setsize(STEP_STATS_BANNER_W, STEP_STATS_BANNER_H):
                zoom(placement.zoom):
                z(z)
            ));
        }
    }
    if let Some(info) = &art.info {
        build_song_info(actors, song, asset_manager, info);
    }
}

fn build_song_info(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    info: &SongInfo,
) {
    let text = &song.gameplay_stats_text;
    let zoom = info.zoom;
    let placement = step_stats_theme::song_info_text_placement(info.slide, info.show_labels, zoom);
    let values = fit_song_info_values(
        asset_manager,
        [
            song.song_full_title.as_ref(),
            text.song_artist.as_ref(),
            song.pack_label.as_ref(),
            text.description(info.player, info.description).as_ref(),
        ],
        zoom,
        placement.values_max_width,
    );
    let row_h = 16.0;
    let first_row_y = info.slide.center_y - row_h * 1.5 * zoom;
    let mut push_row = |text: Arc<str>, x: f32, row: usize| {
        let y = (row_h * row as f32).mul_add(zoom, first_row_y);
        actors.push(act!(text:
            font("miso"): settext(text):
            align(0.0, 0.5): xy(x, y):
            zoom(zoom): z(72):
            horizalign(left)
        ));
    };
    if info.show_labels {
        for row in 0..4 {
            push_row(text.step_info(row), placement.labels_x, row);
        }
    }
    for (row, value) in values.into_iter().enumerate() {
        push_row(value, placement.values_x, row);
    }
}

/// What the side pane's layout depends on.
#[derive(Clone, Copy, PartialEq)]
struct SidePlaceInput {
    screen: [f32; 2],
    playfield_center_x: f32,
    player_side: profile_data::PlayerSide,
    num_players: usize,
    notefield_width: Option<f32>,
    graph_w: f32,
    show_duration: bool,
    live_timing_rows: usize,
}

#[derive(Clone, Copy)]
struct SidePlace {
    view_proj: Mat4,
    wide: bool,
    layout: StepStatsPaneLayout,
    background: StepStatsPaneRect,
    graph: StepStatsGraphRect,
    info_zoom: f32,
    info_slide: StepStatsSongInfoSlide,
    song_banner: StepStatsSpritePlacement,
    pack_banner: StepStatsSpritePlacement,
    counts_x: f32,
    totals: StepStatsFramePlacement,
    scorebox: StepStatsFramePlacement,
}

impl SidePlace {
    /// Reads the screen size that `input` carries through the current metrics.
    fn new(input: SidePlaceInput) -> Self {
        let SidePlaceInput {
            screen: [screen_w, screen_h],
            player_side,
            num_players,
            ..
        } = input;
        let wide = is_wide();
        let layout = step_stats_pane_layout(
            input.playfield_center_x,
            player_side,
            num_players,
            input.notefield_width,
        );
        let graph = step_stats_theme::density_graph_rect(input.graph_w, layout);
        let info_slide = step_stats_theme::song_info_slide(
            layout,
            player_side,
            wide,
            num_players,
            input.show_duration,
            input.live_timing_rows,
            graph.y,
        );
        Self {
            view_proj: step_stats_theme::pane_view_proj(screen_w, screen_h),
            wide,
            layout,
            background: step_stats_theme::pane_rect(layout, screen_h),
            graph,
            info_zoom: step_stats_theme::song_info_text_zoom(layout),
            info_slide,
            song_banner: step_stats_theme::song_banner_placement(
                layout,
                wide,
                player_side,
                num_players,
            ),
            pack_banner: step_stats_theme::pack_banner_placement(info_slide),
            counts_x: step_stats_theme::judgment_count_center_x(
                layout,
                player_side,
                wide,
                num_players,
            ),
            totals: step_stats_theme::holds_mines_rolls_frame(layout, player_side),
            scorebox: step_stats_theme::scorebox_frame(layout, wide, player_side, num_players),
        }
    }
}

pub fn push_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
    player_side: profile_data::PlayerSide,
) {
    let screen = [screen_width(), screen_height()];
    if !step_stats_theme::step_stats_aspect_enabled(screen[0], screen[1]) {
        return;
    }
    let mask = step_stats_mask(state, player_side);
    if mask.is_empty() {
        return;
    }
    let song = state.presentation();
    let num_players = state.num_players();
    let player_idx = step_stats_player_idx(state, player_side);
    let profile = &state.profiles()[player_idx];
    let show_duration = mask.contains(profile_data::StepStatisticsMask::SONG_DURATION);
    let show_judgments = mask.contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER);
    let live_timing_rows = if (show_judgments || show_duration) && profile.live_timing_stats {
        live_timing_enabled_count(profile.live_timing_stats_mask)
    } else {
        0
    };
    let graph_view = state.gameplay.density_graph_view();
    let place = parts.side_place.get(
        SidePlaceInput {
            screen,
            playfield_center_x,
            player_side,
            num_players,
            notefield_width: notefield_width(state),
            graph_w: graph_view.graph_w,
            show_duration,
            live_timing_rows,
        },
        SidePlace::new,
    );
    let layout = place.layout;
    let font = gameplay_font_key(state, FontRole::ScreenEval);

    let background = place.background;
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy((background.left + background.right) * 0.5, (background.top + background.bottom) * 0.5):
        zoomto(background.right - background.left, background.bottom - background.top):
        diffuse(0.0, 0.0, 0.0, 0.95):
        z(-80)
    ));
    parts.pane.push(actors, place.view_proj, |pane| {
        let show_pack_info = mask.pack_info_enabled();
        let art = PaneArt {
            panels: None,
            song_banner: mask
                .contains(profile_data::StepStatisticsMask::SONG_BANNER)
                .then_some(place.song_banner),
            pack_banner: show_pack_info.then_some(place.pack_banner),
            info: show_pack_info.then(|| SongInfo {
                player: player_idx,
                description: song
                    .gameplay_stats_text
                    .description_index(player_idx, state.gameplay.total_elapsed_in_screen()),
                show_labels: !layout.note_field_is_centered,
                zoom: place.info_zoom,
                slide: place.info_slide,
            }),
        };
        parts.art.push(pane, art, |actors, art| {
            build_pane_art(actors, song, asset_manager, art);
        });
        step_stats_gifs::push_step_stats_extra(
            pane,
            state,
            player_idx,
            crate::step_stats_gifs::GifRenderParams {
                player_side,
                wide: place.wide,
                aspect_ratio: screen[0] / screen[1].max(1.0),
                pane_x: layout.sidepane_center_x,
                pane_y: layout.sidepane_center_y,
                banner_data_zoom: layout.banner_data_zoom,
                note_field_is_centered: layout.note_field_is_centered,
            },
        );
        if show_judgments || show_duration {
            let rows = SideRows {
                layout,
                center_x: place.counts_x,
                player_side,
                font,
                total_steps: state.display_totals_for_player(player_idx).total_steps,
                judgments: show_judgments
                    .then(|| JudgmentCounts::read(state, player_idx, shows_fa_split(profile))),
                blue_window_label: shows_blue_window_label(profile),
                clock: show_duration.then(|| SideClock {
                    time: SongClock::read(state, player_idx),
                    is_failing: state.players()[player_idx].is_failing,
                    timing: LiveTiming::read(state, player_idx),
                    timing_frame: place.scorebox,
                }),
            };
            parts.side_rows.push(pane, rows, |actors, rows| {
                build_side_rows(actors, song, asset_manager, rows);
            });
        }
        if mask.contains(profile_data::StepStatisticsMask::STEP_COUNTS) {
            let right_x = match player_side {
                profile_data::PlayerSide::P1 => place.totals.center_x,
                profile_data::PlayerSide::P2 => {
                    100.0f32.mul_add(place.totals.zoom, place.totals.center_x)
                }
            };
            let totals = TotalsPane {
                right_x,
                center_y: place.totals.center_y,
                zoom: place.totals.zoom,
                font,
                counts: step_stats_hmr_counts(state, player_idx),
            };
            parts.totals.push(pane, totals, |actors, totals| {
                build_totals_pane(actors, song, asset_manager, totals);
            });
            if profile.display_scorebox {
                push_scorebox(
                    pane,
                    &mut parts.scorebox,
                    state,
                    player_side,
                    place.scorebox,
                );
            }
        }
    });

    if mask.contains(profile_data::StepStatisticsMask::DENSITY_GRAPH)
        && graph_view.graph_w > 0.0_f32
        && graph_view.graph_h > 0.0_f32
    {
        push_density_graph_at(actors, state, player_idx, place.graph.x, place.graph.y);
    }
    if mask.contains(profile_data::StepStatisticsMask::PEAK_NPS) {
        push_peak_nps_on_graph(
            actors,
            &mut parts.peak_nps,
            state,
            player_idx,
            player_side,
            place.graph,
            place.info_zoom,
        );
    }
}

fn step_stats_pane_layout(
    playfield_center_x: f32,
    player_side: profile_data::PlayerSide,
    num_players: usize,
    notefield_width: Option<f32>,
) -> StepStatsPaneLayout {
    step_stats_theme::pane_layout(StepStatsPaneParams {
        screen_w: screen_width(),
        screen_h: screen_height(),
        screen_center_x: screen_center_x(),
        screen_center_y: screen_center_y(),
        playfield_center_x,
        player_side,
        num_players,
        notefield_width,
        wide: is_wide(),
    })
}

pub fn push_heart_rates(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    playfield_center_x: f32,
) {
    let elapsed = state.gameplay.total_elapsed_in_screen();
    for player_idx in 0..state.num_players() {
        let side = gameplay_screen::runtime_profile_side(state, player_idx);
        let side_idx = profile_data::player_side_index(side);
        let reading = state.presentation().heart_rate_view.players[side_idx];
        if !reading.configured {
            continue;
        }
        let layout = step_stats_pane_layout(
            playfield_center_x,
            side,
            state.num_players(),
            notefield_width(state),
        );
        let x_sign: f32 = if side == profile_data::PlayerSide::P1 {
            1.0
        } else {
            -1.0
        };
        let centered_single_split =
            centered_single_split_geometry(state, playfield_center_x, notefield_width(state));
        let x = centered_single_split.map_or_else(
            || step_stats_theme::pane_anchor_x(layout, x_sign * 94.0 * layout.banner_data_zoom),
            |split| split.right_panel_center_x,
        );
        let y = 37.0f32.mul_add(-layout.banner_data_zoom, layout.sidepane_center_y);
        let view_proj = step_stats_theme::pane_view_proj(screen_width(), screen_height());
        parts.heart_rates[player_idx].push(actors, view_proj, |actors| {
            heart_rate::push(
                actors,
                reading,
                state.presentation().heart_rate_text.get(side_idx),
                elapsed,
                x,
                y,
                layout.banner_data_zoom,
                72,
            );
        });
    }
}

fn centered_single_split_geometry(
    state: &impl GameplayScreenView,
    playfield_center_x: f32,
    notefield_width: Option<f32>,
) -> Option<step_stats_theme::CenteredSingleSplitLayout> {
    if state.num_players() != 1 {
        return None;
    }
    step_stats_theme::centered_single_split_layout(
        screen_center_x(),
        screen_center_y(),
        screen_width(),
        screen_height(),
        playfield_center_x,
        notefield_width?,
        state.gameplay.density_graph_view().graph_w,
    )
}

#[derive(Clone, Copy, PartialEq)]
struct PeakNps {
    player: usize,
    /// Changes with the text.
    revision: u32,
    align_left: bool,
    graph: StepStatsGraphRect,
    zoom: f32,
}

fn push_peak_nps_on_graph(
    actors: &mut Vec<Actor>,
    fragment: &mut Fragment<PeakNps>,
    state: &impl GameplayScreenView,
    player_idx: usize,
    player_side: profile_data::PlayerSide,
    graph: StepStatsGraphRect,
    zoom: f32,
) {
    if player_idx >= state.num_players() {
        return;
    }

    let text = &state.presentation().gameplay_stats_text;
    let input = PeakNps {
        player: player_idx,
        revision: text.peak_nps_revision,
        align_left: player_side == profile_data::PlayerSide::P2,
        graph,
        zoom,
    };
    fragment.push(actors, input, |actors, &PeakNps { align_left, .. }| {
        let peak_nps_text = text.peak_nps(player_idx);
        let x = if align_left {
            graph.x + PEAK_NPS_GRAPH_PAD
        } else {
            graph.x + graph.w - PEAK_NPS_GRAPH_PAD
        };
        let y = graph.y + PEAK_NPS_GRAPH_PAD;
        let max_w = PEAK_NPS_GRAPH_PAD.mul_add(-2.0, graph.w).max(1.0);

        if align_left {
            actors.push(act!(text:
                font("miso"):
                settext(peak_nps_text):
                align(0.0, 0.0):
                xy(x, y):
                zoom(zoom):
                maxwidth(max_w):
                diffuse(1.0, 1.0, 1.0, PEAK_NPS_ALPHA):
                horizalign(left):
                z(200)
            ));
        } else {
            actors.push(act!(text:
                font("miso"):
                settext(peak_nps_text):
                align(1.0, 0.0):
                xy(x, y):
                zoom(zoom):
                maxwidth(max_w):
                diffuse(1.0, 1.0, 1.0, PEAK_NPS_ALPHA):
                horizalign(right):
                z(200)
            ));
        }
    });
}

/// One player's judgment counts in the column between two notefields.
#[derive(Clone, Copy, PartialEq)]
struct VersusRows {
    center: [f32; 2],
    font: &'static str,
    /// The larger of both players' totals sets the number width.
    total_steps: u32,
    row_height: f32,
    counts: JudgmentCounts,
}

fn build_versus_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &VersusRows,
) {
    let digits = count_digits(rows.total_steps);
    let group_zoom_y = 0.8_f32;
    let group_zoom_x = if digits > 4 {
        0.12f32
            .mul_add(-(digits.saturating_sub(4) as f32), group_zoom_y)
            .max(0.1)
    } else {
        group_zoom_y
    };
    let numbers_zoom = [group_zoom_x * 0.5, group_zoom_y * 0.5];
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(rows.font, |font| {
                glyph_width_scaled(font, all_fonts, '0', numbers_zoom[0])
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }

    // Simply Love (VersusStepStatistics.lua) positions the two TapNoteJudgments actorframes at:
    // P1: x=-64, P2: x=+66 (relative to center). TapNoteJudgments internally uses
    // `PlayerNumber:Reverse()[player]` for halign, which is P1=0 (left), P2=1 (right),
    // so both number blocks extend inward and sit inside the 150px black column.
    let [center_x, center_y] = rows.center;
    let player = rows.counts.player;
    let is_p1 = player == 0;
    let block_w = (digits as f32) * digit_w;
    let bar_left = center_x - 75.0;
    let bar_right = center_x + 75.0;
    let margin = 4.0;
    let anchor_x = if is_p1 {
        (center_x - 64.0).clamp(bar_left + margin, bar_right - margin - block_w)
    } else {
        (center_x + 66.0).clamp(bar_left + margin + block_w, bar_right - margin)
    };
    let group_origin_y = center_y + 100.0;
    let palette = song.judgment_palette(player);
    for index in 0..rows.counts.rows() {
        let row = rows.counts.row(&palette, index);
        let y = (index as f32)
            .mul_add(rows.row_height, -280.0)
            .mul_add(group_zoom_y, group_origin_y);
        let slot = count_text_slot(player, index, !is_p1);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        push_versus_count_texts(
            actors,
            rows.font,
            is_p1,
            anchor_x,
            y,
            digit_w,
            numbers_zoom[0],
            numbers_zoom[1],
            dim_text,
            bright_text,
            row.dim,
            row.bright,
            VERSUS_Z,
        );
    }
}

pub(crate) fn push_versus_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    score_counters: &mut [[ScoreCounterCache; 2]; MAX_PLAYERS],
) {
    if !is_wide() {
        return;
    }
    // Simply Love shows centered step stats in 2P versus on widescreen, but not on ultrawide
    // (ultrawide already has native per-player side panes).
    let is_ultrawide = screen_width() / screen_height().max(1.0) > (21.0 / 9.0);
    if is_ultrawide {
        return;
    }
    if state.num_players() < 2 {
        return;
    }
    let show_judgments_for: [bool; 2] = [
        state.profiles()[0]
            .step_statistics
            .contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER),
        state.profiles()[1]
            .step_statistics
            .contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER),
    ];
    let show_score_for: [bool; 2] = [
        state.profiles()[0].score_position == profile_data::ScorePosition::StepStatistics
            && !state.profiles()[0].step_statistics.is_empty(),
        state.profiles()[1].score_position == profile_data::ScorePosition::StepStatistics
            && !state.profiles()[1].step_statistics.is_empty(),
    ];
    let show_song_banner =
        any_step_stats_enabled(state, profile_data::StepStatisticsMask::SONG_BANNER);
    if !show_judgments_for[0]
        && !show_judgments_for[1]
        && !show_score_for[0]
        && !show_score_for[1]
        && !show_song_banner
    {
        return;
    }

    let center_x = screen_center_x();

    // Keep the background bar below the top HUD (song title/BPM), but let the
    // digits sit above playfield elements if needed.
    let z_bg = 80i16;
    let z_fg = VERSUS_Z;

    if show_judgments_for[0] || show_judgments_for[1] {
        // Center black column behind the counters (SL: VersusStepStatistics.lua).
        actors.push(act!(quad:
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoomto(150.0, screen_height()):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(z_bg)
        ));
    }

    if show_judgments_for[0] || show_judgments_for[1] {
        let song = state.presentation();
        let total_steps = (0..state.num_players())
            .map(|player| state.display_totals_for_player(player).total_steps)
            .max()
            .unwrap_or(0);
        let shown = parts
            .versus_rows
            .iter_mut()
            .zip(show_judgments_for)
            .enumerate();
        for (player_idx, (fragment, show)) in shown {
            if !show {
                continue;
            }
            let fa_split = shows_fa_split(&state.profiles()[player_idx]);
            let (start, end) = state.note_range_for_player(player_idx);
            let rows = VersusRows {
                center: [center_x, screen_center_y()],
                font: gameplay_font_key(state, FontRole::ScreenEval),
                total_steps,
                row_height: if fa_split { 29.0 } else { 35.0 },
                counts: JudgmentCounts::read(state, player_idx, fa_split && end > start),
            };
            fragment.push(actors, rows, |actors, rows| {
                build_versus_rows(actors, song, asset_manager, rows);
            });
        }
    }

    let score_alphas = gameplay_screen::gameplay_score_leader_alphas(state);
    for (player_idx, show) in show_judgments_for.iter().copied().enumerate() {
        let player_profile = &state.profiles()[player_idx];
        if !show && !show_score_for[player_idx] {
            continue;
        }
        if !player_profile.nps_graph_at_top && !show_score_for[player_idx] {
            continue;
        }

        let score_mode = score_display_mode_from_profile(player_profile.score_display_mode);
        // EX and H.EX share one score snapshot.
        let ex_score = player_profile.show_ex_score.then(|| {
            state.display_scored_ex_score_data(
                player_idx,
                state.presentation().gameplay_stats_text.blue_window_ms(player_idx),
            )
        });
        let (score_value, mut score_color) = if let Some(ex_score) = &ex_score {
            (
                deadsync_gameplay::display_ex_score_percent_for_mode(ex_score, score_mode).max(0.0),
                state
                    .presentation().judgment_palette(player_idx)
                    .color(JudgmentColorRole::FantasticBlue),
            )
        } else {
            let score_percent = state.display_gameplay_itg_score_percent(player_idx, score_mode);
            (score_percent, [1.0, 1.0, 1.0, 1.0])
        };
        let golf = super::golf::score(state, player_idx);
        let score_value = if let Some((score, _)) = golf {
            score_color = super::golf::COLOR;
            score.displayed()
        } else {
            score_value
        };
        score_color[3] *= score_alphas[player_idx];
        let x = center_x + if player_idx == 0 { -7.0 } else { 65.0 };
        score_counters[player_idx][0].push(
            actors,
            asset_manager.fonts(),
            ScoreCounterParams {
                value: score_value,
                font: gameplay_font_key(state, FontRole::Numbers),
                position: [x, screen_center_y() - 150.0],
                align: [1.0, 1.0],
                text_align: TextAlign::Right,
                zoom: 0.25,
                color: score_color,
                z: z_fg,
            },
        );

        super::golf::push_details(
            actors,
            state,
            player_idx,
            [x, screen_center_y() - 150.0],
            0.25,
        );
        if golf.is_none()
            && player_profile.show_hard_ex_score
            && let Some(ex_score) = &ex_score
        {
            let hard_ex_percent =
                deadsync_gameplay::display_hard_ex_score_percent_for_mode(ex_score, score_mode);
            let mut hex = color::HARD_EX_SCORE_RGBA;
            hex[3] *= score_alphas[player_idx];
            let is_p1 = player_idx == 0;
            score_counters[player_idx][1].push(
                actors,
                asset_manager.fonts(),
                ScoreCounterParams {
                    value: hard_ex_percent.max(0.0),
                    font: gameplay_font_key(state, FontRole::Numbers),
                    position: [
                        if is_p1 { x + 1.0 } else { x - 52.0 },
                        screen_center_y() - 154.0,
                    ],
                    align: if is_p1 { [0.0, 0.0] } else { [1.0, 0.0] },
                    text_align: if is_p1 {
                        TextAlign::Left
                    } else {
                        TextAlign::Right
                    },
                    zoom: 0.13,
                    color: hex,
                    z: z_fg,
                },
            );
        }
    }

    if show_song_banner && let Some(key) = &state.presentation().song_banner_key {
        actors.push(act!(sprite(key):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() + 70.0):
            setsize(418.0, 164.0):
            zoom(0.3):
            z(z_fg)
        ));
    }
}

pub fn push_double_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
) {
    push_split_step_stats(
        actors,
        parts,
        state,
        asset_manager,
        playfield_center_x,
        false,
    );
}

pub fn push_centered_single_split_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
) {
    push_split_step_stats(
        actors,
        parts,
        state,
        asset_manager,
        playfield_center_x,
        true,
    );
}

/// What the layout of a pane split around the notefield depends on.
#[derive(Clone, Copy, PartialEq)]
struct SplitPlaceInput {
    screen: [f32; 2],
    playfield_center_x: f32,
    centered_single: bool,
    notefield_width: f32,
    graph_w: f32,
}

#[derive(Clone, Copy)]
struct SplitPlace {
    aspect_ratio: f32,
    /// Set for one centered player instead of a double pane.
    single: Option<step_stats_theme::CenteredSingleSplitLayout>,
    zoom: f32,
    note_field_is_centered: bool,
    panels: SplitPanels,
    song_banner: StepStatsSpritePlacement,
    pack_banner: StepStatsSpritePlacement,
    info_slide: Option<StepStatsSongInfoSlide>,
    info_zoom: f32,
    gif: [f32; 2],
    counts: [f32; 2],
    totals: StepStatsFramePlacement,
    scorebox: StepStatsFramePlacement,
    clock: [f32; 2],
    graph: StepStatsGraphRect,
    peak_nps_zoom: f32,
}

impl SplitPlace {
    /// Reads the screen size that `input` carries through the current metrics.
    fn new(input: SplitPlaceInput) -> Option<Self> {
        let SplitPlaceInput {
            screen: [screen_w, screen_h],
            playfield_center_x,
            centered_single,
            notefield_width,
            graph_w,
        } = input;
        let single = if centered_single {
            Some(step_stats_theme::centered_single_split_layout(
                screen_center_x(),
                screen_center_y(),
                screen_w,
                screen_h,
                playfield_center_x,
                notefield_width,
                graph_w,
            )?)
        } else {
            None
        };
        let layout = single.map_or_else(
            || {
                step_stats_theme::double_pane_layout(
                    screen_center_x(),
                    screen_center_y(),
                    screen_w,
                    screen_h,
                    playfield_center_x,
                )
            },
            |split| split.pane,
        );
        let pane_cx = layout.pane_center_x;
        let pane_cy = layout.pane_center_y;
        let zoom = layout.banner_data_zoom;
        let half_notefield = notefield_width * 0.5;
        let sidepane_width = single.map_or_else(
            || step_stats_theme::double_sidepane_width(screen_w, notefield_width),
            |split| split.sidepane_width,
        );
        Some(Self {
            aspect_ratio: screen_w / screen_h.max(1.0),
            single,
            zoom,
            note_field_is_centered: layout.note_field_is_centered,
            // DarkBackground.lua (double): two 200px-wide panels flanking the notefield.
            panels: SplitPanels {
                inner_x: [pane_cx - half_notefield, pane_cx + half_notefield],
                center_y: screen_center_y(),
                size: [single.map_or(200.0, |split| split.sidepane_width), screen_h],
            },
            // Banner.lua (double): xy(GetNotefieldWidth() - 140, -200)
            song_banner: single.map_or_else(
                || step_stats_theme::double_song_banner_placement(layout, notefield_width),
                |split| split.song_banner(),
            ),
            // Banner2.lua (zmod pack banner): static (no animation) at the final position.
            pack_banner: step_stats_theme::double_pack_banner_placement(layout, notefield_width),
            info_slide: single.map(|split| StepStatsSongInfoSlide {
                left: split.graph.x,
                center_y: split.graph.y - 34.0 * zoom,
                width: split.graph.w,
                height: 120.0 * zoom,
                banner_width: 0.0,
            }),
            info_zoom: step_stats_theme::song_info_text_zoom(StepStatsPaneLayout {
                sidepane_center_x: single.map_or(pane_cx, |split| split.right_panel_center_x),
                sidepane_center_y: pane_cy,
                sidepane_width,
                note_field_is_centered: true,
                is_ultrawide: false,
                banner_data_zoom: zoom,
            }),
            gif: [
                single.map_or(pane_cx, |split| split.right_panel_center_x),
                pane_cy,
            ],
            // TapNoteJudgments.lua (double): x(-GetNotefieldWidth() + 75), y(40), zoom(0.8)
            counts: single.map_or_else(
                || {
                    [
                        (-notefield_width + 75.0).mul_add(zoom, pane_cx),
                        40.0f32.mul_add(zoom, pane_cy),
                    ]
                },
                |split| [split.judgment_origin_x(), pane_cy],
            ),
            // HoldsMinesRolls.lua (double): x(-GetNotefieldWidth() + 212), y(-10), zoom(0.8)
            totals: single.map_or_else(
                || step_stats_theme::double_holds_mines_rolls_frame(layout, notefield_width),
                |split| split.holds_mines_rolls_frame(),
            ),
            // Scorebox.lua (double): x(GetNotefieldWidth() - 140), y(-115)
            scorebox: single.map_or_else(
                || step_stats_theme::double_scorebox_frame(layout, notefield_width),
                |split| split.scorebox_frame(),
            ),
            // Time.lua (double): x(-GetNotefieldWidth() + 150), y(75)
            clock: single.map_or_else(
                || {
                    [
                        (-notefield_width + 150.0).mul_add(zoom, pane_cx),
                        75.0f32.mul_add(zoom, pane_cy),
                    ]
                },
                |split| [split.time_base_x(), split.time_base_y()],
            ),
            // DensityGraph.lua (double): graph ActorFrame xy(260, 40), with width
            // calculated as 95% of the side pane in gameplay init.
            graph: single.map_or_else(
                || {
                    step_stats_theme::double_density_graph_rect(
                        layout,
                        screen_w,
                        notefield_width,
                        graph_w,
                    )
                },
                |split| split.graph,
            ),
            peak_nps_zoom: step_stats_theme::song_info_text_zoom(StepStatsPaneLayout {
                sidepane_center_x: pane_cx,
                sidepane_center_y: pane_cy,
                sidepane_width,
                note_field_is_centered: layout.note_field_is_centered,
                is_ultrawide: false,
                banner_data_zoom: zoom,
            }),
        })
    }
}

fn push_split_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
    centered_single: bool,
) {
    let screen = [screen_width(), screen_height()];
    let is_ultrawide = screen[0] / screen[1].max(1.0) > (21.0 / 9.0);
    if is_ultrawide {
        return;
    }
    if centered_single {
        if is_wide() || state.cols_per_player() > 4 {
            return;
        }
    } else if !is_wide() || state.cols_per_player() <= 4 {
        return;
    }
    let Some(profile) = state.profiles().first() else {
        return;
    };
    let mask = profile.step_statistics;
    if mask.is_empty() {
        return;
    }
    let Some(notefield_width) = notefield_width(state) else {
        return;
    };
    if centered_single && state.num_players() != 1 {
        return;
    }
    let input = SplitPlaceInput {
        screen,
        playfield_center_x,
        centered_single,
        notefield_width,
        graph_w: state.gameplay.density_graph_view().graph_w,
    };
    let Some(place) = parts.split_place.get(input, SplitPlace::new) else {
        return;
    };
    let song = state.presentation();
    let font = gameplay_font_key(state, FontRole::ScreenEval);
    let player_side = gameplay_screen::runtime_profile_side(state, 0);

    let show_pack_info = mask.pack_info_enabled();
    let art = PaneArt {
        panels: Some(place.panels),
        song_banner: mask
            .contains(profile_data::StepStatisticsMask::SONG_BANNER)
            .then_some(place.song_banner),
        pack_banner: (!centered_single && show_pack_info).then_some(place.pack_banner),
        info: place
            .info_slide
            .filter(|_| show_pack_info)
            .map(|slide| SongInfo {
                player: 0,
                description: song
                    .gameplay_stats_text
                    .description_index(0, state.gameplay.total_elapsed_in_screen()),
                show_labels: false,
                zoom: place.info_zoom,
                slide,
            }),
    };
    parts.art.push(actors, art, |actors, art| {
        build_pane_art(actors, song, asset_manager, art);
    });

    step_stats_gifs::push_step_stats_extra(
        actors,
        state,
        0,
        crate::step_stats_gifs::GifRenderParams {
            player_side,
            wide: !centered_single,
            aspect_ratio: place.aspect_ratio,
            pane_x: place.gif[0],
            pane_y: place.gif[1],
            banner_data_zoom: place.zoom,
            note_field_is_centered: place.note_field_is_centered,
        },
    );

    if mask.contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER) {
        let rows = SplitRows {
            origin: place.counts,
            zoom: 0.8 * place.zoom,
            font,
            total_steps: state.display_totals_for_player(0).total_steps,
            counts: JudgmentCounts::read(state, 0, shows_fa_split(profile)),
            blue_window_label: shows_blue_window_label(profile),
        };
        parts.split_rows.push(actors, rows, |actors, rows| {
            build_split_rows(actors, song, asset_manager, rows);
        });
    }

    if mask.contains(profile_data::StepStatisticsMask::STEP_COUNTS) {
        if profile.display_scorebox {
            push_scorebox(
                actors,
                &mut parts.scorebox,
                state,
                player_side,
                place.scorebox,
            );
        } else {
            let totals = TotalsPane {
                right_x: place.totals.center_x,
                center_y: place.totals.center_y,
                zoom: place.totals.zoom,
                font,
                counts: step_stats_hmr_counts(state, 0),
            };
            parts.totals.push(actors, totals, |actors, totals| {
                build_totals_pane(actors, song, asset_manager, totals);
            });
        }
    }

    if mask.contains(profile_data::StepStatisticsMask::SONG_DURATION) {
        let clock = SplitClock {
            origin: place.clock,
            zoom: place.zoom,
            time: SongClock::read(state, 0),
            timing: LiveTiming::read(state, 0),
            single: place.single,
        };
        parts.split_clock.push(actors, clock, |actors, clock| {
            build_split_clock(actors, song, asset_manager, clock);
        });
    }

    if mask.contains(profile_data::StepStatisticsMask::DENSITY_GRAPH) {
        push_density_graph_at(actors, state, 0, place.graph.x, place.graph.y);
    }

    // Peak NPS text (DensityGraph.lua drives this in SL).
    if mask.contains(profile_data::StepStatisticsMask::PEAK_NPS) {
        push_peak_nps_on_graph(
            actors,
            &mut parts.peak_nps,
            state,
            0,
            player_side,
            place.graph,
            place.peak_nps_zoom,
        );
    }
}

/// Judgment counts left of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
struct SplitRows {
    origin: [f32; 2],
    zoom: f32,
    font: &'static str,
    total_steps: u32,
    counts: JudgmentCounts,
    blue_window_label: bool,
}

fn build_split_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SplitRows,
) {
    let SplitRows {
        origin: [origin_x, origin_y],
        zoom,
        font,
        ..
    } = *rows;
    let numbers_zoom = zoom * 0.5;
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(font, |metrics| {
                glyph_width_scaled(metrics, all_fonts, '0', numbers_zoom)
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }
    let digits = count_digits(rows.total_steps);
    let block_w = digit_w * digits as f32;
    let numbers_x = 1.4f32.mul_add(block_w, origin_x);
    let label_x = (digits.saturating_sub(4) as f32)
        .mul_add(16.0, 80.0)
        .mul_add(zoom, origin_x);
    let row_height = if rows.counts.split { 29.0 } else { 35.0 };
    let palette = song.judgment_palette(rows.counts.player);
    for index in 0..rows.counts.rows() {
        let row = rows.counts.row(&palette, index);
        let JudgmentRow { dim, bright, .. } = row;
        let local_y = (index as f32).mul_add(row_height, -280.0);
        let y = origin_y + (local_y * zoom);
        let label_y = (local_y + 1.0).mul_add(zoom, origin_y);
        let slot = count_text_slot(rows.counts.player, index, false);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        let bright_x = (dim_text.len() as f32).mul_add(digit_w, numbers_x);

        if !dim_text.is_empty() {
            actors.push(act!(text:
                font(font): settext(dim_text):
                align(0.0, 0.5): xy(numbers_x, y):
                zoom(numbers_zoom):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(71):
                horizalign(left)
            ));
        }
        if !bright_text.is_empty() {
            actors.push(act!(text:
                font(font): settext(bright_text):
                align(0.0, 0.5): xy(bright_x, y):
                zoom(numbers_zoom):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71):
                horizalign(left)
            ));
        }

        actors.push(act!(text:
            font("miso"): settext(song.gameplay_stats_text.judgment(row.label)):
            align(1.0, 0.5): horizalign(right):
            xy(label_x, label_y):
            zoom(zoom * 0.833):
            maxwidth(72.0 * zoom):
            diffuse(bright[0], bright[1], bright[2], bright[3]):
            z(71)
        ));

        if rows.blue_window_label && index == 0 {
            let y = 12.0f32.mul_add(zoom, label_y);
            actors.push(act!(text:
                font("miso"): settext(song.gameplay_stats_text.blue_window(rows.counts.player)):
                align(1.0, 0.5): horizalign(right):
                xy(label_x, y):
                zoom(0.6 * zoom):
                maxwidth(72.0 * zoom):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
        }
    }
}

/// Clock and live timing left of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
struct SplitClock {
    origin: [f32; 2],
    zoom: f32,
    time: SongClock,
    timing: Option<LiveTiming>,
    single: Option<step_stats_theme::CenteredSingleSplitLayout>,
}

fn build_split_clock(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    clock: &SplitClock,
) {
    let [base_x, base_y] = clock.origin;
    let zoom = clock.zoom;
    let label_zoom = 0.833 * zoom;
    let SongClock { total, remaining } = clock.time;
    let total_w = cached_game_time_width_for_key(total, 0, asset_manager);

    // Simply Love (Time.lua):
    // label x = 32 + (total_width - 28) == total_width + 4
    let label_x = (total_w + 4.0).mul_add(zoom, base_x);

    let text = &song.gameplay_stats_text;
    let lines = [
        (remaining, 1, &text.time_remaining, base_y),
        (total, 0, &text.time_total, 20.0f32.mul_add(zoom, base_y)),
    ];
    for (time, slot, label, y) in lines {
        actors.push(act!(text:
            font("miso"):
            settext(game_time_text(time.0, time.1, slot)):
            align(-1.2, 0.5):
            xy(base_x, y):
            zoom(zoom):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(71)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(Arc::clone(label)):
            align(1.0, 0.5):
            horizalign(right):
            xy(label_x, 1.0f32.mul_add(zoom, y)):
            zoom(label_zoom):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(71)
        ));
    }

    if let Some(timing) = &clock.timing {
        let placement =
            step_stats_theme::live_timing_placement(clock.single, label_x, base_y, zoom);
        build_live_timing(actors, timing, placement, label_zoom);
    }
}

// --- Statics for Judgment Counter Display ---

const JUDGMENT_ORDER: [JudgeGrade; 6] = [
    JudgeGrade::Fantastic,
    JudgeGrade::Excellent,
    JudgeGrade::Great,
    JudgeGrade::Decent,
    JudgeGrade::WayOff,
    JudgeGrade::Miss,
];

fn fit_song_info_values(
    asset_manager: &dyn AssetView,
    values: [&str; 4],
    zoom: f32,
    max_width: f32,
) -> [Arc<str>; 4] {
    let mut fitted = values.map(Arc::from);
    asset_manager.with_fonts(|all_fonts| {
        asset_manager.with_font("miso", |miso_font| {
            let measure = |text: &str| {
                font::measure_line_width_logical(miso_font, text, all_fonts) as f32 * zoom
            };
            for (result, value) in fitted.iter_mut().zip(values) {
                *result = Arc::from(truncate_text_to_width(value, max_width, &measure));
            }
        });
    });
    fitted
}

fn truncate_text_to_width(text: &str, max_width: f32, measure: &impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }

    const ELLIPSIS: &str = "...";
    if measure(ELLIPSIS) > max_width {
        return String::new();
    }

    let boundaries = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    let (mut low, mut high) = (0, boundaries.len() - 1);
    while low < high {
        let middle = (low + high + 1) / 2;
        let candidate = format!("{}{}", &text[..boundaries[middle]], ELLIPSIS);
        if measure(&candidate) <= max_width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    format!("{}{}", &text[..boundaries[low]], ELLIPSIS)
}

#[cfg(test)]
mod song_info_text_fit_tests {
    use super::truncate_text_to_width;

    #[test]
    fn truncates_to_available_width_without_scaling() {
        let measure = |text: &str| text.chars().count() as f32;

        assert_eq!(truncate_text_to_width("Song", 8.0, &measure), "Song");
        let truncated = truncate_text_to_width("Simply Love Preview", 7.0, &measure);
        assert_eq!(truncated, "Simp...");
        assert!(measure(&truncated) <= 7.0);
        assert_eq!(truncate_text_to_width("Song", 2.0, &measure), "");
    }
}

/// Achieved and possible holds, mines, and rolls.
#[derive(Clone, Copy, PartialEq)]
struct TotalsPane {
    /// Right edge of the numbers.
    right_x: f32,
    center_y: f32,
    zoom: f32,
    font: &'static str,
    counts: [(u32, u32); 3],
}

fn build_totals_pane(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    pane: &TotalsPane,
) {
    const GRAY: [f32; 4] = deadlib_present::color::rgba_hex("#5A6166");
    const WHITE: [f32; 4] = [1.0; 4];
    // Labels are placed by a fixed character width, as Simply Love does.
    const LABEL_CHAR_WIDTH: f32 = 36.0;

    let TotalsPane {
        right_x,
        center_y,
        zoom,
        font,
        counts,
    } = *pane;
    let largest_count = counts
        .iter()
        .map(|&(achieved, total)| achieved.max(total))
        .max()
        .unwrap_or(0);
    let digits_needed = if largest_count == 0 {
        1
    } else {
        (largest_count as f32).log10().floor() as usize + 1
    };
    let digits = digits_needed.clamp(3, 4);
    let row_height = 28.0 * zoom;
    let value_zoom = 0.4 * zoom;
    let [digit_w, slash_w] = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(font, |metrics| {
                ['0', '/'].map(|ch| glyph_width_scaled(metrics, all_fonts, ch, value_zoom))
            })
        })
        .unwrap_or_default();
    if digit_w <= 0.0 {
        return;
    }
    let value_char = |text: Arc<str>, x: f32, y: f32, color: [f32; 4]| {
        act!(text:
            font(font): settext(text):
            align(1.0, 0.5): xy(x, y):
            zoom(value_zoom): diffuse(color[0], color[1], color[2], color[3]): z(70)
        )
    };
    actors.reserve(counts.len() * (digits * 2 + 2));
    for (row, (achieved, total)) in counts.into_iter().enumerate() {
        let y = (row as f32 - 1.0).mul_add(row_height, center_y);
        let mut cursor_x = right_x;
        let mut chars = 1;
        // From the right: the total, a slash, then the achieved count.
        for (count, before_slash) in [(total, true), (achieved, false)] {
            let value = padded_num_text(count, digits);
            let value = value.as_str();
            let dim_len = padded_dim_len(value, count, digits);
            for (place, digit) in value.bytes().rev().enumerate() {
                let color = if value.len() - 1 - place < dim_len {
                    GRAY
                } else {
                    WHITE
                };
                let x = (place as f32).mul_add(-digit_w, cursor_x);
                actors.push(value_char(digit_text(digit), x, y, color));
            }
            cursor_x = (value.len() as f32).mul_add(-digit_w, cursor_x);
            if before_slash {
                actors.push(value_char(SLASH_TEXT.clone(), cursor_x, y, GRAY));
                cursor_x -= slash_w;
            }
            chars += value.len();
        }

        let label_width = chars as f32 * (LABEL_CHAR_WIDTH * value_zoom);
        let label_x = 10.0f32.mul_add(-zoom, right_x - label_width);
        actors.push(act!(text:
            font("miso"): settext(song.gameplay_stats_text.holds_mines_rolls(row)):
            align(1.0, 0.5): xy(label_x, y):
            zoom(0.833 * zoom):
            horizalign(right):
            diffuse(WHITE[0], WHITE[1], WHITE[2], WHITE[3]):
            z(70)
        ));
    }
}

fn notefield_width(state: &impl GameplayScreenView) -> Option<f32> {
    if state.cols_per_player() == 0 {
        return None;
    }
    // Simply Love GetNotefieldWidth() parity: dance single/versus are 256
    // and double is 512. This is independent of Mini, Spacing, and noteskin
    // render scale, so step-stat panes do not drift with visual modifiers.
    Some(state.cols_per_player() as f32 * 64.0)
}

/// A score box between two crossfades.
#[derive(Clone, Copy, PartialEq)]
struct SteadyScorebox {
    side: usize,
    revision: u64,
    pane: usize,
    frame: StepStatsFramePlacement,
    /// Logos are sized from texture dimensions.
    texture_generation: u64,
}

fn push_scorebox(
    actors: &mut Vec<Actor>,
    fragment: &mut Fragment<SteadyScorebox>,
    state: &impl GameplayScreenView,
    player_side: profile_data::PlayerSide,
    frame: StepStatsFramePlacement,
) {
    let side = profile_data::player_side_index(player_side);
    let plan = state.presentation().scorebox_plan(side);
    let elapsed = state.current_music_time_display();
    let StepStatsFramePlacement {
        center_x,
        center_y,
        zoom,
    } = frame;
    let Some(pane) = plan.steady_pane(elapsed) else {
        plan.push_actors(actors, center_x, center_y, zoom, elapsed);
        return;
    };
    let input = SteadyScorebox {
        side,
        revision: plan.revision(),
        pane,
        frame,
        texture_generation: deadlib_assets::texture_registry_generation(),
    };
    fragment.push(actors, input, |actors, _| {
        plan.push_actors(actors, center_x, center_y, zoom, elapsed);
    });
}

/// Judgment counts, clock, and live timing of the side pane.
#[derive(Clone, Copy, PartialEq)]
struct SideRows {
    layout: StepStatsPaneLayout,
    center_x: f32,
    player_side: profile_data::PlayerSide,
    font: &'static str,
    total_steps: u32,
    judgments: Option<JudgmentCounts>,
    blue_window_label: bool,
    clock: Option<SideClock>,
}

#[derive(Clone, Copy, PartialEq)]
struct SideClock {
    time: SongClock,
    is_failing: bool,
    timing: Option<LiveTiming>,
    /// Live timing lines up with the edges of the score box.
    timing_frame: StepStatsFramePlacement,
}

/// Where the side pane's number column sits.
#[derive(Clone, Copy)]
struct SideNumbers {
    x: f32,
    digit_w: f32,
    digits: usize,
}

fn build_side_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SideRows,
) {
    let text_base_zoom = rows.layout.banner_data_zoom * 0.8;
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(rows.font, |font| {
                glyph_width_scaled(font, all_fonts, '0', text_base_zoom * 0.5)
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }

    const LABEL_X_OFFSET: f32 = 80.0;
    const LABEL_DIGIT_STEP: f32 = 16.0;
    const NUMBER_TO_LABEL_GAP: f32 = 8.0;
    let x_sign = match rows.player_side {
        profile_data::PlayerSide::P1 => 1.0,
        profile_data::PlayerSide::P2 => -1.0,
    };
    let digits = count_digits(rows.total_steps);
    let extra_digits = digits.saturating_sub(4) as f32;
    let digit_local_width = digit_w / text_base_zoom;
    let label_local_x = LABEL_X_OFFSET + (extra_digits * LABEL_DIGIT_STEP);
    let label_x = (x_sign * label_local_x).mul_add(text_base_zoom, rows.center_x);
    let numbers_local_x = LABEL_X_OFFSET - NUMBER_TO_LABEL_GAP + (extra_digits * digit_local_width);
    let numbers = SideNumbers {
        x: (x_sign * numbers_local_x).mul_add(text_base_zoom, rows.center_x),
        digit_w,
        digits,
    };
    if let Some(counts) = &rows.judgments {
        build_side_judgments(actors, song, rows, counts, numbers, label_x, text_base_zoom);
    }
    if let Some(clock) = &rows.clock {
        build_side_clock(actors, song, asset_manager, rows, clock, numbers);
    }
}

fn build_side_judgments(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    rows: &SideRows,
    counts: &JudgmentCounts,
    SideNumbers {
        x: numbers_x,
        digit_w,
        digits,
    }: SideNumbers,
    label_x: f32,
    text_base_zoom: f32,
) {
    let font = rows.font;
    let numbers_zoom = text_base_zoom * 0.5;
    let label_zoom = text_base_zoom * 0.833;
    let row_height = if counts.split { 29.0 } else { 35.0 };
    let palette = song.judgment_palette(counts.player);
    for index in 0..counts.rows() {
        let row = counts.row(&palette, index);
        let JudgmentRow { dim, bright, .. } = row;
        let local_y = (index as f32).mul_add(row_height, -280.0);
        let y = rows.layout.sidepane_center_y + (local_y * text_base_zoom);
        let slot = count_text_slot(counts.player, index, false);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        let label_y = 1.0f32.mul_add(text_base_zoom, y);
        let sublabel = (rows.blue_window_label && index == 0).then(|| {
            (
                song.gameplay_stats_text.blue_window(counts.player),
                12.0f32.mul_add(text_base_zoom, label_y),
            )
        });
        let label = song.gameplay_stats_text.judgment(row.label);

        if rows.player_side == profile_data::PlayerSide::P1 {
            let dim_x = (bright_text.len() as f32).mul_add(-digit_w, numbers_x);
            if !bright_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(bright_text):
                    align(1.0, 0.5): xy(numbers_x, y): zoom(numbers_zoom):
                    diffuse(bright[0], bright[1], bright[2], bright[3]): z(71)
                ));
            }
            if !dim_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(dim_text):
                    align(1.0, 0.5): xy(dim_x, y):
                    zoom(numbers_zoom):
                    diffuse(dim[0], dim[1], dim[2], dim[3]): z(71)
                ));
            }
            actors.push(act!(text:
                font("miso"): settext(label): align(0.0, 0.5):
                xy(label_x, label_y): zoom(label_zoom):
                maxwidth(72.0 * text_base_zoom): horizalign(left):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
            if let Some((text, y)) = sublabel {
                actors.push(act!(text:
                    font("miso"): settext(text): align(0.0, 0.5):
                    xy(label_x, y): zoom(text_base_zoom * 0.6):
                    maxwidth(72.0 * text_base_zoom): horizalign(left):
                    diffuse(bright[0], bright[1], bright[2], bright[3]):
                    z(71)
                ));
            }
        } else {
            let bright_x = (dim_text.len() as f32).mul_add(digit_w, numbers_x);
            if !dim_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(dim_text):
                    align(0.0, 0.5): xy(numbers_x, y): zoom(numbers_zoom):
                    diffuse(dim[0], dim[1], dim[2], dim[3]): z(71):
                    horizalign(left)
                ));
            }
            if !bright_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(bright_text):
                    align(0.0, 0.5): xy(bright_x, y):
                    zoom(numbers_zoom):
                    diffuse(bright[0], bright[1], bright[2], bright[3]): z(71):
                    horizalign(left)
                ));
            }
            actors.push(act!(text:
                font("miso"): settext(label): align(1.0, 0.5):
                xy(label_x, label_y): zoom(label_zoom):
                maxwidth(72.0 * text_base_zoom): horizalign(right):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
            if let Some((text, y)) = sublabel {
                actors.push(act!(text:
                    font("miso"): settext(text): align(1.0, 0.5):
                    xy(label_x, y): zoom(text_base_zoom * 0.6):
                    maxwidth(72.0 * text_base_zoom): horizalign(right):
                    diffuse(bright[0], bright[1], bright[2], bright[3]):
                    z(71)
                ));
            }
        }
    }
}

fn build_side_clock(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SideRows,
    clock: &SideClock,
    numbers: SideNumbers,
) {
    let layout = rows.layout;
    let is_p1 = rows.player_side == profile_data::PlayerSide::P1;
    let time_slot = if is_p1 { 0 } else { 2 };
    let text_zoom = layout.banner_data_zoom * 0.833;
    let local_y = -40.0 * layout.banner_data_zoom;
    let numbers_block_width = (numbers.digits as f32) * numbers.digit_w;
    let (time_x, label_dir) = if is_p1 {
        (numbers.x - numbers_block_width + 2.0, 1.0_f32)
    } else {
        (numbers.x + numbers_block_width - 2.0, -1.0_f32)
    };

    // The layout was tuned for "9:59". A wider time pushes its label along.
    let baseline_width = cached_game_time_width_for_key(
        (9 * 60 + 59, 2),
        GAME_TIME_WIDTH_BASELINE_SLOT,
        asset_manager,
    );
    const LABEL_OFFSET: f32 = 29.0;
    let label_gap = (LABEL_OFFSET - baseline_width).max(4.0_f32);

    let y_total = layout.sidepane_center_y + local_y + 13.0;
    let y_remaining = layout.sidepane_center_y + local_y - 7.0;
    let white = [1.0, 1.0, 1.0, 1.0];
    let remaining_color = if clock.is_failing {
        deadlib_present::color::rgba_hex("#ff3030")
    } else {
        white
    };
    let text = &song.gameplay_stats_text;
    let lines = [
        (
            clock.time.total,
            time_slot,
            &text.time_total,
            y_total,
            white,
        ),
        (
            clock.time.remaining,
            time_slot + 1,
            &text.time_remaining,
            y_remaining,
            remaining_color,
        ),
    ];
    for (time, slot, label, y, color) in lines {
        let value = game_time_text(time.0, time.1, slot);
        let label = Arc::clone(label);
        let width = cached_game_time_width_for_key(time, slot, asset_manager);
        let label_offset = if width > baseline_width {
            width + label_gap
        } else {
            LABEL_OFFSET
        };
        let label_x = label_dir.mul_add(label_offset, time_x);
        if is_p1 {
            actors.push(act!(text: font("miso"): settext(value):
                align(0.0, 0.5): horizalign(left):
                xy(time_x, y):
                z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
            actors.push(act!(text: font("miso"): settext(label):
                align(0.0, 0.5): horizalign(left):
                xy(label_x, y + 1.0):
                zoom(text_zoom): z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
        } else {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): horizalign(right):
                xy(time_x, y):
                z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
            actors.push(act!(text: font("miso"): settext(label):
                align(1.0, 0.5): horizalign(right):
                xy(label_x, y + 1.0):
                zoom(text_zoom): z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
        }
    }

    if let Some(timing) = &clock.timing {
        let frame = clock.timing_frame;
        let half_width = crate::scorebox::SCOREBOX_W * frame.zoom * 0.5;
        let placement = step_stats_theme::StepStatsLiveTimingPlacement::unconstrained(
            frame.center_x - half_width,
            frame.center_x + half_width,
            y_remaining,
            20.0,
        );
        build_live_timing(actors, timing, placement, text_zoom);
    }
}

fn build_live_timing(
    actors: &mut Vec<Actor>,
    timing: &LiveTiming,
    placement: step_stats_theme::StepStatsLiveTimingPlacement,
    zoom: f32,
) {
    let compact = live_timing_enabled_count(timing.mask) >= 3;
    let row_h = placement.row_height;
    let row_h = if compact { row_h * 0.68 } else { row_h };
    let zoom = if compact { zoom * 0.82 } else { zoom };
    let first_y = if compact {
        placement.first_y - row_h * 0.12
    } else {
        placement.first_y
    };
    let label_max_w = if compact { 150.0 } else { 170.0 } * zoom;
    let label_max_w = placement
        .max_column_width
        .map_or(label_max_w, |width| label_max_w.min(width));
    let mut row = 0usize;

    for (index, label) in LIVE_TIMING_LABELS.iter().enumerate() {
        if !timing.mask.contains(live_timing_stat_mask(index)) {
            continue;
        }

        let y = first_y + row_h * row as f32;
        let slot = timing.player * LIVE_TIMING_LABELS.len() + index;
        let [recent, all] = timing.values[index].map(f32::from_bits);
        let value = live_timing_pair_text_in_slot(recent, all, slot);
        row += 1;

        actors.push(act!(text: font("miso"): settext(label.clone()):
            align(0.0, 0.5): xy(placement.label_x, y):
            zoom(zoom): maxwidth(label_max_w): horizalign(left):
            diffuse(1.0, 1.0, 1.0, 1.0): z(71)
        ));
        if let Some(max_width) = placement.max_column_width {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): xy(placement.value_x, y):
                zoom(zoom): maxwidth(max_width): horizalign(right):
                diffuse(1.0, 1.0, 1.0, 1.0): z(71)
            ));
        } else {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): xy(placement.value_x, y):
                zoom(zoom): horizalign(right):
                diffuse(1.0, 1.0, 1.0, 1.0): z(71)
            ));
        }
    }
}
