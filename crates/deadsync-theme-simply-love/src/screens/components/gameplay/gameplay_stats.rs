mod density;
mod render_side;
mod render_split;
mod text_format;
#[cfg(test)]
mod tests;

pub(crate) use density::refresh_density_graph_meshes;
pub use render_side::{push_heart_rates, push_step_stats};
pub use render_split::{push_centered_single_split_step_stats, push_double_step_stats};
pub(crate) use render_split::push_versus_step_stats;
pub use text_format::{prewarm_frame_text_scratch, prewarm_text_layout};

use density::*;
use render_side::*;
use render_split::*;
use text_format::*;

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
use super::golf;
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

