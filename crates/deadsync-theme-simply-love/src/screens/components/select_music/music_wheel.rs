use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::screens::components::shared::banner as shared_banner;
use crate::screens::components::shared::panel::Moving;
use deadsync_gameplay::music_wheel::{MusicWheelEntry, wheel_entry_index};
use crate::views::{MUSIC_WHEEL_SLOT_COUNT, MusicWheelRuntimeView, MusicWheelSlotRuntimeRequest};
use deadlib_present::actors::Actor;
use deadlib_present::cache::{
    SharedStrCache, TextCache, cached_shared_str, cached_text, shared_str_cache_with_capacity,
    text_cache_with_capacity,
};
use deadlib_present::space::widescale;
use deadlib_present::space::{screen_center_x, screen_center_y, screen_height, screen_width};
use deadsync_chart::song::resolve_sync_pref;
use deadsync_chart::{
    ChartData, STANDARD_DIFFICULTY_COUNT, STANDARD_DIFFICULTY_NAMES, SongData, SyncPref,
};
use deadsync_config::theme::MachineFont;
use deadsync_config::theme::{
    DefaultSyncOffset, SelectMusicItlRankMode, SelectMusicSongSelectBgMode,
    SelectMusicWheelScoreMode, SelectMusicWheelScoreType,
};
use deadsync_profile as profile_data;
use deadsync_score as score_data;
use deadsync_simfile::event_intro::{is_itl_event_song, is_srpg_event_song};
use deadsync_theme::FontRole;
use deadlib_hash::{FxHashMap, FxHashSet};
use deadlib_collection::SmallVec;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// --- Colors ---
const fn col_music_wheel_box() -> [f32; 4] {
    const C: [f32; 4] = deadlib_present::color::rgba_hex("#0a141b");
    C
}
const fn col_pack_header_box() -> [f32; 4] {
    const C: [f32; 4] = deadlib_present::color::rgba_hex("#4c565d");
    C
}

// --- Layout Constants ---
// Simply Love theme metric: [MusicWheel] NumWheelItems=17.
// StepMania/ITGmania WheelBase allocates `ceil(NumWheelItems+2)` internal items so that
// extra off-screen items can slide in during scroll and avoid exposing gaps.
const NUM_WHEEL_ITEMS_TO_DRAW: usize = 17;
const NUM_VISIBLE_WHEEL_ITEMS: usize = NUM_WHEEL_ITEMS_TO_DRAW - 2; // 17 -> 15 visible on-screen
const NUM_WHEEL_SLOTS: usize = MUSIC_WHEEL_SLOT_COUNT; // 17 -> 19 internal
const CENTER_WHEEL_SLOT_INDEX: usize = NUM_WHEEL_SLOTS / 2;
// Upper bound on actors emitted per wheel slot with every feature enabled and
// both player sides joined (box + art + title + BG art, plus per-side grades,
// lamps, event rank/rate/score and favorite heart). A single joined side
// measures ~6 actors/slot; 18 also accommodates two optional golf par badges and avoids any
// mid-build Vec reallocation regardless of config.
const MAX_ACTORS_PER_WHEEL_SLOT: usize = 18;
const GOLF_PAR_MAX_WIDTH: f32 = 90.0;
const WHEEL_ACTOR_CAPACITY: usize = NUM_WHEEL_SLOTS * MAX_ACTORS_PER_WHEEL_SLOT + 1;
const WHEEL_DRAW_RADIUS: f32 = (NUM_WHEEL_ITEMS_TO_DRAW as f32) * 0.5; // 8.5
const SELECTION_HIGHLIGHT_BEAT_PERIOD: f32 = 2.0;
const LAMP_PULSE_PERIOD: f32 = 0.8;
const LAMP_PULSE_LERP_TO_WHITE: f32 = 0.70;
const NEW_BADGE_PULSE_PERIOD: f32 = 1.2;
const NEW_BADGE_COLOR: [f32; 4] = [0.3, 1.0, 0.3, 1.0];
const NEW_BADGE_COLOR_PEAK: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const SERIES_FOLDER_COLLAPSED: [[f32; 4]; 3] = [
    deadlib_present::color::rgba_hex("#5c6972"),
    deadlib_present::color::rgba_hex("#74818b"),
    deadlib_present::color::rgba_hex("#8495a1"),
];
const SERIES_FOLDER_EXPANDED: [[f32; 4]; 3] = [
    deadlib_present::color::rgba_hex("#516777"),
    deadlib_present::color::rgba_hex("#677f91"),
    deadlib_present::color::rgba_hex("#7793a7"),
];
const FOLDER_NATIVE_WIDTH: f32 = 128.0;
const FOLDER_ZOOM: f32 = 0.175;
const HEART_PULSE_PERIOD: f32 = 0.8;
const HEART_COLOR_P1: [f32; 4] = [0.3, 0.5, 1.0, 1.0]; // blue
const HEART_COLOR_P2: [f32; 4] = [1.0, 0.47, 0.47, 1.0]; // pink (#ff7777)
const HEART_ZOOM_SINGLE: f32 = 0.039; // 512 * 0.039 ≈ 20px
const HEART_ZOOM_DUAL: f32 = 0.029; // 512 * 0.029 ≈ 15px
const LOCK_COLOR_P1: [f32; 4] = [1.0, 1.0, 0.0, 1.0]; // yellow
const LOCK_COLOR_P2: [f32; 4] = [1.0, 0.5, 0.0, 1.0]; // orange
const LOCK_ZOOM_SINGLE: f32 = 0.039; // 512 * 0.039 ≈ 20px
const LOCK_ZOOM_DUAL: f32 = 0.029; // 512 * 0.029 ≈ 15px
const WHEEL_BADGE_ZOOM: f32 = 0.1875;
const ITL_RANK_TEXT_CACHE_LIMIT: usize = 1024;
const WHEEL_SCORE_TEXT_CACHE_LIMIT: usize = 1024;
const ITL_POINTS_TEXT_CACHE_LIMIT: usize = 1024;
const SRPG_RATE_TEXT_CACHE_LIMIT: usize = 512;
const PACK_COUNT_TEXT_CACHE_LIMIT: usize = 1024;
const STR_REF_CACHE_LIMIT: usize = 4096;
// Simply Love and Arrow Cloud both use zoom(0.2) for the single-line ITL wheel value.
// Our stacked Points+Score mode is deadsync-only, so it needs a smaller zoom to
// keep both lines within that same visual footprint.
const WHEEL_SCORE_ZOOM: f32 = 0.2;
// Fits 100.00 at the normal score zoom in both numbers fonts.
const WHEEL_SCORE_MAX_WIDTH: f32 = 56.0;
const WHEEL_SCORE_TITLE_GAP: f32 = 8.0;
const ITL_POINTS_SCORE_ZOOM: f32 = 0.13;
const SONG_NULL_SYNC_RIGHT_EDGE: [f32; 4] = [80.0 / 255.0, 20.0 / 255.0, 27.0 / 255.0, 1.0];

fn pack_header_text_x(is_series_header: bool, is_child_pack: bool) -> f32 {
    if is_series_header {
        widescale(70.0, 74.0)
    } else if is_child_pack {
        widescale(75.0, 84.0)
    } else {
        widescale(65.0, 74.0)
    }
}

fn pack_header_color(
    original_index: usize,
    is_series_header: bool,
    color_pack_headers: bool,
    pack_color_indices: Option<&[usize]>,
) -> [f32; 4] {
    if is_series_header || !color_pack_headers {
        [1.0, 1.0, 1.0, 1.0]
    } else {
        let color_index = pack_color_indices
            .and_then(|indices| indices.get(original_index))
            .copied()
            .unwrap_or(original_index);
        color::simply_love_rgba(color_index as i32)
    }
}

#[inline(always)]
fn song_select_bg_path(song: &SongData, mode: SelectMusicSongSelectBgMode) -> Option<&PathBuf> {
    match mode {
        SelectMusicSongSelectBgMode::Off => None,
        SelectMusicSongSelectBgMode::Banner => {
            song.banner_path.as_ref().or(song.background_path.as_ref())
        }
        SelectMusicSongSelectBgMode::Bg => {
            song.background_path.as_ref().or(song.banner_path.as_ref())
        }
    }
}

fn push_unique_path(paths: &mut Vec<PathBuf>, path: &Path) {
    if !paths.iter().any(|existing| existing.as_path() == path) {
        paths.push(path.to_path_buf());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WheelBgLayout {
    content_generation: u64,
    selected_index: usize,
    visible_slots: u32,
    mode: SelectMusicSongSelectBgMode,
}

pub(crate) fn wheel_bg_layout(
    content_generation: u64,
    entry_count: usize,
    selected_index: usize,
    position_offset_from_selection: f32,
    mode: SelectMusicSongSelectBgMode,
) -> WheelBgLayout {
    let mut visible_slots = 0;
    if entry_count != 0 && mode != SelectMusicSongSelectBgMode::Off {
        for slot in 0..NUM_WHEEL_SLOTS {
            let offset = slot as isize - CENTER_WHEEL_SLOT_INDEX as isize;
            if (offset as f32 + position_offset_from_selection).abs() <= WHEEL_DRAW_RADIUS {
                visible_slots |= 1 << slot;
            }
        }
    }
    WheelBgLayout {
        content_generation,
        selected_index,
        visible_slots,
        mode,
    }
}

fn visit_visible_song_select_bg_paths(
    entries: &[MusicWheelEntry],
    selected_index: usize,
    position_offset_from_selection: f32,
    mode: SelectMusicSongSelectBgMode,
    mut visit: impl FnMut(&Path) -> bool,
) -> bool {
    if entries.is_empty() || mode == SelectMusicSongSelectBgMode::Off {
        return true;
    }

    let num_entries = entries.len();
    for i_slot in 0..NUM_WHEEL_SLOTS {
        let offset_from_center = i_slot as isize - CENTER_WHEEL_SLOT_INDEX as isize;
        let offset_from_center_f = offset_from_center as f32 + position_offset_from_selection;
        if offset_from_center_f.abs() > WHEEL_DRAW_RADIUS {
            continue;
        }
        let list_index = wheel_entry_index(selected_index, offset_from_center, num_entries);
        let path = match entries.get(list_index) {
            Some(MusicWheelEntry::PackHeader {
                banner_path: Some(path),
                ..
            }) => Some(path.as_ref()),
            Some(MusicWheelEntry::Song(song)) => {
                song_select_bg_path(song, mode).map(PathBuf::as_path)
            }
            _ => None,
        };
        if path.is_some_and(|path| !visit(path)) {
            return false;
        }
    }
    true
}

#[must_use]
pub fn visible_song_select_bg_paths(
    entries: &[MusicWheelEntry],
    selected_index: usize,
    position_offset_from_selection: f32,
    mode: SelectMusicSongSelectBgMode,
) -> Vec<PathBuf> {
    if entries.is_empty() || mode == SelectMusicSongSelectBgMode::Off {
        return Vec::new();
    }
    let mut paths = Vec::with_capacity(NUM_WHEEL_ITEMS_TO_DRAW);
    visit_visible_song_select_bg_paths(
        entries,
        selected_index,
        position_offset_from_selection,
        mode,
        |path| {
            push_unique_path(&mut paths, path);
            true
        },
    );
    paths
}

#[must_use]
pub fn visible_song_select_bg_paths_match(
    entries: &[MusicWheelEntry],
    selected_index: usize,
    position_offset_from_selection: f32,
    mode: SelectMusicSongSelectBgMode,
    expected: &[PathBuf],
) -> bool {
    let mut matched = 0;
    let completed = visit_visible_song_select_bg_paths(
        entries,
        selected_index,
        position_offset_from_selection,
        mode,
        |path| {
            if expected[..matched]
                .iter()
                .any(|known| known.as_path() == path)
            {
                return true;
            }
            if expected.get(matched).map(PathBuf::as_path) != Some(path) {
                return false;
            }
            matched += 1;
            true
        },
    );
    completed && matched == expected.len()
}

fn song_select_bg_texture_key(
    path: &Path,
    paths: &[PathBuf],
    texture_keys: &[Arc<str>],
    next_index: &mut usize,
) -> Arc<str> {
    if paths.get(*next_index).map(PathBuf::as_path) == Some(path)
        && let Some(key) = texture_keys.get(*next_index)
    {
        *next_index += 1;
        return Arc::clone(key);
    }
    if let Some(index) = paths.iter().position(|known| known.as_path() == path)
        && let Some(key) = texture_keys.get(index)
    {
        if index >= *next_index {
            *next_index = index + 1;
        }
        return Arc::clone(key);
    }
    Arc::from(path.to_string_lossy().as_ref())
}

fn song_select_bg_sprite(
    key: Arc<str>,
    center_x: f32,
    center_y: f32,
    width: f32,
    height: f32,
    alpha: f32,
    fade_left: f32,
) -> Actor {
    let mut actor = act!(sprite(&key):
        align(0.5, 0.5):
        xy(center_x, center_y):
        setsize(width, height):
        diffuse(1.0, 1.0, 1.0, alpha):
        fadeleft(fade_left):
        z(52)
    );
    if let Some(uv) = shared_banner::cover_uv(&key, width, height)
        && let Actor::Sprite { uv_rect, .. } = &mut actor
    {
        *uv_rect = Some(uv);
    }
    actor
}

thread_local! {
    static GOLF_PAR_TEXT: RefCell<TextCache<(u64, u8, u64)>> = RefCell::new(text_cache_with_capacity(128));
    static ITL_RANK_TEXT_CACHE: RefCell<TextCache<u32>> =
        RefCell::new(text_cache_with_capacity(256));
    static WHEEL_SCORE_TEXT_CACHE: RefCell<TextCache<u32>> =
        RefCell::new(text_cache_with_capacity(256));
    static ITL_POINTS_TEXT_CACHE: RefCell<TextCache<u32>> =
        RefCell::new(text_cache_with_capacity(256));
    static SRPG_RATE_TEXT_CACHE: RefCell<TextCache<u32>> =
        RefCell::new(text_cache_with_capacity(128));
    static PACK_COUNT_TEXT_CACHE: RefCell<TextCache<usize>> =
        RefCell::new(text_cache_with_capacity(256));
    static STR_REF_CACHE: RefCell<SharedStrCache> =
        RefCell::new(shared_str_cache_with_capacity(1024));
}

const fn col_quint_lamp() -> [f32; 4] {
    // zmod quint color: color("1,0.2,0.406,1")
    [1.0, 0.2, 0.406, 1.0]
}
const fn col_clear_lamp() -> [f32; 4] {
    // zmod clear lamp
    const C: [f32; 4] = deadlib_present::color::rgba_hex("#0000CC");
    C
}
const fn col_fail_lamp() -> [f32; 4] {
    // zmod fail lamp
    const C: [f32; 4] = deadlib_present::color::rgba_hex("#990000");
    C
}

const fn lamp_judge_count_color(lamp_index: u8) -> [f32; 4] {
    // zmod uses SL.JudgmentColors["FA+"][lamp+1] for the single-digit overlay.
    match lamp_index {
        1 => color::JUDGMENT_FA_PLUS_WHITE_RGBA,
        2 => color::JUDGMENT_RGBA[1],
        3 => color::JUDGMENT_RGBA[2],
        4 => color::JUDGMENT_RGBA[3],
        _ => [1.0; 4],
    }
}

#[inline(always)]
const fn digit_text(digit: u8) -> &'static str {
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    DIGITS[digit as usize]
}

#[inline(always)]
fn cached_wheel_score_text(hundredths: u32) -> Arc<str> {
    cached_text(
        &WHEEL_SCORE_TEXT_CACHE,
        hundredths,
        WHEEL_SCORE_TEXT_CACHE_LIMIT,
        || format!("{}.{:02}", hundredths / 100, hundredths % 100),
    )
}

#[inline(always)]
fn cached_itl_rank_text(rank: u32) -> Arc<str> {
    cached_text(
        &ITL_RANK_TEXT_CACHE,
        rank,
        ITL_RANK_TEXT_CACHE_LIMIT,
        || rank.to_string(),
    )
}

#[inline(always)]
fn cached_itl_points_text(points: u32) -> Arc<str> {
    cached_text(
        &ITL_POINTS_TEXT_CACHE,
        points,
        ITL_POINTS_TEXT_CACHE_LIMIT,
        || points.to_string(),
    )
}

#[inline(always)]
fn cached_srpg_rate_text(rate_hundredths: u32) -> Arc<str> {
    cached_text(
        &SRPG_RATE_TEXT_CACHE,
        rate_hundredths,
        SRPG_RATE_TEXT_CACHE_LIMIT,
        || format!("{}.{:02}", rate_hundredths / 100, rate_hundredths % 100),
    )
}

#[inline(always)]
fn cached_pack_count_text(count: usize) -> Arc<str> {
    cached_text(
        &PACK_COUNT_TEXT_CACHE,
        count,
        PACK_COUNT_TEXT_CACHE_LIMIT,
        || count.to_string(),
    )
}

#[inline(always)]
fn cached_str_ref(text: &str) -> Arc<str> {
    cached_shared_str(&STR_REF_CACHE, text, STR_REF_CACHE_LIMIT)
}

const fn song_pack_sync_style(pref: SyncPref, default: DefaultSyncOffset) -> DefaultSyncOffset {
    DefaultSyncOffset::from_sync_pref(resolve_sync_pref(pref, default.sync_pref()))
}

#[inline(always)]
fn wheel_points_score_line_y(side: profile_data::PlayerSide, joined_sides: usize) -> (f32, f32) {
    if joined_sides >= 2 {
        return if side == profile_data::PlayerSide::P1 {
            (-15.0, -6.0)
        } else {
            (0.0, 9.0)
        };
    }
    (-7.0, 3.0)
}

#[inline(always)]
fn wheel_score_y(side: profile_data::PlayerSide, joined_sides: usize) -> f32 {
    if joined_sides >= 2 {
        if side == profile_data::PlayerSide::P1 {
            -11.0
        } else {
            4.0
        }
    } else {
        -4.0
    }
}

#[inline(always)]
pub(crate) const fn itl_fetch_flags(
    allow_online_fetch: bool,
    rank_mode: SelectMusicItlRankMode,
    wheel_mode: SelectMusicWheelScoreMode,
    is_srpg_event: bool,
    is_itl_event: bool,
) -> (bool, bool, bool) {
    if !allow_online_fetch {
        return (false, false, false);
    }
    let show_scores = !matches!(wheel_mode, SelectMusicWheelScoreMode::None);
    let fetch_rank = is_itl_event && matches!(rank_mode, SelectMusicItlRankMode::Chart);
    let fetch_score = is_itl_event
        && !is_srpg_event
        && (matches!(rank_mode, SelectMusicItlRankMode::Overall) || show_scores);
    (fetch_rank, fetch_score, show_scores && is_srpg_event)
}

const fn wheel_score_color(score_type: SelectMusicWheelScoreType, failed: bool) -> [f32; 4] {
    if failed {
        color::JUDGMENT_RGBA[5]
    } else {
        match score_type {
            SelectMusicWheelScoreType::Itg => [1.0; 4],
            SelectMusicWheelScoreType::Ex => color::JUDGMENT_RGBA[0],
            SelectMusicWheelScoreType::HardEx => color::HARD_EX_SCORE_RGBA,
        }
    }
}

#[inline(always)]
const fn itl_rank_color(rank: u32, is_double_style: bool) -> [f32; 4] {
    let [t1, t2, t3, t4, t5] = if is_double_style {
        [5, 20, 40, 50, 55]
    } else {
        [10, 25, 50, 75, 85]
    };
    if rank <= t1 {
        color::JUDGMENT_RGBA[0]
    } else if rank <= t2 {
        color::JUDGMENT_RGBA[1]
    } else if rank <= t3 {
        color::JUDGMENT_RGBA[2]
    } else if rank <= t4 {
        color::JUDGMENT_RGBA[3]
    } else if rank <= t5 {
        color::JUDGMENT_RGBA[4]
    } else {
        color::JUDGMENT_RGBA[5]
    }
}

#[inline(always)]
fn srpg_rate_color(rate_hundredths: u32, side: profile_data::PlayerSide) -> [f32; 4] {
    let shade = (1.0 - ((rate_hundredths as f32 - 100.0) / 50.0)).clamp(0.0, 1.0);
    if side == profile_data::PlayerSide::P2 {
        [shade, shade, 1.0, 1.0]
    } else {
        [1.0, shade, shade, 1.0]
    }
}

// Helper from select_music.rs
fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        (b[0] - a[0]).mul_add(t, a[0]),
        (b[1] - a[1]).mul_add(t, a[1]),
        (b[2] - a[2]).mul_add(t, a[2]),
        (b[3] - a[3]).mul_add(t, a[3]),
    ]
}

/// Where the wheel's repeating color changes are on one frame.
#[derive(Clone, Copy)]
pub(crate) struct PulseClock {
    highlight: f32,
    lamp: f32,
    heart: f32,
    new_badge: f32,
}

impl PulseClock {
    pub(crate) fn at(selection_animation_timer: f32, selection_animation_beat: f32) -> Self {
        let turns = |period: f32| (selection_animation_timer / period) * std::f32::consts::PI * 2.0;
        // Selection pulse (Simply Love [MusicWheel] HighlightOnCommand):
        // diffuseshift + effectclock("beatnooffset") + effectperiod(2)
        let highlight_phase = (selection_animation_beat / SELECTION_HIGHLIGHT_BEAT_PERIOD)
            * std::f32::consts::PI
            * 2.0;
        let heart_turn = (selection_animation_timer / HEART_PULSE_PERIOD).fract();
        Self {
            highlight: f32::midpoint(highlight_phase.cos(), 1.0),
            lamp: f32::midpoint(turns(LAMP_PULSE_PERIOD).sin(), 1.0),
            heart: (heart_turn * std::f32::consts::TAU).sin().mul_add(0.5, 0.5),
            new_badge: f32::midpoint(turns(NEW_BADGE_PULSE_PERIOD).sin(), 1.0),
        }
    }
}

/// A wheel color that changes on every frame.
#[derive(Clone, Copy)]
pub(crate) enum Pulse {
    Highlight { favorite: bool },
    Lamp([f32; 4]),
    Heart([f32; 4]),
    NewBadge,
}

impl Pulse {
    fn color(self, clock: &PulseClock) -> [f32; 4] {
        match self {
            // Simply Love: Graphics/MusicWheel highlight.lua, tinted pink on a
            // favorite.
            Self::Highlight { favorite: true } => lerp_color(
                [1.0, 0.75, 0.80, 0.20],
                [1.0, 0.75, 0.80, 0.08],
                clock.highlight,
            ),
            Self::Highlight { favorite: false } => lerp_color(
                [0.8, 0.8, 0.8, 0.15],
                [0.8, 0.8, 0.8, 0.05],
                clock.highlight,
            ),
            Self::Lamp(color) => lerp_color(
                color,
                lerp_color([1.0; 4], color, LAMP_PULSE_LERP_TO_WHITE),
                clock.lamp,
            ),
            Self::Heart(color) => lerp_color(color, [1.0, 1.0, 1.0, 1.0], clock.heart),
            Self::NewBadge => lerp_color(NEW_BADGE_COLOR, NEW_BADGE_COLOR_PEAK, clock.new_badge),
        }
    }

    /// Gives an actor built on an earlier frame its color for this one.
    #[inline]
    pub(crate) fn update(self, clock: &PulseClock, actor: &mut Actor) {
        if let Actor::Sprite { tint: color, .. } | Actor::Text { color, .. } = actor {
            *color = self.color(clock);
        }
    }
}

fn difficulty_slot(difficulty: &str) -> Option<usize> {
    STANDARD_DIFFICULTY_NAMES
        .iter()
        .position(|name| difficulty.eq_ignore_ascii_case(name))
        .or_else(|| {
            difficulty
                .eq_ignore_ascii_case("edit")
                .then_some(EDIT_DIFFICULTY_SLOT)
        })
}

fn chart_for_difficulty<'a>(
    song: &'a SongData,
    chart_type: &str,
    difficulty: &str,
    cached_indices: Option<&WheelChartIndices>,
) -> Option<&'a ChartData> {
    if let Some((indices, slot)) = cached_indices.zip(difficulty_slot(difficulty)) {
        let chart_index = indices[slot];
        return (chart_index != NO_CHART_INDEX)
            .then(|| song.charts.get(chart_index))
            .flatten();
    }

    song.charts.iter().find(|chart| {
        chart.chart_type.eq_ignore_ascii_case(chart_type)
            && chart.difficulty.eq_ignore_ascii_case(difficulty)
    })
}

/// Which chart's par a wheel row shows, matching the theme's `Golf.ChooseSteps`:
/// the chart at the player's current difficulty when the song has one, else the
/// song's last playable chart. Golf holes normally carry a single chart, so a
/// player browsing at any other difficulty still sees that hole's par.
fn wheel_golf_par(song: &SongData, chart_type: &str, chart: Option<&ChartData>) -> Option<f64> {
    let chart = chart.or_else(|| {
        song.charts
            .iter()
            .rfind(|chart| chart.chart_type.eq_ignore_ascii_case(chart_type))
    })?;
    deadsync_chart::golf::par(&song.simfile_path, &chart.difficulty)
}

const NO_CHART_INDEX: usize = usize::MAX;
const EDIT_DIFFICULTY_SLOT: usize = STANDARD_DIFFICULTY_COUNT;
const WHEEL_DIFFICULTY_COUNT: usize = STANDARD_DIFFICULTY_COUNT + 1;

type WheelChartIndices = [usize; WHEEL_DIFFICULTY_COUNT];
type WheelMeterIndices = SmallVec<[(u32, usize); WHEEL_DIFFICULTY_COUNT]>;

/// Select Music's logic thread owns this immutable, per-screen song cache.
/// It is populated during screen initialization, keeps six meter entries inline
/// before spilling for songs with many edits, and is dropped with the screen.
/// Runtime misses do no I/O or allocation and show no score for that level;
/// there is no eviction or instrumentation. Meter lookup is O(log charts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WheelSongMeta {
    chart_indices: WheelChartIndices,
    meter_indices: WheelMeterIndices,
    pub has_edit: bool,
    pub is_srpg_event: bool,
    pub is_itl_event: bool,
    pub is_itl_unlock_pack: bool,
    pub sync_pref: SyncPref,
}

pub(crate) fn wheel_song_meta(
    song: &SongData,
    chart_type: &str,
    has_edit: bool,
    is_itl_unlock_pack: bool,
    sync_pref: SyncPref,
) -> WheelSongMeta {
    let chart_indices = chart_indices(song, chart_type);
    WheelSongMeta {
        meter_indices: meter_indices(song, chart_type, &chart_indices),
        chart_indices,
        has_edit,
        is_srpg_event: is_srpg_event_song(song),
        is_itl_event: is_itl_event_song(song),
        is_itl_unlock_pack,
        sync_pref,
    }
}

/// Precompute the first chart for each ITGmania difficulty. Songs are immutable
/// while Select Music is open, so these indices can be reused every wheel frame.
fn chart_indices(song: &SongData, chart_type: &str) -> WheelChartIndices {
    let mut indices = [NO_CHART_INDEX; WHEEL_DIFFICULTY_COUNT];
    let mut remaining = WHEEL_DIFFICULTY_COUNT;

    for (chart_index, chart) in song.charts.iter().enumerate() {
        if !chart.chart_type.eq_ignore_ascii_case(chart_type) {
            continue;
        }
        let Some(slot) = difficulty_slot(&chart.difficulty) else {
            continue;
        };
        if indices[slot] != NO_CHART_INDEX {
            continue;
        }
        indices[slot] = chart_index;
        remaining -= 1;
        if remaining == 0 {
            break;
        }
    }
    indices
}

fn meter_indices(
    song: &SongData,
    chart_type: &str,
    chart_indices: &WheelChartIndices,
) -> WheelMeterIndices {
    let mut indices = WheelMeterIndices::new();
    let mut insert = |chart_index: usize| {
        let meter = song.charts[chart_index].meter;
        if let Some((_, existing)) = indices.iter_mut().find(|(value, _)| *value == meter) {
            *existing = chart_index;
        } else {
            indices.push((meter, chart_index));
        }
    };

    for &chart_index in &chart_indices[..STANDARD_DIFFICULTY_COUNT] {
        if chart_index != NO_CHART_INDEX {
            insert(chart_index);
        }
    }
    // Sorting all edits only to overwrite equal meters is unnecessary. Keep
    // the last edit in that ordering directly, including source-order ties.
    for (chart_index, chart) in song.charts.iter().enumerate() {
        if !chart.chart_type.eq_ignore_ascii_case(chart_type)
            || !chart.difficulty.eq_ignore_ascii_case("edit")
        {
            continue;
        }
        if let Some((_, existing)) = indices.iter_mut().find(|(meter, _)| *meter == chart.meter) {
            let previous = &song.charts[*existing];
            if !previous.difficulty.eq_ignore_ascii_case("edit")
                || chart
                    .stats
                    .total_steps
                    .cmp(&previous.stats.total_steps)
                    .then_with(|| {
                        profile_data::favorites_view::unicode_case_insensitive_cmp(
                            &chart.description,
                            &previous.description,
                        )
                    })
                    .is_ge()
            {
                *existing = chart_index;
            }
        } else {
            indices.push((chart.meter, chart_index));
        }
    }
    indices.sort_unstable_by_key(|&(meter, _)| meter);
    indices
}

fn chart_for_meter<'a>(
    song: &'a SongData,
    meter: u32,
    meter_indices: &WheelMeterIndices,
) -> Option<&'a ChartData> {
    let index = meter_indices
        .binary_search_by_key(&meter, |&(value, _)| value)
        .ok()?;
    song.charts.get(meter_indices[index].1)
}

#[derive(Default)]
pub(crate) struct WheelSlotOptions {
    pub sort_meter: Option<u32>,
    pub show_golf_pars: bool,
}

/// Build the fixed borrowed slot request shared by Select Music and Select
/// Course. Slot-to-entry and side-to-chart mapping intentionally mirrors the
/// composer so shell-prepared data stays aligned while the wheel animates.
/// Outside meter sort, non-center song scores use each player's current
/// difficulty exactly, as ITGmania does. During meter sort, they instead use
/// each song's chart at the open level so every row reports that level's score.
pub(crate) fn runtime_slot_requests<'a>(
    entries: &'a [MusicWheelEntry],
    selected_index: usize,
    selected_charts: [Option<&'a ChartData>; profile_data::PLAYER_SLOTS],
    preferred_difficulty_index: [usize; profile_data::PLAYER_SLOTS],
    play_style: profile_data::PlayStyle,
    cached_meta: Option<&FxHashMap<usize, WheelSongMeta>>,
    options: WheelSlotOptions,
) -> [MusicWheelSlotRuntimeRequest<'a>; MUSIC_WHEEL_SLOT_COUNT] {
    if entries.is_empty() {
        return [MusicWheelSlotRuntimeRequest::Empty; MUSIC_WHEEL_SLOT_COUNT];
    }
    let target_chart_type = play_style.chart_type();
    let current_difficulties: [&str; profile_data::PLAYER_SLOTS] =
        std::array::from_fn(|player_index| {
            selected_charts[player_index].map_or_else(
                || {
                    STANDARD_DIFFICULTY_NAMES[preferred_difficulty_index[player_index]
                        .min(STANDARD_DIFFICULTY_COUNT - 1)]
                },
                |chart| chart.difficulty.as_str(),
            )
        });
    std::array::from_fn(|slot| {
        let offset = slot as isize - CENTER_WHEEL_SLOT_INDEX as isize;
        let list_index = wheel_entry_index(selected_index, offset, entries.len());
        match &entries[list_index] {
            MusicWheelEntry::Random(_) => MusicWheelSlotRuntimeRequest::Empty,
            MusicWheelEntry::PackHeader {
                name,
                pack_key: None,
                parent_series: Some(_),
                ..
            } => MusicWheelSlotRuntimeRequest::Series { key: name },
            MusicWheelEntry::PackHeader { pack_key, .. } => MusicWheelSlotRuntimeRequest::Pack {
                key: pack_key.as_deref(),
            },
            MusicWheelEntry::Song(song) => {
                let song_meta =
                    cached_meta.and_then(|cache| cache.get(&(Arc::as_ptr(song) as usize)));
                let charts = if slot == CENTER_WHEEL_SLOT_INDEX {
                    selected_charts
                } else if let Some(meter) = options.sort_meter {
                    let chart = song_meta
                        .and_then(|meta| chart_for_meter(song, meter, &meta.meter_indices));
                    [chart, chart]
                } else {
                    let cached_indices = song_meta.map(|meta| &meta.chart_indices);
                    if current_difficulties[0].eq_ignore_ascii_case(current_difficulties[1]) {
                        let chart = chart_for_difficulty(
                            song,
                            target_chart_type,
                            current_difficulties[0],
                            cached_indices,
                        );
                        [chart, chart]
                    } else {
                        [
                            chart_for_difficulty(
                                song,
                                target_chart_type,
                                current_difficulties[0],
                                cached_indices,
                            ),
                            chart_for_difficulty(
                                song,
                                target_chart_type,
                                current_difficulties[1],
                                cached_indices,
                            ),
                        ]
                    }
                };
                let chart_hashes = std::array::from_fn(|side_index| {
                    let side = if side_index == 0 {
                        profile_data::PlayerSide::P1
                    } else {
                        profile_data::PlayerSide::P2
                    };
                    charts[profile_data::runtime_player_index(play_style, side)]
                        .map(|chart| chart.short_hash.as_str())
                });
                MusicWheelSlotRuntimeRequest::Song {
                    song,
                    golf_pars: if options.show_golf_pars {
                        charts.map(|chart| wheel_golf_par(song, target_chart_type, chart))
                    } else {
                        [None; 2]
                    },
                    chart_hashes,
                    has_edit: song_meta.map_or_else(
                        || {
                            song.charts.iter().any(|chart| {
                                chart.chart_type.eq_ignore_ascii_case(target_chart_type)
                                    && chart.difficulty.eq_ignore_ascii_case("edit")
                            })
                        },
                        |meta| meta.has_edit,
                    ),
                    is_srpg_event: song_meta
                        .map_or_else(|| is_srpg_event_song(song), |meta| meta.is_srpg_event),
                    is_itl_event: song_meta
                        .map_or_else(|| is_itl_event_song(song), |meta| meta.is_itl_event),
                    unlock_song_dir: song_meta
                        .map_or_else(
                            || {
                                deadsync_simfile::playlist::song_pack_and_dir_name(song)
                                    .is_some_and(|(pack, _)| score_data::is_itl_unlocks_pack(pack))
                            },
                            |meta| meta.is_itl_unlock_pack,
                        )
                        .then(|| {
                            deadsync_simfile::playlist::song_pack_and_dir_name(song)
                                .map(|(_, song_dir)| song_dir)
                        })
                        .flatten(),
                    sync_pref: song_meta.map_or(SyncPref::Default, |meta| meta.sync_pref),
                }
            }
        }
    })
}

pub struct MusicWheelParams<'a> {
    pub machine_font: MachineFont,
    pub entries: &'a [MusicWheelEntry],
    pub selected_index: usize,
    pub position_offset_from_selection: f32,
    pub selection_animation_timer: f32,
    pub selection_animation_beat: f32,
    pub color_pack_headers: bool,
    pub pack_color_indices: Option<&'a [usize]>,
    pub song_box_color: Option<[f32; 4]>,
    pub song_text_color: Option<[f32; 4]>,
    pub song_text_color_overrides: Option<&'a HashMap<usize, [f32; 4]>>,
    pub show_pack_sync: bool,
    pub show_golf_pars: bool,
    pub show_music_wheel_grades: bool,
    pub show_music_wheel_lamps: bool,
    pub itl_rank_mode: SelectMusicItlRankMode,
    pub show_itl_points: bool,
    pub song_select_bg_mode: SelectMusicSongSelectBgMode,
    pub song_select_bg_paths: &'a [PathBuf],
    pub song_select_bg_texture_keys: &'a [Arc<str>],
    pub expanded_series_name: Option<&'a str>,
    pub expanded_pack_name: Option<&'a str>,
    pub new_pack_names: Option<&'a FxHashSet<String>>,
    pub default_sync_offset: DefaultSyncOffset,
    pub runtime: &'a MusicWheelRuntimeView,
}

pub fn push(actors: &mut Vec<Actor>, p: MusicWheelParams) {
    let clock = PulseClock::at(p.selection_animation_timer, p.selection_animation_beat);
    push_moving(actors, &p, &clock, &mut Moving::ignored());
}

/// Pushes the wheel and notes which of its actors pulse.
pub(crate) fn push_moving(
    actors: &mut Vec<Actor>,
    p: &MusicWheelParams,
    clock: &PulseClock,
    moving: &mut Moving<Pulse>,
) {
    actors.reserve(WHEEL_ACTOR_CAPACITY);
    let translated_titles = p.runtime.translated_titles;
    let song_bg_alpha = if p.runtime.song_bg_dimmed { 0.5 } else { 1.0 };
    let section_bg_alpha = if p.runtime.section_bg_dimmed {
        0.5
    } else {
        1.0
    };
    let play_style = p.runtime.play_style;
    let [p1_joined, p2_joined] = p.runtime.joined;
    let side_joined = |side: profile_data::PlayerSide| match side {
        profile_data::PlayerSide::P1 => p1_joined,
        profile_data::PlayerSide::P2 => p2_joined,
    };
    let mut song_box_color = p.song_box_color.unwrap_or_else(col_music_wheel_box);
    song_box_color[3] *= song_bg_alpha;
    let default_song_text_color = p.song_text_color.unwrap_or([1.0, 1.0, 1.0, 1.0]);

    const WHEEL_WIDTH_DIVISOR: f32 = 2.125;
    let num_visible_items = NUM_VISIBLE_WHEEL_ITEMS;

    // SL metrics-derived values
    let sl_shift = widescale(28.0, 33.0); // InitCommand shift in SL
    let highlight_w: f32 = screen_width() / WHEEL_WIDTH_DIVISOR; // _screen.w/2.125
    let highlight_left_world: f32 = screen_center_x() + sl_shift; // left edge of the column
    let half_highlight: f32 = 0.5 * highlight_w;

    // Local Xs (container is LEFT-anchored at highlight_left_world)
    // In SL, titles are WideScale(75,111) from wheel center (no +sl_shift); cancel the container shift here.
    let title_x_local: f32 = widescale(75.0, 111.0) - sl_shift;
    let title_max_w_local: f32 = widescale(245.0, 350.0);

    // Simply Love [MusicWheelItem] section metrics.
    let empty_center_x_local: f32 = half_highlight - sl_shift + widescale(9.0, 10.0);
    let pack_name_max_w: f32 = widescale(220.0, 310.0);

    // Pack count
    let pack_count_x_local: f32 = screen_width() / 2.0 - widescale(9.0, 10.0) - sl_shift;

    // "Has Edit" icon (Simply Love: Graphics/MusicWheelItem Song NormalPart/default.lua)
    let badge_right_x_local: f32 = screen_width() / widescale(2.15, 2.14) - 8.0;
    let badge_gap_x: f32 = widescale(18.0, 24.0);

    // --- VERTICAL GEOMETRY (1:1 with Simply Love Lua) ---
    let slot_spacing: f32 = screen_height() / (num_visible_items as f32);
    let item_h_full: f32 = slot_spacing;
    let item_h_colored: f32 = slot_spacing - 1.0;
    let center_y: f32 = screen_center_y();
    let line_gap_units: f32 = 6.0;

    let grade_zoom = widescale(0.18, 0.3);
    let grade_x_p1 = widescale(10.0, 17.0);
    let grade_x_p2 = widescale(26.0, 47.0);
    let itl_rank_zoom = widescale(0.2, 0.3);
    let srpg_rate_zoom = widescale(0.15, 0.2);
    let wheel_score_x = screen_width() / widescale(2.15, 2.14) - 40.0;
    let joined_sides = usize::from(p1_joined) + usize::from(p2_joined);

    let is_double_style = play_style.is_double();

    let header_font = machine_font_key(p.machine_font, FontRole::Header);
    let numbers_font = machine_font_key(p.machine_font, FontRole::Numbers);
    let screen_eval_font = machine_font_key(p.machine_font, FontRole::ScreenEval);

    let num_entries = p.entries.len();
    let mut song_select_bg_key_index = 0;

    if num_entries > 0 {
        for i_slot in 0..NUM_WHEEL_SLOTS {
            let offset_from_center = i_slot as isize - CENTER_WHEEL_SLOT_INDEX as isize;
            let offset_from_center_f = offset_from_center as f32 + p.position_offset_from_selection;
            if offset_from_center_f.abs() > WHEEL_DRAW_RADIUS {
                continue;
            }
            let y_center_item = offset_from_center_f.mul_add(slot_spacing, center_y);
            let list_index = wheel_entry_index(p.selected_index, offset_from_center, num_entries);

            let Some(entry) = p.entries.get(list_index) else {
                continue;
            };
            let runtime_slot = &p.runtime.slots[i_slot];
            let runtime_for_side = |side: profile_data::PlayerSide| {
                &runtime_slot.sides[profile_data::player_side_index(side)]
            };

            match entry {
                MusicWheelEntry::Random(_) => {}
                MusicWheelEntry::PackHeader {
                    name,
                    original_index,
                    banner_path,
                    song_count,
                    pack_key,
                    parent_series,
                } => {
                    let is_series_header = pack_key.is_none() && parent_series.is_some();
                    let is_child_pack = pack_key.is_some() && parent_series.is_some();
                    let section_x_local =
                        pack_header_text_x(is_series_header, is_child_pack) - sl_shift;
                    let mut bg_col = col_pack_header_box();
                    bg_col[3] *= section_bg_alpha;
                    let header_color = pack_header_color(
                        *original_index,
                        is_series_header,
                        p.color_pack_headers,
                        p.pack_color_indices,
                    );
                    let show_new_badge = pack_key.is_some()
                        && p.color_pack_headers
                        && p.new_pack_names.is_some_and(|new_packs| {
                            pack_key
                                .as_deref()
                                .is_some_and(|key| new_packs.contains(key))
                        });
                    actors.push(act!(quad:
                        align(0.0, 0.5):
                        xy(highlight_left_world, y_center_item):
                        zoomto(highlight_w, item_h_full):
                        diffuse(0.0, 0.0, 0.0, section_bg_alpha):
                        z(51)
                    ));
                    actors.push(act!(quad:
                        align(0.0, 0.5):
                        xy(highlight_left_world, y_center_item):
                        zoomto(highlight_w, item_h_colored):
                        diffuse(bg_col[0], bg_col[1], bg_col[2], bg_col[3]):
                        z(52)
                    ));
                    if p.song_select_bg_mode != SelectMusicSongSelectBgMode::Off
                        && let Some(path) = banner_path.as_ref()
                    {
                        let active = if is_series_header {
                            p.expanded_series_name
                                .is_some_and(|expanded| expanded == name.as_ref())
                        } else {
                            p.expanded_pack_name.is_some_and(|expanded| {
                                expanded == pack_key.as_deref().unwrap_or_else(|| name.as_ref())
                            })
                        };
                        let alpha = if active { 0.5 } else { 0.1 };
                        actors.push(song_select_bg_sprite(
                            song_select_bg_texture_key(
                                path,
                                p.song_select_bg_paths,
                                p.song_select_bg_texture_keys,
                                &mut song_select_bg_key_index,
                            ),
                            highlight_left_world + half_highlight,
                            y_center_item,
                            highlight_w,
                            item_h_full,
                            alpha,
                            0.1,
                        ));
                    }
                    let folder_frame_x = if is_child_pack { 8.0 } else { -3.0 };
                    let folder_mid_x = FOLDER_NATIVE_WIDTH
                        .mul_add(FOLDER_ZOOM, highlight_left_world + folder_frame_x)
                        - 8.0;
                    if is_series_header {
                        let expanded = p
                            .expanded_series_name
                            .is_some_and(|expanded| expanded == name.as_ref());
                        let [back, mid, front] = if expanded {
                            SERIES_FOLDER_EXPANDED
                        } else {
                            SERIES_FOLDER_COLLAPSED
                        };
                        for (x, y, tint) in [
                            (folder_mid_x - 4.0, 0.0, back),
                            (folder_mid_x, 1.0, mid),
                            (folder_mid_x + 4.0, 2.0, front),
                        ] {
                            actors.push(act!(sprite("folder-solid.png"):
                                align(0.0, 0.5):
                                xy(x, y_center_item + y):
                                zoom(FOLDER_ZOOM):
                                diffuse(tint[0], tint[1], tint[2], tint[3]):
                                z(53)
                            ));
                        }
                    } else {
                        actors.push(act!(sprite("folder-solid.png"):
                            align(0.0, 0.5):
                            xy(folder_mid_x, y_center_item + 1.0):
                            zoom(FOLDER_ZOOM):
                            diffuse(header_color[0], header_color[1], header_color[2], header_color[3]):
                            z(53)
                        ));
                    }
                    actors.push(act!(text:
                        font("miso"):
                        settext(cached_str_ref(name.as_ref())):
                        align(0.0, 0.5):
                        xy(highlight_left_world + section_x_local, y_center_item):
                        maxwidth(pack_name_max_w):
                        zoom(1.0):
                        diffuse(header_color[0], header_color[1], header_color[2], 1.0):
                        z(53)
                    ));
                    if show_new_badge {
                        let color = Pulse::NewBadge.color(clock);
                        moving.next(actors, Pulse::NewBadge);
                        actors.push(act!(text:
                            font("miso"):
                            settext(crate::i18n::tr("SelectMusic", "NewBadge")):
                            align(1.0, 0.5):
                            xy(highlight_left_world + pack_count_x_local - widescale(30.0, 40.0), y_center_item):
                            zoom(0.6):
                            diffuse(color[0], color[1], color[2], color[3]):
                            z(53)
                        ));
                    }
                    if *song_count > 0 {
                        actors.push(act!(text:
                            font("miso"):
                            settext(cached_pack_count_text(*song_count)):
                            align(1.0, 0.5):
                            xy(highlight_left_world + pack_count_x_local, y_center_item):
                            zoom(0.75):
                            horizalign(right):
                            diffuse(1.0, 1.0, 1.0, 1.0):
                            z(53)
                        ));
                    }

                    // Favorite heart icon on favorited pack headers — mirrors
                    // the song-row heart so the player can spot favorited packs
                    // while scrolling Group sort.
                    if pack_key.is_some() || is_series_header {
                        let p1_fav =
                            p1_joined && runtime_for_side(profile_data::PlayerSide::P1).favorite;
                        let p2_fav =
                            p2_joined && runtime_for_side(profile_data::PlayerSide::P2).favorite;
                        let both_joined = p1_joined && p2_joined;
                        let heart_x = -23.0_f32;
                        if p1_fav {
                            let heart_y = if both_joined { -6.0 } else { 0.0 };
                            let heart = Pulse::Heart(HEART_COLOR_P1);
                            let col = heart.color(clock);
                            let zm = if both_joined {
                                HEART_ZOOM_DUAL
                            } else {
                                HEART_ZOOM_SINGLE
                            };
                            moving.next(actors, heart);
                            actors.push(act!(sprite("fave-icon.png"):
                                align(0.5, 0.5):
                                xy(highlight_left_world + heart_x, y_center_item + heart_y):
                                zoom(zm):
                                diffuse(col[0], col[1], col[2], col[3]):
                                z(54)
                            ));
                        }
                        if p2_fav {
                            let heart_y = if both_joined { 6.0 } else { 0.0 };
                            let heart = Pulse::Heart(HEART_COLOR_P2);
                            let col = heart.color(clock);
                            let zm = if both_joined {
                                HEART_ZOOM_DUAL
                            } else {
                                HEART_ZOOM_SINGLE
                            };
                            moving.next(actors, heart);
                            actors.push(act!(sprite("fave-icon.png"):
                                align(0.5, 0.5):
                                xy(highlight_left_world + heart_x, y_center_item + heart_y):
                                zoom(zm):
                                diffuse(col[0], col[1], col[2], col[3]):
                                z(54)
                            ));
                        }
                    }

                    continue;
                }
                MusicWheelEntry::Song(info) => {
                    let song_ptr = std::sync::Arc::as_ptr(info) as usize;
                    let txt_col = p
                        .song_text_color_overrides
                        .and_then(|m| m.get(&song_ptr).copied())
                        .unwrap_or(default_song_text_color);
                    let title = info.display_title(translated_titles);
                    let subtitle = info.display_subtitle(translated_titles);
                    let has_subtitle = !subtitle.trim().is_empty();
                    let has_percentage =
                        [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2]
                            .into_iter()
                            .any(|side| {
                                side_joined(side) && runtime_for_side(side).percentage.is_some()
                            });
                    // Compare rendered widths so zoom does not shrink the available
                    // space a second time. Keep the existing limits on unscored rows.
                    let score_title_max_w = if has_percentage {
                        wheel_score_x
                            - title_x_local
                            - WHEEL_SCORE_MAX_WIDTH
                            - WHEEL_SCORE_TITLE_GAP
                    } else {
                        f32::INFINITY
                    };
                    let has_edit = runtime_slot.has_edit;
                    let has_lua = info.has_lua;
                    let golf_visible = p.show_golf_pars && (0..2).any(|side| p.runtime.joined[side] && runtime_slot.golf_pars[side].is_some());
                    let golf_badge_right = (badge_right_x_local - badge_gap_x * (u8::from(has_lua) + u8::from(has_edit)) as f32)
                        .min(if has_percentage { wheel_score_x - WHEEL_SCORE_MAX_WIDTH - WHEEL_SCORE_TITLE_GAP } else { f32::INFINITY });
                    let golf_title_max_w = if golf_visible { (golf_badge_right - GOLF_PAR_MAX_WIDTH - 8.0 - title_x_local).max(0.0) } else { f32::INFINITY };
                    let title_max_w = (title_max_w_local * 0.85).min(score_title_max_w).min(golf_title_max_w);
                    let subtitle_max_w = (title_max_w_local * 0.7).min(score_title_max_w).min(golf_title_max_w);
                    actors.push(act!(quad:
                        align(0.0, 0.5):
                        xy(highlight_left_world, y_center_item):
                        zoomto(highlight_w, item_h_full):
                        diffuse(0.0, 10.0 / 255.0, 17.0 / 255.0, 0.5):
                        z(51)
                    ));
                    actors.push(act!(quad:
                        align(0.0, 0.5):
                        xy(highlight_left_world, y_center_item):
                        zoomto(highlight_w, item_h_colored):
                        diffuse(song_box_color[0], song_box_color[1], song_box_color[2], song_box_color[3]):
                        z(52)
                    ));
                    if let Some(path) = song_select_bg_path(info, p.song_select_bg_mode) {
                        let art_w = (highlight_w - 50.0).max(1.0);
                        actors.push(song_select_bg_sprite(
                            song_select_bg_texture_key(
                                path,
                                p.song_select_bg_paths,
                                p.song_select_bg_texture_keys,
                                &mut song_select_bg_key_index,
                            ),
                            highlight_left_world + highlight_w - art_w * 0.5,
                            y_center_item,
                            art_w,
                            (item_h_full - 2.0).max(1.0),
                            0.25,
                            1.0,
                        ));
                    }
                    if p.show_pack_sync
                        && song_pack_sync_style(runtime_slot.sync_pref, p.default_sync_offset)
                            == DefaultSyncOffset::Null
                    {
                        actors.push(act!(quad:
                            align(0.0, 0.5):
                            xy(highlight_left_world, y_center_item):
                            zoomto(highlight_w, item_h_colored):
                            diffuse(SONG_NULL_SYNC_RIGHT_EDGE[0], SONG_NULL_SYNC_RIGHT_EDGE[1], SONG_NULL_SYNC_RIGHT_EDGE[2], SONG_NULL_SYNC_RIGHT_EDGE[3] * song_bg_alpha):
                            fadeleft(1.0):
                            z(52)
                        ));
                    }

                    let subtitle_y_offset = if has_subtitle { -line_gap_units } else { 0.0 };
                    actors.push(act!(text:
                        font("miso"):
                        settext(cached_str_ref(title)):
                        align(0.0, 0.5):
                        xy(highlight_left_world + title_x_local, y_center_item + subtitle_y_offset):
                        zoom(0.85):
                        maxwidth(title_max_w):
                        diffuse(txt_col[0], txt_col[1], txt_col[2], txt_col[3]):
                        z(53)
                    ));
                    if has_subtitle {
                        actors.push(act!(text:
                            font("miso"):
                            settext(cached_str_ref(subtitle)):
                            align(0.0, 0.5):
                            xy(highlight_left_world + title_x_local, y_center_item + line_gap_units):
                            zoom(0.7):
                            maxwidth(subtitle_max_w):
                            diffuse(txt_col[0], txt_col[1], txt_col[2], txt_col[3]):
                            z(53)
                        ));
                    }
                    if golf_visible {
                        let pars: [Option<f64>; 2] = std::array::from_fn(|side| p.runtime.joined[side].then_some(runtime_slot.golf_pars[side]).flatten());
                        let both = matches!(pars, [Some(a), Some(b)] if a != b);
                        for (side, par) in pars.into_iter().enumerate().filter_map(|(side, par)| par.map(|par| (side, par))) {
                            let label_side = if both { side as u8 + 1 } else { 0 };
                            let text = cached_text(&GOLF_PAR_TEXT, (par.to_bits(), label_side, crate::i18n::revision()), 512, || {
                                let label = crate::i18n::tr("Golf", "Par").to_uppercase();
                                let par = crate::screens::components::gameplay::golf::format_par(Some(par));
                                if both { format!("P{} {label} {par}", side + 1) } else { format!("{label} {par}") }
                            });
                            actors.push(act!(text: font("miso"): settext(text): align(1.0, 0.5):
                                xy(highlight_left_world + golf_badge_right, y_center_item + if both { side as f32 * 12.0 - 6.0 } else { 0.0 }):
                                maxwidth(GOLF_PAR_MAX_WIDTH):
                                zoom(0.5): diffuse(0.2, 0.9, 0.3, 1.0): z(54)
                            ));
                            if !both { break; }
                        }
                    }
                    if has_lua {
                        let lua_x = if has_edit {
                            badge_right_x_local - badge_gap_x
                        } else {
                            badge_right_x_local
                        };
                        actors.push(act!(sprite("has_lua.png"):
                            align(1.0, 0.5):
                            xy(highlight_left_world + lua_x, y_center_item):
                            zoom(WHEEL_BADGE_ZOOM):
                            z(54)
                        ));
                    }
                    if has_edit {
                        actors.push(act!(sprite("has_edit.png"):
                            align(1.0, 0.5):
                            xy(highlight_left_world + badge_right_x_local, y_center_item):
                            zoom(WHEEL_BADGE_ZOOM):
                            z(53)
                        ));
                    }
                    if p.show_music_wheel_grades || p.show_music_wheel_lamps {
                        for (side, grade_x) in [
                            (profile_data::PlayerSide::P1, grade_x_p1),
                            (profile_data::PlayerSide::P2, grade_x_p2),
                        ] {
                            if !side_joined(side) {
                                continue;
                            }
                            let Some(cached_score) = runtime_for_side(side).score else {
                                continue;
                            };
                            let has_score = cached_score.grade != score_data::Grade::Failed
                                || cached_score.score_percent > 0.0;
                            if !has_score {
                                continue;
                            }

                            if p.show_music_wheel_grades {
                                let mut grade_actor = act!(sprite("grades/grades 1x19.png"):
                                    align(0.5, 0.5):
                                    xy(highlight_left_world + grade_x, y_center_item):
                                    zoom(grade_zoom):
                                    z(53):
                                    visible(true)
                                );
                                if let Actor::Sprite { cell, .. } = &mut grade_actor {
                                    *cell = Some((cached_score.grade.to_sprite_state(), u32::MAX));
                                }
                                actors.push(grade_actor);
                            }

                            if p.show_music_wheel_lamps {
                                let lamp = runtime_for_side(side).lamp;
                                let lamp_dir = if side == profile_data::PlayerSide::P1 {
                                    -1.0
                                } else {
                                    1.0
                                };
                                let lamp_x = grade_x + lamp_dir * widescale(13.0, 20.0);
                                let lamp_w = widescale(5.0, 6.0);
                                let lamp_h = 31.0;
                                let (lamp_color, lamp_pulsing, lamp_index) =
                                    match lamp.map(|lamp| lamp.index) {
                                        Some(0) => (col_quint_lamp(), true, Some(0u8)),
                                        Some(idx @ 1..=4) => {
                                            let color_index = (idx - 1) as usize;
                                            let base = color::JUDGMENT_RGBA[color_index.min(5)];
                                            (base, true, Some(idx))
                                        }
                                        Some(_) => (col_clear_lamp(), false, None),
                                        None if cached_score.grade == score_data::Grade::Failed => {
                                            (col_fail_lamp(), false, None)
                                        }
                                        None => (col_clear_lamp(), false, None),
                                    };
                                let lamp_color_final = if lamp_pulsing {
                                    let pulse = Pulse::Lamp(lamp_color);
                                    moving.next(actors, pulse);
                                    pulse.color(clock)
                                } else {
                                    lamp_color
                                };
                                actors.push(act!(quad:
                                    align(0.5, 0.5):
                                    xy(highlight_left_world + lamp_x, y_center_item):
                                    zoomto(lamp_w, lamp_h):
                                    diffuse(lamp_color_final[0], lamp_color_final[1], lamp_color_final[2], lamp_color_final[3]):
                                    z(53)
                                ));
                                if let Some(lamp_index) = lamp_index
                                    && let Some(count) = lamp.and_then(|lamp| lamp.judge_count)
                                    && count < 10
                                {
                                    let judge_x = grade_x + lamp_dir * widescale(7.0, 13.0);
                                    let judge_col = lamp_judge_count_color(lamp_index);
                                    actors.push(act!(text:
                                        font(screen_eval_font):
                                        settext(digit_text(count)):
                                        align(0.5, 0.5):
                                        horizalign(center):
                                        xy(highlight_left_world + judge_x, y_center_item + 10.0):
                                        zoom(0.15):
                                        diffuse(judge_col[0], judge_col[1], judge_col[2], judge_col[3]):
                                        z(61)
                                    ));
                                }
                            }
                        }
                    }

                    if !matches!(p.itl_rank_mode, SelectMusicItlRankMode::None) && joined_sides == 1
                    {
                        for (side, rank_x) in [
                            (profile_data::PlayerSide::P1, grade_x_p2),
                            (profile_data::PlayerSide::P2, grade_x_p1),
                        ] {
                            let side_joined = match side {
                                profile_data::PlayerSide::P1 => p1_joined,
                                profile_data::PlayerSide::P2 => p2_joined,
                            };
                            if !side_joined {
                                continue;
                            }
                            let Some(rank) = runtime_for_side(side).itl_rank else {
                                continue;
                            };
                            let rank_color = itl_rank_color(rank, is_double_style);
                            actors.push(act!(text:
                                font(header_font):
                                settext(cached_itl_rank_text(rank)):
                                align(0.5, 0.5):
                                horizalign(center):
                                xy(highlight_left_world + rank_x, y_center_item):
                                zoom(itl_rank_zoom):
                                diffuse(rank_color[0], rank_color[1], rank_color[2], rank_color[3]):
                                z(53)
                            ));
                        }
                    }

                    let is_srpg_event = runtime_slot.is_srpg_event;
                    if is_srpg_event && joined_sides == 1 {
                        for (side, rate_x) in [
                            (profile_data::PlayerSide::P1, grade_x_p2),
                            (profile_data::PlayerSide::P2, grade_x_p1),
                        ] {
                            let side_joined = match side {
                                profile_data::PlayerSide::P1 => p1_joined,
                                profile_data::PlayerSide::P2 => p2_joined,
                            };
                            if !side_joined {
                                continue;
                            }
                            let Some(rate_hundredths) =
                                runtime_for_side(side).srpg_pass_rate_hundredths
                            else {
                                continue;
                            };
                            let rate_color = srpg_rate_color(rate_hundredths, side);
                            actors.push(act!(text:
                                font(numbers_font):
                                settext(cached_srpg_rate_text(rate_hundredths)):
                                align(0.5, 0.5):
                                horizalign(center):
                                xy(highlight_left_world + rate_x, y_center_item):
                                zoom(srpg_rate_zoom):
                                diffuse(rate_color[0], rate_color[1], rate_color[2], rate_color[3]):
                                z(53)
                            ));
                        }
                    }

                    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
                        if !side_joined(side) {
                            continue;
                        }
                        let Some(score) = runtime_for_side(side).percentage else {
                            continue;
                        };
                        let score_color = wheel_score_color(score.score_type, score.failed);
                        let points = (p.show_itl_points && joined_sides == 1 && !score.failed)
                            .then_some(score.itl_points)
                            .flatten();
                        let (score_y, score_zoom) = if let Some(points) = points {
                            let (points_y, score_y) = wheel_points_score_line_y(side, joined_sides);
                            actors.push(act!(text:
                                font(numbers_font):
                                settext(cached_itl_points_text(points)):
                                align(1.0, 0.5):
                                horizalign(right):
                                xy(highlight_left_world + wheel_score_x, y_center_item + points_y):
                                zoom(ITL_POINTS_SCORE_ZOOM):
                                maxwidth(WHEEL_SCORE_MAX_WIDTH):
                                diffuse(1.0, 1.0, 1.0, 1.0):
                                z(53)
                            ));
                            (score_y, ITL_POINTS_SCORE_ZOOM)
                        } else {
                            (wheel_score_y(side, joined_sides), WHEEL_SCORE_ZOOM)
                        };
                        actors.push(act!(text:
                            font(numbers_font):
                            settext(cached_wheel_score_text(score.hundredths)):
                            align(1.0, 0.5):
                            horizalign(right):
                            xy(highlight_left_world + wheel_score_x, y_center_item + score_y):
                            zoom(score_zoom):
                            maxwidth(WHEEL_SCORE_MAX_WIDTH):
                            diffuse(score_color[0], score_color[1], score_color[2], score_color[3]):
                            z(53)
                        ));
                    }

                    // Favorite heart icon
                    {
                        let p1_fav =
                            p1_joined && runtime_for_side(profile_data::PlayerSide::P1).favorite;
                        let p2_fav =
                            p2_joined && runtime_for_side(profile_data::PlayerSide::P2).favorite;
                        let both_joined = p1_joined && p2_joined;
                        let heart_x = -23.0_f32;
                        if p1_fav {
                            let heart_y = if both_joined { -6.0 } else { 0.0 };
                            let heart = Pulse::Heart(HEART_COLOR_P1);
                            let col = heart.color(clock);
                            let zm = if both_joined {
                                HEART_ZOOM_DUAL
                            } else {
                                HEART_ZOOM_SINGLE
                            };
                            moving.next(actors, heart);
                            actors.push(act!(sprite("fave-icon.png"):
                                align(0.5, 0.5):
                                xy(highlight_left_world + heart_x, y_center_item + heart_y):
                                zoom(zm):
                                diffuse(col[0], col[1], col[2], col[3]):
                                z(54)
                            ));
                        }
                        if p2_fav {
                            let heart_y = if both_joined { 6.0 } else { 0.0 };
                            let heart = Pulse::Heart(HEART_COLOR_P2);
                            let col = heart.color(clock);
                            let zm = if both_joined {
                                HEART_ZOOM_DUAL
                            } else {
                                HEART_ZOOM_SINGLE
                            };
                            moving.next(actors, heart);
                            actors.push(act!(sprite("fave-icon.png"):
                                align(0.5, 0.5):
                                xy(highlight_left_world + heart_x, y_center_item + heart_y):
                                zoom(zm):
                                diffuse(col[0], col[1], col[2], col[3]):
                                z(54)
                            ));
                        }
                    }

                    // ITL unlocks lock icon (per-player)
                    {
                        let both_joined = p1_joined && p2_joined;
                        if p1_joined || p2_joined {
                            let p1_locked =
                                p1_joined && runtime_for_side(profile_data::PlayerSide::P1).locked;
                            let p2_locked =
                                p2_joined && runtime_for_side(profile_data::PlayerSide::P2).locked;
                            let lock_x = -12.0_f32;
                            if p1_locked {
                                let lock_y = if both_joined { -8.0 } else { 0.0 };
                                let zm = if both_joined {
                                    LOCK_ZOOM_DUAL
                                } else {
                                    LOCK_ZOOM_SINGLE
                                };
                                let c = LOCK_COLOR_P1;
                                actors.push(act!(sprite("lock.png"):
                                    align(0.5, 0.5):
                                    xy(highlight_left_world + lock_x, y_center_item + lock_y):
                                    zoom(zm):
                                    diffuse(c[0], c[1], c[2], c[3]):
                                    z(54)
                                ));
                            }
                            if p2_locked {
                                let lock_y = if both_joined { 8.0 } else { 0.0 };
                                let zm = if both_joined {
                                    LOCK_ZOOM_DUAL
                                } else {
                                    LOCK_ZOOM_SINGLE
                                };
                                let c = LOCK_COLOR_P2;
                                actors.push(act!(sprite("lock.png"):
                                    align(0.5, 0.5):
                                    xy(highlight_left_world + lock_x, y_center_item + lock_y):
                                    zoom(zm):
                                    diffuse(c[0], c[1], c[2], c[3]):
                                    z(54)
                                ));
                            }
                        }
                    }
                    continue;
                }
            }
        }
    } else {
        // Handle the case where there are no songs or packs loaded.
        let empty_text = "- EMPTY -";
        let text_color = color::decorative_rgba(0); // Red

        for i_slot in 0..NUM_WHEEL_SLOTS {
            let offset_from_center = i_slot as isize - CENTER_WHEEL_SLOT_INDEX as isize;
            let offset_from_center_f = offset_from_center as f32 + p.position_offset_from_selection;
            if offset_from_center_f.abs() > WHEEL_DRAW_RADIUS {
                continue;
            }
            let y_center_item = offset_from_center_f.mul_add(slot_spacing, center_y);

            // Use pack header colors for the empty state
            let mut bg_col = col_pack_header_box();
            bg_col[3] *= section_bg_alpha;

            // Add black background for 1px gap effect, just like real pack headers
            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(highlight_left_world, y_center_item):
                zoomto(highlight_w, item_h_full):
                diffuse(0.0, 0.0, 0.0, section_bg_alpha):
                z(51)
            ));

            // Colored (gray) quad background for the slot
            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(highlight_left_world, y_center_item):
                zoomto(highlight_w, item_h_colored):
                diffuse(bg_col[0], bg_col[1], bg_col[2], bg_col[3]):
                z(52)
            ));

            // "- EMPTY -" text, centered like a pack header
            actors.push(act!(text:
                font("miso"):
                settext(empty_text):
                align(0.5, 0.5):
                xy(highlight_left_world + empty_center_x_local, y_center_item):
                maxwidth(pack_name_max_w):
                zoom(1.0):
                diffuse(text_color[0], text_color[1], text_color[2], text_color[3]):
                z(53)
            ));
        }
    }

    // Selection highlight overlay (Simply Love: Graphics/MusicWheel highlight.lua + [MusicWheel] HighlightOnCommand)
    let selected_runtime = &p.runtime.slots[CENTER_WHEEL_SLOT_INDEX];
    let selected_is_favorite = (p1_joined && selected_runtime.sides[0].favorite)
        || (p2_joined && selected_runtime.sides[1].favorite);
    let highlight = Pulse::Highlight {
        favorite: selected_is_favorite,
    };
    let highlight_col = highlight.color(clock);
    moving.next(actors, highlight);
    actors.push(act!(quad:
        align(0.0, 0.5):
        xy(highlight_left_world, center_y):
        zoomto(highlight_w, item_h_colored):
        diffuse(highlight_col[0], highlight_col[1], highlight_col[2], highlight_col[3]):
        z(62)
    ));
}

#[must_use]
pub fn build(p: MusicWheelParams) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(WHEEL_ACTOR_CAPACITY);
    push(&mut actors, p);
    actors
}

#[cfg(test)]
mod tests {
    use super::{
        WheelSlotOptions, chart_for_difficulty, itl_fetch_flags, itl_rank_color, pack_header_color,
        pack_header_text_x,
        runtime_slot_requests, song_select_bg_path, srpg_rate_color, visible_song_select_bg_paths,
        visible_song_select_bg_paths_match, wheel_bg_layout, wheel_score_color, wheel_song_meta,
    };
    use crate::color;
    use crate::screens::select_music::MusicWheelEntry;
    use crate::views::{MUSIC_WHEEL_SLOT_COUNT, MusicWheelSlotRuntimeRequest};
    use deadlib_present::space::{Metrics, set_current_metrics};
    use deadsync_chart::{ChartData, STANDARD_DIFFICULTY_NAMES, SongData, SyncPref};
    use deadsync_config::theme::{
        SelectMusicItlRankMode, SelectMusicSongSelectBgMode, SelectMusicWheelScoreMode,
        SelectMusicWheelScoreType,
    };
    use deadsync_profile as profile_data;
    use deadsync_simfile::event_intro::is_srpg_event_song;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn song_with_art(banner_path: Option<&str>, background_path: Option<&str>) -> Arc<SongData> {
        Arc::new(SongData {
            simfile_path: PathBuf::from("songs/Test/song.ssc"),
            title: "Song".to_string(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: banner_path.map(PathBuf::from),
            background_path: background_path.map(PathBuf::from),
            background_changes: Vec::new(),
            background_layer2_changes: Vec::new(),
            foreground_changes: Vec::new(),
            background_lua_changes: Vec::new(),
            foreground_lua_changes: Vec::new(),
            has_lua: false,
            cdtitle_path: None,
            music_path: None,
            display_bpm: String::new(),
            offset: 0.0,
            sample_start: None,
            sample_length: None,
            min_bpm: 0.0,
            max_bpm: 0.0,
            normalized_bpms: String::new(),
            song_timing: None,
            music_length_seconds: 0.0,
            first_second: 0.0,
            total_length_seconds: 0,
            precise_last_second_seconds: 0.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: None,
            last_second_hint: 0.0,
            charts: Vec::new(),
        })
    }

    fn chart_with_difficulty(
        chart_type: &str,
        difficulty: &str,
        short_hash: &str,
        has_note_data: bool,
    ) -> ChartData {
        ChartData {
            radar_numerators: [0.0; 5],
            chart_type: chart_type.to_string(),
            difficulty: difficulty.to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 9,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: short_hash.to_string(),
            stats: deadsync_chart::ArrowStats::default(),
            tech_counts: deadsync_chart::TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: deadsync_chart::StaminaCounts::default(),
            total_streams: 0,
            matrix_rating: 0.0,
            matrix_profile: Box::default(),
            max_nps: 0.0,
            sn_detailed_breakdown: String::new(),
            sn_partial_breakdown: String::new(),
            sn_simple_breakdown: String::new(),
            detailed_breakdown: String::new(),
            partial_breakdown: String::new(),
            simple_breakdown: String::new(),
            total_measures: 0,
            measure_nps_vec: Vec::new(),
            measure_seconds_vec: Vec::new(),
            first_second: 0.0,
            has_note_data,
            has_chart_attacks: false,
            possible_grade_points: 0,
            holds_total: 0,
            rolls_total: 0,
            mines_total: 0,
            display_bpm: None,
            min_bpm: 120.0,
            max_bpm: 120.0,
        }
    }

    #[test]
    fn pack_header_text_clears_series_icons_in_4_3() {
        set_current_metrics(Metrics::centered(640.0, 480.0));
        assert_eq!(pack_header_text_x(false, false), 65.0);
        assert_eq!(pack_header_text_x(true, false), 70.0);
        assert_eq!(pack_header_text_x(false, true), 75.0);

        set_current_metrics(Metrics::centered(854.0, 480.0));
        assert_eq!(pack_header_text_x(false, false), 74.0);
        assert_eq!(pack_header_text_x(true, false), 74.0);
        assert_eq!(pack_header_text_x(false, true), 84.0);
    }

    #[test]
    fn series_header_text_stays_white_without_shifting_pack_colors() {
        let color_indices = [8, 1, 6, 3, 10, 5, 2, 11, 0, 7, 4, 9];
        for index in 0..12 {
            assert_eq!(
                pack_header_color(index, true, true, Some(&color_indices)),
                [1.0, 1.0, 1.0, 1.0]
            );
            assert_eq!(
                pack_header_color(index, false, true, Some(&color_indices)),
                color::simply_love_rgba(color_indices[index] as i32)
            );
        }
        assert_eq!(
            pack_header_color(3, false, false, Some(&color_indices)),
            [1.0, 1.0, 1.0, 1.0]
        );
    }

    #[test]
    fn golf_wheel_badges_are_optional_and_reserve_title_and_score_space() {
        use super::{MusicWheelParams, push};
        use crate::views::{MusicWheelRuntimeView, MusicWheelScoreView};
        use deadlib_present::actors::Actor;
        crate::i18n::init_for_tests();
        let mut song = song_with_art(None, None);
        Arc::make_mut(&mut song).has_lua = true;
        let entries = [MusicWheelEntry::Song(song)];
        for width in [640.0, 854.0] {
            set_current_metrics(Metrics::centered(width, 480.0));
            let mut runtime = MusicWheelRuntimeView { joined: [true, true], ..Default::default() };
            let center = &mut runtime.slots[MUSIC_WHEEL_SLOT_COUNT / 2];
            center.has_edit = true;
            center.golf_pars = [Some(2.1), Some(3.0)];
            center.sides[0].percentage = Some(MusicWheelScoreView { hundredths: 9200, score_type: SelectMusicWheelScoreType::Itg, failed: false, itl_points: None });
            for enabled in [false, true] {
                let mut actors = Vec::new();
                push(&mut actors, MusicWheelParams {
                    machine_font: Default::default(), entries: &entries, selected_index: 0,
                    position_offset_from_selection: 0.0, selection_animation_timer: 0.0, selection_animation_beat: 0.0,
                    color_pack_headers: false, pack_color_indices: None, song_box_color: None, song_text_color: None,
                    song_text_color_overrides: None, show_pack_sync: false, show_golf_pars: enabled,
                    show_music_wheel_grades: false, show_music_wheel_lamps: false, itl_rank_mode: SelectMusicItlRankMode::None,
                    show_itl_points: false, song_select_bg_mode: SelectMusicSongSelectBgMode::Off,
                    song_select_bg_paths: &[], song_select_bg_texture_keys: &[], expanded_series_name: None,
                    expanded_pack_name: None, new_pack_names: None, default_sync_offset: Default::default(), runtime: &runtime,
                });
                let prefix = format!("P1 {}", crate::i18n::tr("Golf", "Par").to_uppercase());
                let badge = actors.iter().find_map(|actor| match actor {
                    Actor::Text { content, offset, max_width, .. } if content.as_str().starts_with(&prefix) => Some((offset[0], max_width.unwrap())),
                    _ => None,
                });
                assert_eq!(badge.is_some(), enabled);
                if let Some((right, badge_width)) = badge {
                    let title_right = actors.iter().find_map(|actor| match actor {
                        Actor::Text { content, offset, max_width: Some(max_width), .. } if content.as_str() == "Song" && offset[1] == 240.0 => Some(offset[0] + max_width),
                        _ => None,
                    }).unwrap();
                    assert!(title_right <= right - badge_width - 7.9, "golf badges must not overlap titles");
                    let score_right = actors.iter().find_map(|actor| match actor {
                        Actor::Text { content, offset, .. } if content.as_str() == "92.00" => Some(offset[0]),
                        _ => None,
                    }).unwrap();
                    assert!(right <= score_right - super::WHEEL_SCORE_MAX_WIDTH - super::WHEEL_SCORE_TITLE_GAP + 0.01);
                }
            }
        }
    }

    #[test]
    fn wheel_renders_only_joined_players_percentages_and_pass_points() {
        use super::{MusicWheelParams, push};
        use crate::views::{MusicWheelRuntimeView, MusicWheelScoreView};
        use deadlib_present::actors::Actor;
        let entries = [MusicWheelEntry::Song(song_with_art(None, None))];
        for width in [640.0, 854.0] {
            set_current_metrics(Metrics::centered(width, 480.0));
            for joined in [[true, false], [false, true], [true, true]] {
                let mut runtime = MusicWheelRuntimeView {
                    joined,
                    ..Default::default()
                };
                let center = &mut runtime.slots[MUSIC_WHEEL_SLOT_COUNT / 2];
                center.sides[0].percentage = Some(MusicWheelScoreView {
                    hundredths: 9200,
                    score_type: SelectMusicWheelScoreType::Itg,
                    failed: true,
                    itl_points: None,
                });
                center.sides[1].percentage = Some(MusicWheelScoreView {
                    hundredths: 8800,
                    score_type: SelectMusicWheelScoreType::Ex,
                    failed: false,
                    itl_points: Some(12345),
                });
                let mut actors = Vec::new();
                push(
                    &mut actors,
                    MusicWheelParams {
                        machine_font: Default::default(),
                        entries: &entries,
                        selected_index: 0,
                        position_offset_from_selection: 0.0,
                        selection_animation_timer: 0.0,
                        selection_animation_beat: 0.0,
                        color_pack_headers: false,
                        pack_color_indices: None,
                        song_box_color: None,
                        song_text_color: None,
                        song_text_color_overrides: None,
                        show_pack_sync: false,
                        show_golf_pars: false,
                        show_music_wheel_grades: false,
                        show_music_wheel_lamps: false,
                        itl_rank_mode: SelectMusicItlRankMode::None,
                        show_itl_points: true,
                        song_select_bg_mode: SelectMusicSongSelectBgMode::Off,
                        song_select_bg_paths: &[],
                        song_select_bg_texture_keys: &[],
                        expanded_series_name: None,
                        expanded_pack_name: None,
                        new_pack_names: None,
                        default_sync_offset: Default::default(),
                        runtime: &runtime,
                    },
                );
                let text = |expected: &str| {
                    actors
                        .iter()
                        .filter_map(|actor| match actor {
                            Actor::Text {
                                content,
                                color,
                                offset,
                                scale,
                                max_width,
                                max_w_pre_zoom,
                                ..
                            } if content.as_str() == expected => {
                                let zoom = if joined == [false, true] {
                                    super::ITL_POINTS_SCORE_ZOOM
                                } else {
                                    super::WHEEL_SCORE_ZOOM
                                };
                                assert_eq!(*scale, [zoom, zoom]);
                                assert_eq!(*max_width, Some(super::WHEEL_SCORE_MAX_WIDTH));
                                assert!(
                                    !max_w_pre_zoom,
                                    "wheel values must limit width after zoom to avoid squeezing digits"
                                );
                                Some((*color, *offset))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                };
                let title_right = actors
                    .iter()
                    .find_map(|actor| match actor {
                        Actor::Text {
                            content,
                            offset,
                            max_width: Some(max_width),
                            max_w_pre_zoom,
                            ..
                        } if content.as_str() == "Song" && offset[1] == 240.0 => {
                            assert!(
                                !max_w_pre_zoom,
                                "titles must use the available width after zoom"
                            );
                            Some(offset[0] + max_width)
                        }
                        _ => None,
                    })
                    .expect("center row title");
                let fails = text("92.00");
                let passes = text("88.00");
                assert_eq!(fails.len(), usize::from(joined[0]));
                assert_eq!(passes.len(), usize::from(joined[1]));
                assert_eq!(text("12345").len(), usize::from(joined == [false, true]));
                if let Some((color, offset)) = fails.first() {
                    assert_eq!(*color, deadlib_present::color::rgba_hex("#FF3030"));
                    assert!(offset[0] > width / 2.0 && offset[0] < width);
                }
                if let Some((color, _)) = passes.first() {
                    assert_eq!(*color, color::JUDGMENT_RGBA[0]);
                }
                let score_right = fails.first().or_else(|| passes.first()).unwrap().1[0];
                let available_title_right =
                    score_right - super::WHEEL_SCORE_MAX_WIDTH - super::WHEEL_SCORE_TITLE_GAP;
                assert!((title_right - available_title_right).abs() < 0.001);
                if joined == [true, true] {
                    assert!(fails[0].1[1] < passes[0].1[1]);
                }
            }
        }
    }

    #[test]
    fn failed_wheel_percentages_use_standard_red_for_every_metric() {
        for metric in [
            SelectMusicWheelScoreType::Itg,
            SelectMusicWheelScoreType::Ex,
            SelectMusicWheelScoreType::HardEx,
        ] {
            assert_eq!(
                wheel_score_color(metric, true),
                deadlib_present::color::rgba_hex("#FF3030")
            );
            assert_ne!(
                wheel_score_color(metric, false),
                wheel_score_color(metric, true)
            );
        }
    }

    #[test]
    fn single_p2_uses_primary_steps_slot() {
        assert_eq!(
            profile_data::runtime_player_index(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P2
            ),
            0
        );
        assert_eq!(
            profile_data::runtime_player_index(
                profile_data::PlayStyle::Double,
                profile_data::PlayerSide::P2
            ),
            0
        );
        assert_eq!(
            profile_data::runtime_player_index(
                profile_data::PlayStyle::Versus,
                profile_data::PlayerSide::P2
            ),
            1
        );
    }

    #[test]
    fn prepared_song_metadata_matches_independent_scans() {
        let mut song = (*song_with_art(None, None)).clone();
        song.simfile_path = PathBuf::from("Songs/Stamina RPG 10/Test/song.ssc");
        song.charts = vec![
            chart_with_difficulty("dance-single", "Hard", "hard", true),
            chart_with_difficulty("dance-single", "Edit", "edit", true),
        ];

        let meta = wheel_song_meta(&song, "dance-single", true, true, SyncPref::Itg);

        assert_eq!(
            meta.has_edit,
            song.charts.iter().any(|chart| {
                chart.chart_type.eq_ignore_ascii_case("dance-single")
                    && chart.difficulty.eq_ignore_ascii_case("edit")
            })
        );
        assert_eq!(meta.is_srpg_event, is_srpg_event_song(&song));
        assert!(meta.is_itl_unlock_pack);
        assert_eq!(meta.sync_pref, SyncPref::Itg);
        for difficulty in STANDARD_DIFFICULTY_NAMES.into_iter().chain(["Edit"]) {
            let scanned = song
                .charts
                .iter()
                .find(|chart| {
                    chart.chart_type.eq_ignore_ascii_case("dance-single")
                        && chart.difficulty.eq_ignore_ascii_case(difficulty)
                })
                .map(|chart| chart.short_hash.as_str());
            let prepared =
                chart_for_difficulty(&song, "dance-single", difficulty, Some(&meta.chart_indices))
                    .map(|chart| chart.short_hash.as_str());
            assert_eq!(prepared, scanned, "difficulty={difficulty}");
        }
    }

    #[test]
    fn wheel_scores_match_itg() {
        let mut selected = (*song_with_art(None, None)).clone();
        let mut selected_easy =
            chart_with_difficulty("dance-single", "Easy", "selected-easy-12", true);
        selected_easy.meter = 12;
        selected.charts = vec![selected_easy];
        let selected = Arc::new(selected);

        let mut neighbor = (*song_with_art(None, None)).clone();
        let mut neighbor_easy =
            chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
        neighbor_easy.meter = 8;
        let mut neighbor_hard =
            chart_with_difficulty("dance-single", "Hard", "neighbor-hard-12", true);
        neighbor_hard.meter = 12;
        neighbor.charts = vec![neighbor_easy, neighbor_hard];
        let neighbor = Arc::new(neighbor);

        let mut no_easy = (*song_with_art(None, None)).clone();
        let mut no_easy_hard =
            chart_with_difficulty("dance-single", "Hard", "no-easy-hard-12", true);
        no_easy_hard.meter = 12;
        no_easy.charts = vec![no_easy_hard];
        let no_easy = Arc::new(no_easy);

        let entries = vec![
            MusicWheelEntry::Song(Arc::clone(&selected)),
            MusicWheelEntry::Song(Arc::clone(&neighbor)),
            MusicWheelEntry::Song(Arc::clone(&no_easy)),
        ];
        let mut cached = deadlib_hash::FxHashMap::default();
        for song in [&selected, &neighbor, &no_easy] {
            cached.insert(
                Arc::as_ptr(song) as usize,
                wheel_song_meta(song, "dance-single", false, false, SyncPref::Itg),
            );
        }
        let slots = runtime_slot_requests(
            &entries,
            0,
            [Some(&selected.charts[0]), Some(&selected.charts[0])],
            [4, 4],
            profile_data::PlayStyle::Single,
            Some(&cached),
            WheelSlotOptions::default(),
        );
        let center = MUSIC_WHEEL_SLOT_COUNT / 2;

        assert!(matches!(
            slots[center + 1],
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes: [Some("neighbor-easy-8"), Some("neighbor-easy-8")],
                ..
            }
        ));
        assert!(matches!(
            slots[center + 2],
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes: [None, None],
                ..
            }
        ));
    }

    #[test]
    fn golf_pars_fall_back_to_a_songs_only_chart_like_the_theme() {
        fn slot_golf_pars(slots: &[MusicWheelSlotRuntimeRequest<'_>], slot: usize) -> [Option<f64>; 2] {
            match slots[slot] {
                MusicWheelSlotRuntimeRequest::Song { golf_pars, .. } => golf_pars,
                _ => panic!("expected a song slot"),
            }
        }

        let pack = std::path::Path::new("songs/Golf Fallback Pack");
        deadsync_chart::golf::replace_pack(
            pack,
            deadsync_chart::golf::GolfPars::parse(
                "[Hole 1]\nPar=7\n[Hole 2]\nPar=3\n[Hole 2:Challenge]\nPar=5\n",
            ),
        );

        let mut selected = (*song_with_art(None, None)).clone();
        selected.simfile_path = pack.join("Selected/selected.ssc");
        selected.charts =
            vec![chart_with_difficulty("dance-single", "Hard", "selected-hard", true)];
        let selected = Arc::new(selected);

        // A hole with a single Challenge chart, like every song in the beta golf packs.
        let mut hole_1 = (*song_with_art(None, None)).clone();
        hole_1.simfile_path = pack.join("Hole 1/hole.ssc");
        hole_1.charts =
            vec![chart_with_difficulty("dance-single", "Challenge", "hole-1-x", true)];
        let hole_1 = Arc::new(hole_1);

        // Two charts: Hard carries the song-wide par, Challenge its own override.
        let mut hole_2 = (*song_with_art(None, None)).clone();
        hole_2.simfile_path = pack.join("Hole 2/hole.ssc");
        hole_2.charts = vec![
            chart_with_difficulty("dance-single", "Hard", "hole-2-h", true),
            chart_with_difficulty("dance-single", "Challenge", "hole-2-x", true),
        ];
        let hole_2 = Arc::new(hole_2);

        let entries = vec![
            MusicWheelEntry::Song(Arc::clone(&selected)),
            MusicWheelEntry::Song(Arc::clone(&hole_1)),
            MusicWheelEntry::Song(Arc::clone(&hole_2)),
        ];
        let center = MUSIC_WHEEL_SLOT_COUNT / 2;

        // Browsing at Hard.
        let hard_slots = |show_golf_pars| {
            runtime_slot_requests(
                &entries,
                0,
                [Some(&selected.charts[0]), Some(&selected.charts[0])],
                [3, 3],
                profile_data::PlayStyle::Single,
                None,
                WheelSlotOptions {
                    show_golf_pars,
                    ..Default::default()
                },
            )
        };
        let hidden = hard_slots(false);
        assert_eq!(slot_golf_pars(&hidden, center + 1), [None; 2]);
        assert_eq!(slot_golf_pars(&hidden, center + 2), [None; 2]);
        let slots = hard_slots(true);
        assert_eq!(
            slot_golf_pars(&slots, center + 1),
            [Some(7.0), Some(7.0)],
            "a single-chart hole shows its par at any difficulty"
        );
        assert_eq!(
            slot_golf_pars(&slots, center + 2),
            [Some(3.0), Some(3.0)],
            "the chart at the current difficulty wins when it exists"
        );

        // Browsing at Beginner, which neither hole has: fall back to the last chart.
        let slots = runtime_slot_requests(
            &entries,
            0,
            [None, None],
            [0, 0],
            profile_data::PlayStyle::Single,
            None,
            WheelSlotOptions {
                show_golf_pars: true,
                ..Default::default()
            },
        );
        assert_eq!(slot_golf_pars(&slots, center + 1), [Some(7.0), Some(7.0)]);
        assert_eq!(
            slot_golf_pars(&slots, center + 2),
            [Some(5.0), Some(5.0)],
            "the last chart's own override applies"
        );
    }

    #[test]
    fn wheel_scores_follow_meter_sort_level() {
        let mut selected = (*song_with_art(None, None)).clone();
        let mut selected_easy =
            chart_with_difficulty("dance-single", "Easy", "selected-easy-12", true);
        selected_easy.meter = 12;
        selected.charts = vec![selected_easy];
        let selected = Arc::new(selected);

        let mut neighbor = (*song_with_art(None, None)).clone();
        let mut neighbor_easy =
            chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
        neighbor_easy.meter = 8;
        let mut neighbor_hard =
            chart_with_difficulty("dance-single", "Hard", "neighbor-hard-12", true);
        neighbor_hard.meter = 12;
        neighbor.charts = vec![neighbor_easy, neighbor_hard];
        let neighbor = Arc::new(neighbor);

        let entries = vec![
            MusicWheelEntry::Song(Arc::clone(&selected)),
            MusicWheelEntry::Song(Arc::clone(&neighbor)),
        ];
        let mut cached = deadlib_hash::FxHashMap::default();
        for song in [&selected, &neighbor] {
            cached.insert(
                Arc::as_ptr(song) as usize,
                wheel_song_meta(song, "dance-single", false, false, SyncPref::Itg),
            );
        }
        let slots = runtime_slot_requests(
            &entries,
            0,
            [Some(&selected.charts[0]), Some(&selected.charts[0])],
            [0, 0],
            profile_data::PlayStyle::Single,
            Some(&cached),
            WheelSlotOptions {
                sort_meter: Some(12),
                ..Default::default()
            },
        );

        assert!(matches!(
            slots[MUSIC_WHEEL_SLOT_COUNT / 2 + 1],
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes: [Some("neighbor-hard-12"), Some("neighbor-hard-12")],
                ..
            }
        ));
    }

    #[test]
    fn wheel_scores_track_sides() {
        let mut selected = (*song_with_art(None, None)).clone();
        let mut selected_easy =
            chart_with_difficulty("dance-single", "Easy", "selected-easy", true);
        selected_easy.meter = 12;
        let mut selected_hard =
            chart_with_difficulty("dance-single", "Hard", "selected-hard", true);
        selected_hard.meter = 12;
        selected.charts = vec![selected_easy, selected_hard];
        let selected = Arc::new(selected);

        let mut neighbor = (*song_with_art(None, None)).clone();
        let mut neighbor_easy =
            chart_with_difficulty("dance-single", "Easy", "neighbor-easy-8", true);
        neighbor_easy.meter = 8;
        let mut neighbor_hard =
            chart_with_difficulty("dance-single", "Hard", "neighbor-hard-10", true);
        neighbor_hard.meter = 10;
        let mut neighbor_challenge =
            chart_with_difficulty("dance-single", "Challenge", "neighbor-challenge-12", true);
        neighbor_challenge.meter = 12;
        neighbor.charts = vec![neighbor_easy, neighbor_hard, neighbor_challenge];
        let neighbor = Arc::new(neighbor);

        let entries = vec![
            MusicWheelEntry::Song(Arc::clone(&selected)),
            MusicWheelEntry::Song(Arc::clone(&neighbor)),
        ];
        let mut cached = deadlib_hash::FxHashMap::default();
        cached.insert(
            Arc::as_ptr(&neighbor) as usize,
            wheel_song_meta(&neighbor, "dance-single", false, false, SyncPref::Itg),
        );
        let slots = runtime_slot_requests(
            &entries,
            0,
            [Some(&selected.charts[0]), Some(&selected.charts[1])],
            [2, 2],
            profile_data::PlayStyle::Versus,
            Some(&cached),
            WheelSlotOptions::default(),
        );

        assert!(matches!(
            slots[MUSIC_WHEEL_SLOT_COUNT / 2 + 1],
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes: [Some("neighbor-easy-8"), Some("neighbor-hard-10")],
                ..
            }
        ));
    }

    #[test]
    fn runtime_slot_requests_keep_fixed_wheel_alignment() {
        let song = song_with_art(None, None);
        let entries = vec![
            MusicWheelEntry::PackHeader {
                name: Arc::from("Before"),
                original_index: 0,
                banner_path: None,
                song_count: 1,
                pack_key: Some(Arc::from("Before")),
                parent_series: None,
            },
            MusicWheelEntry::Song(song.clone()),
            MusicWheelEntry::PackHeader {
                name: Arc::from("After"),
                original_index: 1,
                banner_path: None,
                song_count: 1,
                pack_key: Some(Arc::from("After")),
                parent_series: None,
            },
        ];
        let slots = runtime_slot_requests(
            &entries,
            1,
            [None, None],
            [0, 0],
            profile_data::PlayStyle::Single,
            None,
            WheelSlotOptions::default(),
        );

        assert_eq!(slots.len(), MUSIC_WHEEL_SLOT_COUNT);
        let center = MUSIC_WHEEL_SLOT_COUNT / 2;
        assert!(matches!(
            slots[center],
            MusicWheelSlotRuntimeRequest::Song {
                song: prepared,
                chart_hashes: [None, None],
                ..
            } if Arc::ptr_eq(prepared, &song)
        ));
        assert!(matches!(
            slots[center - 1],
            MusicWheelSlotRuntimeRequest::Pack {
                key: Some("Before")
            }
        ));
        assert!(matches!(
            slots[center + 1],
            MusicWheelSlotRuntimeRequest::Pack { key: Some("After") }
        ));
    }

    #[test]
    fn runtime_slot_requests_identify_series_headers() {
        let entries = [MusicWheelEntry::PackHeader {
            name: Arc::from("ITG Series"),
            original_index: 0,
            banner_path: None,
            song_count: 3,
            pack_key: None,
            parent_series: Some(Arc::from("ITG Series")),
        }];

        let slots = runtime_slot_requests(
            &entries,
            0,
            [None, None],
            [0, 0],
            profile_data::PlayStyle::Single,
            None,
            WheelSlotOptions::default(),
        );

        assert!(matches!(
            slots[MUSIC_WHEEL_SLOT_COUNT / 2],
            MusicWheelSlotRuntimeRequest::Series { key: "ITG Series" }
        ));
    }

    #[test]
    fn wheel_fetches_only_requested_event_data() {
        use SelectMusicItlRankMode as Rank;
        use SelectMusicWheelScoreMode as Mode;
        assert_eq!(
            itl_fetch_flags(true, Rank::None, Mode::Events, false, true),
            (false, true, false)
        );
        assert_eq!(
            itl_fetch_flags(true, Rank::None, Mode::Events, true, false),
            (false, false, true)
        );
        assert_eq!(
            itl_fetch_flags(true, Rank::None, Mode::None, true, false),
            (false, false, false)
        );
        assert_eq!(
            itl_fetch_flags(true, Rank::Overall, Mode::None, false, true),
            (false, true, false)
        );
        assert_eq!(
            itl_fetch_flags(true, Rank::Chart, Mode::None, false, true),
            (true, false, false)
        );
        assert_eq!(
            itl_fetch_flags(true, Rank::None, Mode::All, false, false),
            (false, false, false)
        );
        assert_eq!(
            itl_fetch_flags(false, Rank::Chart, Mode::All, false, true),
            (false, false, false)
        );
    }

    #[test]
    fn srpg_rate_color_matches_zmod_ramp() {
        assert_eq!(
            srpg_rate_color(100, profile_data::PlayerSide::P1),
            [1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(
            srpg_rate_color(150, profile_data::PlayerSide::P1),
            [1.0, 0.0, 0.0, 1.0]
        );
        assert_eq!(
            srpg_rate_color(150, profile_data::PlayerSide::P2),
            [0.0, 0.0, 1.0, 1.0]
        );
    }

    #[test]
    fn itl_rank_color_matches_arrow_cloud_single_thresholds() {
        assert_eq!(itl_rank_color(10, false), color::JUDGMENT_RGBA[0]);
        assert_eq!(itl_rank_color(11, false), color::JUDGMENT_RGBA[1]);
        assert_eq!(itl_rank_color(25, false), color::JUDGMENT_RGBA[1]);
        assert_eq!(itl_rank_color(26, false), color::JUDGMENT_RGBA[2]);
        assert_eq!(itl_rank_color(50, false), color::JUDGMENT_RGBA[2]);
        assert_eq!(itl_rank_color(51, false), color::JUDGMENT_RGBA[3]);
        assert_eq!(itl_rank_color(75, false), color::JUDGMENT_RGBA[3]);
        assert_eq!(itl_rank_color(76, false), color::JUDGMENT_RGBA[4]);
        assert_eq!(itl_rank_color(85, false), color::JUDGMENT_RGBA[4]);
        assert_eq!(itl_rank_color(86, false), color::JUDGMENT_RGBA[5]);
    }

    #[test]
    fn itl_rank_color_matches_arrow_cloud_double_thresholds() {
        assert_eq!(itl_rank_color(5, true), color::JUDGMENT_RGBA[0]);
        assert_eq!(itl_rank_color(6, true), color::JUDGMENT_RGBA[1]);
        assert_eq!(itl_rank_color(20, true), color::JUDGMENT_RGBA[1]);
        assert_eq!(itl_rank_color(21, true), color::JUDGMENT_RGBA[2]);
        assert_eq!(itl_rank_color(40, true), color::JUDGMENT_RGBA[2]);
        assert_eq!(itl_rank_color(41, true), color::JUDGMENT_RGBA[3]);
        assert_eq!(itl_rank_color(50, true), color::JUDGMENT_RGBA[3]);
        assert_eq!(itl_rank_color(51, true), color::JUDGMENT_RGBA[4]);
        assert_eq!(itl_rank_color(55, true), color::JUDGMENT_RGBA[4]);
        assert_eq!(itl_rank_color(56, true), color::JUDGMENT_RGBA[5]);
    }

    #[test]
    fn song_select_bg_banner_mode_prefers_banner() {
        let song = song_with_art(Some("banner.png"), Some("background.png"));
        let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Banner).unwrap();
        assert_eq!(path.as_path(), PathBuf::from("banner.png").as_path());
    }

    #[test]
    fn song_select_bg_bg_mode_prefers_background() {
        let song = song_with_art(Some("banner.png"), Some("background.png"));
        let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Bg).unwrap();
        assert_eq!(path.as_path(), PathBuf::from("background.png").as_path());
    }

    #[test]
    fn song_select_bg_modes_fall_back_to_available_art() {
        let song = song_with_art(Some("banner.png"), None);
        let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Bg).unwrap();
        assert_eq!(path.as_path(), PathBuf::from("banner.png").as_path());

        let song = song_with_art(None, Some("background.png"));
        let path = song_select_bg_path(&song, SelectMusicSongSelectBgMode::Banner).unwrap();
        assert_eq!(path.as_path(), PathBuf::from("background.png").as_path());
    }

    #[test]
    fn wheel_bg_layout_changes_only_at_visible_sources() {
        let base = wheel_bg_layout(7, 20, 3, 0.0, SelectMusicSongSelectBgMode::Banner);
        assert_eq!(
            base,
            wheel_bg_layout(7, 20, 3, 0.25, SelectMusicSongSelectBgMode::Banner)
        );
        assert_ne!(
            base,
            wheel_bg_layout(7, 20, 3, 0.5, SelectMusicSongSelectBgMode::Banner)
        );
        assert_ne!(
            base,
            wheel_bg_layout(7, 20, 4, 0.0, SelectMusicSongSelectBgMode::Banner)
        );
        assert_ne!(
            base,
            wheel_bg_layout(8, 20, 3, 0.0, SelectMusicSongSelectBgMode::Banner)
        );
        assert_ne!(
            base,
            wheel_bg_layout(7, 20, 3, 0.0, SelectMusicSongSelectBgMode::Bg)
        );
    }

    #[test]
    fn visible_song_select_bg_paths_includes_pack_and_song_art_once() {
        let entries = vec![
            MusicWheelEntry::PackHeader {
                name: Arc::from("Pack"),
                original_index: 0,
                banner_path: Some(Arc::from(PathBuf::from("pack.png"))),
                song_count: 1,
                pack_key: Some(Arc::from("Pack")),
                parent_series: None,
            },
            MusicWheelEntry::Song(song_with_art(Some("song.png"), Some("background.png"))),
        ];

        let paths =
            visible_song_select_bg_paths(&entries, 1, 0.0, SelectMusicSongSelectBgMode::Banner);

        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&PathBuf::from("pack.png")));
        assert!(paths.contains(&PathBuf::from("song.png")));
        assert!(visible_song_select_bg_paths_match(
            &entries,
            1,
            0.0,
            SelectMusicSongSelectBgMode::Banner,
            &paths,
        ));

        let mut changed = paths;
        changed[0] = PathBuf::from("different.png");
        assert!(!visible_song_select_bg_paths_match(
            &entries,
            1,
            0.0,
            SelectMusicSongSelectBgMode::Banner,
            &changed,
        ));
        assert!(visible_song_select_bg_paths_match(
            &entries,
            1,
            0.0,
            SelectMusicSongSelectBgMode::Off,
            &[],
        ));
    }
}
