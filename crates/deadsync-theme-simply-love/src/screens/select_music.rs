use crate::act;
use crate::fonts::machine_font_key;
use crate::i18n;
use crate::i18n::{tr, tr_fmt};
use deadlib_assets::AssetView;
pub use deadsync_gameplay::music_wheel::MusicWheelEntry;
use deadsync_gameplay::music_wheel::{RandomSongPool, WheelRandomAction, wheel_entry_index};
use deadsync_config::null_or_die::GraphOrigin;
use deadsync_config::theme::{
    BreakdownStyle, NewPackMode, SelectMusicPatternInfoMode, SelectMusicSeriesSource,
    SelectMusicSort, SyncGraphMode,
};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_theme::FontRole;
use deadsync_theme::select_music::{
    SELECT_MUSIC_DIFFICULTY_ROWS, SELECT_MUSIC_WHEEL_ROWS, SelectMusicDifficultyRow,
    SelectMusicPlayerView, SelectMusicPrompt, SelectMusicSongView, SelectMusicView,
    SelectMusicWheelAction, SelectMusicWheelRow,
};
use deadsync_theme::views::ScoreboxSideView;
use null_or_die::GraphOrientation;

use crate::color;
use crate::rgba_const;
use crate::screens::components::{
    select_music::{
        lobby_overlay, music_wheel, request_chip, screen_bars, select_music_menu, select_pane,
        step_artist_bar,
    },
    shared::{
        banner as shared_banner, gs_scorebox, heart_rate, lobby_hud, mode_pads,
        panel::{Moving, Panel, PanelScreen, address},
        profile_boxes, test_input, timers, transitions, visual_style_bg,
    },
};
use crate::screens::pad_config;
use crate::screens::{DensityGraphSlot, DensityGraphSource, Screen, input as screen_input};
use crate::views::{
    MUSIC_WHEEL_SLOT_COUNT, MusicWheelRankSource, MusicWheelRuntimeRequest, MusicWheelRuntimeView,
    MusicWheelSideRuntimeRequest, MusicWheelSlotRuntimeRequest, ProfilePickerView,
    SelectMusicDownloadView, SelectMusicHistorySideView, SelectMusicHistoryView,
    SelectMusicInitView, SelectMusicLastPlayedView, SelectMusicLeaderboardRequest,
    SelectMusicPadProfileView, SelectMusicPlaylistView, SelectMusicPolicyView,
    SelectMusicProfileView, SelectMusicRuntimeView, SelectMusicScoreboxRequest,
    SelectMusicSessionView,
};
use crate::{SimplyLoveEffect as ThemeEffect, SimplyLoveInputResult as ThemeInputResult};
use deadlib_platform::input::{KeyCode, PadDir, PadEvent, RawKeyboardEvent};
use deadlib_present::actors::{Actor, SizeSpec, SpriteSource};
use deadlib_present::cache::{
    SharedStrCache, TextCache, cached_shared_str, cached_text, shared_str_cache_with_capacity,
    text_cache_with_capacity,
};
use deadlib_present::font;
use deadlib_present::space::{
    current_window_px, is_wide, screen_center_x, screen_center_y, screen_height, screen_width,
    widescale,
};
use deadlib_render_core::{BlendMode, MeshVertex, SamplerDesc, SamplerFilter};
use deadsync_assets::progress::{ContentReloadEvent, ContentReloadPhase};
use deadsync_chart::song::{chart_ix_for_steps_index, format_display_bpm_range};
use deadsync_chart::{
    ChartData, ChartDisplayBpm, STANDARD_DIFFICULTY_COUNT, STANDARD_DIFFICULTY_NAMES, SongData,
    SongPack,
};
use deadsync_config::theme::GameFlag;
use deadsync_core::input::InputSource;
use deadsync_gameplay::song_launch::{
    SongLaunchPrompt, SongLaunchRequest, SongSelection, synchronize_song_charts,
};
use deadsync_input::{InputEvent, Keymap, VirtualAction, with_keymap};
use deadsync_online::lobbies as lobby_data;
use deadsync_online::lobby_selection::{self, LocalSongSelection, RemoteSelectionOutcome};
use deadsync_online::lobby_wait::{LobbyWaitReason, LocalLobbyPlayers, SelectMusicLobbySession};
use deadsync_profile as profile_data;
use deadsync_profile::favorites_view::ascii_case_insensitive_cmp;
use deadsync_profile::pad_config_sync::{AppliedPadConfig, PadConfigIntent};
use deadsync_profile_gameplay::gameplay_play_style_from_profile;
use deadsync_profile_gameplay::stage_charts::{SelectMusicJoinContext, select_music_join_charts};
use deadsync_score as score_data;
use deadsync_simfile::bpm::{BpmTimeline, beat_at_sec_from_bpms, sec_at_beat_from_bpms};
use deadsync_simfile::playlist::{PlaylistSongLookup, song_pack_and_dir_name};
use deadsync_simfile::song_sort::{
    GroupedSongs, SongSortGroup, alpha_group_char, artist_grouped_songs, bpm_grouped_songs,
    genre_grouped_songs, length_grouped_songs, meter_grouped_songs, song_title_cmp,
    song_title_sort_key, title_grouped_songs,
};
use deadsync_simfile::sync_offset::SongOffsetSyncChange;
use deadsync_theme::views::{AudioPlaybackView, SmxAssignmentPadView, SmxAssignmentView};
use deadsync_theme::{AudioCut, AudioRequest};
use deadlib_log::{debug, warn};
use deadlib_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread::LocalKey;
use std::time::{Duration, Instant};

#[path = "select_music/pack_sync.rs"]
mod pack_sync;
#[path = "select_music/playlists.rs"]
mod playlists;
#[path = "select_music/requests.rs"]
mod requests;
use playlists::{
    PlaylistCacheEntry, build_playlist_library, build_playlist_song_lookup, lobby_song_path,
};
#[cfg(test)]
use playlists::build_playlist_entries_from_text;
#[path = "select_music/sync_graph.rs"]
mod sync_graph;
use sync_graph::{
    SYNC_HEAT_ALPHA, SyncGraphCols, build_sync_heat_image, sync_graph_cols, update_sync_curve_mesh,
};

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.5;
const TRANSITION_OUT_DURATION: f32 = 0.3;
const RELOAD_BAR_H: f32 = 30.0;
const SYNC_OVERLAY_Z: i16 = 1495;
const SYNC_HEAT_TEXTURE_KEY: &str = "__generated/sync-overlay-heat";
const SYNC_READY_TEXT_ZOOM: f32 = 0.95;
static NEXT_WHEEL_CONTENT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[inline(always)]
fn next_wheel_content_generation() -> u64 {
    NEXT_WHEEL_CONTENT_GENERATION.fetch_add(1, Ordering::Relaxed)
}
const SYNC_READY_LINE_STEP: f32 = 24.0 * SYNC_READY_TEXT_ZOOM;
const SYNC_BEAT_MARKER_INSET: f32 = 7.0;
const SYNC_ADJUST_STEP_SECONDS: f32 = 0.001;
// Sync Song overlay only: per-tap step is 1 ms. Holding LEFT/RIGHT keeps
// stepping by exactly 1 ms (unit-aligned with the displayed value) and ramps
// up by *firing more often* — see `sync_song_hold_tick_interval`. Tier
// cadences are chosen to match the effective ms/sec of the previous
// 0.01 ms × 30 Hz ramp (0.3 / 3 / 15 / 30 / 60 ms/sec), so a held key feels
// the same as before despite the coarser per-tick granularity.
const SYNC_SONG_TAP_STEP_SECONDS: f32 = 0.001;
const SYNC_SONG_HOLD_INITIAL_DELAY: Duration = Duration::from_millis(250);
const SYNC_SONG_HOLD_SFX_INTERVAL: Duration = Duration::from_millis(75);

// Beat rate is suppressed for the first ~half second of analysis so the
// computed value isn't dominated by warm-up noise.
const SYNC_BEAT_RATE_MIN_ELAPSED_SECS: f32 = 0.5;

// SELECT (or START) toggles between Edit mode (LEFT/RIGHT nudge) and Confirm
// mode (3-button row: Confirm, Edit Sync, Discard) so 3-key arcade users
// (LEFT/RIGHT/SELECT only) can both confirm and discard without other inputs.

// Simply Love BGAnimations/ScreenSelectMusic overlay/PerPlayer/StepArtist.lua
// Cycles through AuthorCredit, Description, ChartName every 2 seconds.
const STEP_ARTIST_CYCLE_SECONDS: f32 = 2.0;

// Simply Love BGAnimations/ScreenSelectMusic background.lua white flash overlay.
const SL_BG_FLASH_SLEEP_SECONDS: f32 = 0.6;
const SL_BG_FLASH_FADE_SECONDS: f32 = 0.5;
const SL_BG_FLASH_TOTAL_SECONDS: f32 = SL_BG_FLASH_SLEEP_SECONDS + SL_BG_FLASH_FADE_SECONDS;

// Simply Love BGAnimations/ScreenSelectMusic overlay/MusicWheelAnimation.lua
const SL_WHEEL_CASCADE_NUM_VISIBLE_ITEMS: usize = 15;
const SL_WHEEL_CASCADE_ITEM_COUNT: usize = SL_WHEEL_CASCADE_NUM_VISIBLE_ITEMS - 2;
const SL_WHEEL_CASCADE_DELAY_STEP_SECONDS: f32 = 0.05;
const SL_WHEEL_CASCADE_REVEAL_SECONDS: f32 = 0.1;
const SL_WHEEL_CASCADE_TOTAL_SECONDS: f32 = SL_WHEEL_CASCADE_ITEM_COUNT as f32
    * SL_WHEEL_CASCADE_DELAY_STEP_SECONDS
    + SL_WHEEL_CASCADE_REVEAL_SECONDS;
const SL_WHEEL_CASCADE_FINAL_ALPHA: f32 = 0.25;
const SL_WHEEL_CASCADE_ROW_Y_UPPER: f32 = 9.0;
const SL_WHEEL_CASCADE_ROW_Y_LOWER: f32 = 25.0;
const SL_WHEEL_CASCADE_Z: i16 = 63;

// Simply Love ScreenSelectMusic out.lua "Entering Options..." timings.
const ENTERING_OPTIONS_FADE_OUT_SECONDS: f32 = 0.125;
const ENTERING_OPTIONS_HIBERNATE_SECONDS: f32 = 0.1;
const ENTERING_OPTIONS_FADE_IN_SECONDS: f32 = 0.125;
const ENTERING_OPTIONS_HOLD_SECONDS: f32 = 1.0;

// Simply Love BGAnimations/ScreenSelectMusic overlay/EscapeFromEventMode.lua prompt.
const SL_EXIT_PROMPT_BG_ALPHA: f32 = 0.925;
const SL_EXIT_PROMPT_CHOICE_Y: f32 = 250.0;
const SL_EXIT_PROMPT_CHOICE_X_OFFSET: f32 = 100.0;
const SL_EXIT_PROMPT_PROMPT_Y_OFFSET: f32 = -70.0;
const SL_EXIT_PROMPT_PROMPT_ZOOM: f32 = 1.3;
const SL_EXIT_PROMPT_LABEL_ZOOM: f32 = 1.1;
const SL_EXIT_PROMPT_INFO_ZOOM: f32 = 0.825;
const SL_EXIT_PROMPT_INFO_Y_OFFSET: f32 = 30.0;
const SL_EXIT_PROMPT_ACTIVE_ZOOM: f32 = 1.1;
const SL_EXIT_PROMPT_INACTIVE_ZOOM: f32 = 0.5;
const SONG_DELETE_PROMPT_Z: i16 = 1600;
const SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS: f32 = 0.1;
const SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS: f32 = 0.0;
const SL_EXIT_PROMPT_CHOICES_FADE_SECONDS: f32 = 0.15;

// --- THEME LAYOUT CONSTANTS ---
const BANNER_NATIVE_WIDTH: f32 = 418.0;
const BANNER_NATIVE_HEIGHT: f32 = 164.0;
const CDTITLE_SPIN_SECONDS: f32 = 0.5;
const CDTITLE_FRAME_DELAY_SECONDS: f32 = 0.1;
const CDTITLE_ZOOM_BASE: f32 = 22.0;
const CDTITLE_RATIO_MIN: f32 = 2.5;
const CDTITLE_OFFSET_X: f32 = (BANNER_NATIVE_WIDTH - 30.0) * 0.5;
const CDTITLE_OFFSET_Y: f32 = (BANNER_NATIVE_HEIGHT - 30.0) * 0.5;
rgba_const!(UI_BOX_BG_COLOR, "#1E282F");

// --- Timing & Logic Constants ---
// ITGmania WheelBase::Move() uses `m_TimeBeforeMovingBegins = 1/4.0f` before auto-scrolling.
const NAV_INITIAL_HOLD_DELAY: Duration = Duration::from_millis(250);
// ScreenSelectMusic inherits Screen's default menu repeat timing via InputFilter:
// 0.375s before repeating, then 8 repeats/sec.
const OVERLAY_NAV_INITIAL_HOLD_DELAY: Duration = screen_input::OVERLAY_NAV_INITIAL_HOLD_DELAY;
const OVERLAY_NAV_REPEAT_SCROLL_INTERVAL: Duration = screen_input::OVERLAY_NAV_REPEAT_INTERVAL;
const SRPG_TAB_SCROLL_DIVISOR: u32 = 4;
const DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(300);
// Simply Love [ScreenSelectMusic] CodeTogglePatternInfo="Select,Select".
// ITGmania InputQueueCode gives a two-press code (presses - 1) * 0.6s.
const TOGGLE_PATTERN_INFO_CODE_WINDOW: Duration = Duration::from_millis(600);
// ITGmania InputQueue: g_fSimultaneousThreshold = 0.05f.
const CHORD_SIMULTANEOUS_WINDOW: Duration = Duration::from_millis(50);
const PREVIEW_DELAY_SECONDS: f32 = 0.25;
const PREVIEW_FADE_OUT_SECONDS: f64 = 1.5;
const DEFAULT_PREVIEW_LENGTH: f64 = 12.0;
const SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES: usize = 13;

const MUSIC_WHEEL_SWITCH_SECONDS: f32 = 0.10;
const MUSIC_WHEEL_SETTLE_MIN_SPEED: f32 = 0.2;
// ITGmania PrefsManager default: MusicWheelSwitchSpeed=15.
const MUSIC_WHEEL_HOLD_SPIN_SPEED_DEFAULT: f32 = 15.0;
// WheelBase caps sustained high-speed scrolling clicks at 15 Hz.
const MUSIC_WHEEL_MAX_SOUND_SPEED: f32 = 15.0;
const MUSIC_WHEEL_SOUND_INTERVAL: Duration = Duration::from_nanos(66_666_667);
// ITGmania WheelBase::MoveSpecific(): if |offset| < 0.25 then one more move for spin-down.
const MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD: f32 = 0.25;

#[derive(Clone, Copy)]
enum WheelChangeSound {
    /// An individual input press, even if it wraps back to the same item.
    Immediate,
    /// Continuous held navigation; use a per-item click below 15 items/sec.
    Automatic,
    /// Undoing a chord step or finishing held-scroll spin-down.
    Silent,
}

const CHORD_UP: u8 = 1 << 0;
const CHORD_DOWN: u8 = 1 << 1;
const MENU_CHORD_LEFT: u8 = 1 << 0;
const MENU_CHORD_RIGHT: u8 = 1 << 1;
// Simply Love [ScreenSelectMusic] CodeEscapeFromEventMode:
// "MenuLeft,MenuLeft,MenuRight,MenuRight,MenuLeft,MenuLeft,MenuRight,MenuRight".
// ITGmania InputQueueCode allows `(presses - 1) * 0.6s` for multi-press codes.
const EXIT_CODE_TIMEOUT: Duration = Duration::from_millis(4200);

// Simply Love [ScreenSelectMusic] [MusicWheel]: RecentSongsToShow=30.
const RECENT_SONGS_TO_SHOW: usize = 30;
const POPULAR_SONGS_TO_SHOW: usize = 50;
const AUTO_STAMINA_MIN_METER: u32 = 11;
const AUTO_STAMINA_MIN_STREAM_PERCENT: f32 = 10.0;
const AUTO_STAMINA_MAX_CROSSOVERS: u32 = 9;
const AUTO_STAMINA_MAX_SIDESWITCHES: u32 = 9;
const NUM_STANDARD_DIFFICULTIES: usize = STANDARD_DIFFICULTY_COUNT;
const TEXT_CACHE_LIMIT: usize = 8192;

/// One-entry front caches for stable Select Music info text.
///
/// The game thread owns these thread-local cells without synchronization. Each
/// lives for the thread/session, holds exactly one shared string, and warms on
/// first use. A miss probes the existing bounded hash cache and replaces the
/// prior entry without scanning or pruning; replaced strings drop on the game
/// thread. Worst-case work is one key comparison, one bounded-cache probe, and
/// formatting on a double miss.
type BpmTextKey = (u64, u64, u32);
type LastTextCell<K> = RefCell<Option<(K, Arc<str>)>>;

thread_local! {
    static PADDED_TIME_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(2048));
    static CHART_LENGTH_CACHE: RefCell<TextCache<i32>> = RefCell::new(text_cache_with_capacity(2048));
    static BPM_TEXT_CACHE: RefCell<TextCache<BpmTextKey>> = RefCell::new(text_cache_with_capacity(2048));
    static PADDED_TIME_LAST: LastTextCell<u32> = const { RefCell::new(None) };
    static CHART_LENGTH_LAST: LastTextCell<i32> = const { RefCell::new(None) };
    static BPM_TEXT_LAST: LastTextCell<BpmTextKey> = const { RefCell::new(None) };
    static UINT_TEXT_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(4096));
    static MUSIC_RATE_FMT_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(256));
    static MUSIC_RATE_BANNER_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(128));
    static CHART_INFO_CACHE: RefCell<TextCache<(u8, u32, u64, u64)>> = RefCell::new(text_cache_with_capacity(512));
    static STAMINA_MONO_CACHE: RefCell<TextCache<u64>> = RefCell::new(text_cache_with_capacity(512));
    static STAMINA_CANDLES_CACHE: RefCell<TextCache<u64>> = RefCell::new(text_cache_with_capacity(512));
    static STREAM_TOTAL_CACHE: RefCell<TextCache<(u32, u32)>> = RefCell::new(text_cache_with_capacity(512));
    static TECH_STREAM_CACHE: RefCell<TextCache<(u32, usize, u32)>> = RefCell::new(text_cache_with_capacity(512));
    static TOTAL_LABEL_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(512));
    static STR_REF_CACHE: RefCell<SharedStrCache> =
        RefCell::new(shared_str_cache_with_capacity(4096));
}

fn cached_last_text<K: Copy + Eq>(
    last: &'static LocalKey<LastTextCell<K>>,
    key: K,
    load: impl FnOnce() -> Arc<str>,
) -> Arc<str> {
    if let Some(text) = last.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(cached_key, _)| *cached_key == key)
            .map(|(_, text)| Arc::clone(text))
    }) {
        return text;
    }
    let text = load();
    last.with(|last| *last.borrow_mut() = Some((key, Arc::clone(&text))));
    text
}

#[inline(always)]
fn music_wheel_hold_spin_speed(configured: u8) -> f32 {
    if configured == 0 {
        MUSIC_WHEEL_HOLD_SPIN_SPEED_DEFAULT
    } else {
        f32::from(configured.max(1))
    }
}

#[inline(always)]
fn cached_u32_text(value: u32) -> Arc<str> {
    cached_text(&UINT_TEXT_CACHE, value, TEXT_CACHE_LIMIT, || {
        value.to_string()
    })
}

#[inline(always)]
fn cached_total_label_text(total: u32) -> Arc<str> {
    cached_text(&TOTAL_LABEL_CACHE, total, TEXT_CACHE_LIMIT, || {
        format!("{} {}", total, tr("SelectMusic", "TotalLabel"))
    })
}

#[inline(always)]
fn cached_str_ref(text: &str) -> Arc<str> {
    cached_shared_str(&STR_REF_CACHE, text, TEXT_CACHE_LIMIT)
}

#[inline(always)]
fn chart_matrix_rating_text(meter: u32, matrix_rating_rounded: f64) -> String {
    if meter >= 11 && matrix_rating_rounded > 0.0 {
        tr_fmt(
            "SelectMusic",
            "MrValue",
            &[("value", &format!("{matrix_rating_rounded:.2}"))],
        )
        .to_string()
    } else {
        tr("SelectMusic", "MrNotAvailable").to_string()
    }
}

#[inline(always)]
fn cached_chart_info_text(
    show_peak_nps: bool,
    show_effective_bpm: bool,
    show_matrix_rating: bool,
    meter: u32,
    peak_nps: f64,
    matrix_rating: f64,
) -> Arc<str> {
    let peak_nps = if peak_nps.is_finite() {
        peak_nps.max(0.0)
    } else {
        0.0
    };
    let matrix_rating = if matrix_rating.is_finite() {
        matrix_rating.max(0.0)
    } else {
        0.0
    };
    let mut mask = u8::from(show_peak_nps)
        | (u8::from(show_effective_bpm) << 1)
        | (u8::from(show_matrix_rating) << 2);
    if mask == 0 {
        mask = 1;
    }
    let effective_bpm = peak_nps * 15.0;
    let matrix_rating_rounded = (matrix_rating * 100.0).round() / 100.0;
    cached_text(
        &CHART_INFO_CACHE,
        (mask, meter, peak_nps.to_bits(), matrix_rating.to_bits()),
        TEXT_CACHE_LIMIT,
        || match mask {
            0b001 => tr_fmt(
                "SelectMusic",
                "PeakNpsOnly",
                &[("peak_nps", &format!("{peak_nps:.1}"))],
            )
            .to_string(),
            0b010 => tr_fmt(
                "SelectMusic",
                "PeakEbpmOnly",
                &[("effective_bpm", &format!("{effective_bpm:.0}"))],
            )
            .to_string(),
            0b011 => tr_fmt(
                "SelectMusic",
                "PnpsAndEbpm",
                &[
                    ("peak_nps", &format!("{peak_nps:.1}")),
                    ("effective_bpm", &format!("{effective_bpm:.0}")),
                ],
            )
            .to_string(),
            0b100 => chart_matrix_rating_text(meter, matrix_rating_rounded),
            0b101 => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "PnpsAndMr",
                    &[
                        ("peak_nps", &format!("{peak_nps:.1}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
            0b110 => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "EbpmAndMr",
                    &[
                        ("effective_bpm", &format!("{effective_bpm:.0}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
            _ => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "PnpsEbpmAndMr",
                    &[
                        ("peak_nps", &format!("{peak_nps:.1}")),
                        ("effective_bpm", &format!("{effective_bpm:.0}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
        },
    )
}

#[inline(always)]
fn cached_stamina_mono_text(percent: f64) -> Arc<str> {
    let percent = if percent.is_finite() { percent } else { 0.0 };
    cached_text(
        &STAMINA_MONO_CACHE,
        percent.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            tr_fmt(
                "SelectMusic",
                "StaminaMono",
                &[("percent", &format!("{percent:.1}"))],
            )
            .to_string()
        },
    )
}

#[inline(always)]
fn cached_stamina_candles_text(percent: f64) -> Arc<str> {
    let percent = if percent.is_finite() { percent } else { 0.0 };
    cached_text(
        &STAMINA_CANDLES_CACHE,
        percent.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            tr_fmt(
                "SelectMusic",
                "StaminaCandles",
                &[("percent", &format!("{percent:.1}"))],
            )
            .to_string()
        },
    )
}

#[inline(always)]
fn cached_stream_total_text(total_streams: u32, stream_percent: f32) -> Arc<str> {
    let stream_percent = if stream_percent.is_finite() {
        stream_percent
    } else {
        0.0
    };
    cached_text(
        &STREAM_TOTAL_CACHE,
        (total_streams, stream_percent.to_bits()),
        TEXT_CACHE_LIMIT,
        || format!("{total_streams} ({stream_percent:.1}%)"),
    )
}

#[inline(always)]
fn cached_tech_stream_text(
    total_streams: u32,
    total_measures: usize,
    stream_percent: f32,
) -> Arc<str> {
    let stream_percent = if stream_percent.is_finite() {
        stream_percent
    } else {
        0.0
    };
    cached_text(
        &TECH_STREAM_CACHE,
        (total_streams, total_measures, stream_percent.to_bits()),
        TEXT_CACHE_LIMIT,
        || format!("{total_streams}/{total_measures} ({stream_percent:.1}%)"),
    )
}

#[inline(always)]
fn chart_stream_percent(chart: &ChartData) -> f32 {
    if chart.total_measures == 0 {
        return 0.0;
    }
    (chart.total_streams as f32 / chart.total_measures as f32) * 100.0
}

#[inline(always)]
fn chart_is_stamina_like(chart: &ChartData) -> bool {
    chart.meter >= AUTO_STAMINA_MIN_METER
        && chart_stream_percent(chart) >= AUTO_STAMINA_MIN_STREAM_PERCENT
        && chart.tech_counts.crossovers <= AUTO_STAMINA_MAX_CROSSOVERS
        && chart.tech_counts.sideswitches <= AUTO_STAMINA_MAX_SIDESWITCHES
}

#[inline(always)]
fn show_stamina_panel(mode: SelectMusicPatternInfoMode, chart: Option<&ChartData>) -> bool {
    match mode {
        SelectMusicPatternInfoMode::Tech => false,
        SelectMusicPatternInfoMode::Stamina => true,
        SelectMusicPatternInfoMode::Auto => chart.is_some_and(chart_is_stamina_like),
    }
}

#[inline(always)]
const fn chord_bit(dir: PadDir) -> u8 {
    match dir {
        PadDir::Up => CHORD_UP,
        PadDir::Down => CHORD_DOWN,
        _ => 0,
    }
}

#[inline(always)]
fn chord_times_are_simultaneous(a: Option<Instant>, b: Option<Instant>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            if a >= b {
                a.duration_since(b) <= CHORD_SIMULTANEOUS_WINDOW
            } else {
                b.duration_since(a) <= CHORD_SIMULTANEOUS_WINDOW
            }
        }
        _ => false,
    }
}

// --- Preview helpers ---
fn sec_at_beat(song: &SongData, target_beat: f64) -> f64 {
    if !target_beat.is_finite() || target_beat <= 0.0 {
        return 0.0;
    }
    sec_at_beat_from_bpms(&song.normalized_bpms, target_beat)
}

fn beat_at_sec(song: &SongData, target_sec: f64) -> f64 {
    if !target_sec.is_finite() || target_sec <= 0.0 {
        return 0.0;
    }
    beat_at_sec_from_bpms(&song.normalized_bpms, target_sec)
}

#[inline(always)]
fn preview_song_sec(state: &State) -> Option<f64> {
    state.currently_playing_preview_start_sec?;
    state.currently_playing_preview_length_sec?;
    let music_sec = state.audio_playback.music_position_seconds;
    if !music_sec.is_finite() {
        return None;
    }
    Some(music_sec)
}

#[inline(always)]
fn preview_marker(
    displayed: Option<&DisplayedChart>,
    preview_sec: Option<f64>,
    graph_w: f32,
) -> Option<PreviewMarker> {
    let displayed = displayed?;
    let preview_sec = preview_sec?;
    let chart = displayed.song.charts.get(displayed.chart_ix)?;
    if graph_w <= 0.0 || !preview_sec.is_finite() {
        return None;
    }
    let first_second = chart.first_second;
    let last_second = displayed
        .song
        .precise_last_second()
        .max(first_second + 0.001);
    let (window_w_px, _) = current_window_px();
    let px_per_unit = window_w_px as f32 / screen_width().max(1.0);
    let width = if px_per_unit.is_finite() && px_per_unit > 0.0 {
        3.0 / px_per_unit
    } else {
        3.0
    };
    let max_x = (graph_w - width).max(0.0);
    let x = (((preview_sec as f32 - first_second) / (last_second - first_second)).clamp(0.0, 1.0)
        * max_x)
        .clamp(0.0, max_x);
    Some(PreviewMarker { x, width })
}

#[derive(Clone, Copy, Debug)]
struct PreviewMarker {
    x: f32,
    width: f32,
}

#[inline(always)]
fn sl_selection_anim_beat(song: Option<&Arc<SongData>>, state: &State) -> f32 {
    match song {
        Some(song) => preview_song_sec(state).map_or_else(
            || state.session_elapsed * song.max_bpm.max(1.0) as f32 / 60.0,
            |sec| {
                if state
                    .cached_song
                    .as_ref()
                    .is_some_and(|cached| Arc::ptr_eq(cached, song))
                {
                    state.cached_bpm_timeline.beat_at_sec(sec) as f32
                } else {
                    beat_at_sec(song, sec) as f32
                }
            },
        ),
        _ => state.session_elapsed * 2.5, // 150 BPM fallback
    }
}

/// The beat position driving selection-synced animations on this screen (what
/// the bouncing selection arrow follows): the playing preview's musical beat,
/// or steady fallbacks when nothing is previewing. Used by the app to beat-lock
/// SMX pad background animations on song select.
pub fn selection_anim_beat(state: &State) -> f32 {
    sl_selection_anim_beat(focused_song(state), state)
}

fn prepare_scorebox_presentation(
    scoreboxes: &[ScoreboxSideView; 2],
) -> [gs_scorebox::SelectMusicScoreboxPresentation; 2] {
    scoreboxes
        .each_ref()
        .map(gs_scorebox::SelectMusicScoreboxPresentation::new)
}

#[inline(always)]
pub fn sync_runtime_view(state: &mut State, view: SelectMusicRuntimeView) {
    let chart_type_changed = view.session.is_some_and(|session| {
        session.play_style.chart_type() != state.session.play_style.chart_type()
    });
    if let Some(session) = view.session {
        state.session = session;
    }
    if let Some(profiles) = view.profiles {
        state.profiles = profiles;
    }
    if let Some(favorites) = view.favorites {
        state.favorites = favorites;
        state.joined_favorites_entries = build_favorites_view_entries(
            &state.group_entries,
            &state.series_entries,
            state.session,
            &state.favorites,
        )
        .into();
        if matches!(state.sort_mode, WheelSortMode::Favorites(_)) {
            let sort_mode = state.sort_mode;
            apply_wheel_sort(state, sort_mode);
        }
    }
    if chart_type_changed {
        // Inline profile selection can change Double to Versus without entering
        // this screen again. Rebuild from the full catalog, not the old filter.
        let song_packs = std::mem::take(&mut state.song_packs);
        refresh_after_reload(state, song_packs);
    }
    if let Some(pad_profiles) = view.pad_profiles {
        state.pad_profiles = pad_profiles;
        rebuild_select_music_menu(state);
    }
    state.audio_playback = view.audio_playback;
    if let Some(lobby) = view.lobby {
        state.lobby_session.sync_runtime_view(lobby);
    }
    if let Some(downloads) = view.downloads {
        state.downloads = downloads;
    }
    if let Some(srpg_shop) = view.srpg_shop {
        state.srpg_shop_snapshot = srpg_shop;
    }
    if let Some(requestline) = view.requestline {
        requests::apply_view(state, requestline);
        rebuild_select_music_menu(state);
    }
    if let Some(mut settings) = view.settings {
        // The mounted screen keeps its theme policy until the next application start.
        settings.policy.interaction.show_random_entries =
            state.policy.interaction.show_random_entries;
        state.arrow_bounce_offset = settings.arrow_bounce_offset;
        state.policy = settings.policy;
        pad_config::set_fsr_enabled(&mut state.pad_config_overlay, state.policy.fsr_profiles);
        state.sync_graph_mode = settings.sync_graph_mode;
        state.sync_graph_orientation = settings.sync_graph_orientation;
        state.sync_graph_origin = settings.sync_graph_origin;
        state.sync_confidence_percent = settings.sync_confidence_percent.min(100);
    }
    if let Some(music_wheel) = view.music_wheel {
        state.music_wheel = music_wheel;
        state.music_wheel_revision += 1;
    }
    if let Some(scoreboxes) = view.scoreboxes {
        let now = state.selection_animation_timer;
        for (phase, (previous, current)) in state
            .scorebox_fetch_phase
            .iter_mut()
            .zip(state.scoreboxes.iter().zip(scoreboxes.iter()))
        {
            *phase = phase.advanced(
                previous.chart_hash.is_some() && previous.chart_hash == current.chart_hash,
                previous.leaderboards.as_ref().map(|snapshot| snapshot.loading),
                current.leaderboards.as_ref().map(|snapshot| snapshot.loading),
                now,
            );
        }
        state.scorebox_presentation = prepare_scorebox_presentation(&scoreboxes);
        state.scoreboxes = scoreboxes;
        for (clock, runtime) in state.scorebox_cycle_clocks.iter_mut().zip(&state.scoreboxes) {
            clock.sync(runtime, now);
        }
    }
    if let Some(leaderboard) = view.leaderboard {
        select_music_menu::sync_leaderboard_overlay(&mut state.leaderboard, leaderboard);
    }
    if let Some(available) = view.unlock_downloads_available {
        state.unlock_downloads_available = available;
    }
    if let Some(ready_dirs) = view.ready_song_reload_dirs {
        state.ready_song_reload_dirs.extend(ready_dirs);
    }
}

pub fn sync_profile_picker(state: &mut State, view: ProfilePickerView) {
    state.profile_picker = view;
}

#[inline(always)]
pub const fn downloads_overlay_visible(state: &State) -> bool {
    matches!(
        state.downloads_overlay,
        select_music_menu::DownloadsOverlayState::Visible(_)
    )
}

#[inline(always)]
pub const fn srpg_shop_overlay_visible(state: &State) -> bool {
    matches!(
        state.srpg_shop_overlay,
        select_music_menu::SrpgShopOverlayState::Visible(_)
    )
}

#[inline(always)]
pub const fn local_profile_ids(state: &State) -> &[Option<Arc<str>>; 2] {
    &state.profiles.local_profile_ids
}

#[inline(always)]
pub const fn pad_profile_menu_visible(state: &State) -> bool {
    state.policy.fsr_profiles && state.select_music_menu.is_visible()
}

#[inline(always)]
pub fn pad_profile_rows(state: &State, pad: usize) -> &[SelectMusicPadProfileView] {
    state
        .pad_profiles
        .get(pad)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

#[inline(always)]
fn sl_arrow_bounce01(selection_animation_beat: f32, arrow_bounce_offset: f32) -> f32 {
    let t = (selection_animation_beat + arrow_bounce_offset).rem_euclid(1.0);
    (t * std::f32::consts::PI).sin().clamp(0.0, 1.0)
}

fn default_preview_start(song: &SongData, total_len: f64) -> f64 {
    let at_beat_100 = sec_at_beat(song, 100.0);
    if total_len <= 0.0 || at_beat_100 + DEFAULT_PREVIEW_LENGTH <= total_len {
        return at_beat_100;
    }

    let last_beat = beat_at_sec(song, total_len);
    let mut i_beat = (last_beat / 2.0).round();
    if i_beat.is_finite() {
        i_beat -= i_beat % 4.0;
    } else {
        i_beat = 0.0;
    }
    sec_at_beat(song, i_beat)
}

fn song_music_length(song: &SongData) -> f32 {
    if song.music_length_seconds.is_finite() && song.music_length_seconds > 0.0 {
        song.music_length_seconds
    } else {
        song.total_length_seconds.max(0) as f32
    }
}

fn compute_preview_cut(song: &SongData) -> AudioCut {
    let mut start = f64::from(song.sample_start.unwrap_or(0.0));
    let mut length = f64::from(song.sample_length.unwrap_or(0.0));
    let total_len = f64::from(song_music_length(song));

    if !(length.is_finite() && length > 0.0) {
        start = default_preview_start(song, total_len);
        length = DEFAULT_PREVIEW_LENGTH;
    } else if total_len > 0.0 && (start + length) > total_len {
        start = default_preview_start(song, total_len);
    }

    if !start.is_finite() || start < 0.0 {
        start = 0.0;
    }
    if !length.is_finite() || length <= 0.0 {
        length = DEFAULT_PREVIEW_LENGTH;
    }

    AudioCut {
        start_sec: start,
        length_sec: length,
        fade_out_sec: PREVIEW_FADE_OUT_SECONDS,
        ..Default::default()
    }
}

static FALLBACK_BANNER_KEYS: LazyLock<[Arc<str>; 12]> = LazyLock::new(|| {
    std::array::from_fn(|index| Arc::<str>::from(format!("banner{}.png", index + 1)))
});

#[inline(always)]
fn fallback_banner_key(active_color_index: i32) -> Arc<str> {
    FALLBACK_BANNER_KEYS[active_color_index.rem_euclid(12) as usize].clone()
}

/// Choose the built-in artwork when the selected wheel item has no loaded banner.
pub fn resolve_wheel_banner(loaded: Option<Arc<str>>, had_path: bool, color_index: i32) -> Arc<str> {
    loaded.unwrap_or_else(|| fallback_banner_key(if had_path { 0 } else { color_index }))
}

/// Install a prepared density graph at the wheel's existing refresh boundary.
pub fn set_density_graph(
    state: &mut State,
    slot: DensityGraphSlot,
    chart: Option<DensityGraphSource>,
) {
    let mesh = build_density_graph_mesh(chart, is_wide());
    match slot {
        DensityGraphSlot::SelectMusicP1 => state.current_graph_mesh = mesh,
        DensityGraphSlot::SelectMusicP2 => state.current_graph_mesh_p2 = mesh,
    }
}

fn build_density_graph_mesh(
    chart_opt: Option<DensityGraphSource>,
    wide_screen: bool,
) -> Option<Arc<[MeshVertex]>> {
    let graph_w = if wide_screen { 286.0 } else { 276.0 };
    let graph_h = 64.0;
    chart_opt.and_then(|chart| {
        let verts = super::components::shared::density::build_density_histogram_mesh(
            &chart.measure_nps_vec,
            chart.max_nps,
            &chart.measure_seconds_vec,
            chart.first_second,
            chart.last_second,
            graph_w,
            graph_h,
            0.0,
            graph_w,
            None,
            1.0,
        );
        (!verts.is_empty()).then(|| Arc::from(verts))
    })
}

// Optimized formatter
fn fmt_music_rate(rate: f32) -> Arc<str> {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    cached_text(
        &MUSIC_RATE_FMT_CACHE,
        rate.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            let scaled = (rate * 100.0).round() as i32;
            if scaled == 100 {
                return "1.0".to_string();
            }
            let int_part = scaled / 100;
            let frac2 = (scaled % 100).abs();
            if frac2 == 0 {
                int_part.to_string()
            } else if frac2 % 10 == 0 {
                format!("{int_part}.{}", frac2 / 10)
            } else {
                format!("{int_part}.{frac2:02}")
            }
        },
    )
}

#[inline(always)]
fn cached_music_rate_banner_text(rate: f32) -> Arc<str> {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    cached_text(
        &MUSIC_RATE_BANNER_CACHE,
        rate.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            let rate_text = fmt_music_rate(rate);
            let mut text = String::with_capacity(rate_text.len() + 12);
            text.push_str(rate_text.as_ref());
            text.push_str(&tr("SelectMusic", "MusicRateSuffix"));
            text
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum NavDirection {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InputId {
    source: InputSource,
    slot: u32,
}

#[derive(Clone, Copy, Debug)]
struct WheelNavPress {
    input: Option<InputId>,
    timestamp: Instant,
}

impl InputId {
    #[inline(always)]
    const fn from_event(ev: &InputEvent) -> Self {
        Self {
            source: ev.source,
            slot: ev.input_slot,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ExitPromptState {
    None,
    Active {
        elapsed: f32,
        active_choice: u8,
        switch_from: Option<u8>,
        switch_elapsed: f32,
    },
}

#[derive(Debug)]
struct SongDeletePromptState {
    simfile_path: PathBuf,
    title: String,
    directory: String,
    yes_selected: bool,
    pending: bool,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ExitCodeSideState {
    index: usize,
    first_input_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ExitCodeTracker {
    p1: ExitCodeSideState,
    p2: ExitCodeSideState,
}

const EXIT_CODE_SEQUENCE: [NavDirection; 8] = [
    NavDirection::Left,
    NavDirection::Left,
    NavDirection::Right,
    NavDirection::Right,
    NavDirection::Left,
    NavDirection::Left,
    NavDirection::Right,
    NavDirection::Right,
];

impl ExitCodeSideState {
    #[inline(always)]
    const fn reset(&mut self) {
        self.index = 0;
        self.first_input_at = None;
    }

    fn check(&mut self, dir: NavDirection, timestamp: Instant) -> bool {
        if let Some(first) = self.first_input_at {
            match timestamp.checked_duration_since(first) {
                Some(elapsed) if elapsed <= EXIT_CODE_TIMEOUT => {}
                _ => self.reset(),
            }
        }

        if EXIT_CODE_SEQUENCE[self.index] == dir {
            if self.index == 0 {
                self.first_input_at = Some(timestamp);
            }
            self.index += 1;
            if self.index == EXIT_CODE_SEQUENCE.len() {
                self.reset();
                return true;
            }
        } else if EXIT_CODE_SEQUENCE[0] == dir {
            self.index = 1;
            self.first_input_at = Some(timestamp);
        } else {
            self.reset();
        }
        false
    }
}

impl ExitCodeTracker {
    #[inline(always)]
    const fn side_mut(&mut self, side: profile_data::PlayerSide) -> &mut ExitCodeSideState {
        match side {
            profile_data::PlayerSide::P1 => &mut self.p1,
            profile_data::PlayerSide::P2 => &mut self.p2,
        }
    }

    #[inline(always)]
    const fn reset(&mut self, side: profile_data::PlayerSide) {
        self.side_mut(side).reset();
    }

    #[inline(always)]
    fn check(
        &mut self,
        side: profile_data::PlayerSide,
        dir: NavDirection,
        timestamp: Instant,
    ) -> bool {
        self.side_mut(side).check(dir, timestamp)
    }
}

struct ReloadUiState {
    phase: ContentReloadPhase,
    line2: String,
    line3: String,
    songs_done: usize,
    songs_total: usize,
    courses_done: usize,
    courses_total: usize,
    replaygain_done: usize,
    replaygain_total: usize,
    done: bool,
    song_packs: Option<Vec<SongPack>>,
    phase_started_at: Instant,
}

impl ReloadUiState {
    fn new() -> Self {
        Self {
            phase: ContentReloadPhase::Songs,
            line2: String::new(),
            line3: String::new(),
            songs_done: 0,
            songs_total: 0,
            courses_done: 0,
            courses_total: 0,
            replaygain_done: 0,
            replaygain_total: 0,
            done: false,
            song_packs: None,
            phase_started_at: Instant::now(),
        }
    }

    fn set_phase(&mut self, phase: ContentReloadPhase) {
        if self.phase != phase {
            self.phase = phase;
            self.phase_started_at = Instant::now();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NullOrDieOverlayPhase {
    Running,
    Ready,
    Failed,
    AnalysisUnavailable,
}

struct NullOrDieOverlayData {
    simfile_path: PathBuf,
    song_title: String,
    chart_label: String,
    kernel_target: crate::SimplyLoveSyncKernelTarget,
    kernel_type: crate::SimplyLoveSyncKernel,
    graph_mode: SyncGraphMode,
    graph_orientation: GraphOrientation,
    graph_origin: GraphOrigin,
    confidence_threshold: f64,
    cols: usize,
    freq_rows: usize,
    total_beats: usize,
    digest_rows: usize,
    times_ms: Vec<f64>,
    freq_domain: Vec<f64>,
    beat_digest: Vec<f64>,
    digest_col_sums: Vec<f64>,
    post_rows: usize,
    post_kernel: Vec<f64>,
    convolution: Vec<f64>,
    curve_mesh: Option<Arc<Vec<MeshVertex>>>,
    edge_discard: usize,
    beats_processed: usize,
    preview_bias_ms: Option<f64>,
    final_bias_ms: Option<f64>,
    final_confidence: Option<f64>,
    result_cached: bool,
    phase: NullOrDieOverlayPhase,
    phase_changed_at: Instant,
    error_text: Option<String>,
    manual_delta_seconds: f32,
    nav_held_dir: Option<i8>,
    nav_held_since: Option<Instant>,
    nav_last_tick_at: Option<Instant>,
    nav_last_sfx_at: Option<Instant>,
    confirm_selection: Option<ConfirmAction>,
    /// Game-thread-owned, one-entry review-tree cache. The first non-running
    /// frame warms it; worker/input mutations, color, font, or viewport changes
    /// replace it, and closing the overlay drops it. Its fixed bound needs no
    /// eviction policy or instrumentation.
    presentation_revision: u64,
    presentation: RefCell<Option<NullOrDiePresentation>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NullOrDiePresentationKey {
    revision: u64,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
    screen_width_bits: u32,
    screen_height_bits: u32,
}

struct NullOrDiePresentation {
    key: NullOrDiePresentationKey,
    children: Arc<[Actor]>,
}

impl NullOrDieOverlayData {
    #[inline(always)]
    fn invalidate_presentation(&mut self) {
        self.presentation_revision = self.presentation_revision.wrapping_add(1);
        self.presentation.get_mut().take();
    }
}

enum ManualSyncTarget {
    Pack {
        pack_name: String,
        simfile_paths: Vec<PathBuf>,
    },
}

struct ManualSyncOverlayData {
    target: ManualSyncTarget,
    delta_seconds: f32,
    yes_selected: bool,
}

enum SyncOverlayState {
    Hidden,
    NullOrDie(Box<NullOrDieOverlayData>),
    Manual(ManualSyncOverlayData),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelSortMode {
    Series,
    Group,
    Title,
    Artist,
    Genre,
    Bpm,
    Length,
    Meter,
    Popularity,
    Recent,
    TopGrades,
    PopularityP1,
    PopularityP2,
    RecentP1,
    RecentP2,
    TopGradesP1,
    TopGradesP2,
    Favorites(profile_data::PlayerSide),
    Playlist,
}

impl From<SelectMusicSort> for WheelSortMode {
    fn from(sort: SelectMusicSort) -> Self {
        match sort {
            SelectMusicSort::Series => Self::Series,
            SelectMusicSort::Group => Self::Group,
            SelectMusicSort::Title => Self::Title,
            SelectMusicSort::Artist => Self::Artist,
            SelectMusicSort::Genre => Self::Genre,
            SelectMusicSort::Bpm => Self::Bpm,
            SelectMusicSort::Length => Self::Length,
            SelectMusicSort::Meter => Self::Meter,
            SelectMusicSort::Popularity => Self::Popularity,
            SelectMusicSort::Recent => Self::Recent,
            SelectMusicSort::TopGrades => Self::TopGrades,
        }
    }
}

const fn saved_sort(sort: WheelSortMode) -> Option<SelectMusicSort> {
    Some(match sort {
        WheelSortMode::Series => SelectMusicSort::Series,
        WheelSortMode::Group => SelectMusicSort::Group,
        WheelSortMode::Title => SelectMusicSort::Title,
        WheelSortMode::Artist => SelectMusicSort::Artist,
        WheelSortMode::Genre => SelectMusicSort::Genre,
        WheelSortMode::Bpm => SelectMusicSort::Bpm,
        WheelSortMode::Length => SelectMusicSort::Length,
        WheelSortMode::Meter => SelectMusicSort::Meter,
        WheelSortMode::Popularity => SelectMusicSort::Popularity,
        WheelSortMode::Recent => SelectMusicSort::Recent,
        WheelSortMode::TopGrades => SelectMusicSort::TopGrades,
        WheelSortMode::PopularityP1
        | WheelSortMode::PopularityP2
        | WheelSortMode::RecentP1
        | WheelSortMode::RecentP2
        | WheelSortMode::TopGradesP1
        | WheelSortMode::TopGradesP2
        | WheelSortMode::Favorites(_)
        | WheelSortMode::Playlist => return None,
    })
}

enum MediaPathSource {
    SongBanner(Arc<SongData>),
    SongCdTitle(Arc<SongData>),
    Shared(Arc<Path>),
}

impl MediaPathSource {
    #[inline(always)]
    fn path(&self) -> Option<&Path> {
        match self {
            Self::SongBanner(song) => song.banner_path.as_deref(),
            Self::SongCdTitle(song) => song.cdtitle_path.as_deref(),
            Self::Shared(path) => Some(path),
        }
    }
}

struct FolderStatsPackIndex {
    header_index: usize,
    entry_range: Range<usize>,
    banner_texture_key: Option<Arc<str>>,
}

#[derive(Default)]
struct FolderStatsPackSummaries {
    /// Indexed by side, then dance-single, dance-double, pump-single, pump-double.
    by_side_chart: [[FxHashMap<String, score_data::FolderStatsSummary>; 4]; 2],
}

/// Screen-lifetime folder-stat index and summary cache.
///
/// Owner/threading: Select Music owns it on the main thread; `RefCell` only
/// permits immutable actor composition to populate a missing summary.
/// Capacity: one index and optional actor-ready banner key per pack, plus at
/// most one summary per requested `(pack, side, single/double, difficulty)`
/// tuple.
/// Warmup: pack ranges, song identities, and banner keys are compiled when the
/// screen is initialized. Summaries are populated on their first visible menu
/// frame.
/// Miss: scans only the selected pack range and performs cached-score lookups.
/// Hits: two Fx lookups with no allocation or source entry/chart scan.
/// Eviction: none; history replacement clears summaries and content reload
/// builds a fresh screen cache. Entries are destroyed with the screen.
/// Worst-case frame work is one pack scan per newly requested
/// side/chart-type/difficulty combination.
#[derive(Default)]
struct FolderStatsCache {
    packs: Vec<FolderStatsPackIndex>,
    pack_by_key: FxHashMap<Arc<str>, usize>,
    pack_by_song: FxHashMap<usize, usize>,
    summaries: RefCell<Vec<FolderStatsPackSummaries>>,
}

impl FolderStatsCache {
    fn new(entries: &[MusicWheelEntry]) -> Self {
        let mut packs: Vec<FolderStatsPackIndex> = Vec::new();
        let mut pack_by_key = FxHashMap::default();
        let mut pack_by_song = FxHashMap::default();
        pack_by_song.reserve(entries.len());
        let mut current_pack: Option<usize> = None;
        for (entry_index, entry) in entries.iter().enumerate() {
            match entry {
                MusicWheelEntry::PackHeader {
                    pack_key,
                    banner_path,
                    ..
                } => {
                    if let Some(pack_index) = current_pack.take() {
                        packs[pack_index].entry_range.end = entry_index;
                    }
                    if let Some(pack_key) = pack_key {
                        let pack_index = packs.len();
                        packs.push(FolderStatsPackIndex {
                            header_index: entry_index,
                            entry_range: entry_index + 1..entries.len(),
                            banner_texture_key: banner_path
                                .as_deref()
                                .map(|path| Arc::<str>::from(path.to_string_lossy().as_ref())),
                        });
                        pack_by_key.insert(pack_key.clone(), pack_index);
                        current_pack = Some(pack_index);
                    }
                }
                MusicWheelEntry::Song(song) => {
                    if let Some(pack_index) = current_pack {
                        pack_by_song.insert(Arc::as_ptr(song) as usize, pack_index);
                    }
                }
                MusicWheelEntry::Random(_) => {}
            }
        }
        let summaries = std::iter::repeat_with(FolderStatsPackSummaries::default)
            .take(packs.len())
            .collect();
        Self {
            packs,
            pack_by_key,
            pack_by_song,
            summaries: RefCell::new(summaries),
        }
    }

    fn clear_summaries(&mut self) {
        for pack in self.summaries.get_mut() {
            for side in &mut pack.by_side_chart {
                for chart_type in side {
                    chart_type.clear();
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct DisplayedChart {
    song: Arc<SongData>,
    chart_ix: usize,
}

#[derive(Clone, Debug)]
struct EditSortCache {
    song: Arc<SongData>,
    chart_type: &'static str,
    indices: Vec<usize>,
}

#[derive(Debug, Default)]
struct PatternInfoState {
    visible: [bool; 2],
    last_select_at: [Option<Instant>; 2],
}

/// Game-thread-owned, fixed-size translated text for Select Music's stable
/// actor labels. The 23 entries are loaded when the screen is created and only
/// refreshed after the observable locale revision changes. There is no miss or
/// eviction path, the replaced `Arc`s are released on the game thread, and the
/// steady-frame cost is one revision load. The revision itself is the
/// invalidation counter; the bounded refresh cost is 23 language-map lookups.
struct SelectMusicLabels {
    revision: u64,
    title: Arc<str>,
    artist: Arc<str>,
    bpm: Arc<str>,
    length: Arc<str>,
    steps: Arc<str>,
    ex_score: Arc<str>,
    itg_score: Arc<str>,
    boxes: Arc<str>,
    anchors: Arc<str>,
    staircases: Arc<str>,
    sweeps: Arc<str>,
    triangles: Arc<str>,
    hip_breakers: Arc<str>,
    doritos: Arc<str>,
    towers: Arc<str>,
    spirals: Arc<str>,
    copters: Arc<str>,
    total_stream: Arc<str>,
    crossovers: Arc<str>,
    footswitches: Arc<str>,
    sideswitches: Arc<str>,
    jacks: Arc<str>,
    brackets: Arc<str>,
}

impl SelectMusicLabels {
    fn load() -> Self {
        Self {
            revision: i18n::revision(),
            title: tr("ScreenTitles", "SelectMusic"),
            artist: tr("SelectMusic", "ArtistLabel"),
            bpm: tr("SelectMusic", "BPMLabel"),
            length: tr("SelectMusic", "LengthLabel"),
            steps: tr("SelectMusic", "StepsLabel"),
            ex_score: tr("SelectMusic", "ExScore"),
            itg_score: tr("SelectMusic", "ItgScore"),
            boxes: tr("PatternInfo", "Boxes"),
            anchors: tr("PatternInfo", "Anchors"),
            staircases: tr("PatternInfo", "Staircases"),
            sweeps: tr("PatternInfo", "Sweeps"),
            triangles: tr("PatternInfo", "Triangles"),
            hip_breakers: tr("PatternInfo", "HipBreakers"),
            doritos: tr("PatternInfo", "Doritos"),
            towers: tr("PatternInfo", "Towers"),
            spirals: tr("PatternInfo", "Spirals"),
            copters: tr("PatternInfo", "Copters"),
            total_stream: tr("PatternInfo", "TotalStream"),
            crossovers: tr("PatternInfo", "Crossovers"),
            footswitches: tr("PatternInfo", "Footswitches"),
            sideswitches: tr("PatternInfo", "Sideswitches"),
            jacks: tr("PatternInfo", "Jacks"),
            brackets: tr("PatternInfo", "Brackets"),
        }
    }

    fn sync(&mut self) {
        if self.revision != i18n::revision() {
            *self = Self::load();
        }
    }
}

fn register_pattern_info_select(
    state: &mut PatternInfoState,
    side: profile_data::PlayerSide,
    timestamp: Instant,
) -> bool {
    let index = profile_data::player_side_index(side);
    let matched = state.last_select_at[index].is_some_and(|last| {
        timestamp
            .checked_duration_since(last)
            .is_some_and(|elapsed| elapsed <= TOGGLE_PATTERN_INFO_CODE_WINDOW)
    });
    // ITGmania's InputQueue keeps the newest press, so a third quick press can
    // match the second one rather than starting a fresh pair.
    state.last_select_at[index] = Some(timestamp);
    if matched {
        state.visible[index] = !state.visible[index];
    }
    matched
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SmxPadProfileEvent {
    Applied {
        pad: usize,
        preset: bool,
        name: String,
    },
    Captured {
        pad: usize,
        name: String,
        overwrite: bool,
    },
}

#[derive(Clone, PartialEq, Eq)]
struct InfoBoxActorKey {
    box_w_bits: u32,
    artist_label: Arc<str>,
    bpm_label: Arc<str>,
    length_label: Arc<str>,
    artist: Arc<str>,
    bpm: Arc<str>,
    length: Arc<str>,
}

#[derive(Default)]
struct InfoBoxActorCache {
    key: Option<InfoBoxActorKey>,
    children: Option<Arc<[Actor]>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MatrixRatingCacheKey {
    song: usize,
    chart_ix: usize,
    music_rate_bits: u32,
}

#[derive(Clone, Copy)]
struct MatrixRatingCacheEntry {
    key: MatrixRatingCacheKey,
    rating: f64,
}

#[derive(Default)]
struct MatrixRatingCache {
    entries: [Option<MatrixRatingCacheEntry>; 2],
    next: usize,
}

impl MatrixRatingCache {
    fn resolve(&mut self, displayed: &DisplayedChart, chart: &ChartData, music_rate: f32) -> f64 {
        let key = MatrixRatingCacheKey {
            song: Arc::as_ptr(&displayed.song) as usize,
            chart_ix: displayed.chart_ix,
            music_rate_bits: music_rate.to_bits(),
        };
        self.resolve_key(key, chart.matrix_rating, &chart.matrix_profile, music_rate)
    }

    fn resolve_key(
        &mut self,
        key: MatrixRatingCacheKey,
        base_rating: f64,
        profile: &[deadsync_chart::MatrixRatingInput],
        music_rate: f32,
    ) -> f64 {
        if let Some(entry) = self.entries.iter().flatten().find(|entry| entry.key == key) {
            return entry.rating;
        }

        let rating =
            deadsync_simfile::matrix::matrix_rating_at_rate(base_rating, profile, music_rate);
        self.entries[self.next] = Some(MatrixRatingCacheEntry { key, rating });
        self.next = (self.next + 1) % self.entries.len();
        rating
    }
}

impl InfoBoxActorCache {
    fn resolve(
        &mut self,
        box_w: f32,
        labels: &SelectMusicLabels,
        artist: Arc<str>,
        bpm: Arc<str>,
        length: Arc<str>,
    ) -> Arc<[Actor]> {
        if let Some(key) = self.key.as_ref()
            && key.box_w_bits == box_w.to_bits()
            && key.artist_label == labels.artist
            && key.bpm_label == labels.bpm
            && key.length_label == labels.length
            && key.artist == artist
            && key.bpm == bpm
            && key.length == length
        {
            return Arc::clone(
                self.children
                    .as_ref()
                    .expect("matching info-box cache key should have children"),
            );
        }

        let key = InfoBoxActorKey {
            box_w_bits: box_w.to_bits(),
            artist_label: Arc::clone(&labels.artist),
            bpm_label: Arc::clone(&labels.bpm),
            length_label: Arc::clone(&labels.length),
            artist,
            bpm,
            length,
        };

        let children = Arc::<[Actor]>::from(build_info_box_children(&key, box_w));
        self.key = Some(key);
        self.children = Some(Arc::clone(&children));
        children
    }
}

fn build_info_box_children(key: &InfoBoxActorKey, box_w: f32) -> Vec<Actor> {
    vec![
        act!(quad: setsize(box_w, 50.0): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])),
        Actor::Frame {
            align: [0.0, 0.0],
            offset: [-110.0, -6.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            background: None,
            z: 0,
            children: vec![
                act!(text: font("miso"): settext(key.artist_label.clone()): align(1.0, 0.0): y(-11.0): maxwidth(44.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                act!(text: font("miso"): settext(key.artist.clone()): align(0.0, 0.0): xy(5.0, -11.0): maxwidth(box_w - 60.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
                act!(text: font("miso"): settext(key.bpm_label.clone()): align(1.0, 0.0): y(10.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                act!(text: font("miso"): settext(key.bpm.clone()): align(0.0, 0.0): xy(5.0, 10.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
                act!(text: font("miso"): settext(key.length_label.clone()): align(1.0, 0.0): xy(box_w - 130.0, 10.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                act!(text: font("miso"): settext(key.length.clone()): align(0.0, 0.0): xy(box_w - 125.0, 10.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
            ],
        },
    ]
}

/// What deadsync last applied to an SMX pad, so the UI can flag the active one.
/// `preset` = a built-in preset (name is its label); otherwise a saved config.
/// A request from the Song Select UI to the App-owned pad-config controller
/// (`deadsync_profile::pad_config_sync`). The UI can't reach the controller directly, so it
/// queues these on `State::pad_config_intents` and the app drains them. `pad` is
/// the pad slot (0/1) in every variant — the same key the resolver uses.
/// A preset/config was manually applied to a pad → mark it the active config.
/// Something the resolver's signature can't see changed for this pad (a
/// per-pad default edit, overwrite, delete, or a play-style switch) →
/// re-resolve + re-apply it.
/// The saved-config *list* changed (new config saved, or a rename) but what's
/// applied to the pad did not → rebuild the cached list, but do NOT re-resolve
/// (that would rewrite the pad's just-captured live values).
pub struct State {
    /// Reused visible-wheel buffer owned by Select Music's main-thread state.
    /// It lives for the screen, is pre-sized to the largest built-in cached sort
    /// during initialization, and is then cleared/refilled without allocation.
    /// A later dynamic Favorites or user-playlist view can grow it once; those
    /// unbounded inputs are deliberately not used for eager reservation. There
    /// are no evictions. Replacement entries release on the main thread and the
    /// allocation is destroyed with the screen. Worst per-frame work is one
    /// linear scan of the active sort list.
    pub entries: Vec<MusicWheelEntry>,
    /// Main-thread content revision assigned whenever `entries` is refilled.
    /// It lets the shell skip reconstructing the fixed 19-slot request while
    /// the active wheel contents are unchanged.
    wheel_content_generation: u64,
    pub selected_index: usize,
    pub selected_steps_index: usize,
    pub preferred_difficulty_index: usize,
    pub p2_selected_steps_index: usize,
    pub p2_preferred_difficulty_index: usize,
    pub active_color_index: i32,
    pub selection_animation_timer: f32,
    /// Per-side scorebox cycle clocks, restarted when a side's boards change.
    pub(crate) scorebox_cycle_clocks: [gs_scorebox::ScoreboxCycleClock; 2],
    /// Per-side online fetch timeline on the selection-animation clock.
    scorebox_fetch_phase: [crate::scorebox::ScoreboxFetchPhase; 2],
    pub wheel_offset_from_selection: f32,
    chance_lock_velocity: Option<f32>,
    random_song_pool: Option<RandomSongPool>,
    portal_song: Option<Arc<SongData>>,
    pub current_banner_key: Arc<str>,
    pub current_cdtitle_key: Option<Arc<str>>,
    pub current_graph_mesh: Option<Arc<[MeshVertex]>>,
    pub current_graph_mesh_p2: Option<Arc<[MeshVertex]>>,
    session_elapsed: f32,
    gameplay_elapsed: f32,
    session_timer: timers::TimerText,
    gameplay_timer: timers::TimerText,
    heart_rate_view: heart_rate::HeartRateView,
    displayed_chart_p1: Option<DisplayedChart>,
    displayed_chart_p2: Option<DisplayedChart>,
    step_artist_cycle_base: f32,

    // Internal state
    song_launch_prompt: SongLaunchPrompt,
    exit_prompt: ExitPromptState,
    song_delete_prompt: Option<SongDeletePromptState>,
    reload_ui: Option<ReloadUiState>,
    song_search: select_music_menu::SongSearchState,
    /// Monotonic request id; results not matching it are stale and dropped.
    song_search_generation: u64,
    /// Ranking requests queued for the shell's background search worker.
    pending_search: Vec<crate::SimplyLoveSongSearchRequest>,
    song_search_ignore_next_back_select: bool,
    song_search_ignore_next_text: bool,
    replay_overlay: select_music_menu::ReplayOverlayState,
    lobby_overlay: lobby_overlay::OverlayState,
    sync_overlay: SyncOverlayState,
    pack_sync_overlay: crate::screens::pack_sync::OverlayState,
    pub hard_tech_arena_enabled: bool,
    pub hard_tech_arena_requested: bool,
    pub test_input_overlay_visible: bool,
    test_input_overlay: test_input::State,
    pub pad_config_overlay_visible: bool,
    pub pad_config_overlay: pad_config::State,
    /// What deadsync last applied to each SMX pad (index = pad slot 0/1), so the
    /// menus can show which preset/config is currently active. Read-only mirror of
    /// the App pad-config controller's active markers (`deadsync_profile::pad_config_sync`),
    /// pushed every frame; the authoritative state lives on the app, so screen
    /// rebuilds can't lose it.
    pub smx_applied: [Option<AppliedPadConfig>; 2],
    pub smx_pads: [SmxAssignmentPadView; 2],
    pub smx_pad_profile_events: Vec<SmxPadProfileEvent>,
    /// Queued requests for the App pad-config controller (drained each frame).
    pub pad_config_intents: Vec<PadConfigIntent>,
    pad_profiles: [Vec<SelectMusicPadProfileView>; 2],
    profile_picker: ProfilePickerView,
    profile_switch_overlay: Option<profile_boxes::State>,
    profile_switch_overlay_is_late_join: bool,
    select_music_menu: select_music_menu::State,
    leaderboard: select_music_menu::LeaderboardOverlayState,
    downloads_overlay: select_music_menu::DownloadsOverlayState,
    srpg_shop_overlay: select_music_menu::SrpgShopOverlayState,
    sort_mode: WheelSortMode,
    /// Immutable sort views owned by Select Music on the main thread and shared
    /// for the screen lifetime. They are built during screen initialization or
    /// explicit content/history refresh, have no capacity growth, miss path, or
    /// eviction, and are released on the main thread with the screen. Switching
    /// to a prebuilt sort clones only the `Arc` (Favorites is rebuilt when its
    /// mutable profile data changes). `select_music_hot_paths` measures cycles,
    /// throughput, and allocation churn. Worst-case cached-sort switching work
    /// is the subsequent bounded visible-list rebuild.
    all_entries: Arc<[MusicWheelEntry]>,
    wheel_sections: WheelSectionIndex,
    series_entries: Arc<[MusicWheelEntry]>,
    group_entries: Arc<[MusicWheelEntry]>,
    folder_stats: FolderStatsCache,
    title_entries: Arc<[MusicWheelEntry]>,
    artist_entries: Arc<[MusicWheelEntry]>,
    genre_entries: Arc<[MusicWheelEntry]>,
    bpm_entries: Arc<[MusicWheelEntry]>,
    length_entries: Arc<[MusicWheelEntry]>,
    meter_entries: Arc<[MusicWheelEntry]>,
    popularity_entries: Arc<[MusicWheelEntry]>,
    recent_entries: Arc<[MusicWheelEntry]>,
    top_grades_entries: Arc<[MusicWheelEntry]>,
    popularity_p1_entries: Arc<[MusicWheelEntry]>,
    popularity_p2_entries: Arc<[MusicWheelEntry]>,
    recent_p1_entries: Arc<[MusicWheelEntry]>,
    recent_p2_entries: Arc<[MusicWheelEntry]>,
    top_grades_p1_entries: Arc<[MusicWheelEntry]>,
    top_grades_p2_entries: Arc<[MusicWheelEntry]>,
    /// Union of the joined players' favorites, used only to decide whether the
    /// Favorites menu item is available. The active wheel is built per-player.
    joined_favorites_entries: Arc<[MusicWheelEntry]>,
    playlist_entries: Arc<[MusicWheelEntry]>,
    playlist_library: Vec<PlaylistCacheEntry>,
    /// Resolves `Pack/SongDir` lines against this screen's catalog for
    /// playlists and Requestline. Built during init when there are playlists,
    /// else on the first request; a library reload builds a new screen, and
    /// with it a new lookup.
    song_lookup: Option<PlaylistSongLookup>,
    /// Requestline's queue as a wheel view, and what the menu says about it.
    requests: requests::Requests,
    playlist_views: Vec<SelectMusicPlaylistView>,
    history: SelectMusicHistoryView,
    active_playlist_id: Option<String>,
    expanded_series_name: Option<Arc<str>>,
    expanded_pack_name: Option<Arc<str>>,
    /// Last pack name for which we enqueued `ReplayGain` prewarm jobs. Guards
    /// against re-enqueueing every frame while the same pack is expanded.
    last_replaygain_prewarmed_pack: Option<Arc<str>>,
    pending_audio: Vec<AudioRequest>,
    pending_profile: Vec<crate::SimplyLoveProfileRequest>,
    pending_sync: Vec<crate::SimplyLoveSyncRequest>,
    pending_hardware: Vec<crate::SimplyLoveHardwareRequest>,
    pending_online: Vec<crate::SimplyLoveOnlineRequest>,
    bg: visual_style_bg::State,
    labels: RefCell<SelectMusicLabels>,
    info_box_actor_cache: RefCell<InfoBoxActorCache>,
    panels: RefCell<SelectMusicPanels>,
    matrix_rating_cache: RefCell<MatrixRatingCache>,
    last_requested_banner_source: Option<MediaPathSource>,
    last_requested_cdtitle_source: Option<MediaPathSource>,
    last_requested_folder_stats_banner_source: Option<MediaPathSource>,
    /// Aligned song-select background paths and texture keys retained until
    /// the visible wheel set changes. The media request owns separate paths.
    last_requested_wheel_item_bg_paths: Vec<PathBuf>,
    wheel_item_bg_texture_keys: Vec<Arc<str>>,
    /// Counts the changes of the two lists above.
    wheel_item_bg_revision: u64,
    /// Last fixed-size wheel layout whose borrowed art paths were compared.
    /// The content generation invalidates entry replacement; selection, slot
    /// visibility, and media mode cover the remaining path sources.
    wheel_item_bg_layout: Option<music_wheel::WheelBgLayout>,
    pub banner_high_quality_requested: bool,
    cdtitle_spin_elapsed: f32,
    cdtitle_anim_elapsed: f32,
    last_requested_chart_hash: Option<String>,
    last_requested_chart_hash_p2: Option<String>,
    last_refreshed_leaderboard_hash: Option<String>,
    last_refreshed_leaderboard_hash_p2: Option<String>,
    chord_mask_p1: u8,
    chord_mask_p2: u8,
    menu_chord_mask: u8,
    p1_chord_up_pressed_at: Option<Instant>,
    p1_chord_down_pressed_at: Option<Instant>,
    p2_chord_up_pressed_at: Option<Instant>,
    p2_chord_down_pressed_at: Option<Instant>,
    p1_select_held: bool,
    p2_select_held: bool,
    pattern_info: PatternInfoState,
    menu_chord_left_pressed_at: Option<Instant>,
    menu_chord_right_pressed_at: Option<Instant>,
    // Physical Left/Right holds per player, including those masked by Select.
    wheel_nav_pressed: [[Option<WheelNavPress>; 2]; 2],
    exit_code: ExitCodeTracker,
    favorite_code: crate::screens::favorite_code::FavoriteCodeTracker,
    last_steps_nav_dir_p1: Option<PadDir>,
    last_steps_nav_time_p1: Option<Instant>,
    last_steps_nav_dir_p2: Option<PadDir>,
    last_steps_nav_time_p2: Option<Instant>,
    nav_key_held_direction: Option<NavDirection>,
    nav_key_held_elapsed: Duration,
    fast_wheel_sound_elapsed: Duration,
    wheel_change_sound_handled: bool,
    overlay_nav_held_direction: Option<NavDirection>,
    overlay_nav_held_since: Option<Instant>,
    overlay_nav_last_scrolled_at: Option<Instant>,
    srpg_tab_held: bool,
    /// Retain the wheel's song identity while its preview is active so the
    /// audio request is the only owner that must copy the decoder path.
    currently_playing_preview_song: Option<Arc<SongData>>,
    currently_playing_preview_start_sec: Option<f32>,
    currently_playing_preview_length_sec: Option<f32>,
    audio_playback: AudioPlaybackView,
    lobby_session: SelectMusicLobbySession,
    lobby_hud_cache: RefCell<lobby_hud::LobbyHudCache>,
    arrow_bounce_offset: f32,
    policy: SelectMusicPolicyView,
    session: SelectMusicSessionView,
    profiles: SelectMusicProfileView,
    last_played: SelectMusicLastPlayedView,
    favorites: profile_data::FavoriteSnapshot,
    known_packs: profile_data::KnownPackSnapshot,
    music_wheel: MusicWheelRuntimeView,
    /// Counts the replacements of `music_wheel`.
    music_wheel_revision: u64,
    downloads: Vec<SelectMusicDownloadView>,
    srpg_shop_snapshot: Arc<deadsync_online::srpg_shop::SrpgShopSnapshot>,
    scoreboxes: [ScoreboxSideView; 2],
    scorebox_presentation: [gs_scorebox::SelectMusicScoreboxPresentation; 2],
    unlock_downloads_available: bool,
    ready_song_reload_dirs: Vec<PathBuf>,
    sync_graph_mode: SyncGraphMode,
    sync_graph_orientation: GraphOrientation,
    sync_graph_origin: GraphOrigin,
    sync_confidence_percent: u8,
    songs_root: PathBuf,
    song_scan_roots: Vec<PathBuf>,
    song_packs: Vec<SongPack>,
    courses_root: PathBuf,
    preview_music_muted: bool,
    music_wheel_moved: bool,
    prev_selected_index: usize,
    time_since_selection_change: f32,
    lobby_notice_text: Option<String>,
    lobby_notice_time_left: f32,

    // Caches to avoid O(N) ops in hot paths
    cached_song: Option<Arc<SongData>>,
    /// Parsed once when the selected song changes, then queried without
    /// allocation by the per-frame selection animation.
    cached_bpm_timeline: BpmTimeline,
    cached_chart_type: &'static str,
    cached_steps_index_p1: usize,
    cached_steps_index_p2: usize,
    cached_chart_ix_p1: Option<usize>,
    cached_chart_ix_p2: Option<usize>,
    cached_edits: Option<EditSortCache>,
    cached_standard_chart_ixs: [Option<usize>; NUM_STANDARD_DIFFICULTIES],
    /// Immutable wheel metadata, keyed by the stable `Arc<SongData>` address.
    /// Select Music owns it on the main thread for the screen lifetime and
    /// pre-sizes/populates it during initialization. Every accepted song has
    /// one entry; content refresh replaces the whole screen state, so there is
    /// no live miss, eviction, or incremental destruction path. A defensive
    /// miss falls back to the exact scans used while building the cache.
    /// `select_music_hot_paths` reports lookup cycles/allocation churn. The
    /// worst steady-frame cost is one pointer-key lookup per visible song.
    wheel_song_meta: FxHashMap<usize, music_wheel::WheelSongMeta>,
    pack_total_seconds_by_index: Vec<f64>,
    pack_color_indices: Vec<usize>,
    new_pack_names: FxHashSet<String>,
}

#[inline(always)]
fn cached_score_exists(score: score_data::CachedScore) -> bool {
    score.grade != score_data::Grade::Failed || score.score_percent > 0.0
}

fn history_score(
    history: &SelectMusicHistorySideView,
    chart_hash: &str,
) -> Option<score_data::CachedScore> {
    history
        .cached_scores
        .binary_search_by(|(hash, _)| hash.as_str().cmp(chart_hash))
        .ok()
        .map(|index| history.cached_scores[index].1)
}

fn song_has_cached_score(
    song: &SongData,
    history: &SelectMusicHistoryView,
    session: SelectMusicSessionView,
) -> bool {
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        if !session.side_joined(side) {
            continue;
        }
        let side_history = &history.sides[profile_data::player_side_index(side)];
        for chart in &song.charts {
            if history_score(side_history, &chart.short_hash).is_some_and(cached_score_exists) {
                return true;
            }
        }
    }
    false
}

fn joined_local_profile_ids(
    session: SelectMusicSessionView,
    profiles: &SelectMusicProfileView,
) -> Vec<String> {
    let mut profile_ids = Vec::with_capacity(2);
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        if !session.side_joined(side) {
            continue;
        }
        let Some(profile_id) = profiles.local_profile_id(side) else {
            continue;
        };
        if !profile_ids.iter().any(|id| id == profile_id) {
            profile_ids.push(profile_id.to_owned());
        }
    }
    profile_ids
}

fn sync_new_pack_names(
    profile_ids: &[String],
    scanned_pack_names: Vec<String>,
    scored_pack_names: &FxHashSet<String>,
    mode: NewPackMode,
    profiles: &SelectMusicProfileView,
    known_packs: &mut profile_data::KnownPackSnapshot,
) -> (FxHashSet<String>, Vec<crate::SimplyLoveProfileRequest>) {
    match mode {
        NewPackMode::Disabled => {
            for (idx, profile_id) in profiles.local_profile_ids.iter().enumerate() {
                if profile_id.as_ref().is_some_and(|id| {
                    profile_ids
                        .iter()
                        .any(|profile_id| profile_id == id.as_ref())
                }) {
                    known_packs.names[idx].extend(scanned_pack_names.iter().cloned());
                }
            }
            let requests = (!profile_ids.is_empty() && !scanned_pack_names.is_empty())
                .then(|| crate::SimplyLoveProfileRequest::MarkPacksKnown {
                    profile_ids: profile_ids.to_vec(),
                    pack_names: scanned_pack_names,
                })
                .into_iter()
                .collect();
            (FxHashSet::default(), requests)
        }
        NewPackMode::OpenPack => {
            let mut unknown = FxHashSet::default();
            let mut requests = Vec::new();
            for profile_id in profile_ids {
                let Some(side_idx) = profiles
                    .local_profile_ids
                    .iter()
                    .position(|id| id.as_deref() == Some(profile_id.as_str()))
                else {
                    continue;
                };
                if known_packs.names[side_idx].is_empty() && !scanned_pack_names.is_empty() {
                    for (idx, id) in profiles.local_profile_ids.iter().enumerate() {
                        if id.as_deref() == Some(profile_id) {
                            known_packs.names[idx].extend(scanned_pack_names.iter().cloned());
                        }
                    }
                    requests.push(crate::SimplyLoveProfileRequest::MarkPacksKnown {
                        profile_ids: vec![profile_id.clone()],
                        pack_names: scanned_pack_names.clone(),
                    });
                } else {
                    unknown.extend(
                        scanned_pack_names
                            .iter()
                            .filter(|name| !known_packs.names[side_idx].contains(name.as_str()))
                            .cloned(),
                    );
                }
            }
            (unknown, requests)
        }
        NewPackMode::HasScore => (
            scanned_pack_names
                .into_iter()
                .filter(|name| !scored_pack_names.contains(name.as_str()))
                .collect(),
            Vec::new(),
        ),
    }
}

fn maybe_clear_selected_pack_on_score(state: &mut State, mode: NewPackMode) {
    if mode != NewPackMode::HasScore
        || !matches!(
            state.sort_mode,
            WheelSortMode::Series | WheelSortMode::Group
        )
        || state.new_pack_names.is_empty()
    {
        return;
    }
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let song = song.clone();
    if !song_has_cached_score(&song, &state.history, state.session) {
        return;
    }
    let Some(pack_name) = group_name_for_song(&state.entries, &song) else {
        return;
    };
    state.new_pack_names.remove(pack_name.as_ref());
}

#[must_use]
pub fn is_difficulty_playable(
    song: &Arc<SongData>,
    chart_type: &str,
    difficulty_index: usize,
) -> bool {
    song.has_standard_difficulty(chart_type, difficulty_index)
}

fn ensure_chart_cache_for_song(
    state: &mut State,
    song: &Arc<SongData>,
    chart_type: &'static str,
    is_versus: bool,
) {
    if is_versus {
        let (steps, preferred) = synchronize_song_charts(
            song,
            gameplay_play_style_from_profile(state.session.play_style),
            Some([state.cached_steps_index_p1, state.cached_steps_index_p2]),
            [state.selected_steps_index, state.p2_selected_steps_index],
            [state.preferred_difficulty_index, state.p2_preferred_difficulty_index],
        );
        [state.selected_steps_index, state.p2_selected_steps_index] = steps;
        [state.preferred_difficulty_index, state.p2_preferred_difficulty_index] = preferred;
    }

    let song_changed = state
        .cached_song
        .as_ref()
        .is_none_or(|s| !Arc::ptr_eq(s, song));
    let type_changed = state.cached_chart_type != chart_type;
    let p1_changed = state.cached_steps_index_p1 != state.selected_steps_index;
    let p2_changed = state.cached_steps_index_p2 != state.p2_selected_steps_index;

    if song_changed || type_changed {
        state.cached_standard_chart_ixs = song.standard_chart_indices(chart_type);
        state.cached_edits = None;
    }
    if song_changed {
        state.cached_bpm_timeline = BpmTimeline::new(&song.normalized_bpms);
    }

    let rebuild_edits = state
        .cached_edits
        .as_ref()
        .is_none_or(|c| !Arc::ptr_eq(&c.song, song) || c.chart_type != chart_type);
    if rebuild_edits {
        state.cached_edits = Some(EditSortCache {
            song: song.clone(),
            chart_type,
            indices: song.edit_chart_indices_sorted(chart_type),
        });
    }

    let edits: &[usize] = state
        .cached_edits
        .as_ref()
        .map_or(&[], |c| c.indices.as_slice());

    if song_changed || type_changed || p1_changed {
        state.cached_chart_ix_p1 = chart_ix_for_steps_index(
            &state.cached_standard_chart_ixs,
            state.selected_steps_index,
            edits,
        );
    }
    if !is_versus {
        state.cached_chart_ix_p2 = None;
    } else if song_changed || type_changed || p2_changed || state.cached_chart_ix_p2.is_none() {
        // Recover from stale/missing P2 cache without requiring wheel movement.
        state.cached_chart_ix_p2 = chart_ix_for_steps_index(
            &state.cached_standard_chart_ixs,
            state.p2_selected_steps_index,
            edits,
        );
    }

    state.cached_song = Some(song.clone());
    state.cached_chart_type = chart_type;
    state.cached_steps_index_p1 = state.selected_steps_index;
    state.cached_steps_index_p2 = state.p2_selected_steps_index;
}

#[inline(always)]
fn displayed_chart_matches(
    displayed: Option<&DisplayedChart>,
    song: &Arc<SongData>,
    desired_ix: Option<usize>,
) -> bool {
    match (displayed, desired_ix) {
        (Some(d), Some(ix)) => Arc::ptr_eq(&d.song, song) && d.chart_ix == ix,
        (None, None) => true,
        _ => false,
    }
}

fn apply_initial_steps_for_song(
    state: &mut State,
    song: &SongData,
    target_chart_type: &str,
    chart_hash: Option<&str>,
) -> bool {
    if let Some(hash) = chart_hash
        && let Some(idx) = song.steps_index_for_chart_hash(target_chart_type, hash)
    {
        state.selected_steps_index = idx;
        if idx < STANDARD_DIFFICULTY_COUNT {
            state.preferred_difficulty_index = idx;
        }
        state.p2_selected_steps_index = state.selected_steps_index;
        state.p2_preferred_difficulty_index = state.preferred_difficulty_index;
        return true;
    }

    if let Some(idx) = song.best_steps_index(target_chart_type, state.preferred_difficulty_index) {
        state.selected_steps_index = idx;
    }
    if let Some(idx) = song.best_steps_index(target_chart_type, state.p2_preferred_difficulty_index)
    {
        state.p2_selected_steps_index = idx;
    } else {
        state.p2_selected_steps_index = state.selected_steps_index;
    }
    false
}

/// Apply loaded preferences to changed wheel slots, retaining unchanged charts.
/// The primary slot belongs to the active side in singles and P1 in versus.
pub fn apply_profile_preferences(state: &mut State, preferred_difficulties: [Option<usize>; 2]) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
        _ => None,
    };
    let chart_type = state.session.play_style.chart_type();
    if let Some(preferred) = preferred_difficulties[0] {
        state.preferred_difficulty_index = preferred;
        state.selected_steps_index = song
            .as_ref()
            .and_then(|song| song.best_steps_index(chart_type, preferred))
            .unwrap_or(preferred);
    }
    if let Some(preferred) = preferred_difficulties[1] {
        state.p2_preferred_difficulty_index = preferred;
        state.p2_selected_steps_index = song
            .as_ref()
            .and_then(|song| song.best_steps_index(chart_type, preferred))
            .unwrap_or(preferred);
    }
    trigger_immediate_refresh(state);
    prime_displayed_chart_data(state);
}

/// ITGmania's PlayerJoined selects the first playable chart for the new player.
pub fn apply_player_join(
    state: &mut State,
    session: SelectMusicSessionView,
    join_side: profile_data::PlayerSide,
    preferred_difficulties: [usize; 2],
) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.as_ref()),
        _ => None,
    };
    let plan = select_music_join_charts(
        SelectMusicJoinContext {
            active_side: session.player_side,
            join_side,
            selected_steps: state.selected_steps_index,
            preferred_difficulty: state.preferred_difficulty_index,
            p1_profile_preferred: preferred_difficulties[0],
            p2_profile_preferred: preferred_difficulties[1],
        },
        song,
        session.play_style,
    );
    state.session = session;
    state.selected_steps_index = plan.selected_steps;
    state.preferred_difficulty_index = plan.preferred_difficulty;
    state.p2_selected_steps_index = plan.p2_selected_steps;
    state.p2_preferred_difficulty_index = plan.p2_preferred_difficulty;

    trigger_immediate_refresh(state);
    prime_displayed_chart_data(state);
}

fn meter_sort_section_meter(sort_mode: WheelSortMode, section: Option<&str>) -> Option<u32> {
    if sort_mode != WheelSortMode::Meter {
        return None;
    }
    section?.parse().ok()
}

fn select_wheel_steps(state: &mut State, song: &SongData) {
    let chart_type = state.session.play_style.chart_type();
    let section = state.expanded_pack_name.as_deref().filter(|_| {
        !matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Random(_))
        )
    });
    let meter_index = meter_sort_section_meter(state.sort_mode, section)
        .and_then(|meter| song.steps_index_for_meter(chart_type, meter));
    if let Some(index) = meter_index
        .or_else(|| song.best_steps_index(chart_type, state.preferred_difficulty_index))
    {
        state.selected_steps_index = index;
    }
    if let Some(index) = meter_index
        .or_else(|| song.best_steps_index(chart_type, state.p2_preferred_difficulty_index))
    {
        state.p2_selected_steps_index = index;
    }
}

#[cfg(feature = "reference-tests")]
pub fn select_preferred_steps(state: &mut State) {
    if let Some(song) = focused_song(state).cloned() {
        select_wheel_steps(state, &song);
    }
}

fn rebuild_displayed_entries(state: &mut State) {
    state.wheel_sections.sync(&state.all_entries);
    fill_displayed_entries(
        &mut state.entries,
        &state.wheel_sections,
        state.expanded_series_name.as_deref(),
        state.expanded_pack_name.as_deref(),
        state.policy.interaction.wheel_style,
        state.policy.interaction.hide_inactive_series,
    );
    if state.policy.interaction.show_random_entries {
        let pool = state
            .random_song_pool
            .get_or_insert_with(RandomSongPool::default);
        pool.sync(&state.all_entries, state.session.play_style.chart_type());
        if !pool.is_empty() {
            state.entries.extend([
                MusicWheelEntry::Random(WheelRandomAction::Reveal),
                MusicWheelEntry::Random(WheelRandomAction::Portal),
            ]);
        }
    }
    state.chance_lock_velocity = None;
    state.portal_song = None;
    if state.entries.is_empty() {
        state.wheel_offset_from_selection = 0.0;
    }
    state.wheel_content_generation = next_wheel_content_generation();
}

fn clear_wheel_item_bg(state: &mut State) {
    state.last_requested_wheel_item_bg_paths.clear();
    state.wheel_item_bg_texture_keys.clear();
    state.wheel_item_bg_revision += 1;
    state.wheel_item_bg_layout = None;
}

/// Boundaries between contiguous song runs in the current immutable sort.
/// Reopening a section can skip hidden runs entirely. A replacement sort
/// rebuilds the boundaries and reuses their storage.
#[derive(Default)]
struct WheelSectionIndex {
    source: Arc<[MusicWheelEntry]>,
    boundaries: Vec<usize>,
    has_pack_headers: bool,
}

impl WheelSectionIndex {
    fn sync(&mut self, source: &Arc<[MusicWheelEntry]>) {
        if Arc::ptr_eq(&self.source, source) {
            return;
        }
        self.source = Arc::clone(source);
        self.boundaries.clear();
        self.has_pack_headers = false;
        for (index, entry) in source.iter().enumerate() {
            match entry {
                MusicWheelEntry::Song(_) => continue,
                MusicWheelEntry::PackHeader { .. } => self.has_pack_headers = true,
                MusicWheelEntry::Random(_) => {}
            }
            self.boundaries.push(index);
        }
    }
}

#[cfg(test)]
fn build_displayed_entries(
    all_entries: &[MusicWheelEntry],
    expanded_series_name: Option<&str>,
    expanded_pack_name: Option<&str>,
    wheel_style: deadsync_config::theme::SelectMusicWheelStyle,
    hide_inactive_series: bool,
) -> Vec<MusicWheelEntry> {
    let mut entries = Vec::with_capacity(all_entries.len());
    let mut sections = WheelSectionIndex::default();
    sections.sync(&Arc::from(all_entries));
    fill_displayed_entries(
        &mut entries,
        &sections,
        expanded_series_name,
        expanded_pack_name,
        wheel_style,
        hide_inactive_series,
    );
    entries
}

fn fill_displayed_entries(
    entries: &mut Vec<MusicWheelEntry>,
    sections: &WheelSectionIndex,
    expanded_series_name: Option<&str>,
    expanded_pack_name: Option<&str>,
    wheel_style: deadsync_config::theme::SelectMusicWheelStyle,
    hide_inactive_series: bool,
) {
    let all_entries = &sections.source;
    entries.clear();
    entries.reserve(all_entries.len());
    if !sections.has_pack_headers {
        entries.extend_from_slice(all_entries);
        return;
    }

    // Simply Love parity: IIDX pack focus hides every inactive pack and Series
    // header, while retaining the active pack's parent. `Hide Inactive Series`
    // only focuses a Series before drilling into one of its child packs.
    let show_only_active_pack = expanded_pack_name.is_some()
        && matches!(
            wheel_style,
            deadsync_config::theme::SelectMusicWheelStyle::Iidx
        );
    let focus_open_series =
        hide_inactive_series && expanded_series_name.is_some() && expanded_pack_name.is_none();
    let show_only_active_series_header = show_only_active_pack || focus_open_series;

    let mut show_songs = false;
    for (boundary, &index) in sections.boundaries.iter().enumerate() {
        let entry = &all_entries[index];
        match entry {
            MusicWheelEntry::PackHeader {
                name,
                pack_key,
                parent_series,
                ..
            } if pack_key.is_none() && parent_series.is_some() => {
                show_songs = false;
                if !show_only_active_series_header || expanded_series_name == Some(name.as_ref()) {
                    entries.push(entry.clone());
                }
            }
            MusicWheelEntry::PackHeader {
                name,
                pack_key,
                parent_series,
                ..
            } => {
                let section_key = pack_key.as_deref().unwrap_or_else(|| name.as_ref());
                let parent_is_open = parent_series
                    .as_deref()
                    .is_none_or(|parent| expanded_series_name == Some(parent));
                let pack_visible = parent_is_open
                    && (!focus_open_series || parent_series.as_deref() == expanded_series_name)
                    && (!show_only_active_pack || expanded_pack_name == Some(section_key));
                if pack_visible {
                    entries.push(entry.clone());
                }
                show_songs = pack_visible && expanded_pack_name == Some(section_key);
            }
            MusicWheelEntry::Song(_) => unreachable!("song entries are inside the indexed runs"),
            MusicWheelEntry::Random(_) => entries.push(entry.clone()),
        }
        if show_songs {
            let end = sections
                .boundaries
                .get(boundary + 1)
                .copied()
                .unwrap_or(all_entries.len());
            entries.extend_from_slice(&all_entries[index + 1..end]);
        }
    }
}

#[inline(always)]
fn selected_song_arc(state: &State) -> Option<Arc<SongData>> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
        _ => None,
    }
}

/// The currently playable song, including the stable preview of a Random row.
#[must_use]
pub fn focused_song(state: &State) -> Option<&Arc<SongData>> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => state.portal_song.as_ref(),
        _ => None,
    }
}

fn choose_random_song(state: &State, action: WheelRandomAction) -> Option<Arc<SongData>> {
    let session = state.session;
    let preferred = std::array::from_fn(|side| {
        session.joined[side].then_some(if side == 1 && session.play_style.is_versus() {
            state.p2_preferred_difficulty_index
        } else {
            state.preferred_difficulty_index
        })
    });
    let section = match action {
        WheelRandomAction::Portal => state.expanded_pack_name.as_deref(),
        WheelRandomAction::Reveal => None,
    };
    state
        .random_song_pool
        .as_ref()?
        .pick(preferred, section, deadlib_random::random_u64())
        .cloned()
}

fn prepare_portal_song(state: &mut State) {
    if state.portal_song.is_some() {
        return;
    }
    if let Some(song) = choose_random_song(state, WheelRandomAction::Portal) {
        select_wheel_steps(state, &song);
        state.portal_song = Some(song);
    }
}

fn song_choice(state: &State, song: Arc<SongData>) -> SongSelection {
    SongSelection {
        song,
        steps: [state.selected_steps_index, state.p2_selected_steps_index],
        preferred: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
    }
}

pub fn selected_song_choice(state: &State) -> Option<SongSelection> {
    focused_song(state).map(|song| song_choice(state, Arc::clone(song)))
}

fn reload_selected_song(state: &State) -> Option<ThemeEffect> {
    let Some(song) = selected_song_arc(state) else {
        return None;
    };
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Content(crate::SimplyLoveContentRequest::ReloadSong {
            simfile_path: song.simfile_path.clone(),
        }),
    ))
}

#[inline(always)]
fn song_delete_shortcut_allowed(state: &State) -> bool {
    state.policy.allow_song_deletion
        && state.nav_key_held_direction.is_none()
        && state.wheel_offset_from_selection.abs() < 0.0001
        && state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && state.song_delete_prompt.is_none()
        && !delayed_selection_updates_blocked(state)
        && matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_))
        )
}

fn begin_song_delete_prompt(state: &mut State) -> bool {
    if !song_delete_shortcut_allowed(state) {
        return false;
    }
    let Some(song) = selected_song_arc(state) else {
        return false;
    };
    let directory = song
        .simfile_path
        .parent()
        .unwrap_or(song.simfile_path.as_path())
        .display()
        .to_string();
    state.song_delete_prompt = Some(SongDeletePromptState {
        simfile_path: song.simfile_path.clone(),
        title: song.display_full_title(false),
        directory,
        yes_selected: false,
        pending: false,
        error: None,
    });
    clear_preview(state);
    clear_nav_hold(state);
    true
}

fn close_song_delete_prompt(state: &mut State) {
    state.song_delete_prompt = None;
    state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
    if state.policy.media.show_previews && !state.preview_music_muted {
        let song = selected_song_arc(state);
        sync_preview_song(state, song.as_ref(), state.policy.media.preview_loop, true);
    }
}

/// The song currently highlighted on the music wheel, if the cursor is on a
/// song (not a pack header). Used to resolve its per-song SMX pad background.
pub fn highlighted_song(state: &State) -> Option<Arc<SongData>> {
    focused_song(state).cloned()
}

fn difficulty_rows<'a>(
    state: &'a State,
    song: Option<&'a Arc<SongData>>,
) -> ([SelectMusicDifficultyRow<'a>; SELECT_MUSIC_DIFFICULTY_ROWS], [usize; MAX_PLAYERS]) {
    let chart_type = state.session.play_style.chart_type();
    let cached_song = song.filter(|song| {
        state
            .cached_song
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, song))
            && state.cached_chart_type == chart_type
    });
    let edits = cached_song
        .and_then(|song| {
            state.cached_edits.as_ref().filter(|cache| {
                Arc::ptr_eq(&cache.song, song) && cache.chart_type == chart_type
            })
        })
        .map_or(&[][..], |cache| cache.indices.as_slice());
    let count = NUM_STANDARD_DIFFICULTIES + edits.len();
    let selections = if song.is_some() {
        [state.selected_steps_index, state.p2_selected_steps_index]
    } else {
        [state.preferred_difficulty_index, state.p2_preferred_difficulty_index]
    }
    .map(|index| index.min(count - 1));
    let focus = if state.session.play_style.is_versus() {
        selections[0].max(selections[1])
    } else {
        selections[0]
    };
    let first = focus.saturating_sub(SELECT_MUSIC_DIFFICULTY_ROWS - 1);

    let rows = std::array::from_fn(|slot| {
        let step_index = first + slot;
        let chart = cached_song.and_then(|song| {
            chart_ix_for_steps_index(&state.cached_standard_chart_ixs, step_index, edits)
                .and_then(|chart_ix| song.charts.get(chart_ix))
        });
        SelectMusicDifficultyRow { step_index, chart }
    });
    (rows, selections)
}

pub(super) fn select_wheel_rows<'a>(
    entries: &'a [MusicWheelEntry],
    center: usize,
    translated: bool,
    is_expanded: impl Fn(&MusicWheelEntry) -> bool,
) -> [Option<SelectMusicWheelRow<'a>>; SELECT_MUSIC_WHEEL_ROWS] {
    if entries.is_empty() {
        return [None; SELECT_MUSIC_WHEEL_ROWS];
    }
    std::array::from_fn(|slot| {
        let offset = slot as isize - (SELECT_MUSIC_WHEEL_ROWS / 2) as isize;
        let entry = &entries[wheel_entry_index(center, offset, entries.len())];
        Some(match entry {
            MusicWheelEntry::Song(song) => SelectMusicWheelRow {
                title: song.display_title(translated),
                subtitle: song.display_subtitle(translated),
                artist: if translated && !song.translit_artist.trim().is_empty() {
                    &song.translit_artist
                } else {
                    &song.artist
                },
                song_count: None,
                expanded: false,
                action: None,
            },
            MusicWheelEntry::PackHeader { name, song_count, .. } => SelectMusicWheelRow {
                title: name,
                subtitle: "",
                artist: "",
                song_count: Some(*song_count),
                expanded: is_expanded(entry),
                action: None,
            },
            MusicWheelEntry::Random(action) => SelectMusicWheelRow {
                title: "",
                subtitle: "",
                artist: "",
                song_count: None,
                expanded: false,
                action: Some(match action {
                    WheelRandomAction::Reveal => SelectMusicWheelAction::RevealSong,
                    WheelRandomAction::Portal => SelectMusicWheelAction::PreviewedSong,
                }),
            },
        })
    })
}

/// Read the wheel and prepared chart and media data without cloning songs or rebuilding caches.
pub fn select_music_view<'a>(
    state: &'a State,
    stage_number: usize,
    loaded_banner: Option<&'a Arc<str>>,
) -> SelectMusicView<'a> {
    let translated = state.music_wheel.translated_titles;
    let rows = select_wheel_rows(&state.entries, state.selected_index, translated, |entry| {
        if entry.is_series_header() {
            matches!(entry, MusicWheelEntry::PackHeader { name, .. }
                if state.expanded_series_name.as_deref() == Some(name.as_ref()))
        } else {
            entry.section_key().is_some_and(|key| {
                state.expanded_pack_name.as_deref() == Some(key)
            })
        }
    });
    let song = focused_song(state);
    let play_style = state.session.play_style;
    let charts = immediate_selected_charts(state, play_style);
    let (difficulty_rows, step_indexes) = difficulty_rows(state, song);
    let prompt = if state.reload_ui.is_some() || delayed_selection_updates_blocked(state) {
        SelectMusicPrompt::Hidden
    } else {
        match state.song_launch_prompt {
            SongLaunchPrompt::Hidden => SelectMusicPrompt::Hidden,
            SongLaunchPrompt::OfferOptions => SelectMusicPrompt::OfferOptions,
            SongLaunchPrompt::EnteringOptions => SelectMusicPrompt::EnteringOptions,
        }
    };
    SelectMusicView {
        session_style: deadsync_theme::select_music::SessionStyleView {
            double: play_style.is_double(),
            versus: play_style.is_versus(),
            primary_side: profile_data::player_side_index(state.session.player_side),
        },
        rows,
        wheel_offset: state.wheel_offset_from_selection,
        wheel_locked: state.chance_lock_velocity.is_some(),
        sort: {
            use deadsync_theme::select_music::SelectMusicSortView as Sort;
            match state.sort_mode {
                WheelSortMode::Series => Sort::Series,
                WheelSortMode::Group => Sort::Group,
                WheelSortMode::Title => Sort::Title,
                WheelSortMode::Artist => Sort::Artist,
                WheelSortMode::Genre => Sort::Genre,
                WheelSortMode::Bpm => Sort::Bpm,
                WheelSortMode::Length => Sort::Length,
                WheelSortMode::Meter => Sort::Meter,
                WheelSortMode::Popularity => Sort::Popularity { side: None },
                WheelSortMode::Recent => Sort::Recent { side: None },
                WheelSortMode::TopGrades => Sort::TopGrades { side: None },
                WheelSortMode::PopularityP1 | WheelSortMode::PopularityP2 => Sort::Popularity {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::PopularityP2)),
                },
                WheelSortMode::RecentP1 | WheelSortMode::RecentP2 => Sort::Recent {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::RecentP2)),
                },
                WheelSortMode::TopGradesP1 | WheelSortMode::TopGradesP2 => Sort::TopGrades {
                    side: Some(usize::from(state.sort_mode == WheelSortMode::TopGradesP2)),
                },
                WheelSortMode::Favorites(side) => Sort::Favorites {
                    side: usize::from(side == profile_data::PlayerSide::P2),
                },
                WheelSortMode::Playlist => Sort::Playlist,
            }
        },
        selection_beat: selection_anim_beat(state),
        song: song.map(|song| SelectMusicSongView {
            music_length_seconds: song.music_length_seconds,
            title: song.display_title(translated),
            subtitle: song.display_subtitle(translated),
            artist: if translated && !song.translit_artist.is_empty() {
                &song.translit_artist
            } else {
                &song.artist
            },
            display_bpm: &song.display_bpm,
            display_bpm_range: song.chart_display_bpm_range(charts[if play_style.is_versus() {
                profile_data::player_side_index(state.session.player_side)
            } else { 0 }]),
        }),
        banner_texture: loaded_banner.filter(|key| {
            state.policy.media.show_banners && key.as_ref() == state.current_banner_key.as_ref()
        }),
        players: std::array::from_fn(|side| {
            let slot = if play_style.is_versus() { side } else { 0 };
            let joined = state.session.joined[side];
            let chart = charts[slot].filter(|_| joined);
            SelectMusicPlayerView {
                joined,
                name: state.profiles.display_names[side].as_ref(),
                chart,
                step_index: step_indexes[slot],
                local_records: state.scoreboxes[side]
                    .local_records(chart.map(|chart| chart.short_hash.as_str())),
            }
        }),
        difficulty_rows,
        stage_number: state.policy.presentation.show_stage_display.then_some(stage_number),
        music_rate: state.session.music_rate,
        prompt,
    }
}

fn song_entry_index(entries: &[MusicWheelEntry], target_song: &Arc<SongData>) -> Option<usize> {
    entries
        .iter()
        .position(|e| matches!(e, MusicWheelEntry::Song(song) if Arc::ptr_eq(song, target_song)))
}

fn first_song_entry_index(entries: &[MusicWheelEntry]) -> Option<usize> {
    entries
        .iter()
        .position(|entry| matches!(entry, MusicWheelEntry::Song(_)))
}

fn group_name_for_song(
    grouped_entries: &[MusicWheelEntry],
    target_song: &Arc<SongData>,
) -> Option<Arc<str>> {
    let mut current_pack_key: Option<&Arc<str>> = None;
    for entry in grouped_entries {
        match entry {
            MusicWheelEntry::PackHeader {
                pack_key: None,
                parent_series: Some(_),
                ..
            } => {}
            MusicWheelEntry::PackHeader { name, pack_key, .. } => {
                current_pack_key = Some(pack_key.as_ref().unwrap_or(name));
            }
            MusicWheelEntry::Song(song) => {
                if Arc::ptr_eq(song, target_song) {
                    return current_pack_key.map(Arc::clone);
                }
            }
            MusicWheelEntry::Random(_) => {}
        }
    }
    None
}

fn series_name_for_song(
    series_entries: &[MusicWheelEntry],
    target_song: &Arc<SongData>,
) -> Option<Arc<str>> {
    let mut current_series: Option<&Arc<str>> = None;
    for entry in series_entries {
        match entry {
            MusicWheelEntry::PackHeader {
                pack_key: Some(_),
                parent_series,
                ..
            } => current_series = parent_series.as_ref(),
            MusicWheelEntry::PackHeader {
                parent_series: None,
                ..
            } => current_series = None,
            MusicWheelEntry::PackHeader { .. } => {}
            MusicWheelEntry::Song(song) if Arc::ptr_eq(song, target_song) => {
                return current_series.map(Arc::clone);
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    None
}

fn series_name_for_pack<'a>(
    series_entries: &'a [MusicWheelEntry],
    pack_key: &str,
) -> Option<&'a Arc<str>> {
    series_entries.iter().find_map(|entry| match entry {
        MusicWheelEntry::PackHeader {
            pack_key: Some(key),
            parent_series,
            ..
        } if key.as_ref() == pack_key => parent_series.as_ref(),
        _ => None,
    })
}

fn selected_group_header_for_folder_stats(
    state: &State,
) -> Option<(usize, &str, Option<&Arc<Path>>)> {
    if !matches!(
        state.sort_mode,
        WheelSortMode::Series | WheelSortMode::Group
    ) {
        return None;
    }
    let pack_index = match state.entries.get(state.selected_index)? {
        MusicWheelEntry::PackHeader {
            pack_key: Some(pack_key),
            ..
        } => state
            .folder_stats
            .pack_by_key
            .get(pack_key.as_ref())
            .copied(),
        MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        MusicWheelEntry::Song(song) => state
            .folder_stats
            .pack_by_song
            .get(&(Arc::as_ptr(song) as usize))
            .copied(),
    }?;
    let header_index = state.folder_stats.packs.get(pack_index)?.header_index;
    match state.group_entries.get(header_index)? {
        MusicWheelEntry::PackHeader {
            name, banner_path, ..
        } => Some((pack_index, name.as_ref(), banner_path.as_ref())),
        MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => None,
    }
}

#[inline(always)]
fn folder_stats_preferred_difficulty(preferred_idx: usize) -> &'static str {
    STANDARD_DIFFICULTY_NAMES[preferred_idx.min(NUM_STANDARD_DIFFICULTIES.saturating_sub(1))]
}

fn build_folder_stats_summary(
    state: &State,
    pack_index: usize,
    side: profile_data::PlayerSide,
    target_chart_type: &str,
    difficulty: &str,
) -> score_data::FolderStatsSummary {
    let chart_type_index = ["dance-single", "dance-double", "pump-single", "pump-double"]
        .iter()
        .position(|chart_type| target_chart_type.eq_ignore_ascii_case(chart_type));
    let side_index = profile_data::player_side_index(side);
    if let Some(chart_type_index) = chart_type_index {
        let cached = {
            let summaries = state.folder_stats.summaries.borrow();
            summaries
                .get(pack_index)
                .and_then(|pack| pack.by_side_chart[side_index][chart_type_index].get(difficulty))
                .copied()
        };
        if let Some(summary) = cached {
            return summary;
        }
    }

    let Some(pack) = state.folder_stats.packs.get(pack_index) else {
        return score_data::FolderStatsSummary::default();
    };
    let history = &state.history.sides[side_index];
    let songs = state.group_entries[pack.entry_range.clone()]
        .iter()
        .filter_map(|entry| match entry {
            MusicWheelEntry::Song(song) => Some(song.as_ref()),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        });
    let summary = score_data::folder_stats_summary(songs, target_chart_type, difficulty, |hash| {
        history_score(history, hash)
    });
    if let Some(chart_type_index) = chart_type_index
        && let Some(pack) = state
            .folder_stats
            .summaries
            .borrow_mut()
            .get_mut(pack_index)
    {
        pack.by_side_chart[side_index][chart_type_index].insert(difficulty.to_owned(), summary);
    }
    summary
}

#[inline(always)]
fn alpha_group_label(bucket: u8) -> String {
    match bucket {
        0 => tr("SelectMusic", "AlphaGroupOther").to_string(),
        1 => tr("SelectMusic", "AlphaGroupDigits").to_string(),
        b => alpha_group_char(b).unwrap_or('?').to_string(),
    }
}

fn song_sort_group_label(group: &SongSortGroup) -> String {
    match group {
        SongSortGroup::Title(bucket) | SongSortGroup::Artist(bucket) => alpha_group_label(*bucket),
        SongSortGroup::Genre(Some(genre)) => genre.clone(),
        SongSortGroup::Genre(None) => tr("SelectMusic", "UnknownGenre").to_string(),
        SongSortGroup::Bpm { lo, hi } => format!("{lo:03}-{hi:03}"),
        SongSortGroup::Length { lo, hi } => {
            format!("{}-{}", format_chart_length(*lo), format_chart_length(*hi))
        }
        // ITGmania's SORT_METER uses %d. These names also identify the
        // opened section and its selected chart, so preserve the full meter.
        SongSortGroup::Meter(Some(meter)) => meter.to_string(),
        SongSortGroup::Meter(None) => tr("SelectMusic", "NotAvailable").to_string(),
    }
}

#[inline(always)]
fn first_header_name(entries: &[MusicWheelEntry]) -> Option<Arc<str>> {
    entries.iter().find_map(|e| match e {
        MusicWheelEntry::PackHeader {
            pack_key: None,
            parent_series: Some(_),
            ..
        } => None,
        MusicWheelEntry::PackHeader { name, pack_key, .. } => {
            Some(Arc::clone(pack_key.as_ref().unwrap_or(name)))
        }
        MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => None,
    })
}

const fn write_header_song_count(
    entries: &mut [MusicWheelEntry],
    header_index: Option<usize>,
    count: usize,
) {
    let Some(header_index) = header_index else {
        return;
    };
    if let MusicWheelEntry::PackHeader { song_count, .. } = &mut entries[header_index] {
        *song_count = count;
    }
}

fn songs_from_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<Arc<SongData>> {
    grouped_entries
        .iter()
        .filter_map(|e| match e {
            MusicWheelEntry::Song(song) => Some(song.clone()),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        })
        .collect()
}

struct SeriesPackEntries {
    sort_key: String,
    series: Option<String>,
    entries: Vec<MusicWheelEntry>,
}

enum SeriesTopLevel {
    Pack(SeriesPackEntries),
    Series {
        name: String,
        packs: Vec<SeriesPackEntries>,
    },
}

fn series_pack_entries(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
    source: SelectMusicSeriesSource,
) -> Vec<SeriesPackEntries> {
    let starts: Vec<usize> = group_entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            matches!(entry, MusicWheelEntry::PackHeader { .. }).then_some(index)
        })
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| {
            let end = starts
                .get(index + 1)
                .copied()
                .unwrap_or(group_entries.len());
            let MusicWheelEntry::PackHeader {
                original_index,
                name,
                ..
            } = &group_entries[*start]
            else {
                return None;
            };
            let pack = packs.get(*original_index)?;
            let sort_title = pack.sort_title.trim();
            let sort_key = if sort_title.is_empty() {
                name
            } else {
                sort_title
            };
            let series = match source {
                SelectMusicSeriesSource::PackIni => pack.series.trim(),
                SelectMusicSeriesSource::Folder => pack.folder_series.trim(),
            };
            let series = (!series.is_empty()).then(|| series.to_string());
            Some(SeriesPackEntries {
                sort_key: sort_key.to_ascii_lowercase(),
                series,
                entries: group_entries[*start..end].to_vec(),
            })
        })
        .collect()
}

fn push_series_pack(
    entries: &mut Vec<MusicWheelEntry>,
    mut pack: SeriesPackEntries,
    parent_series: Option<&str>,
) {
    if let Some(MusicWheelEntry::PackHeader {
        parent_series: parent,
        ..
    }) = pack.entries.first_mut()
    {
        *parent = parent_series.map(Arc::from);
    }
    entries.extend(pack.entries);
}

fn build_series_grouped_entries_from(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
    source: SelectMusicSeriesSource,
) -> Vec<MusicWheelEntry> {
    let mut series = FxHashMap::<String, Vec<SeriesPackEntries>>::default();
    let mut top_level = Vec::new();
    for pack in series_pack_entries(group_entries, packs, source) {
        if let Some(name) = pack.series.clone() {
            series.entry(name).or_default().push(pack);
        } else {
            top_level.push(SeriesTopLevel::Pack(pack));
        }
    }
    for (name, mut packs) in series {
        packs.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        top_level.push(SeriesTopLevel::Series { name, packs });
    }
    top_level.sort_by_cached_key(|entry| match entry {
        SeriesTopLevel::Pack(pack) => pack.sort_key.clone(),
        SeriesTopLevel::Series { name, .. } => name.to_ascii_lowercase(),
    });

    let mut entries = Vec::with_capacity(group_entries.len().saturating_add(top_level.len()));
    for entry in top_level {
        match entry {
            SeriesTopLevel::Pack(pack) => push_series_pack(&mut entries, pack, None),
            SeriesTopLevel::Series { name, packs } => {
                let banner_path = packs.first().and_then(|pack| match pack.entries.first() {
                    Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.clone(),
                    _ => None,
                });
                let song_count = packs
                    .iter()
                    .flat_map(|pack| pack.entries.iter())
                    .filter(|entry| matches!(entry, MusicWheelEntry::Song(_)))
                    .count();
                let name: Arc<str> = Arc::from(name.as_str());
                entries.push(MusicWheelEntry::PackHeader {
                    name: Arc::clone(&name),
                    // Simply Love inherits one white parent-section color;
                    // child packs keep their original song-group indices.
                    original_index: 0,
                    banner_path,
                    song_count,
                    pack_key: None,
                    parent_series: Some(Arc::clone(&name)),
                });
                for pack in packs {
                    push_series_pack(&mut entries, pack, Some(&name));
                }
            }
        }
    }
    entries
}

#[cfg(test)]
fn build_series_grouped_entries(
    group_entries: &[MusicWheelEntry],
    packs: &[SongPack],
) -> Vec<MusicWheelEntry> {
    build_series_grouped_entries_from(group_entries, packs, SelectMusicSeriesSource::PackIni)
}

fn song_group_color_indices(packs: &[SongPack]) -> Vec<usize> {
    // ITGmania assigns SongGroupColor from the case-sensitive std::map that
    // holds physical group folders, before applying pack.ini SortTitle.
    let mut group_order = (0..packs.len()).collect::<Vec<_>>();
    group_order.sort_by(|&left, &right| packs[left].group_name.cmp(&packs[right].group_name));
    let mut color_indices = vec![0; packs.len()];
    for (color_index, pack_index) in group_order.into_iter().enumerate() {
        color_indices[pack_index] = color_index;
    }
    color_indices
}

fn single_header_song_entries(
    header: String,
    songs: impl IntoIterator<Item = Arc<SongData>>,
) -> Vec<MusicWheelEntry> {
    let songs: Vec<Arc<SongData>> = songs.into_iter().collect();
    let count = songs.len();
    let mut entries = Vec::with_capacity(count.saturating_add(1));
    entries.push(MusicWheelEntry::PackHeader {
        name: Arc::from(header),
        original_index: 0,
        banner_path: None,
        song_count: count,
        pack_key: None,
        parent_series: None,
    });
    entries.extend(songs.into_iter().map(MusicWheelEntry::Song));
    entries
}

fn grouped_song_entries(groups: Vec<GroupedSongs>) -> Vec<MusicWheelEntry> {
    let mut entries = Vec::with_capacity(
        groups
            .iter()
            .map(|group| group.songs.len().saturating_add(1))
            .sum(),
    );
    for (header_idx, group) in groups.into_iter().enumerate() {
        entries.push(MusicWheelEntry::PackHeader {
            name: Arc::from(song_sort_group_label(&group.group)),
            original_index: header_idx,
            banner_path: None,
            song_count: group.songs.len(),
            pack_key: None,
            parent_series: None,
        });
        entries.extend(group.songs.into_iter().map(MusicWheelEntry::Song));
    }
    entries
}

fn build_title_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(title_grouped_songs(songs_from_entries(grouped_entries)))
}

fn build_artist_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(artist_grouped_songs(songs_from_entries(grouped_entries)))
}

fn build_genre_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(genre_grouped_songs(
        songs_from_entries(grouped_entries),
        tr("SelectMusic", "UnknownGenre").as_ref(),
    ))
}

const RANDOM_BPM_CYCLE_SPEED: f32 = 0.2;

fn random_bpm_cycle(elapsed: f32) -> u32 {
    (elapsed / RANDOM_BPM_CYCLE_SPEED) as u32
}

fn random_bpm_cycle_text(elapsed: f32) -> Arc<str> {
    let cycle = random_bpm_cycle(elapsed);
    // Deterministic per-cycle "random" via integer hash (Knuth multiplicative)
    let hash = cycle.wrapping_mul(2_654_435_761);
    if hash.is_multiple_of(10) {
        cached_str_ref("???")
    } else {
        cached_u32_text(hash % 1000)
    }
}

/// Formats a BPM range with music rate applied, matching Simply Love's
/// `StringifyDisplayBPMs` semantics: integers at 1.0x, one decimal otherwise.
fn format_bpm_with_rate(range: Option<(f64, f64)>, music_rate: f32) -> Arc<str> {
    let Some((lo, hi)) = range else {
        return cached_str_ref("");
    };
    let rate_f32 = if music_rate.is_finite() && music_rate > 0.0 {
        music_rate
    } else {
        1.0
    };
    let key = (lo.to_bits(), hi.to_bits(), rate_f32.to_bits());
    cached_last_text(&BPM_TEXT_LAST, key, || {
        format_bpm_with_rate_hashed(lo, hi, rate_f32)
    })
}

fn format_bpm_with_rate_hashed(lo: f64, hi: f64, rate: f32) -> Arc<str> {
    cached_text(
        &BPM_TEXT_CACHE,
        (lo.to_bits(), hi.to_bits(), rate.to_bits()),
        TEXT_CACHE_LIMIT,
        || format_display_bpm_range(Some((lo, hi)), rate),
    )
}

#[inline(always)]
fn stats_unknown_text(entry_opt: Option<&MusicWheelEntry>) -> Arc<str> {
    if matches!(entry_opt, Some(MusicWheelEntry::Song(_))) {
        cached_str_ref("?")
    } else {
        cached_str_ref("")
    }
}

#[inline(always)]
fn chart_panel_stats(
    chart: Option<&ChartData>,
    entry_opt: Option<&MusicWheelEntry>,
) -> (
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
    Arc<str>,
) {
    if let Some(c) = chart {
        (
            cached_u32_text(c.stats.total_steps),
            cached_u32_text(c.stats.jumps),
            cached_u32_text(c.stats.holds),
            cached_u32_text(c.mines_nonfake),
            cached_u32_text(c.stats.hands),
            cached_u32_text(c.stats.rolls),
            cached_u32_text(c.meter),
        )
    } else {
        let unknown = cached_str_ref("?");
        (
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown.clone(),
            unknown,
            stats_unknown_text(entry_opt),
        )
    }
}

fn build_bpm_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(bpm_grouped_songs(songs_from_entries(grouped_entries)))
}

fn build_length_grouped_entries(grouped_entries: &[MusicWheelEntry]) -> Vec<MusicWheelEntry> {
    grouped_song_entries(length_grouped_songs(songs_from_entries(grouped_entries)))
}

fn build_meter_grouped_entries(
    grouped_entries: &[MusicWheelEntry],
    chart_type: &str,
) -> Vec<MusicWheelEntry> {
    grouped_song_entries(meter_grouped_songs(
        songs_from_entries(grouped_entries),
        chart_type,
    ))
}

fn build_popularity_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_popular(
        history
            .machine_played_chart_counts
            .iter()
            .map(|(hash, count)| (hash.as_str(), *count)),
        POPULAR_SONGS_TO_SHOW,
        true,
        workspace,
        song_title_cmp,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        tr("SelectMusic", "MostPopular").to_string(),
        workspace
            .drain_popular()
            .map(|(song_ix, _)| Arc::clone(&songs[song_ix])),
    )
}

fn build_recent_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_recent(
        history
            .machine_recent_chart_hashes
            .iter()
            .map(String::as_str),
        RECENT_SONGS_TO_SHOW,
        workspace,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        tr("SelectMusic", "RecentlyPlayed").to_string(),
        workspace
            .drain_recent_song_indices()
            .map(|song_ix| Arc::clone(&songs[song_ix])),
    )
}

fn build_top_grades_grouped_entries(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    chart_type: &str,
    history: &SelectMusicHistoryView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_top_grades(
        chart_type,
        |chart_hash, out| {
            for side_history in &history.sides {
                if let Some(score) = history_score(side_history, chart_hash) {
                    out.push(score);
                }
            }
        },
        workspace,
        song_title_cmp,
    );

    let mut entries: Vec<MusicWheelEntry> =
        Vec::with_capacity(workspace.top_grades().len().saturating_add(20));
    let mut current_group: Option<Arc<str>> = None;
    let mut current_header_index: Option<usize> = None;
    let mut current_count = 0usize;
    let mut header_idx = 0usize;
    let songs = ranking.songs();

    for (song_ix, best) in workspace.drain_top_grades() {
        let unplayed;
        let group_name = match best {
            Some(g) => score_data::grade_group_name(g),
            None => {
                unplayed = tr("SelectMusic", "Unplayed");
                unplayed.as_ref()
            }
        };
        if current_group.as_deref() != Some(group_name) {
            write_header_song_count(&mut entries, current_header_index, current_count);
            let name = Arc::from(group_name);
            entries.push(MusicWheelEntry::PackHeader {
                name: Arc::clone(&name),
                original_index: header_idx,
                banner_path: None,
                song_count: 0,
                pack_key: None,
                parent_series: None,
            });
            current_header_index = Some(entries.len() - 1);
            current_group = Some(name);
            current_count = 0;
            header_idx += 1;
        }
        current_count += 1;
        entries.push(MusicWheelEntry::Song(Arc::clone(&songs[song_ix])));
    }

    write_header_song_count(&mut entries, current_header_index, current_count);
    entries
}

fn build_popularity_grouped_entries_for_profile(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    let header = format!("{} (Profile)", tr("SelectMusic", "MostPopular"));
    ranking.rank_popular(
        history
            .played_chart_counts
            .iter()
            .map(|(hash, count)| (hash.as_str(), *count)),
        POPULAR_SONGS_TO_SHOW,
        false,
        workspace,
        song_title_cmp,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        header,
        workspace
            .drain_popular()
            .map(|(song_ix, _)| Arc::clone(&songs[song_ix])),
    )
}

fn build_recent_grouped_entries_for_profile(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    let header = format!("{} (Profile)", tr("SelectMusic", "RecentlyPlayed"));
    ranking.rank_recent(
        history.recent_chart_hashes.iter().map(String::as_str),
        RECENT_SONGS_TO_SHOW,
        workspace,
    );
    let songs = ranking.songs();
    single_header_song_entries(
        header,
        workspace
            .drain_recent_song_indices()
            .map(|song_ix| Arc::clone(&songs[song_ix])),
    )
}

fn build_top_grades_grouped_entries_for_side(
    ranking: &score_data::SongRankingIndex<'_>,
    workspace: &mut score_data::SongRankingWorkspace,
    chart_type: &str,
    history: &SelectMusicHistorySideView,
) -> Vec<MusicWheelEntry> {
    ranking.rank_top_grades(
        chart_type,
        |chart_hash, out| {
            if let Some(score) = history_score(history, chart_hash) {
                out.push(score);
            }
        },
        workspace,
        song_title_cmp,
    );

    let mut entries: Vec<MusicWheelEntry> =
        Vec::with_capacity(workspace.top_grades().len().saturating_add(20));
    let mut current_group: Option<Arc<str>> = None;
    let mut current_header_index: Option<usize> = None;
    let mut current_count = 0usize;
    let mut header_idx = 0usize;
    let songs = ranking.songs();

    for (song_ix, best) in workspace.drain_top_grades() {
        let unplayed;
        let group_name = match best {
            Some(g) => score_data::grade_group_name(g),
            None => {
                unplayed = tr("SelectMusic", "Unplayed");
                unplayed.as_ref()
            }
        };
        if current_group.as_deref() != Some(group_name) {
            write_header_song_count(&mut entries, current_header_index, current_count);
            let name = Arc::from(group_name);
            entries.push(MusicWheelEntry::PackHeader {
                name: Arc::clone(&name),
                original_index: header_idx,
                banner_path: None,
                song_count: 0,
                pack_key: None,
                parent_series: None,
            });
            current_header_index = Some(entries.len() - 1);
            current_group = Some(name);
            current_count = 0;
            header_idx += 1;
        }
        current_count += 1;
        entries.push(MusicWheelEntry::Song(Arc::clone(&songs[song_ix])));
    }

    write_header_song_count(&mut entries, current_header_index, current_count);
    entries
}

fn build_favorites_view_entries(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    session: SelectMusicSessionView,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let p1_joined = session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = session.side_joined(profile_data::PlayerSide::P2);

    let pack_is_favorited = |pack_key: &str| -> bool {
        (p1_joined && favorites.pack_names[0].contains(pack_key))
            || (p2_joined && favorites.pack_names[1].contains(pack_key))
            || series_name_for_pack(series_entries, pack_key).is_some_and(|series| {
                (p1_joined && favorites.series_names[0].contains(series.as_ref()))
                    || (p2_joined && favorites.series_names[1].contains(series.as_ref()))
            })
    };

    let song_is_favorited = |song: &SongData| -> bool {
        song.charts.iter().any(|chart| {
            (p1_joined && favorites.chart_hashes[0].contains(&chart.short_hash))
                || (p2_joined && favorites.chart_hashes[1].contains(&chart.short_hash))
        })
    };

    let favorites_label = tr("SelectMusic", "Favorites");
    build_favorites_view_entries_with_label(
        grouped_entries,
        favorites_label.as_ref(),
        pack_is_favorited,
        song_is_favorited,
    )
}

fn build_favorites_view_entries_for_side(
    grouped_entries: &[MusicWheelEntry],
    series_entries: &[MusicWheelEntry],
    side: profile_data::PlayerSide,
    favorites: &profile_data::FavoriteSnapshot,
) -> Vec<MusicWheelEntry> {
    let side_index = profile_data::player_side_index(side);
    let pack_is_favorited = |pack_key: &str| {
        favorites.pack_names[side_index].contains(pack_key)
            || series_name_for_pack(series_entries, pack_key)
                .is_some_and(|series| favorites.series_names[side_index].contains(series.as_ref()))
    };
    let song_is_favorited = |song: &SongData| {
        song.charts
            .iter()
            .any(|chart| favorites.chart_hashes[side_index].contains(&chart.short_hash))
    };

    let favorites_label = tr("SelectMusic", "Favorites");
    build_favorites_view_entries_with_label(
        grouped_entries,
        favorites_label.as_ref(),
        pack_is_favorited,
        song_is_favorited,
    )
}

#[cfg(test)]
fn build_favorites_view_entries_with(
    grouped_entries: &[MusicWheelEntry],
    mut pack_is_favorited: impl FnMut(&str) -> bool,
    mut song_is_favorited: impl FnMut(&SongData) -> bool,
) -> Vec<MusicWheelEntry> {
    build_favorites_view_entries_with_label(
        grouped_entries,
        "Favorites",
        |pack_key| pack_is_favorited(pack_key),
        |song| song_is_favorited(song),
    )
}

fn build_favorites_view_entries_with_label(
    grouped_entries: &[MusicWheelEntry],
    favorites_label: &str,
    mut pack_is_favorited: impl FnMut(&str) -> bool,
    mut song_is_favorited: impl FnMut(&SongData) -> bool,
) -> Vec<MusicWheelEntry> {
    let mut current_header_index = None;
    let mut current_pack_is_favorited = false;
    let mut pack_ranges = Vec::<Range<usize>>::new();
    let mut loose_songs = Vec::new();

    for (index, entry) in grouped_entries.iter().enumerate() {
        match entry {
            MusicWheelEntry::PackHeader { pack_key, .. } => {
                if current_pack_is_favorited && let Some(header_index) = current_header_index {
                    pack_ranges.push(header_index..index);
                }
                current_header_index = Some(index);
                current_pack_is_favorited = pack_key.as_deref().is_some_and(&mut pack_is_favorited);
            }
            MusicWheelEntry::Song(song) => {
                if !current_pack_is_favorited && song_is_favorited(song) {
                    loose_songs.push(song.clone());
                }
            }
            MusicWheelEntry::Random(_) => {}
        }
    }
    if current_pack_is_favorited && let Some(header_index) = current_header_index {
        pack_ranges.push(header_index..grouped_entries.len());
    }

    loose_songs.sort_by_cached_key(|song| song_title_sort_key(song));
    pack_ranges.sort_by(|left, right| {
        ascii_case_insensitive_cmp(
            favorite_header_name(grouped_entries, left.start),
            favorite_header_name(grouped_entries, right.start),
        )
    });

    let total_capacity = loose_songs
        .len()
        .saturating_add(usize::from(!loose_songs.is_empty()))
        + pack_ranges
            .iter()
            .map(|range| range.end.saturating_sub(range.start))
            .sum::<usize>();
    let mut entries: Vec<MusicWheelEntry> = Vec::with_capacity(total_capacity);

    if !loose_songs.is_empty() {
        entries.push(MusicWheelEntry::PackHeader {
            name: Arc::from(favorites_label),
            original_index: 0,
            banner_path: None,
            song_count: loose_songs.len(),
            pack_key: None,
            parent_series: None,
        });
        entries.extend(loose_songs.into_iter().map(MusicWheelEntry::Song));
    }

    for range in pack_ranges {
        entries.push(grouped_entries[range.start].clone());
        for entry in &grouped_entries[range.start + 1..range.end] {
            if matches!(entry, MusicWheelEntry::Song(_)) {
                entries.push(entry.clone());
            }
        }
    }

    entries
}

fn favorite_header_name(entries: &[MusicWheelEntry], index: usize) -> &str {
    match entries.get(index) {
        Some(MusicWheelEntry::PackHeader { name, .. }) => name,
        Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_)) | None => "",
    }
}

#[inline(always)]
fn playlist_cache_entry<'a>(state: &'a State, id: &str) -> Option<&'a PlaylistCacheEntry> {
    state
        .playlist_library
        .iter()
        .find(|playlist| playlist.menu_entry.id == id)
}

fn refresh_recent_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.recent_entries =
        build_recent_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

fn refresh_popularity_cache(state: &mut State) {
    let songs = songs_from_entries(&state.group_entries);
    let ranking = score_data::SongRankingIndex::new(&songs);
    let mut workspace = score_data::SongRankingWorkspace::default();
    state.popularity_entries =
        build_popularity_grouped_entries(&ranking, &mut workspace, &state.history).into();
}

fn apply_wheel_sort(state: &mut State, sort_mode: WheelSortMode) {
    // Favorites are mutable while this sort is active, and the playlist sort
    // shows whichever playlist is active, so applying either again must still
    // rebuild the wheel.
    if state.sort_mode == sort_mode
        && !matches!(sort_mode, WheelSortMode::Favorites(_) | WheelSortMode::Playlist)
    {
        return;
    }

    let selected_song = selected_song_arc(state);
    let mut effective_sort_mode = sort_mode;
    if sort_mode != WheelSortMode::Series {
        state.expanded_series_name = None;
    }

    match sort_mode {
        WheelSortMode::Series => {
            state.all_entries = Arc::clone(&state.series_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.series_entries, song))
                .or_else(|| first_header_name(&state.series_entries));
            state.expanded_series_name = selected_song
                .as_ref()
                .and_then(|song| series_name_for_song(&state.series_entries, song))
                .or_else(|| {
                    state
                        .expanded_pack_name
                        .as_deref()
                        .and_then(|pack| series_name_for_pack(&state.series_entries, pack))
                        .map(Arc::clone)
                });
        }
        WheelSortMode::Group => {
            state.all_entries = Arc::clone(&state.group_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.group_entries, song))
                .or_else(|| first_header_name(&state.group_entries));
        }
        WheelSortMode::Title => {
            state.all_entries = Arc::clone(&state.title_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.title_entries, song))
                .or_else(|| first_header_name(&state.title_entries));
        }
        WheelSortMode::Artist => {
            state.all_entries = Arc::clone(&state.artist_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.artist_entries, song))
                .or_else(|| first_header_name(&state.artist_entries));
        }
        WheelSortMode::Genre => {
            state.all_entries = Arc::clone(&state.genre_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.genre_entries, song))
                .or_else(|| first_header_name(&state.genre_entries));
        }
        WheelSortMode::Bpm => {
            state.all_entries = Arc::clone(&state.bpm_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.bpm_entries, song))
                .or_else(|| first_header_name(&state.bpm_entries));
        }
        WheelSortMode::Length => {
            state.all_entries = Arc::clone(&state.length_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.length_entries, song))
                .or_else(|| first_header_name(&state.length_entries));
        }
        WheelSortMode::Meter => {
            state.all_entries = Arc::clone(&state.meter_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.meter_entries, song))
                .or_else(|| first_header_name(&state.meter_entries));
        }
        WheelSortMode::Popularity => {
            state.all_entries = Arc::clone(&state.popularity_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.popularity_entries, song))
                .or_else(|| first_header_name(&state.popularity_entries));
        }
        WheelSortMode::Recent => {
            state.all_entries = Arc::clone(&state.recent_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.recent_entries, song))
                .or_else(|| first_header_name(&state.recent_entries));
        }
        WheelSortMode::TopGrades => {
            state.all_entries = Arc::clone(&state.top_grades_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_entries, song))
                .or_else(|| first_header_name(&state.top_grades_entries));
        }
        WheelSortMode::PopularityP1 => {
            state.all_entries = Arc::clone(&state.popularity_p1_entries);
            state.expanded_pack_name = first_header_name(&state.popularity_p1_entries);
        }
        WheelSortMode::PopularityP2 => {
            state.all_entries = Arc::clone(&state.popularity_p2_entries);
            state.expanded_pack_name = first_header_name(&state.popularity_p2_entries);
        }
        WheelSortMode::RecentP1 => {
            state.all_entries = Arc::clone(&state.recent_p1_entries);
            state.expanded_pack_name = first_header_name(&state.recent_p1_entries);
        }
        WheelSortMode::RecentP2 => {
            state.all_entries = Arc::clone(&state.recent_p2_entries);
            state.expanded_pack_name = first_header_name(&state.recent_p2_entries);
        }
        WheelSortMode::TopGradesP1 => {
            state.all_entries = Arc::clone(&state.top_grades_p1_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_p1_entries, song))
                .or_else(|| first_header_name(&state.top_grades_p1_entries));
        }
        WheelSortMode::TopGradesP2 => {
            state.all_entries = Arc::clone(&state.top_grades_p2_entries);
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.top_grades_p2_entries, song))
                .or_else(|| first_header_name(&state.top_grades_p2_entries));
        }
        WheelSortMode::Favorites(side) => {
            // Simply Love's Preferred sort is per-player: the side whose Start
            // activated Favorites determines which profile's list is shown.
            state.all_entries = build_favorites_view_entries_for_side(
                &state.group_entries,
                &state.series_entries,
                side,
                &state.favorites,
            )
            .into();
            state.expanded_pack_name = selected_song
                .as_ref()
                .and_then(|song| group_name_for_song(&state.all_entries, song))
                .or_else(|| first_header_name(&state.all_entries));
        }
        WheelSortMode::Playlist => {
            let active = state.active_playlist_id.as_deref();
            let playlist_entries = if active == Some(requests::REQUESTS_PLAYLIST_ID) {
                requests::playlist_entries(state)
            } else {
                active
                    .and_then(|active_id| playlist_cache_entry(state, active_id))
                    .map(|playlist| Arc::clone(&playlist.entries))
            };
            if let Some(playlist_entries) = playlist_entries {
                state.playlist_entries = playlist_entries;
                state.all_entries = Arc::clone(&state.playlist_entries);
                state.expanded_pack_name = selected_song
                    .as_ref()
                    .and_then(|song| group_name_for_song(&state.playlist_entries, song))
                    .or_else(|| first_header_name(&state.playlist_entries));
            } else {
                effective_sort_mode = WheelSortMode::Group;
                state.active_playlist_id = None;
                state.all_entries = Arc::clone(&state.group_entries);
                state.expanded_pack_name = selected_song
                    .as_ref()
                    .and_then(|song| group_name_for_song(&state.group_entries, song))
                    .or_else(|| first_header_name(&state.group_entries));
            }
        }
    }

    state.sort_mode = effective_sort_mode;
    rebuild_displayed_entries(state);

    state.selected_index = if let Some(song) = selected_song.as_ref() {
        song_entry_index(&state.entries, song).unwrap_or_else(|| {
            state
                .selected_index
                .min(state.entries.len().saturating_sub(1))
        })
    } else {
        state
            .selected_index
            .min(state.entries.len().saturating_sub(1))
    };

    if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned() {
        select_wheel_steps(state, song.as_ref());
    }

    state.prev_selected_index = state.selected_index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
    state.cached_song = None;
    state.cached_chart_ix_p1 = None;
    state.cached_chart_ix_p2 = None;
    state.cached_edits = None;
    state.cached_standard_chart_ixs = [None; NUM_STANDARD_DIFFICULTIES];
}

/// Synchronizes shell-owned elapsed values and their retained presentation.
pub fn sync_elapsed(state: &mut State, session_elapsed: f32, gameplay_elapsed: f32) {
    state.session_elapsed = session_elapsed;
    state.gameplay_elapsed = gameplay_elapsed;
    state.session_timer.sync(session_elapsed);
    state.gameplay_timer.sync(gameplay_elapsed);
}

/// Premium Free replaces the normal elapsed session clock with its countdown.
pub fn sync_premium_free_countdown(state: &mut State, seconds_left: Option<u32>) {
    if let Some(seconds_left) = seconds_left {
        state.session_timer.sync(seconds_left as f32);
    }
}

pub fn has_selectable_songs(state: &State) -> bool {
    state
        .entries
        .iter()
        .any(|entry| matches!(entry, MusicWheelEntry::Song(_)))
}

#[inline(always)]
pub const fn elapsed_times(state: &State) -> (f32, f32) {
    (state.session_elapsed, state.gameplay_elapsed)
}

#[must_use]
pub fn init(init_view: SelectMusicInitView) -> State {
    let started = Instant::now();
    debug!("Preparing SelectMusic state...");
    let song_cache = &init_view.song_packs;

    let target_chart_type = init_view.session.play_style.chart_type();
    let total_packs = song_cache.len();
    let total_songs: usize = song_cache.iter().map(|p| p.songs.len()).sum();
    let interaction = init_view.policy.interaction;
    let new_pack_mode = interaction.new_pack_mode;
    let clear_new_packs_on_score = new_pack_mode == NewPackMode::HasScore;
    let joined_profile_ids = joined_local_profile_ids(init_view.session, &init_view.profiles);

    let mut all_entries = Vec::with_capacity(total_packs.saturating_add(total_songs));
    let mut scanned_pack_names = Vec::with_capacity(total_packs);
    let mut pack_total_seconds_by_index = vec![0.0_f64; total_packs];
    let pack_color_indices = song_group_color_indices(song_cache);
    let mut wheel_song_meta =
        FxHashMap::with_capacity_and_hasher(total_songs, deadlib_hash::FxBuildHasher::default());
    let mut scored_pack_names = FxHashSet::default();

    let last_played = init_view.last_played.clone();
    let max_diff_index = STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    let initial_diff_index = if max_diff_index == 0 {
        0
    } else {
        last_played.difficulty_index.min(max_diff_index)
    };

    let mut last_song_arc: Option<Arc<SongData>> = None;
    let mut last_pack_key: Option<Arc<str>> = None;
    let last_path = last_played.song_music_path.as_deref();

    let mut matched_packs = 0usize;
    let mut matched_songs = 0usize;

    // Filter and build entries in one pass
    for (i, pack) in song_cache.iter().enumerate() {
        let mut pack_key: Option<String> = None;
        let mut pack_header_index: Option<usize> = None;
        let mut pack_song_count = 0usize;
        let mut pack_total_seconds = 0.0_f64;
        let mut pack_has_cached_score = false;

        for song in &pack.songs {
            let mut has_target_chart_type = false;
            let mut has_edit = false;
            for chart in &song.charts {
                if !chart.chart_type.eq_ignore_ascii_case(target_chart_type) {
                    continue;
                }
                has_target_chart_type = true;
                if chart.difficulty.eq_ignore_ascii_case("edit") {
                    has_edit = true;
                    break;
                }
            }
            if !has_target_chart_type {
                continue;
            }
            let is_itl_unlock_pack = song_pack_and_dir_name(song)
                .is_some_and(|(pack_dir, _)| score_data::is_itl_unlocks_pack(pack_dir));
            wheel_song_meta.insert(
                Arc::as_ptr(song) as usize,
                music_wheel::wheel_song_meta(
                    song,
                    target_chart_type,
                    has_edit,
                    is_itl_unlock_pack,
                    pack.sync_pref,
                ),
            );
            if clear_new_packs_on_score
                && !pack_has_cached_score
                && song_has_cached_score(song, &init_view.history, init_view.session)
            {
                pack_has_cached_score = true;
            }

            let pack_key = pack_key.get_or_insert_with(|| {
                matched_packs += 1;
                let name = pack.name.clone();
                let key = pack.group_name.clone();
                all_entries.push(MusicWheelEntry::PackHeader {
                    name: Arc::from(name),
                    original_index: i,
                    banner_path: pack.banner_path.as_deref().map(Arc::from),
                    song_count: 0,
                    pack_key: Some(Arc::from(key.as_str())),
                    parent_series: None,
                });
                pack_header_index = Some(all_entries.len() - 1);
                key
            });

            pack_song_count += 1;
            matched_songs += 1;
            pack_total_seconds += f64::from(song_music_length(song));
            all_entries.push(MusicWheelEntry::Song(song.clone()));

            // Check for last played song
            if last_song_arc.is_none()
                && let Some(last_path) = last_path
                && song
                    .music_path
                    .as_ref()
                    .is_some_and(|p| p.to_string_lossy() == last_path)
            {
                last_song_arc = Some(song.clone());
                last_pack_key = Some(Arc::from(pack_key.as_str()));
            }
        }

        if let Some(key) = pack_key {
            write_header_song_count(&mut all_entries, pack_header_index, pack_song_count);
            // Compute cache for get_actors (HOT PATH OPTIMIZATION)
            if pack_has_cached_score {
                scored_pack_names.insert(key.clone());
            }
            scanned_pack_names.push(key);
            pack_total_seconds_by_index[i] = pack_total_seconds;
        }
    }

    let series_entries: Arc<[MusicWheelEntry]> = build_series_grouped_entries_from(
        &all_entries,
        song_cache.as_slice(),
        interaction.series_source,
    )
    .into();
    let title_entries = build_title_grouped_entries(&all_entries).into();
    let artist_entries = build_artist_grouped_entries(&all_entries).into();
    let genre_entries = build_genre_grouped_entries(&all_entries).into();
    let bpm_entries = build_bpm_grouped_entries(&all_entries).into();
    let length_entries = build_length_grouped_entries(&all_entries).into();
    let meter_entries = build_meter_grouped_entries(&all_entries, target_chart_type).into();
    let ranking_songs = songs_from_entries(&all_entries);
    let mut ranking = score_data::SongRankingIndex::new(&ranking_songs);
    ranking.prepare_song_order(song_title_cmp);
    let mut ranking_workspace = score_data::SongRankingWorkspace::default();
    let popularity_entries =
        build_popularity_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history)
            .into();
    let recent_entries =
        build_recent_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history).into();
    let top_grades_entries = build_top_grades_grouped_entries(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        &init_view.history,
    )
    .into();

    // Per-player sort entries use shell-prepared history and side-specific grades.
    let p1_history =
        &init_view.history.sides[profile_data::player_side_index(profile_data::PlayerSide::P1)];
    let p2_history =
        &init_view.history.sides[profile_data::player_side_index(profile_data::PlayerSide::P2)];
    let popularity_p1_entries: Arc<[MusicWheelEntry]> = if p1_history.available {
        build_popularity_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p1_history)
    } else {
        Vec::default()
    }
    .into();
    let popularity_p2_entries: Arc<[MusicWheelEntry]> = if p2_history.available {
        build_popularity_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p2_history)
    } else {
        Vec::default()
    }
    .into();
    let recent_p1_entries: Arc<[MusicWheelEntry]> = if p1_history.available {
        build_recent_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p1_history)
    } else {
        Vec::default()
    }
    .into();
    let recent_p2_entries: Arc<[MusicWheelEntry]> = if p2_history.available {
        build_recent_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p2_history)
    } else {
        Vec::default()
    }
    .into();
    let top_grades_p1_entries = build_top_grades_grouped_entries_for_side(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        p1_history,
    )
    .into();
    let top_grades_p2_entries = build_top_grades_grouped_entries_for_side(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        p2_history,
    )
    .into();
    let joined_favorites_entries = build_favorites_view_entries(
        &all_entries,
        &series_entries,
        init_view.session,
        &init_view.favorites,
    )
    .into();
    let song_lookup = (!init_view.playlists.is_empty())
        .then(|| build_playlist_song_lookup(&all_entries, &init_view.song_scan_roots));
    let playlist_library = song_lookup.as_ref().map_or_else(Vec::new, |lookup| {
        build_playlist_library(&init_view.playlists, lookup)
    });

    let mut known_packs = init_view.known_packs;
    let (new_pack_names, pending_profile) = sync_new_pack_names(
        &joined_profile_ids,
        scanned_pack_names,
        &scored_pack_names,
        new_pack_mode,
        &init_view.profiles,
        &mut known_packs,
    );
    // ITGmania falls back to the first selectable song and opens its group.
    let initial_expanded_pack_name = last_pack_key.or_else(|| first_header_name(&all_entries));
    let initial_sort = WheelSortMode::from(interaction.initial_sort);
    let group_entries: Arc<[MusicWheelEntry]> = all_entries.into();
    let cached_sort_capacity = [
        &group_entries,
        &series_entries,
        &title_entries,
        &artist_entries,
        &genre_entries,
        &bpm_entries,
        &length_entries,
        &meter_entries,
        &popularity_entries,
        &recent_entries,
        &top_grades_entries,
        &popularity_p1_entries,
        &popularity_p2_entries,
        &recent_p1_entries,
        &recent_p2_entries,
        &top_grades_p1_entries,
        &top_grades_p2_entries,
        &joined_favorites_entries,
    ]
    .into_iter()
    .map(|entries| entries.len())
    .max()
    .unwrap_or(0);
    let folder_stats = FolderStatsCache::new(&group_entries);

    let mut state = State {
        all_entries: Arc::clone(&group_entries),
        wheel_sections: WheelSectionIndex::default(),
        series_entries,
        group_entries,
        folder_stats,
        title_entries,
        artist_entries,
        genre_entries,
        bpm_entries,
        length_entries,
        meter_entries,
        popularity_entries,
        recent_entries,
        top_grades_entries,
        popularity_p1_entries,
        popularity_p2_entries,
        recent_p1_entries,
        recent_p2_entries,
        top_grades_p1_entries,
        top_grades_p2_entries,
        joined_favorites_entries,
        playlist_entries: Arc::from([]),
        song_lookup,
        requests: requests::Requests::default(),
        playlist_library,
        playlist_views: init_view.playlists,
        history: init_view.history,
        active_playlist_id: None,
        entries: Vec::with_capacity(
            cached_sort_capacity + 2 * usize::from(interaction.show_random_entries),
        ),
        wheel_content_generation: next_wheel_content_generation(),
        selected_index: 0,
        selected_steps_index: initial_diff_index,
        preferred_difficulty_index: initial_diff_index,
        p2_selected_steps_index: initial_diff_index,
        p2_preferred_difficulty_index: initial_diff_index,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        selection_animation_timer: 0.0,
        scorebox_cycle_clocks: Default::default(),
        scorebox_fetch_phase: Default::default(),
        wheel_offset_from_selection: 0.0,
        chance_lock_velocity: None,
        random_song_pool: None,
        portal_song: None,
        song_launch_prompt: SongLaunchPrompt::Hidden,
        exit_prompt: ExitPromptState::None,
        song_delete_prompt: None,
        reload_ui: None,
        song_search: select_music_menu::SongSearchState::Hidden,
        song_search_generation: 0,
        pending_search: Vec::new(),
        song_search_ignore_next_back_select: false,
        song_search_ignore_next_text: false,
        replay_overlay: select_music_menu::ReplayOverlayState::Hidden,
        lobby_overlay: lobby_overlay::OverlayState::Hidden,
        sync_overlay: SyncOverlayState::Hidden,
        pack_sync_overlay: crate::screens::pack_sync::OverlayState::Hidden,
        hard_tech_arena_enabled: false,
        hard_tech_arena_requested: false,
        test_input_overlay_visible: false,
        test_input_overlay: test_input::State::default(),
        pad_config_overlay_visible: false,
        pad_config_overlay: pad_config::State::default(),
        smx_applied: [None, None],
        smx_pads: std::array::from_fn(|_| SmxAssignmentPadView::default()),
        smx_pad_profile_events: Vec::new(),
        pad_config_intents: Vec::new(),
        pad_profiles: Default::default(),
        profile_picker: init_view.profile_picker,
        profile_switch_overlay: None,
        profile_switch_overlay_is_late_join: false,
        select_music_menu: select_music_menu::State::Hidden,
        leaderboard: select_music_menu::LeaderboardOverlayState::Hidden,
        downloads_overlay: select_music_menu::DownloadsOverlayState::Hidden,
        srpg_shop_overlay: select_music_menu::SrpgShopOverlayState::Hidden,
        sort_mode: WheelSortMode::Group,
        expanded_series_name: None,
        expanded_pack_name: initial_expanded_pack_name,
        last_replaygain_prewarmed_pack: None,
        pending_audio: Vec::new(),
        pending_profile,
        pending_sync: Vec::new(),
        pending_hardware: Vec::new(),
        pending_online: Vec::new(),
        bg: visual_style_bg::State::new(),
        labels: RefCell::new(SelectMusicLabels::load()),
        info_box_actor_cache: RefCell::new(InfoBoxActorCache::default()),
        panels: RefCell::default(),
        matrix_rating_cache: RefCell::new(MatrixRatingCache::default()),
        last_requested_banner_source: None,
        last_requested_cdtitle_source: None,
        last_requested_folder_stats_banner_source: None,
        last_requested_wheel_item_bg_paths: Vec::new(),
        wheel_item_bg_texture_keys: Vec::new(),
        wheel_item_bg_revision: 0,
        wheel_item_bg_layout: None,
        banner_high_quality_requested: false,
        cdtitle_spin_elapsed: 0.0,
        cdtitle_anim_elapsed: 0.0,
        current_banner_key: Arc::<str>::from("banner1.png"),
        current_cdtitle_key: None,
        last_requested_chart_hash: None,
        current_graph_mesh: None,
        current_graph_mesh_p2: None,
        displayed_chart_p1: None,
        displayed_chart_p2: None,
        last_requested_chart_hash_p2: None,
        last_refreshed_leaderboard_hash: None,
        last_refreshed_leaderboard_hash_p2: None,
        chord_mask_p1: 0,
        chord_mask_p2: 0,
        menu_chord_mask: 0,
        p1_chord_up_pressed_at: None,
        p1_chord_down_pressed_at: None,
        p2_chord_up_pressed_at: None,
        p2_chord_down_pressed_at: None,
        p1_select_held: false,
        p2_select_held: false,
        pattern_info: PatternInfoState::default(),
        menu_chord_left_pressed_at: None,
        menu_chord_right_pressed_at: None,
        wheel_nav_pressed: [[None; 2]; 2],
        exit_code: ExitCodeTracker::default(),
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        last_steps_nav_dir_p1: None,
        last_steps_nav_time_p1: None,
        last_steps_nav_dir_p2: None,
        last_steps_nav_time_p2: None,
        nav_key_held_direction: None,
        nav_key_held_elapsed: Duration::ZERO,
        fast_wheel_sound_elapsed: MUSIC_WHEEL_SOUND_INTERVAL,
        wheel_change_sound_handled: false,
        overlay_nav_held_direction: None,
        overlay_nav_held_since: None,
        overlay_nav_last_scrolled_at: None,
        srpg_tab_held: false,
        currently_playing_preview_song: None,
        currently_playing_preview_start_sec: None,
        currently_playing_preview_length_sec: None,
        audio_playback: deadsync_theme::views::AudioPlaybackView::default(),
        lobby_session: SelectMusicLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        arrow_bounce_offset: 0.0,
        policy: init_view.policy,
        session: init_view.session,
        profiles: init_view.profiles,
        last_played: init_view.last_played,
        favorites: init_view.favorites,
        known_packs,
        music_wheel: MusicWheelRuntimeView::default(),
        music_wheel_revision: 0,
        downloads: Vec::new(),
        srpg_shop_snapshot: Arc::default(),
        scoreboxes: Default::default(),
        scorebox_presentation: Default::default(),
        unlock_downloads_available: false,
        ready_song_reload_dirs: Vec::new(),
        sync_graph_mode: SyncGraphMode::PostKernelFingerprint,
        sync_graph_orientation: GraphOrientation::Vertical,
        sync_graph_origin: GraphOrigin::Bottom,
        sync_confidence_percent: 80,
        songs_root: init_view.songs_root,
        song_scan_roots: init_view.song_scan_roots,
        song_packs: init_view.song_packs,
        courses_root: init_view.courses_root,
        preview_music_muted: false,
        music_wheel_moved: false,
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        prev_selected_index: 0,
        time_since_selection_change: 0.0,
        lobby_notice_text: None,
        lobby_notice_time_left: 0.0,
        step_artist_cycle_base: 0.0,
        cached_song: None,
        cached_bpm_timeline: BpmTimeline::default(),
        cached_chart_type: "",
        cached_steps_index_p1: usize::MAX,
        cached_steps_index_p2: usize::MAX,
        cached_chart_ix_p1: None,
        cached_chart_ix_p2: None,
        cached_edits: None,
        cached_standard_chart_ixs: [None; NUM_STANDARD_DIFFICULTIES],
        wheel_song_meta,
        pack_total_seconds_by_index,
        pack_color_indices,
        new_pack_names,
    };

    // Index on the worker: cleaning every title is the part of setup that grows
    // with the library, and this runs on the render thread. Drained on `update`.
    state
        .pending_search
        .push(crate::SimplyLoveSongSearchRequest::BuildIndex {
            entries: Arc::clone(&state.group_entries),
        });

    let rebuild_started = Instant::now();
    rebuild_displayed_entries(&mut state);

    // Restore selection
    let restored_last_song = if let Some(last_song) = last_song_arc {
        if let Some(idx) = song_entry_index(&state.entries, &last_song) {
            state.selected_index = idx;
            true
        } else {
            false
        }
    } else {
        false
    };

    if !restored_last_song && let Some(idx) = first_song_entry_index(&state.entries) {
        state.selected_index = idx;
    }

    apply_wheel_sort(&mut state, initial_sort);
    let rebuild_dur = rebuild_started.elapsed();
    let built_entries_len = state.all_entries.len();
    let displayed_entries_len = state.entries.len();

    if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned() {
        let chart_hash = if restored_last_song {
            last_played.chart_hash.as_deref()
        } else {
            None
        };
        if apply_initial_steps_for_song(&mut state, song.as_ref(), target_chart_type, chart_hash) {
            state.prev_selected_index = state.selected_index;
            debug!(
                "SelectMusic state ready: chart_type={target_chart_type} matched {matched_songs} songs in {matched_packs}/{total_packs} packs ({} total songs), entries {built_entries_len}→{displayed_entries_len}, rebuild {:?}, total {:?}.",
                total_songs,
                rebuild_dur,
                started.elapsed()
            );
            return state;
        }
    }

    state.prev_selected_index = state.selected_index;
    debug!(
        "SelectMusic state ready: chart_type={target_chart_type} matched {matched_songs} songs in {matched_packs}/{total_packs} packs ({} total songs), entries {built_entries_len}→{displayed_entries_len}, rebuild {:?}, total {:?}.",
        total_songs,
        rebuild_dur,
        started.elapsed()
    );
    state
}

#[must_use]
pub fn init_placeholder() -> State {
    let session = SelectMusicSessionView::default();
    let last_played = SelectMusicLastPlayedView::default();
    let max_diff_index = STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    let initial_diff_index = if max_diff_index == 0 {
        0
    } else {
        last_played.difficulty_index.min(max_diff_index)
    };

    State {
        all_entries: Arc::from([]),
        wheel_sections: WheelSectionIndex::default(),
        series_entries: Arc::from([]),
        group_entries: Arc::from([]),
        folder_stats: FolderStatsCache::default(),
        title_entries: Arc::from([]),
        artist_entries: Arc::from([]),
        genre_entries: Arc::from([]),
        bpm_entries: Arc::from([]),
        length_entries: Arc::from([]),
        meter_entries: Arc::from([]),
        popularity_entries: Arc::from([]),
        recent_entries: Arc::from([]),
        top_grades_entries: Arc::from([]),
        popularity_p1_entries: Arc::from([]),
        popularity_p2_entries: Arc::from([]),
        recent_p1_entries: Arc::from([]),
        recent_p2_entries: Arc::from([]),
        top_grades_p1_entries: Arc::from([]),
        top_grades_p2_entries: Arc::from([]),
        joined_favorites_entries: Arc::from([]),
        playlist_entries: Arc::from([]),
        song_lookup: None,
        requests: requests::Requests::default(),
        playlist_library: Vec::new(),
        playlist_views: Vec::new(),
        history: SelectMusicHistoryView::default(),
        active_playlist_id: None,
        entries: Vec::new(),
        wheel_content_generation: next_wheel_content_generation(),
        selected_index: 0,
        selected_steps_index: initial_diff_index,
        preferred_difficulty_index: initial_diff_index,
        p2_selected_steps_index: initial_diff_index,
        p2_preferred_difficulty_index: initial_diff_index,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        selection_animation_timer: 0.0,
        scorebox_cycle_clocks: Default::default(),
        scorebox_fetch_phase: Default::default(),
        wheel_offset_from_selection: 0.0,
        chance_lock_velocity: None,
        random_song_pool: None,
        portal_song: None,
        song_launch_prompt: SongLaunchPrompt::Hidden,
        exit_prompt: ExitPromptState::None,
        song_delete_prompt: None,
        reload_ui: None,
        song_search: select_music_menu::SongSearchState::Hidden,
        song_search_generation: 0,
        pending_search: Vec::new(),
        song_search_ignore_next_back_select: false,
        song_search_ignore_next_text: false,
        replay_overlay: select_music_menu::ReplayOverlayState::Hidden,
        lobby_overlay: lobby_overlay::OverlayState::Hidden,
        sync_overlay: SyncOverlayState::Hidden,
        pack_sync_overlay: crate::screens::pack_sync::OverlayState::Hidden,
        hard_tech_arena_enabled: false,
        hard_tech_arena_requested: false,
        test_input_overlay_visible: false,
        test_input_overlay: test_input::State::default(),
        pad_config_overlay_visible: false,
        pad_config_overlay: pad_config::State::default(),
        smx_applied: [None, None],
        smx_pads: std::array::from_fn(|_| SmxAssignmentPadView::default()),
        smx_pad_profile_events: Vec::new(),
        pad_config_intents: Vec::new(),
        pad_profiles: Default::default(),
        profile_picker: ProfilePickerView::default(),
        profile_switch_overlay: None,
        profile_switch_overlay_is_late_join: false,
        select_music_menu: select_music_menu::State::Hidden,
        leaderboard: select_music_menu::LeaderboardOverlayState::Hidden,
        downloads_overlay: select_music_menu::DownloadsOverlayState::Hidden,
        srpg_shop_overlay: select_music_menu::SrpgShopOverlayState::Hidden,
        sort_mode: WheelSortMode::Group,
        expanded_series_name: None,
        expanded_pack_name: None,
        last_replaygain_prewarmed_pack: None,
        pending_audio: Vec::new(),
        pending_profile: Vec::new(),
        pending_sync: Vec::new(),
        pending_hardware: Vec::new(),
        pending_online: Vec::new(),
        bg: visual_style_bg::State::new(),
        labels: RefCell::new(SelectMusicLabels::load()),
        info_box_actor_cache: RefCell::new(InfoBoxActorCache::default()),
        panels: RefCell::default(),
        matrix_rating_cache: RefCell::new(MatrixRatingCache::default()),
        last_requested_banner_source: None,
        last_requested_cdtitle_source: None,
        last_requested_folder_stats_banner_source: None,
        last_requested_wheel_item_bg_paths: Vec::new(),
        wheel_item_bg_texture_keys: Vec::new(),
        wheel_item_bg_revision: 0,
        wheel_item_bg_layout: None,
        banner_high_quality_requested: false,
        cdtitle_spin_elapsed: 0.0,
        cdtitle_anim_elapsed: 0.0,
        current_banner_key: Arc::<str>::from("banner1.png"),
        current_cdtitle_key: None,
        last_requested_chart_hash: None,
        current_graph_mesh: None,
        current_graph_mesh_p2: None,
        displayed_chart_p1: None,
        displayed_chart_p2: None,
        last_requested_chart_hash_p2: None,
        last_refreshed_leaderboard_hash: None,
        last_refreshed_leaderboard_hash_p2: None,
        chord_mask_p1: 0,
        chord_mask_p2: 0,
        menu_chord_mask: 0,
        p1_chord_up_pressed_at: None,
        p1_chord_down_pressed_at: None,
        p2_chord_up_pressed_at: None,
        p2_chord_down_pressed_at: None,
        p1_select_held: false,
        p2_select_held: false,
        pattern_info: PatternInfoState::default(),
        menu_chord_left_pressed_at: None,
        menu_chord_right_pressed_at: None,
        wheel_nav_pressed: [[None; 2]; 2],
        exit_code: ExitCodeTracker::default(),
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        last_steps_nav_dir_p1: None,
        last_steps_nav_time_p1: None,
        last_steps_nav_dir_p2: None,
        last_steps_nav_time_p2: None,
        nav_key_held_direction: None,
        nav_key_held_elapsed: Duration::ZERO,
        fast_wheel_sound_elapsed: MUSIC_WHEEL_SOUND_INTERVAL,
        wheel_change_sound_handled: false,
        overlay_nav_held_direction: None,
        overlay_nav_held_since: None,
        overlay_nav_last_scrolled_at: None,
        srpg_tab_held: false,
        currently_playing_preview_song: None,
        currently_playing_preview_start_sec: None,
        currently_playing_preview_length_sec: None,
        audio_playback: deadsync_theme::views::AudioPlaybackView::default(),
        lobby_session: SelectMusicLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        arrow_bounce_offset: 0.0,
        policy: SelectMusicPolicyView::default(),
        session,
        profiles: SelectMusicProfileView::default(),
        last_played,
        favorites: deadsync_profile::FavoriteSnapshot::default(),
        known_packs: deadsync_profile::KnownPackSnapshot::default(),
        music_wheel: MusicWheelRuntimeView::default(),
        music_wheel_revision: 0,
        downloads: Vec::new(),
        srpg_shop_snapshot: Arc::default(),
        scoreboxes: Default::default(),
        scorebox_presentation: Default::default(),
        unlock_downloads_available: false,
        ready_song_reload_dirs: Vec::new(),
        sync_graph_mode: SyncGraphMode::PostKernelFingerprint,
        sync_graph_orientation: GraphOrientation::Vertical,
        sync_graph_origin: GraphOrigin::Bottom,
        sync_confidence_percent: 80,
        songs_root: PathBuf::new(),
        song_scan_roots: Vec::new(),
        song_packs: Vec::new(),
        courses_root: PathBuf::new(),
        preview_music_muted: false,
        music_wheel_moved: false,
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        prev_selected_index: 0,
        time_since_selection_change: 0.0,
        lobby_notice_text: None,
        lobby_notice_time_left: 0.0,
        step_artist_cycle_base: 0.0,
        cached_song: None,
        cached_bpm_timeline: BpmTimeline::default(),
        cached_chart_type: "",
        cached_steps_index_p1: usize::MAX,
        cached_steps_index_p2: usize::MAX,
        cached_chart_ix_p1: None,
        cached_chart_ix_p2: None,
        cached_edits: None,
        cached_standard_chart_ixs: [None; NUM_STANDARD_DIFFICULTIES],
        wheel_song_meta: FxHashMap::default(),
        pack_total_seconds_by_index: Vec::new(),
        pack_color_indices: Vec::new(),
        new_pack_names: FxHashSet::default(),
    }
}

pub const fn set_heart_rate_view(state: &mut State, view: heart_rate::HeartRateView) {
    state.heart_rate_view = view;
}

#[inline(always)]
fn music_wheel_settle_offset(state: &mut State, dt: f32) {
    if dt <= 0.0 || state.wheel_offset_from_selection == 0.0 {
        return;
    }
    let off = state.wheel_offset_from_selection;
    let spin_speed = MUSIC_WHEEL_SETTLE_MIN_SPEED + off.abs() / MUSIC_WHEEL_SWITCH_SECONDS;
    if off > 0.0 {
        state.wheel_offset_from_selection = spin_speed.mul_add(-dt, off).max(0.0);
    } else {
        state.wheel_offset_from_selection = spin_speed.mul_add(dt, off).min(0.0);
    }
}

#[inline(always)]
fn music_wheel_change(state: &mut State, dist: isize, sound: WheelChangeSound) {
    if dist == 0 {
        return;
    }
    if let Some(velocity) = &mut state.chance_lock_velocity {
        if !matches!(sound, WheelChangeSound::Silent) {
            *velocity = 7.0 * dist.signum() as f32;
            queue_sfx(state, "assets/sounds/expand.ogg");
        }
        return;
    }
    state.music_wheel_moved = true;
    let num_entries = state.entries.len();
    if num_entries == 0 {
        state.selected_index = 0;
        state.wheel_offset_from_selection = 0.0;
        state.time_since_selection_change = 0.0;
        return;
    }

    let direction = dist.signum();
    let index = wheel_entry_index(state.selected_index, direction, num_entries);
    if index != state.selected_index {
        state.portal_song = None;
        state.selected_index = index;
    }
    state.wheel_offset_from_selection += direction as f32;
    state.time_since_selection_change = 0.0;
    // Audio belongs to the wheel movement, not the final selected index of the
    // next update. Two presses between frames must play two independent clicks.
    state.wheel_change_sound_handled = true;
    if matches!(sound, WheelChangeSound::Immediate)
        || matches!(sound, WheelChangeSound::Automatic)
            && music_wheel_hold_spin_speed(state.policy.interaction.wheel_switch_speed)
                < MUSIC_WHEEL_MAX_SOUND_SPEED
    {
        queue_audio(state, AudioRequest::PlayUiCue(deadsync_theme::UiCue::Wheel));
    }
}

#[inline(always)]
fn music_wheel_update_hold_scroll(state: &mut State, dt: f32, dir: NavDirection) {
    if dt <= 0.0 {
        return;
    }

    let moving = match dir {
        NavDirection::Left => -1.0,
        NavDirection::Right => 1.0,
    };

    let hold_spin_speed = music_wheel_hold_spin_speed(state.policy.interaction.wheel_switch_speed);
    state.wheel_offset_from_selection =
        (hold_spin_speed * moving).mul_add(-dt, state.wheel_offset_from_selection);
    state.wheel_offset_from_selection = state.wheel_offset_from_selection.clamp(-1.0, 1.0);

    let off = state.wheel_offset_from_selection;
    let passed_selection = (moving < 0.0 && off >= 0.0) || (moving > 0.0 && off <= 0.0);
    if !passed_selection {
        return;
    }

    let dist = if moving < 0.0 { -1 } else { 1 };
    music_wheel_change(state, dist, WheelChangeSound::Automatic);
}

#[inline(always)]
fn current_preview_path(state: &State) -> Option<&Path> {
    state
        .currently_playing_preview_song
        .as_deref()
        .and_then(|song| song.music_path.as_deref())
}

#[inline(always)]
fn clear_preview(state: &mut State) {
    state.currently_playing_preview_song = None;
    state.currently_playing_preview_start_sec = None;
    state.currently_playing_preview_length_sec = None;
    queue_audio(state, AudioRequest::StopMusic);
}

/// Requests `ReplayGain` analysis for every song in the currently-expanded
/// pack as soon as the pack changes. The shell runs it at background priority
/// so the foreground preview always jumps ahead of any pack-warm backlog. The
/// `last_replaygain_prewarmed_pack` guard prevents re-enqueueing every
/// frame while the same pack stays expanded.
fn maybe_prewarm_replaygain_for_pack(
    state: &mut State,
    replaygain_enabled: bool,
) -> Option<ThemeEffect> {
    if !replaygain_enabled {
        return None;
    }
    let Some(pack) = state.expanded_pack_name.clone() else {
        state.last_replaygain_prewarmed_pack = None;
        return None;
    };
    if state.last_replaygain_prewarmed_pack.as_deref() == Some(pack.as_ref()) {
        return None;
    }
    let mut current_pack_key: Option<&str> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in state.group_entries.iter() {
        match entry {
            MusicWheelEntry::PackHeader { name, pack_key, .. } => {
                current_pack_key = Some(pack_key.as_deref().unwrap_or_else(|| name.as_ref()));
            }
            MusicWheelEntry::Song(song) if current_pack_key == Some(pack.as_ref()) => {
                if let Some(path) = song.music_path.clone() {
                    paths.push(path);
                }
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    state.last_replaygain_prewarmed_pack = Some(pack);
    if paths.is_empty() {
        return None;
    }
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Audio(deadsync_theme::AudioRequest::PrewarmReplayGain(
            paths,
        )),
    ))
}

#[inline(always)]
fn prepend_pending_effect(pending: Option<ThemeEffect>, next: ThemeEffect) -> ThemeEffect {
    match pending {
        Some(pending) => ThemeEffect::sequence(pending, next),
        None => next,
    }
}

#[inline(always)]
fn queue_audio(state: &mut State, request: AudioRequest) {
    state.pending_audio.push(request);
}

#[inline(always)]
fn queue_profile(state: &mut State, request: crate::SimplyLoveProfileRequest) {
    state.pending_profile.push(request);
}

fn set_session(
    state: &mut State,
    play_style: profile_data::PlayStyle,
    player_side: profile_data::PlayerSide,
    joined: [bool; 2],
) {
    state.session.play_style = play_style;
    state.session.player_side = player_side;
    state.session.joined = joined;
    queue_profile(
        state,
        crate::SimplyLoveProfileRequest::SetSession {
            play_style,
            player_side,
            joined,
        },
    );
}

fn set_music_rate(state: &mut State, rate: f32) {
    state.session.music_rate = rate;
    queue_profile(state, crate::SimplyLoveProfileRequest::SetMusicRate(rate));
}

#[inline(always)]
fn queue_sfx(state: &mut State, path: &'static str) {
    queue_audio(state, AudioRequest::PlaySfx(path));
}

#[inline(always)]
fn queue_sync(state: &mut State, request: crate::SimplyLoveSyncRequest) {
    state.pending_sync.push(request);
}

#[inline(always)]
fn queue_hardware(state: &mut State, request: crate::SimplyLoveHardwareRequest) {
    state.pending_hardware.push(request);
}

#[inline(always)]
fn queue_online(state: &mut State, request: crate::SimplyLoveOnlineRequest) {
    state.pending_online.push(request);
}

fn queue_lobby_sounds(state: &mut State) {
    let sounds = lobby_overlay::take_pending_sounds(&mut state.lobby_overlay);
    for sound in sounds {
        queue_sfx(state, sound.asset_path());
    }
}

fn append_pending_runtime(state: &mut State, effect: ThemeEffect, effects: &mut Vec<ThemeEffect>) {
    effects.extend(
        state
            .pending_profile
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(request))),
    );
    effects.extend(
        state.pending_hardware.drain(..).map(|request| {
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Hardware(request))
        }),
    );
    effects.extend(
        state
            .pending_audio
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(request))),
    );
    effects.extend(
        state
            .pending_sync
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(request))),
    );
    effects.extend(
        state
            .pending_online
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(request))),
    );
    effects.extend(
        state.pending_search.drain(..).map(|request| {
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(request))
        }),
    );
    effect.append_to(effects);
}

#[inline(always)]
fn sync_preview_song(
    state: &mut State,
    selected_song: Option<&Arc<SongData>>,
    loop_preview: bool,
    preview_starts_immediately: bool,
) {
    if !state.music_wheel_moved && !preview_starts_immediately {
        return;
    }
    let selected_path = selected_song.and_then(|song| song.music_path.as_deref());
    let current_path = current_preview_path(state);
    if current_path == selected_path {
        return;
    }

    state.currently_playing_preview_song = selected_song
        .filter(|song| song.music_path.is_some())
        .cloned();
    if let Some(song) = selected_song {
        if let Some(path) = song.music_path.clone() {
            let cut = compute_preview_cut(song);
            state.currently_playing_preview_start_sec = Some(cut.start_sec as f32);
            state.currently_playing_preview_length_sec = Some(cut.length_sec as f32);
            queue_audio(
                state,
                AudioRequest::PlayMusic {
                    path,
                    cut,
                    looping: loop_preview,
                    rate: state.session.music_rate,
                },
            );
        } else {
            state.currently_playing_preview_start_sec = None;
            state.currently_playing_preview_length_sec = None;
            queue_audio(state, AudioRequest::StopMusic);
        }
    } else {
        state.currently_playing_preview_start_sec = None;
        state.currently_playing_preview_length_sec = None;
        queue_audio(state, AudioRequest::StopMusic);
    }
}

#[inline(always)]
fn clear_stale_preview(
    state: &mut State,
    selected_song: Option<&Arc<SongData>>,
    previews_ready: bool,
) {
    let should_clear = {
        let Some(current_path) = current_preview_path(state) else {
            return;
        };
        let selected_path = selected_song.and_then(|song| song.music_path.as_deref());
        !previews_ready || selected_path != Some(current_path)
    };
    if should_clear {
        clear_preview(state);
    }
}

#[inline(always)]
fn preview_hotkey_allowed(state: &State) -> bool {
    state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && !delayed_selection_updates_blocked(state)
}

#[inline(always)]
fn preview_mute_allowed(state: &State) -> bool {
    preview_hotkey_allowed(state)
        && state
            .lobby_session
            .wait_reason(local_lobby_players(state.session))
            .is_none()
}

#[inline(always)]
fn toggle_preview_mute(state: &mut State, resume_immediately: bool) {
    state.preview_music_muted = !state.preview_music_muted;
    if state.preview_music_muted {
        clear_preview(state);
    } else {
        state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
        if resume_immediately
            && state.policy.media.show_previews
            && allow_gs_fetch_for_selection(state)
        {
            let selected_song = match state.entries.get(state.selected_index) {
                Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
                _ => None,
            };
            sync_preview_song(
                state,
                selected_song.as_ref(),
                state.policy.media.preview_loop,
                true,
            );
        }
    }
}

#[inline(always)]
const fn clear_menu_chord(state: &mut State) {
    state.menu_chord_mask = 0;
    state.menu_chord_left_pressed_at = None;
    state.menu_chord_right_pressed_at = None;
    state.wheel_nav_pressed = [[None; 2]; 2];
}

/// ITGmania excludes players holding Select when polling wheel directions.
/// Keep their physical holds so releasing Select can resume normal navigation.
fn sync_wheel_nav_chord(state: &mut State) {
    let select_held = [state.p1_select_held, state.p2_select_held];
    let pressed_at = |dir: usize| {
        state
            .wheel_nav_pressed
            .iter()
            .enumerate()
            .filter(|(side, _)| !select_held[*side])
            .filter_map(|(_, held)| held[dir].map(|press| press.timestamp))
            .min()
    };
    let left = pressed_at(0);
    let right = pressed_at(1);
    state.menu_chord_left_pressed_at = left;
    state.menu_chord_right_pressed_at = right;
    state.menu_chord_mask = if left.is_some() { MENU_CHORD_LEFT } else { 0 }
        | if right.is_some() { MENU_CHORD_RIGHT } else { 0 };
}

fn resume_wheel_nav_hold(state: &mut State) {
    let direction = match state.menu_chord_mask {
        MENU_CHORD_LEFT => Some(NavDirection::Left),
        MENU_CHORD_RIGHT => Some(NavDirection::Right),
        _ => None,
    };
    if direction != state.nav_key_held_direction {
        if let Some(dir) = direction {
            start_nav_hold(state, dir);
        } else {
            clear_nav_hold(state);
        }
    }
}

#[inline(always)]
fn logic_dt_duration(dt: f32) -> Duration {
    if dt.is_finite() && dt > 0.0 {
        Duration::from_secs_f32(dt)
    } else {
        Duration::ZERO
    }
}

#[inline(always)]
const fn clear_nav_hold(state: &mut State) {
    state.nav_key_held_direction = None;
    state.nav_key_held_elapsed = Duration::ZERO;
    state.fast_wheel_sound_elapsed = MUSIC_WHEEL_SOUND_INTERVAL;
}

#[inline(always)]
const fn start_nav_hold(state: &mut State, dir: NavDirection) {
    state.nav_key_held_direction = Some(dir);
    state.nav_key_held_elapsed = Duration::ZERO;
}

#[inline(always)]
fn nav_hold_started(state: &State) -> bool {
    state.nav_key_held_elapsed >= NAV_INITIAL_HOLD_DELAY
}

#[inline(always)]
fn advance_nav_hold(state: &mut State, dt: f32) -> bool {
    if state.nav_key_held_direction.is_none() {
        state.nav_key_held_elapsed = Duration::ZERO;
        return false;
    }
    state.nav_key_held_elapsed += logic_dt_duration(dt);
    nav_hold_started(state)
}

/// WheelBase plays per-item clicks at low speeds, and timer-driven 15 Hz
/// clicks during fast automatic scrolling. Discrete taps always click.
fn wheel_change_sound_due(
    elapsed: &mut Duration,
    auto_scrolling: bool,
    switch_speed: u8,
    dt: f32,
) -> bool {
    if !auto_scrolling || music_wheel_hold_spin_speed(switch_speed) < MUSIC_WHEEL_MAX_SOUND_SPEED {
        *elapsed = MUSIC_WHEEL_SOUND_INTERVAL;
        return false;
    }
    if !dt.is_finite() || dt <= 0.0 {
        return false;
    }

    *elapsed = (*elapsed + logic_dt_duration(dt)).min(MUSIC_WHEEL_SOUND_INTERVAL);
    if *elapsed < MUSIC_WHEEL_SOUND_INTERVAL {
        return false;
    }
    *elapsed = Duration::ZERO;
    true
}

fn finish_favorite_toggle(state: &mut State, is_now_favorite: bool) {
    state.joined_favorites_entries = build_favorites_view_entries(
        &state.group_entries,
        &state.series_entries,
        state.session,
        &state.favorites,
    )
    .into();
    if matches!(state.sort_mode, WheelSortMode::Favorites(_)) {
        apply_wheel_sort(state, state.sort_mode);
    }
    queue_sfx(
        state,
        crate::screens::favorite_code::toggle_sfx(is_now_favorite),
    );
}

fn toggle_favorite_for_selected_entry(state: &mut State, side: profile_data::PlayerSide) {
    let side_idx = profile_data::player_side_index(side);
    if state.profiles.local_profile_id(side).is_none() {
        return;
    }
    match state.entries.get(state.selected_index).cloned() {
        Some(MusicWheelEntry::Song(song)) => {
            let target_chart_type = state.session.play_style.chart_type();
            let steps_index = steps_index_for_side(
                state.session.play_style,
                side,
                state.selected_steps_index,
                state.p2_selected_steps_index,
            );
            if let Some(chart) = song.chart_for_steps_index(target_chart_type, steps_index) {
                let is_now_favorite = profile_data::toggle_favorite_hash(
                    &mut state.favorites.chart_hashes[side_idx],
                    &chart.short_hash,
                );
                queue_profile(
                    state,
                    crate::SimplyLoveProfileRequest::ToggleFavorite {
                        side,
                        chart_hash: chart.short_hash.clone(),
                    },
                );
                finish_favorite_toggle(state, is_now_favorite);
            }
        }
        Some(MusicWheelEntry::PackHeader {
            name,
            pack_key: None,
            parent_series: Some(_),
            ..
        }) => {
            let is_now_favorite = profile_data::toggle_favorited_series(
                &mut state.favorites.series_names[side_idx],
                &name,
            );
            queue_profile(
                state,
                crate::SimplyLoveProfileRequest::ToggleSeriesFavorite {
                    side,
                    series_name: name.to_string(),
                },
            );
            finish_favorite_toggle(state, is_now_favorite);
        }
        Some(MusicWheelEntry::PackHeader {
            pack_key: Some(pack_key),
            ..
        }) => {
            let is_now_favorite = profile_data::toggle_favorited_pack(
                &mut state.favorites.pack_names[side_idx],
                &pack_key,
            );
            queue_profile(
                state,
                crate::SimplyLoveProfileRequest::TogglePackFavorite {
                    side,
                    pack_name: pack_key.to_string(),
                },
            );
            finish_favorite_toggle(state, is_now_favorite);
        }
        Some(MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_)) | None => {}
    }
}

#[inline(always)]
const fn clear_p1_ud_chord(state: &mut State) {
    state.chord_mask_p1 = 0;
    state.p1_chord_up_pressed_at = None;
    state.p1_chord_down_pressed_at = None;
}

#[inline(always)]
const fn clear_p2_ud_chord(state: &mut State) {
    state.chord_mask_p2 = 0;
    state.p2_chord_up_pressed_at = None;
    state.p2_chord_down_pressed_at = None;
}

#[inline(always)]
const fn clear_overlay_nav_hold(state: &mut State) {
    state.overlay_nav_held_direction = None;
    state.overlay_nav_held_since = None;
    state.overlay_nav_last_scrolled_at = None;
}

#[inline(always)]
fn start_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    let now = Instant::now();
    state.overlay_nav_held_direction = Some(dir);
    state.overlay_nav_held_since = Some(now);
    state.overlay_nav_last_scrolled_at = Some(now);
}

#[inline(always)]
fn release_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    if state.overlay_nav_held_direction == Some(dir) {
        clear_overlay_nav_hold(state);
    }
}

#[inline(always)]
const fn overlay_nav_delta(dir: NavDirection) -> isize {
    match dir {
        NavDirection::Left => -1,
        NavDirection::Right => 1,
    }
}

#[inline(always)]
const fn overlay_nav_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(NavDirection::Left),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
const fn overlay_ud_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => Some(NavDirection::Left),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => Some(NavDirection::Right),
        _ => None,
    }
}

/// True for a horizontal menu action; the song search uses it to flip scope.
#[inline(always)]
const fn overlay_horizontal(action: VirtualAction) -> bool {
    matches!(
        action,
        VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
            | VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
    )
}

#[inline(always)]
const fn wheel_lr_dir(dir: PadDir) -> Option<NavDirection> {
    match dir {
        PadDir::Left => Some(NavDirection::Left),
        PadDir::Right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
const fn input_side(action: VirtualAction) -> Option<profile_data::PlayerSide> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_down
        | VirtualAction::p1_left
        | VirtualAction::p1_right
        | VirtualAction::p1_start
        | VirtualAction::p1_back
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_menu_right
        | VirtualAction::p1_select
        | VirtualAction::p1_operator
        | VirtualAction::p1_restart
        | VirtualAction::p1_center => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_up
        | VirtualAction::p2_down
        | VirtualAction::p2_left
        | VirtualAction::p2_right
        | VirtualAction::p2_start
        | VirtualAction::p2_back
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_menu_right
        | VirtualAction::p2_select
        | VirtualAction::p2_operator
        | VirtualAction::p2_restart
        | VirtualAction::p2_center => Some(profile_data::PlayerSide::P2),
        VirtualAction::p1_coin
        | VirtualAction::p2_coin
        | VirtualAction::system_fast_forward
        | VirtualAction::system_slow_down => None,
    }
}

#[inline(always)]
const fn exit_code_action_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(NavDirection::Left),
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
const fn reset_exit_code_on_non_lr_press(state: &mut State, ev: &InputEvent) {
    if ev.pressed
        && exit_code_action_dir(ev.action).is_none()
        && let Some(side) = input_side(ev.action)
    {
        state.exit_code.reset(side);
    }
}

#[inline(always)]
const fn direct_lr_blocked_by_dedicated_menu(
    action: VirtualAction,
    only_dedicated_menu_buttons: bool,
) -> bool {
    only_dedicated_menu_buttons
        && matches!(
            action,
            VirtualAction::p1_left
                | VirtualAction::p1_right
                | VirtualAction::p2_left
                | VirtualAction::p2_right
        )
}

#[inline(always)]
const fn modal_blocks_arrow(state: &State, action: VirtualAction) -> bool {
    screen_input::dedicated_blocks_arrow(action, state.policy.dedicated_menu_only)
}

#[inline(always)]
fn show_select_music_menu(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Visible(select_music_menu::open());
    rebuild_select_music_menu(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.exit_code = ExitCodeTracker::default();
    clear_preview(state);
    queue_sfx(state, "assets/sounds/start.ogg");
}

#[inline(always)]
fn hide_select_music_menu(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Hidden;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
}

#[inline(always)]
fn try_open_select_music_menu(state: &mut State) -> bool {
    if state.chance_lock_velocity.is_none()
        && state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
        == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
        && chord_times_are_simultaneous(
            state.menu_chord_left_pressed_at,
            state.menu_chord_right_pressed_at,
        )
    {
        // Simply Love parity: Left+Right / MenuLeft+MenuRight code opens SortMenu
        // without leaving the current wheel selection. Our input path moves on the
        // first press, so cancel that first move before opening the menu.
        match state.nav_key_held_direction {
            Some(NavDirection::Left) => music_wheel_change(state, 1, WheelChangeSound::Silent),
            Some(NavDirection::Right) => music_wheel_change(state, -1, WheelChangeSound::Silent),
            None => {}
        }
        show_select_music_menu(state);
        true
    } else {
        false
    }
}

#[inline(always)]
fn try_open_select_music_menu_with_select_start(
    state: &mut State,
    select_held: bool,
    pressed: bool,
) -> bool {
    if !pressed || !select_held || state.chance_lock_velocity.is_some() {
        return false;
    }
    // Simply Love parity: holding Select and pressing Start opens SortMenu.
    show_select_music_menu(state);
    true
}

/// SL enables ITGmania's SelectMenuChangesDifficulty: Select+Left/Right
/// changes the player's chart. Gameplay arrows follow the same path when
/// dedicated-menu-only navigation is disabled. Consume releases as well as
/// presses, including on headers and at the ends of the difficulty list.
#[inline(always)]
fn try_change_difficulty_with_select(
    state: &mut State,
    side: profile_data::PlayerSide,
    select_held: bool,
    easier: bool,
    pressed: bool,
) -> bool {
    if !select_held {
        return false;
    }
    if pressed {
        step_difficulty_for_side(state, side, easier);
    }
    true
}

#[inline(always)]
fn update_select_hold_state(state: &mut State, ev: &InputEvent) {
    let held = match ev.action {
        VirtualAction::p1_select => &mut state.p1_select_held,
        VirtualAction::p2_select => &mut state.p2_select_held,
        _ => return,
    };
    if *held == ev.pressed {
        return;
    }
    *held = ev.pressed;
    sync_wheel_nav_chord(state);
    resume_wheel_nav_hold(state);
}

/// Quick-recall "Pad Profile" menu items: for each connected, in-play SMX pad,
/// the built-in presets plus the machine's saved configs (the store is
/// machine-global, so a guest pad lists them too). Selecting one applies it to
/// that physical pad. `None` hides the category.
fn build_pad_profile_menu_items(state: &State) -> Option<Vec<select_music_menu::Item>> {
    if !state.policy.fsr_profiles {
        return None;
    }
    let style = state.session.play_style;
    let mut pads: Vec<(bool, usize)> = Vec::new(); // (p2, slot)
    for slot in 0..2 {
        if !state.smx_pads[slot].connected {
            continue;
        }
        // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2 per the
        // pad→player assignment), not the raw jumper bit.
        let is_p2 = slot == 1;
        // In play? Doubles/Versus drive both pads; Singles only the joined side.
        let in_play = match style {
            profile_data::PlayStyle::Double
            | profile_data::PlayStyle::Versus
            | profile_data::PlayStyle::PumpDouble
            | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => true,
            profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => {
                state.session.side_joined(if is_p2 {
                    profile_data::PlayerSide::P2
                } else {
                    profile_data::PlayerSide::P1
                })
            }
        };
        if !in_play {
            continue;
        }
        pads.push((is_p2, slot));
    }
    if pads.is_empty() {
        return None;
    }
    let show_side = pads.len() > 1;
    let mut items = Vec::new();
    for (p2, slot) in &pads {
        let prefix = if show_side {
            if *p2 { "P2 " } else { "P1 " }
        } else {
            ""
        };
        let applied = state.smx_applied[*slot].as_ref();
        // The main label goes in `bottom_label` (the large line); `top_label` is
        // the small flavor line, matching every other menu item's two-line style.
        // `* ` marks the active config; `(default)` is independent. The star goes
        // in the top (flavor) line, which renders in miso — the bold machine font
        // used for the main line has no `*` glyph (it shows a button sprite).
        for preset in ["Low", "Medium", "High"] {
            let active = applied.is_some_and(|a| a.preset && a.name == preset);
            let star = if active { "* " } else { "" };
            items.push(select_music_menu::pad_profile_item(
                format!("{star}{prefix}{}", tr("SelectMusicMenu", "Sensitivity")),
                tr("SelectMusicMenu", preset).to_string(),
                *p2,
                true,
                preset,
                active,
            ));
        }
        for c in &state.pad_profiles[*slot] {
            let active = applied.is_some_and(|a| !a.preset && a.name == c.name);
            let star = if active { "* " } else { "" };
            let default = if c.is_default { format!(" ({})", tr("Common", "Default")) } else { String::new() };
            items.push(select_music_menu::pad_profile_item(
                format!("{star}{prefix}{}", tr("SelectMusicMenu", "PadProfile")),
                format!("{}{default}", c.name),
                *p2,
                false,
                c.name.clone(),
                active,
            ));
        }
    }
    Some(items)
}

fn build_select_music_menu(state: &State) -> select_music_menu::MenuLists {
    let replays_enabled = state.policy.replays;
    let downloads_enabled = state.unlock_downloads_available;
    let has_song_selected = matches!(
        state.entries.get(state.selected_index),
        Some(MusicWheelEntry::Song(_))
    );
    let has_pack_selected = state
        .entries
        .get(state.selected_index)
        .and_then(MusicWheelEntry::pack_key)
        .is_some();
    let has_series_selected = state
        .entries
        .get(state.selected_index)
        .is_some_and(MusicWheelEntry::is_series_header);
    let p1_joined = state.session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = state.session.side_joined(profile_data::PlayerSide::P2);
    let single_player_joined = p1_joined ^ p2_joined;

    let mut standalone = Vec::with_capacity(10);
    standalone.push(select_music_menu::ITEM_GO_BACK);
    if state.policy.profile_switch {
        standalone.push(select_music_menu::ITEM_SWITCH_PROFILE);
    }
    standalone.push(select_music_menu::ITEM_SONG_SEARCH);
    if state.hard_tech_arena_enabled {
        standalone.push(select_music_menu::ITEM_HARD_TECH_ARENA);
    }
    if has_song_selected {
        standalone.push(select_music_menu::ITEM_PRACTICE_MODE);
        standalone.push(select_music_menu::ITEM_SHOW_LEADERBOARD);
        standalone.push(select_music_menu::ITEM_TOGGLE_FAVORITE);
    } else if has_pack_selected || has_series_selected {
        standalone.push(select_music_menu::ITEM_TOGGLE_FAVORITE);
    }
    // Favorites shortcut (only when favorites exist)
    let any_has_favorites = state.joined_favorites_entries.len() > 1;
    if any_has_favorites {
        standalone.push(select_music_menu::ITEM_SORT_BY_FAVORITES);
    }

    let sorts = select_music_menu::SORT_ITEMS.to_vec();

    let p1_has_profile = p1_joined
        && state
            .profiles
            .local_profile_id(profile_data::PlayerSide::P1)
            .is_some();
    let p2_has_profile = p2_joined
        && state
            .profiles
            .local_profile_id(profile_data::PlayerSide::P2)
            .is_some();
    let profile_items = if p1_has_profile || p2_has_profile {
        let mut items = Vec::with_capacity(8);
        if p1_has_profile {
            items.push(select_music_menu::ITEM_SORT_BY_POPULARITY_P1);
            items.push(select_music_menu::ITEM_SORT_BY_RECENT_P1);
            items.push(select_music_menu::ITEM_SORT_BY_TOP_GRADES_P1);
        }
        if p2_has_profile {
            items.push(select_music_menu::ITEM_SORT_BY_POPULARITY_P2);
            items.push(select_music_menu::ITEM_SORT_BY_RECENT_P2);
            items.push(select_music_menu::ITEM_SORT_BY_TOP_GRADES_P2);
        }
        // Favorites sort (if any player has favorites)
        let any_has_favorites = state.joined_favorites_entries.len() > 1;
        if any_has_favorites {
            items.push(select_music_menu::ITEM_SORT_BY_FAVORITES);
        }
        Some(items)
    } else {
        None
    };

    let mut advanced = Vec::with_capacity(10);
    advanced.push(select_music_menu::ITEM_TEST_INPUT);
    if state.policy.fsr_profiles {
        advanced.push(select_music_menu::ITEM_CONFIGURE_PADS);
    }
    advanced.push(select_music_menu::ITEM_RELOAD_SONGS_COURSES);
    advanced.push(select_music_menu::ITEM_SHOW_LOBBIES);
    if downloads_enabled {
        advanced.push(select_music_menu::ITEM_VIEW_DOWNLOADS);
    }
    if state.policy.interaction.show_srpg_shop {
        advanced.push(select_music_menu::ITEM_SRPG_SHOP);
    }
    advanced.push(select_music_menu::ITEM_SET_SUMMARY);
    if has_pack_selected {
        advanced.push(select_music_menu::ITEM_NULL_OR_DIE_PACK);
        advanced.push(select_music_menu::ITEM_SYNC_PACK);
    }
    if has_song_selected {
        advanced.push(select_music_menu::ITEM_SYNC_SONG);
        if replays_enabled {
            advanced.push(select_music_menu::ITEM_PLAY_REPLAY);
        }
    }

    let styles = match (state.session.play_style, single_player_joined) {
        (profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle, true) => {
            Some(vec![select_music_menu::ITEM_SWITCH_TO_DOUBLE])
        }
        (profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble, true) => {
            Some(vec![select_music_menu::ITEM_SWITCH_TO_SINGLE])
        }
        // Simply Love's SortMenu offers the two-player styles once both
        // players are joined: Versus, Couples (Routine) and Half Couple.
        (style, false) if style.player_count() == 2 => Some(
            [
                (style.is_couple() || style.is_routine())
                    .then_some(select_music_menu::ITEM_SWITCH_TO_VERSUS),
                (!style.is_routine()).then_some(select_music_menu::ITEM_SWITCH_TO_ROUTINE),
                (!style.is_couple()).then_some(select_music_menu::ITEM_SWITCH_TO_COUPLE),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        _ => None,
    };
    let playlists = if state.playlist_library.is_empty() {
        None
    } else {
        Some(
            state
                .playlist_library
                .iter()
                .map(|playlist| {
                    select_music_menu::playlist_item(
                        playlist.menu_entry.top_label.clone(),
                        playlist.menu_entry.bottom_label.clone(),
                        playlist.menu_entry.id.clone(),
                    )
                })
                .collect(),
        )
    };

    select_music_menu::MenuLists {
        requestline: requests::menu_items(state),
        standalone,
        sorts,
        profile: profile_items,
        advanced,
        pad_profile: build_pad_profile_menu_items(state),
        styles,
        playlists,
    }
}

#[inline(always)]
fn rebuild_select_music_menu(state: &mut State) {
    let lists = build_select_music_menu(state);
    if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
        menu_state.rebuild_entries(lists);
    }
}

#[inline(always)]
fn move_select_music_menu(state: &mut State, delta: isize) -> bool {
    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return false;
    };
    select_music_menu::move_selection(menu_state, menu_state.cached_entries.len(), delta)
}

#[inline(always)]
fn show_test_input_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.test_input_overlay_visible = true;
    test_input::clear(&mut state.test_input_overlay);
}

#[inline(always)]
const fn hide_test_input_overlay(state: &mut State) {
    state.test_input_overlay_visible = false;
}

/// Refresh Snek's binary sensor indicators while the Test Input overlay is
/// visible. HID ownership and polling remain in the shell.
pub fn set_snek_sensor_state(
    state: &mut State,
    connected: bool,
    read_error: bool,
    sensors: [[[bool; 4]; 4]; 2],
    revision: u64,
) {
    test_input::set_snek_sensor_state(
        &mut state.test_input_overlay,
        connected,
        read_error,
        sensors,
        revision,
    );
}

fn show_pad_config_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.test_input_overlay_visible = false;
    state.pad_config_overlay_visible = true;
    state.pad_config_overlay.active_color_index = state.active_color_index;
    pad_config::set_fsr_enabled(&mut state.pad_config_overlay, state.policy.fsr_profiles);
    pad_config::reset_modes(&mut state.pad_config_overlay);

    // Show the pads for the active sides. Doubles and Versus both drive two
    // physical pads (in Versus the second side may be a guest, but its pad is
    // still in play and tunable), so show both; Singles shows just the joined side.
    let (mut p1, mut p2) = match state.session.play_style {
        profile_data::PlayStyle::Double
        | profile_data::PlayStyle::Versus
        | profile_data::PlayStyle::PumpDouble
        | profile_data::PlayStyle::PumpVersus
        | profile_data::PlayStyle::Couple
        | profile_data::PlayStyle::PumpCouple
        | profile_data::PlayStyle::Routine
        | profile_data::PlayStyle::PumpRoutine => (true, true),
        profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => (
            state.session.side_joined(profile_data::PlayerSide::P1),
            state.session.side_joined(profile_data::PlayerSide::P2),
        ),
    };
    if !p1 && !p2 {
        match state.session.player_side {
            profile_data::PlayerSide::P1 => p1 = true,
            profile_data::PlayerSide::P2 => p2 = true,
        }
    }
    pad_config::set_filter(
        &mut state.pad_config_overlay,
        pad_config::PadFilter::Sides { p1, p2 },
    );
}

#[inline(always)]
const fn hide_pad_config_overlay(state: &mut State) {
    state.pad_config_overlay_visible = false;
}

fn show_lobby_overlay(state: &mut State) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.lobby_overlay = lobby_overlay::show_overlay();
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search),
    );
    clear_preview(state);
}

fn open_song_search(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.song_search = select_music_menu::begin_song_search();
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.chart_type = state.session.play_style.chart_type();
    }
    rebuild_song_search_matches(state);
    state.song_search_ignore_next_text = false;
}

/// Queue an off-thread re-rank. The overlay keeps its previous matches until
/// [`apply_song_search_result`] lands, but the highlight resets now so it can
/// never point at a stale row.
fn rebuild_song_search_matches(state: &mut State) {
    let select_music_menu::SongSearchState::Open(open) = &state.song_search else {
        return;
    };
    let query = open.query.clone();
    let scope = open.scope;
    let chart_type = open.chart_type;

    state.song_search_generation = state.song_search_generation.wrapping_add(1);
    let generation = state.song_search_generation;

    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.request_generation = generation;
        open.selected_index = 0;
    }

    state
        .pending_search
        .push(crate::SimplyLoveSongSearchRequest::Rank {
            generation,
            query,
            scope,
            chart_type,
        });
}

/// Apply a ranking result, discarding it if a newer request superseded it.
pub fn apply_song_search_result(state: &mut State, result: crate::SimplyLoveSongSearchResult) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search
        && result.generation == open.request_generation
    {
        open.matches = result.matches;
        open.matches_generation = result.generation;
        open.has_result = true;
        let shown = select_music_menu::song_search_shown(open);
        open.selected_index = open.selected_index.min(shown.saturating_sub(1));
    }
}

/// Toggle the search scope (Songs ⇄ Packs) and re-rank, keeping the typed query.
fn toggle_song_search_scope(state: &mut State) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.scope = open.scope.toggled();
    }
    rebuild_song_search_matches(state);
}

/// Accept the ghost completion (Tab / →). No-op when none is offered.
fn accept_song_search_ghost(state: &mut State) {
    let accepted = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            select_music_menu::song_search_completion(open).map(|c| c.accepted)
        }
        _ => None,
    };
    let Some(accepted) = accepted else {
        return;
    };
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.query = accepted;
    }
    rebuild_song_search_matches(state);
}

/// Jump the wheel to the focused result and close the overlay.
fn commit_song_search(state: &mut State) {
    let pick = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            // While a re-rank is in flight the list still belongs to the older
            // query. Committing it would jump somewhere the user never saw for
            // what they typed, and the reload it triggers is not undoable, so
            // wait for the result instead. An empty list has nothing to
            // mis-commit, so Enter still just closes.
            if open.matches_generation != open.request_generation && !open.matches.is_empty() {
                return;
            }
            select_music_menu::song_search_focused_match(open).cloned()
        }
        _ => None,
    };
    close_song_search(state);
    match pick {
        Some(select_music_menu::SongSearchMatch::Song { candidate, .. }) => {
            let song = candidate.song;
            focus_song_from_search(state, &song);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        Some(select_music_menu::SongSearchMatch::Pack { name, .. }) => {
            focus_pack_from_search(state, &name);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        None => {}
    }
}

fn active_profile_choices(state: &State) -> [profile_data::ActiveProfile; 2] {
    std::array::from_fn(|idx| match &state.profiles.local_profile_ids[idx] {
        Some(id) => profile_data::ActiveProfile::Local { id: id.to_string() },
        None => profile_data::ActiveProfile::Guest,
    })
}

fn show_profile_switch_overlay(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay =
        profile_boxes::init_active(state.profile_picker.clone(), active_profile_choices(state));
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::set_joined(
        &mut overlay,
        state.session.side_joined(profile_data::PlayerSide::P1),
        state.session.side_joined(profile_data::PlayerSide::P2),
    );
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = false;
}

/// Open the profile-select overlay for a player who pressed Start mid-set to
/// late-join the session. The already-joined player is pre-readied with their
/// current profile; only `joining_side` needs to pick a profile. If the
/// joining player cancels, `handle_profile_switch_overlay_input` will revert
/// the late-join via `cancel_late_join_profile_overlay`.
pub fn open_late_join_profile_overlay(
    state: &mut State,
    joining_side: profile_data::PlayerSide,
    effects: &mut Vec<ThemeEffect>,
) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay = profile_boxes::init_late_join(
        state.profile_picker.clone(),
        joining_side,
        active_profile_choices(state),
    );
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::enter_late_join(&mut overlay, joining_side);
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = true;
    append_pending_runtime(state, ThemeEffect::None, effects);
}

#[inline(always)]
fn restore_select_music_menu_after_profile_overlay(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Visible(select_music_menu::open());
    rebuild_select_music_menu(state);
    clear_overlay_nav_hold(state);
}

#[inline(always)]
fn close_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
}

#[inline(always)]
fn cancel_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
    state.song_search_ignore_next_back_select = true;
}

fn focus_pack_from_search(state: &mut State, pack_name: &Arc<str>) {
    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    state.expanded_series_name = None;
    state.expanded_pack_name = Some(Arc::clone(pack_name));
    rebuild_displayed_entries(state);
    if let Some(index) = state.entries.iter().position(|entry| {
        matches!(entry, MusicWheelEntry::PackHeader { name, pack_key: Some(_), .. } if name.as_ref() == pack_name.as_ref())
    }) {
        state.selected_index = index;
    } else {
        state.selected_index = state
            .selected_index
            .min(state.entries.len().saturating_sub(1));
    }
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

fn focus_song_from_search(state: &mut State, song: &Arc<SongData>) {
    if let Some(index) = song_entry_index(&state.entries, song) {
        focus_wheel_index(state, index);
        return;
    }

    if let Some(group_name) = group_name_for_song(&state.all_entries, song) {
        state.expanded_series_name = series_name_for_song(&state.all_entries, song);
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
        if let Some(index) = song_entry_index(&state.entries, song) {
            focus_wheel_index(state, index);
            return;
        }
    }

    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    if let Some(group_name) = group_name_for_song(&state.group_entries, song) {
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
    }
    let index = song_entry_index(&state.entries, song)
        .unwrap_or_else(|| state.selected_index.min(state.entries.len().saturating_sub(1)));
    focus_wheel_index(state, index);
}

/// Put the wheel on `index` of the displayed entries at once, without a
/// scroll, and drop media requested for the previous selection.
fn focus_wheel_index(state: &mut State, index: usize) {
    state.selected_index = index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

fn begin_reload_ui(state: &mut State) -> bool {
    if state.reload_ui.is_some() {
        return false;
    }

    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.music_wheel_moved = false;

    state.reload_ui = Some(ReloadUiState::new());
    true
}

fn start_reload_songs_and_courses(state: &mut State) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadLibrary {
            songs_root: state.songs_root.clone(),
            courses_root: state.courses_root.clone(),
        },
    ))
}

fn start_reload_song_dirs(state: &mut State, pack_dirs: Vec<PathBuf>) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadSongDirs {
            songs_root: state.songs_root.clone(),
            pack_dirs,
        },
    ))
}

pub fn sync_reload_events(
    state: &mut State,
    events: impl IntoIterator<Item = ContentReloadEvent>,
) {
    let Some(reload) = state.reload_ui.as_mut() else {
        return;
    };
    for event in events {
        match event {
            ContentReloadEvent::Phase(phase) => {
                reload.set_phase(phase);
                reload.line2.clear();
                reload.line3.clear();
            }
            ContentReloadEvent::Song {
                done,
                total,
                pack,
                song,
            } => {
                reload.set_phase(ContentReloadPhase::Songs);
                reload.songs_done = done;
                reload.songs_total = total;
                reload.line2 = pack;
                reload.line3 = song;
            }
            ContentReloadEvent::Course {
                done,
                total,
                group,
                course,
            } => {
                reload.set_phase(ContentReloadPhase::Courses);
                reload.courses_done = done;
                reload.courses_total = total;
                reload.line2 = group;
                reload.line3 = course;
            }
            ContentReloadEvent::ReplayGain {
                done,
                total,
                line2,
                line3,
            } => {
                reload.set_phase(ContentReloadPhase::ReplayGain);
                reload.replaygain_done = done;
                reload.replaygain_total = total;
                reload.line2 = line2;
                reload.line3 = line3;
            }
            ContentReloadEvent::Artwork { .. }
            | ContentReloadEvent::Noteskins { .. } => {}
            ContentReloadEvent::Finished { song_packs } => {
                reload.done = true;
                reload.song_packs = Some(song_packs);
            }
        }
    }
}

#[inline(always)]
fn reload_progress(reload: &ReloadUiState) -> (usize, usize, f32) {
    let (done, mut total) = if reload.phase == ContentReloadPhase::ReplayGain {
        (reload.replaygain_done, reload.replaygain_total)
    } else {
        (
            reload.songs_done.saturating_add(reload.courses_done),
            reload.songs_total.saturating_add(reload.courses_total),
        )
    };
    if total < done {
        total = done;
    }
    let mut progress = if total > 0 {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !reload.done && total > 0 && progress >= 1.0 {
        progress = 0.999;
    }
    (done, total, progress)
}

fn reload_detail_lines(reload: &ReloadUiState) -> (String, String) {
    (reload.line2.clone(), reload.line3.clone())
}

fn push_reload_overlay(actors: &mut Vec<Actor>, reload: &ReloadUiState, active_color_index: i32) {
    let (done, total, progress) = reload_progress(reload);
    let elapsed = reload.phase_started_at.elapsed().as_secs_f32().max(0.0);
    let count_text = if total == 0 {
        String::new()
    } else {
        crate::screens::progress_count_text(done, total)
    };
    let show_speed_row = total > 0;
    let speed_text: Arc<str> = if elapsed > 0.0 && show_speed_row {
        tr_fmt(
            "SelectMusic",
            "LoadingSpeed",
            &[("speed", &format!("{:.1}", done as f32 / elapsed))],
        )
    } else if show_speed_row {
        tr_fmt("SelectMusic", "LoadingSpeed", &[("speed", "0.0")])
    } else {
        Arc::from("")
    };
    let (line2, line3) = reload_detail_lines(reload);
    let fill = color::decorative_rgba(active_color_index);

    let bar_w = widescale(360.0, 520.0);
    let bar_h = RELOAD_BAR_H;
    let bar_cx = screen_center_x();
    let bar_cy = screen_center_y() + 34.0;
    let fill_w = (bar_w - 4.0) * progress.clamp(0.0, 1.0);

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.8):
        z(1450)
    ));
    let phase_label = match reload.phase {
        ContentReloadPhase::Songs => tr("Init", "LoadingSongsText"),
        ContentReloadPhase::Courses => tr("Init", "LoadingCoursesText"),
        ContentReloadPhase::Artwork => tr("Init", "CachingArtworkText"),
        ContentReloadPhase::Noteskins => tr("Init", "CompilingNoteskinsText"),
        ContentReloadPhase::ReplayGain => tr("Init", "AnalyzingLoudnessText"),
    };
    actors.push(act!(text:
        font("miso"):
        settext(if total == 0 { tr("Init", "InitializingText") } else { phase_label }):
        align(0.5, 0.5):
        xy(screen_center_x(), bar_cy - 98.0):
        zoom(1.05):
        horizalign(center):
        z(1451)
    ));
    if !line2.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(line2):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy - 74.0):
            zoom(0.95):
            maxwidth(screen_width() * 0.9):
            horizalign(center):
            z(1451)
        ));
    }
    if !line3.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(line3):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy - 50.0):
            zoom(0.95):
            maxwidth(screen_width() * 0.9):
            horizalign(center):
            z(1451)
        ));
    }

    let mut bar_children = Vec::with_capacity(4);
    bar_children.push(act!(quad:
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoomto(bar_w, bar_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(0)
    ));
    bar_children.push(act!(quad:
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoomto(bar_w - 4.0, bar_h - 4.0):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(1)
    ));
    if fill_w > 0.0 {
        bar_children.push(act!(quad:
            align(0.0, 0.5):
            xy(2.0, bar_h / 2.0):
            zoomto(fill_w, bar_h - 4.0):
            diffuse(fill[0], fill[1], fill[2], 1.0):
            z(2)
        ));
    }
    bar_children.push(act!(text:
        font("miso"):
        settext(count_text):
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoom(0.9):
        horizalign(center):
        z(3)
    ));
    actors.push(Actor::Frame {
        align: [0.5, 0.5],
        offset: [bar_cx, bar_cy],
        size: [SizeSpec::Px(bar_w), SizeSpec::Px(bar_h)],
        background: None,
        z: 1451,
        children: bar_children,
    });

    if show_speed_row {
        actors.push(act!(text:
            font("miso"):
            settext(speed_text):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy + 36.0):
            zoom(0.9):
            horizalign(center):
            z(1451)
        ));
    }
}

#[inline(always)]
fn sync_bias_axis_pos(bias_ms: f64, times_ms: &[f64], axis_len: f32, reverse: bool) -> f32 {
    if times_ms.len() < 2 || axis_len <= 0.0 {
        return axis_len * 0.5;
    }
    let start = times_ms[0];
    let end = *times_ms.last().unwrap_or(&start);
    let span = end - start;
    if !span.is_finite() || span.abs() < f64::EPSILON {
        return axis_len * 0.5;
    }
    let mut t = ((bias_ms - start) / span).clamp(0.0, 1.0) as f32;
    if reverse {
        t = 1.0 - t;
    }
    t * (axis_len - 1.0).max(0.0)
}

fn sync_heat_source(overlay: &NullOrDieOverlayData) -> Option<(&[f64], usize, usize)> {
    match overlay.graph_mode {
        SyncGraphMode::Frequency
            if overlay.freq_rows > 0
                && overlay.freq_domain.len() == overlay.freq_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.freq_domain.as_slice(),
                overlay.freq_rows,
                overlay.freq_rows,
            ))
        }
        SyncGraphMode::BeatIndex
            if overlay.digest_rows > 0
                && overlay.beat_digest.len()
                    == overlay.digest_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.beat_digest.as_slice(),
                overlay.total_beats.max(overlay.digest_rows),
                overlay.digest_rows,
            ))
        }
        SyncGraphMode::PostKernelFingerprint
            if overlay.post_rows > 0
                && overlay.post_kernel.len() == overlay.post_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.post_kernel.as_slice(),
                overlay.post_rows,
                overlay.post_rows,
            ))
        }
        SyncGraphMode::PostKernelFingerprint
            if overlay.phase == NullOrDieOverlayPhase::Running
                && overlay.digest_rows > 0
                && overlay.beat_digest.len()
                    == overlay.digest_rows.saturating_mul(overlay.cols) =>
        {
            Some((
                overlay.beat_digest.as_slice(),
                overlay.total_beats.max(overlay.digest_rows),
                overlay.digest_rows,
            ))
        }
        _ => None,
    }
}

fn sync_beat_axis_rows(overlay: &NullOrDieOverlayData) -> Option<usize> {
    if overlay.graph_orientation != GraphOrientation::Vertical
        || !matches!(
            overlay.graph_mode,
            SyncGraphMode::BeatIndex | SyncGraphMode::PostKernelFingerprint
        )
        || (overlay.graph_mode == SyncGraphMode::PostKernelFingerprint
            && overlay.kernel_target != crate::SimplyLoveSyncKernelTarget::Digest)
    {
        return None;
    }
    let (_, total_rows, _) = sync_heat_source(overlay)?;
    (total_rows > 0).then_some(total_rows)
}

fn sync_beat_marker_rows(total_rows: usize) -> [Option<usize>; 3] {
    if total_rows == 0 {
        return [None; 3];
    }
    let last = total_rows - 1;
    [
        Some(0),
        (last > 1).then_some(last / 2),
        (last > 0).then_some(last),
    ]
}

fn sync_beat_row_y(
    row: usize,
    total_rows: usize,
    graph_y: f32,
    graph_h: f32,
    origin: GraphOrigin,
) -> f32 {
    let total_rows = total_rows.max(1);
    let row_center = (row.min(total_rows - 1) as f32 + 0.5) / total_rows as f32;
    match origin {
        GraphOrigin::Bottom => graph_h.mul_add(1.0 - row_center, graph_y),
        GraphOrigin::Top => graph_h.mul_add(row_center, graph_y),
    }
}

#[inline(always)]
fn sync_heat_clim_pct(overlay: &NullOrDieOverlayData) -> Option<(f64, f64)> {
    match overlay.graph_mode {
        SyncGraphMode::Frequency => None,
        SyncGraphMode::BeatIndex if overlay.phase == NullOrDieOverlayPhase::Ready => {
            Some((10.0, 90.0))
        }
        SyncGraphMode::PostKernelFingerprint => Some((3.0, 97.0)),
        _ => None,
    }
}

#[inline(always)]
fn sync_overlay_graph_size() -> (f32, f32) {
    (widescale(520.0, 640.0) - 80.0, 132.0)
}

fn set_sync_overlay_phase(overlay: &mut NullOrDieOverlayData, phase: NullOrDieOverlayPhase) {
    if overlay.phase != phase {
        overlay.phase = phase;
        overlay.phase_changed_at = Instant::now();
        exit_confirm_mode(overlay);
        overlay.invalidate_presentation();
    }
}

fn sync_beat_rate(overlay: &NullOrDieOverlayData) -> Option<u32> {
    if overlay.phase != NullOrDieOverlayPhase::Running {
        return None;
    }
    if overlay.beats_processed == 0 {
        return None;
    }
    let elapsed = overlay.phase_changed_at.elapsed().as_secs_f32();
    if elapsed < SYNC_BEAT_RATE_MIN_ELAPSED_SECS {
        return None;
    }
    let rate = overlay.beats_processed as f32 / elapsed;
    Some(rate.round().max(0.0) as u32)
}

fn sync_overlay_graph_cols(overlay: &NullOrDieOverlayData) -> SyncGraphCols {
    sync_graph_cols(
        overlay.cols,
        &overlay.times_ms,
        overlay.graph_orientation,
        overlay.final_bias_ms.or(overlay.preview_bias_ms),
    )
}

fn refresh_sync_overlay_heat_texture(overlay: &NullOrDieOverlayData) {
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let cols = sync_overlay_graph_cols(overlay);
    let Some((matrix, total_rows, data_rows)) = sync_heat_source(overlay) else {
        return;
    };
    let clim_pct = sync_heat_clim_pct(overlay);
    let Some(image) = build_sync_heat_image(
        matrix,
        total_rows,
        data_rows,
        cols,
        [graph_w, graph_h],
        overlay.graph_orientation,
        overlay.graph_origin,
        clim_pct,
    ) else {
        return;
    };
    deadlib_assets::register_generated_texture(
        SYNC_HEAT_TEXTURE_KEY,
        image,
        SamplerDesc {
            filter: SamplerFilter::Nearest,
            ..SamplerDesc::default()
        },
    );
}

fn refresh_sync_overlay_curve_mesh(overlay: &mut NullOrDieOverlayData) {
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let cols = sync_overlay_graph_cols(overlay);
    update_sync_curve_mesh(
        &mut overlay.curve_mesh,
        &overlay.convolution,
        overlay.edge_discard,
        cols,
        graph_w,
        graph_h,
        overlay.graph_orientation,
        [1.0, 1.0, 1.0, 1.0],
    );
}

#[derive(Default)]
struct NullOrDieOverlayRefresh {
    heat: bool,
    curve: bool,
}

impl NullOrDieOverlayRefresh {
    #[inline(always)]
    const fn heat(&mut self) {
        self.heat = true;
    }

    #[inline(always)]
    const fn meshes(&mut self) {
        self.heat = true;
        self.curve = true;
    }

    fn flush(self, overlay: &mut NullOrDieOverlayData) {
        if self.heat {
            refresh_sync_overlay_heat_texture(overlay);
        }
        if self.curve {
            refresh_sync_overlay_curve_mesh(overlay);
        }
    }
}

fn push_null_or_die_overlay(
    actors: &mut Vec<Actor>,
    overlay: &NullOrDieOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    // Running analysis contains elapsed-time rate text and keeps using the
    // dynamic builder. Ready/error review states are immutable between input
    // or worker events, so share their complete tree across stable frames.
    if overlay.phase == NullOrDieOverlayPhase::Running {
        actors.reserve(36);
        push_null_or_die_overlay_unreserved(actors, overlay, active_color_index, machine_font);
        return;
    }
    let key = NullOrDiePresentationKey {
        revision: overlay.presentation_revision,
        active_color_index,
        machine_font,
        screen_width_bits: screen_width().to_bits(),
        screen_height_bits: screen_height().to_bits(),
    };
    let cached = overlay
        .presentation
        .borrow()
        .as_ref()
        .filter(|presentation| presentation.key == key)
        .map(|presentation| Arc::clone(&presentation.children));
    let children = cached.unwrap_or_else(|| {
        let mut children = Vec::with_capacity(36);
        push_null_or_die_overlay_unreserved(
            &mut children,
            overlay,
            active_color_index,
            machine_font,
        );
        let children = Arc::<[Actor]>::from(children);
        *overlay.presentation.borrow_mut() = Some(NullOrDiePresentation {
            key,
            children: Arc::clone(&children),
        });
        children
    });
    crate::screens::components::select_music::push_retained_overlay(actors, children);
}

fn push_null_or_die_overlay_unreserved(
    actors: &mut Vec<Actor>,
    overlay: &NullOrDieOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let pane_w = widescale(520.0, 640.0);
    let pane_h = 430.0;
    let pane_cx = screen_center_x();
    let pane_cy = screen_center_y() - 10.0;
    let pane_left = pane_cx - pane_w * 0.5;
    let pane_top = pane_cy - pane_h * 0.5;
    let (graph_w, graph_h) = sync_overlay_graph_size();
    let graph_x = pane_left + 40.0;
    let graph_y = pane_top + 116.0;
    let graph_center_x = graph_w.mul_add(0.5, graph_x);
    let graph_center_y = graph_h.mul_add(0.5, graph_y);
    let graph_bottom = graph_y + graph_h;

    let in_confirm_mode = overlay.confirm_selection.is_some();
    let title = match overlay.phase {
        NullOrDieOverlayPhase::Running => tr("SelectMusic", "SyncingTitle"),
        NullOrDieOverlayPhase::Ready => {
            if in_confirm_mode {
                tr("SelectMusic", "SyncApplyTitle")
            } else if overlay.result_cached {
                tr("SelectMusic", "SyncCachedTitle")
            } else {
                tr("SelectMusic", "SyncCompleteTitle")
            }
        }
        NullOrDieOverlayPhase::Failed => tr("SelectMusic", "SyncFailedTitle"),
        NullOrDieOverlayPhase::AnalysisUnavailable => tr("SelectMusic", "ManualSyncSongTitle"),
    };
    let subtitle = if overlay.chart_label.is_empty() {
        overlay.song_title.clone()
    } else {
        format!("{}  [{}]", overlay.song_title, overlay.chart_label)
    };

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.85):
        z(SYNC_OVERLAY_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 1)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SYNC_OVERLAY_Z + 2)
    ));
    actors.push(act!(text:
        font(machine_font_key(machine_font, FontRole::Header)):
        settext(title):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 34.0):
        zoom(0.62):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(subtitle):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 62.0):
        zoom(0.9):
        maxwidth(pane_w - 30.0):
        diffuse(0.82, 0.82, 0.82, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(graph_center_x, graph_center_y):
        zoomto(graph_w + 2.0, graph_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(graph_center_x, graph_center_y):
        zoomto(graph_w, graph_h):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(SYNC_OVERLAY_Z + 4)
    ));
    if sync_heat_source(overlay).is_some() {
        actors.push(Actor::Sprite {
            align: [0.0, 0.0],
            vertex_color_encoding: Default::default(),
            offset: [graph_x, graph_y],
            world_z: 0.0,
            size: [SizeSpec::Px(graph_w), SizeSpec::Px(graph_h)],
            source: SpriteSource::TextureStatic(SYNC_HEAT_TEXTURE_KEY),
            tint: [1.0, 1.0, 1.0, SYNC_HEAT_ALPHA],
            glow: [0.0, 0.0, 0.0, 0.0],
            z: SYNC_OVERLAY_Z + 4,
            cell: None,
            grid: None,
            uv_rect: None,
            visible: true,
            flip_x: false,
            flip_y: false,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: 0.0,
            faderight: 0.0,
            fadetop: 0.0,
            fadebottom: 0.0,
            blend: BlendMode::Alpha,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            skew: [0.0, 0.0],
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: deadlib_present::anim::EffectState::default(),
        });
    }
    actors.push(act!(text:
        font("miso"):
        settext(sync_graph_label(overlay)):
        align(0.5, 0.5):
        xy(graph_center_x, graph_y - 14.0):
        zoom(0.8):
        diffuse(0.75, 0.75, 0.75, 1.0):
        z(SYNC_OVERLAY_Z + 5):
        horizalign(center)
    ));
    match overlay.graph_orientation {
        GraphOrientation::Vertical => actors.push(act!(quad:
            align(0.0, 0.5):
            xy(graph_x, graph_center_y):
            zoomto(graph_w, 1.0):
            diffuse(0.25, 0.25, 0.25, 1.0):
            z(SYNC_OVERLAY_Z + 5)
        )),
        GraphOrientation::Horizontal => actors.push(act!(quad:
            align(0.5, 0.0):
            xy(graph_center_x, graph_y):
            zoomto(1.0, graph_h):
            diffuse(0.25, 0.25, 0.25, 1.0):
            z(SYNC_OVERLAY_Z + 5)
        )),
    }

    if let Some(mesh) = overlay.curve_mesh.clone() {
        actors.push(Actor::ReusableMesh {
            vertex_range: None,
            align: [0.0, 0.0],
            offset: [graph_x, graph_y],
            size: [SizeSpec::Px(graph_w), SizeSpec::Px(graph_h)],
            tint: [1.0; 4],
            vertices: mesh,
            vertex_color_encoding: Default::default(),
            visible: true,
            blend: BlendMode::Alpha,
            z: SYNC_OVERLAY_Z + 6,
        });
    } else {
        let placeholder_text = match overlay.phase {
            NullOrDieOverlayPhase::AnalysisUnavailable => {
                tr("SelectMusic", "SyncAnalysisUnavailable")
            }
            NullOrDieOverlayPhase::Ready if overlay.result_cached => {
                tr("SelectMusic", "SyncResultCached")
            }
            _ => tr("SelectMusic", "WaitingForAnalysis"),
        };
        actors.push(act!(text:
            font("miso"):
            settext(placeholder_text):
            align(0.5, 0.5):
            xy(graph_center_x, graph_center_y):
            zoom(0.9):
            maxwidth(graph_w - 30.0):
            diffuse(0.6, 0.6, 0.6, 1.0):
            z(SYNC_OVERLAY_Z + 6):
            horizalign(center)
        ));
    }

    if let Some(bias_ms) = sync_marker_bias_ms(overlay) {
        let cols = sync_overlay_graph_cols(overlay);
        let visible_times = overlay
            .times_ms
            .get(cols.first..cols.end)
            .unwrap_or(overlay.times_ms.as_slice());
        match overlay.graph_orientation {
            GraphOrientation::Vertical => {
                let marker_x = graph_x + sync_bias_axis_pos(bias_ms, visible_times, graph_w, false);
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(marker_x, graph_center_y):
                    zoomto(2.0, graph_h):
                    diffuse(0.9, 0.1, 0.1, 1.0):
                    z(SYNC_OVERLAY_Z + 7)
                ));
            }
            GraphOrientation::Horizontal => {
                let marker_y = graph_y + sync_bias_axis_pos(bias_ms, visible_times, graph_h, true);
                actors.push(act!(quad:
                    align(0.5, 0.5):
                    xy(graph_center_x, marker_y):
                    zoomto(graph_w, 2.0):
                    diffuse(0.9, 0.1, 0.1, 1.0):
                    z(SYNC_OVERLAY_Z + 7)
                ));
            }
        }
    }

    if let Some(total_rows) = sync_beat_axis_rows(overlay) {
        for row in sync_beat_marker_rows(total_rows).into_iter().flatten() {
            let marker_y = sync_beat_row_y(row, total_rows, graph_y, graph_h, overlay.graph_origin);
            let label_y = marker_y.clamp(
                graph_y + SYNC_BEAT_MARKER_INSET,
                graph_bottom - SYNC_BEAT_MARKER_INSET,
            );
            let label_key = if row == 0 {
                "SyncGraphBeatStart"
            } else if row + 1 == total_rows {
                "SyncGraphBeatEnd"
            } else {
                "SyncGraphBeatMarker"
            };
            let beat = row.to_string();
            let label = tr_fmt("SelectMusic", label_key, &[("beat", &beat)]);

            actors.push(act!(quad:
                align(0.0, 0.5):
                xy(graph_x + 1.0, marker_y):
                zoomto(6.0, 1.0):
                diffuse(1.0, 1.0, 1.0, 0.9):
                z(SYNC_OVERLAY_Z + 8)
            ));
            actors.push(act!(text:
                font("miso"):
                settext(label):
                align(0.0, 0.5):
                xy(graph_x + 9.0, label_y):
                zoom(0.58):
                diffuse(1.0, 1.0, 1.0, 0.95):
                strokecolor(0.0, 0.0, 0.0, 1.0):
                shadowlength(0.5):
                z(SYNC_OVERLAY_Z + 8):
                horizalign(left)
            ));
        }
    }

    let status_lines = build_sync_status_lines(overlay);
    let status_y = graph_bottom + 22.0;
    // Right-align labels ending at a fixed x left-of-center, then start the
    // value just past that anchor so the colons of all labeled rows line up.
    let status_center_x = pane_cx;
    let status_max_w = pane_w - 26.0;
    let warning_max_w = pane_w - 30.0;
    let colon_anchor_x = pane_cx - 30.0;
    let value_x = colon_anchor_x + 6.0;
    let value_max_w = pane_w * 0.5 - 10.0;
    for (i, line) in status_lines.iter().enumerate() {
        let line_y = (i as f32).mul_add(SYNC_READY_LINE_STEP, status_y);
        match line {
            SyncStatusLine::Plain(text) => {
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(text)):
                    align(0.5, 0.5):
                    xy(status_center_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(status_max_w):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(center)
                ));
            }
            SyncStatusLine::Labeled { label, value } => {
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(label)):
                    align(1.0, 0.5):
                    xy(colon_anchor_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(right)
                ));
                actors.push(act!(text:
                    font("miso"):
                    settext(Arc::clone(value)):
                    align(0.0, 0.5):
                    xy(value_x, line_y):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(value_max_w):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(left)
                ));
            }
        }
    }

    if matches!(overlay.phase, NullOrDieOverlayPhase::Ready)
        && let Some(warning) =
            sync_low_confidence_warning(overlay.final_confidence, overlay.confidence_threshold)
    {
        let warning_y =
            SYNC_READY_LINE_STEP.mul_add(status_lines.len() as f32 - 1.0 + 1.2, status_y);
        actors.push(act!(text:
            font("miso"):
            settext(warning):
            align(0.5, 0.5):
            xy(status_center_x, warning_y):
            zoom(SYNC_READY_TEXT_ZOOM * 0.85):
            maxwidth(warning_max_w):
            diffuse(1.0, 0.9, 0.5, 1.0):
            z(SYNC_OVERLAY_Z + 4):
            horizalign(center)
        ));
    }

    let answer_y = pane_top + pane_h - 48.0;
    let footer_y = pane_top + pane_h - 16.0;

    let confirm_mode = overlay.confirm_selection;

    match overlay.phase {
        NullOrDieOverlayPhase::Ready
        | NullOrDieOverlayPhase::Failed
        | NullOrDieOverlayPhase::AnalysisUnavailable => {
            let action_cy = answer_y - 4.0;

            if let Some(selected) = confirm_mode {
                let button_w = 110.0_f32;
                let button_h = 36.0_f32;
                let button_gap = 12.0_f32;
                let total_w = 2.0f32.mul_add(button_gap, 3.0 * button_w);
                let first_cx = button_w.mul_add(0.5, pane_cx - total_w * 0.5);

                let select_color = color::simply_love_rgba(active_color_index);
                for action in ConfirmAction::ALL {
                    let i = action.index() as f32;
                    let cx = i.mul_add(button_w + button_gap, first_cx);
                    let is_selected = action == selected;

                    // Match the lobby overlay's build_box_row style: white
                    // border + white text by default; selected button gets a
                    // simply-love-tinted border while the label stays white.
                    let border = if is_selected {
                        [select_color[0], select_color[1], select_color[2]]
                    } else {
                        [1.0, 1.0, 1.0]
                    };
                    let text_color = [1.0, 1.0, 1.0];

                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoomto(button_w, button_h):
                        diffuse(border[0], border[1], border[2], 1.0):
                        z(SYNC_OVERLAY_Z + 4)
                    ));
                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoomto(button_w - 2.0, button_h - 2.0):
                        diffuse(0.0, 0.0, 0.0, 1.0):
                        z(SYNC_OVERLAY_Z + 5)
                    ));

                    let label_key = match action {
                        ConfirmAction::Confirm => "SyncButtonConfirm",
                        ConfirmAction::Edit => "SyncButtonEdit",
                        ConfirmAction::Discard => "SyncButtonDiscard",
                    };

                    actors.push(act!(text:
                        font(machine_font_key(machine_font, FontRole::Header)):
                        settext(tr("SelectMusic", label_key)):
                        align(0.5, 0.5):
                        xy(cx, action_cy):
                        zoom(0.46):
                        maxwidth(button_w - 12.0):
                        diffuse(text_color[0], text_color[1], text_color[2], 1.0):
                        z(SYNC_OVERLAY_Z + 6):
                        horizalign(center)
                    ));
                }
            } else {
                // Edit mode hint always shows (even with no pending change),
                // since SELECT now always opens the review surface. Use the
                // &START; glyph (green) because both START and SELECT enter
                // confirm mode and the SELECT glyph renders red in our font.
                actors.push(act!(text:
                    font("miso"):
                    settext(tr("SelectMusic", "SyncEditModeHint")):
                    align(0.5, 0.5):
                    xy(pane_cx, action_cy):
                    zoom(SYNC_READY_TEXT_ZOOM):
                    maxwidth(pane_w - 40.0):
                    diffuse(0.85, 0.85, 0.85, 1.0):
                    z(SYNC_OVERLAY_Z + 4):
                    horizalign(center)
                ));
            }

            let footer_key = if confirm_mode.is_some() {
                "SyncReviewHelp"
            } else {
                "SyncSongHelp"
            };
            actors.push(act!(text:
                font("miso"):
                settext(tr("SelectMusic", footer_key)):
                align(0.5, 0.5):
                xy(pane_cx, footer_y):
                zoom(0.74):
                maxwidth(pane_w - 40.0):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(SYNC_OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
        NullOrDieOverlayPhase::Running => {
            actors.push(act!(text:
                font("miso"):
                settext(tr("SelectMusic", "SyncCancelHint")):
                align(0.5, 0.5):
                xy(pane_cx, footer_y):
                zoom(0.82):
                diffuse(0.85, 0.85, 0.85, 1.0):
                z(SYNC_OVERLAY_Z + 4):
                horizalign(center)
            ));
        }
    }
}

fn push_sync_overlay(
    actors: &mut Vec<Actor>,
    state: &SyncOverlayState,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) -> bool {
    match state {
        SyncOverlayState::Hidden => false,
        SyncOverlayState::NullOrDie(overlay) => {
            push_null_or_die_overlay(actors, overlay, active_color_index, machine_font);
            true
        }
        SyncOverlayState::Manual(overlay) => {
            push_manual_sync_overlay(actors, overlay, active_color_index, machine_font);
            true
        }
    }
}

fn push_manual_sync_overlay(
    actors: &mut Vec<Actor>,
    overlay: &ManualSyncOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    actors.reserve(22);
    push_manual_sync_overlay_unreserved(actors, overlay, active_color_index, machine_font);
}

fn push_manual_sync_overlay_unreserved(
    actors: &mut Vec<Actor>,
    overlay: &ManualSyncOverlayData,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let accent = color::simply_love_rgba(active_color_index);
    let pane_w = widescale(520.0, 640.0);
    let pane_h = 440.0;
    let pane_cx = screen_center_x();
    let pane_cy = screen_center_y() - 8.0;
    let pane_top = pane_cy - pane_h * 0.5;
    let title = sync_overlay_title(overlay);
    let subtitle = sync_overlay_subtitle(overlay);
    let prompt = sync_overlay_prompt_text(overlay);
    let can_save = manual_sync_has_change(overlay);
    let answer_y = pane_top + pane_h - 92.0;
    let choice_yes_x = pane_cx - 100.0;
    let choice_no_x = pane_cx + 100.0;
    let cursor_x = if overlay.yes_selected {
        choice_yes_x
    } else {
        choice_no_x
    };

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.85):
        z(SYNC_OVERLAY_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w + 2.0, pane_h + 2.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 1)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(pane_cx, pane_cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SYNC_OVERLAY_Z + 2)
    ));
    actors.push(act!(text:
        font(machine_font_key(machine_font, FontRole::Header)):
        settext(title):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 36.0):
        zoom(0.62):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(subtitle):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 76.0):
        zoom(0.9):
        maxwidth(pane_w - 44.0):
        diffuse(0.82, 0.82, 0.82, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(prompt):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + 214.0):
        zoom(0.86):
        maxwidth(pane_w - 72.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SYNC_OVERLAY_Z + 3):
        horizalign(center)
    ));

    if can_save {
        actors.push(act!(quad:
            align(0.5, 0.5):
            xy(cursor_x, answer_y):
            zoomto(145.0, 40.0):
            diffuse(accent[0], accent[1], accent[2], 1.0):
            z(SYNC_OVERLAY_Z + 4)
        ));
        actors.push(act!(text:
            font(machine_font_key(machine_font, FontRole::Header)):
            settext(tr("Common", "Yes")):
            align(0.5, 0.5):
            xy(choice_yes_x, answer_y):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SYNC_OVERLAY_Z + 5):
            horizalign(center)
        ));
        actors.push(act!(text:
            font(machine_font_key(machine_font, FontRole::Header)):
            settext(tr("Common", "No")):
            align(0.5, 0.5):
            xy(choice_no_x, answer_y):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SYNC_OVERLAY_Z + 5):
            horizalign(center)
        ));
    }

    actors.push(act!(text:
        font("miso"):
        settext(tr("SelectMusic", "ManualSyncHelp")):
        align(0.5, 0.5):
        xy(pane_cx, pane_top + pane_h - 26.0):
        zoom(0.74):
        maxwidth(pane_w - 40.0):
        diffuse(0.85, 0.85, 0.85, 1.0):
        z(SYNC_OVERLAY_Z + 4):
        horizalign(center)
    ));
}

/// Carry the song-search request counter over from the screen being replaced.
///
/// The worker and its result queue are shell-owned and outlive this screen, so
/// the counter has to outlive it too. Restarting at 0 on re-entry would let a
/// result still queued from a previous visit match the new screen's generation
/// and be applied as if it were current.
pub const fn adopt_song_search_generation(state: &mut State, previous: &State) {
    state.song_search_generation = previous.song_search_generation;
}

fn refresh_after_reload(state: &mut State, song_packs: Vec<SongPack>) {
    let selected_song = selected_song_arc(state);
    let selected_simfile_path = selected_song.as_ref().map(|song| song.simfile_path.clone());
    let selected_pack_key = if let Some(song) = selected_song.as_ref() {
        group_name_for_song(&state.entries, song)
    } else {
        match state.entries.get(state.selected_index) {
            Some(MusicWheelEntry::PackHeader {
                pack_key: Some(pack_key),
                ..
            }) => Some(Arc::clone(pack_key)),
            _ => None,
        }
    };
    let target_chart_type = state.session.play_style.chart_type();
    let selected_hash_p1 = selected_song
        .as_ref()
        .and_then(|song| song.chart_for_steps_index(target_chart_type, state.selected_steps_index))
        .map(|chart| chart.short_hash.clone());
    let selected_hash_p2 = selected_song
        .as_ref()
        .and_then(|song| {
            song.chart_for_steps_index(target_chart_type, state.p2_selected_steps_index)
        })
        .map(|chart| chart.short_hash.clone());

    let sort_mode = state.sort_mode;
    let active_playlist_id = state.active_playlist_id.clone();
    let expanded_series_name = state.expanded_series_name.clone();
    let expanded_pack_name = state.expanded_pack_name.clone();
    let active_color_index = state.active_color_index;
    let old_steps_index_p1 = state.selected_steps_index;
    let old_steps_index_p2 = state.p2_selected_steps_index;
    let session_elapsed = state.session_elapsed;
    let gameplay_elapsed = state.gameplay_elapsed;
    let preferred_difficulty_index = state.preferred_difficulty_index;
    let p2_preferred_difficulty_index = state.p2_preferred_difficulty_index;
    let pending_audio = std::mem::take(&mut state.pending_audio);
    let pending_profile = std::mem::take(&mut state.pending_profile);
    let audio_playback = state.audio_playback;
    let arrow_bounce_offset = state.arrow_bounce_offset;
    let policy = state.policy;
    let scoreboxes = state.scoreboxes.clone();
    let scorebox_presentation = state.scorebox_presentation.clone();
    let unlock_downloads_available = state.unlock_downloads_available;
    let ready_song_reload_dirs = std::mem::take(&mut state.ready_song_reload_dirs);
    // The worker and its channels outlive this rebuild, so the request counter
    // has to as well; restarting it at 0 would make in-flight results look
    // current again.
    let song_search_generation = state.song_search_generation;
    let init_view = SelectMusicInitView {
        songs_root: state.songs_root.clone(),
        song_scan_roots: state.song_scan_roots.clone(),
        courses_root: state.courses_root.clone(),
        song_packs,
        playlists: state.playlist_views.clone(),
        history: state.history.clone(),
        session: state.session,
        profiles: state.profiles.clone(),
        profile_picker: state.profile_picker.clone(),
        last_played: state.last_played.clone(),
        favorites: state.favorites.clone(),
        known_packs: state.known_packs.clone(),
        policy,
    };

    let mut refreshed = init(init_view);
    refreshed.active_color_index = active_color_index;
    refreshed.preferred_difficulty_index = preferred_difficulty_index;
    refreshed.p2_preferred_difficulty_index = p2_preferred_difficulty_index;
    sync_elapsed(&mut refreshed, session_elapsed, gameplay_elapsed);
    refreshed.active_playlist_id = active_playlist_id;
    refreshed.pending_audio = pending_audio;
    refreshed.pending_profile = pending_profile;
    refreshed.audio_playback = audio_playback;
    refreshed.arrow_bounce_offset = arrow_bounce_offset;
    refreshed.policy = policy;
    // The shell sends settings only when they change, not after a wheel rebuild.
    refreshed.sync_graph_mode = state.sync_graph_mode;
    refreshed.sync_graph_orientation = state.sync_graph_orientation;
    refreshed.sync_graph_origin = state.sync_graph_origin;
    refreshed.sync_confidence_percent = state.sync_confidence_percent;
    refreshed.scoreboxes = scoreboxes;
    refreshed.scorebox_presentation = scorebox_presentation;
    refreshed.scorebox_cycle_clocks = state.scorebox_cycle_clocks.clone();
    refreshed.scorebox_fetch_phase = state.scorebox_fetch_phase;
    refreshed.unlock_downloads_available = unlock_downloads_available;
    refreshed.ready_song_reload_dirs = ready_song_reload_dirs;
    refreshed.song_search_generation = song_search_generation;

    requests::carry_over(state, &mut refreshed);
    if sort_mode != refreshed.sort_mode {
        apply_wheel_sort(&mut refreshed, sort_mode);
    }

    // Preserve collapsed sections too; init otherwise reopens the last played pack.
    refreshed.expanded_series_name = expanded_series_name.filter(|expanded| {
        refreshed.all_entries.iter().any(|entry| {
            matches!(
                entry,
                MusicWheelEntry::PackHeader {
                    name,
                    pack_key: None,
                    parent_series: Some(_),
                    ..
                } if name.as_ref() == expanded.as_ref()
            )
        })
    });
    refreshed.expanded_pack_name = expanded_pack_name.filter(|expanded| {
        refreshed
            .all_entries
            .iter()
            .any(|entry| entry.section_key() == Some(expanded.as_ref()))
    });
    rebuild_displayed_entries(&mut refreshed);

    let mut restored = false;
    if let Some(simfile_path) = selected_simfile_path {
        if let Some(index) = refreshed.entries.iter().position(|entry| {
            matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == simfile_path)
        }) {
            refreshed.selected_index = index;
            restored = true;
        } else if let Some(pack_key) = selected_pack_key.as_ref()
            && refreshed.expanded_pack_name.as_deref() != Some(pack_key.as_ref())
            && refreshed
                .all_entries
                .iter()
                .any(|entry| entry.section_key() == Some(pack_key.as_ref()))
        {
            refreshed.expanded_pack_name = Some(pack_key.clone());
            rebuild_displayed_entries(&mut refreshed);
            if let Some(index) = refreshed.entries.iter().position(|entry| {
                matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == simfile_path)
            }) {
                refreshed.selected_index = index;
                restored = true;
            }
        }
    }

    if !restored
        && let Some(pack_key) = selected_pack_key
        && let Some(index) = refreshed
            .entries
            .iter()
            .position(|entry| entry.section_key() == Some(pack_key.as_ref()))
    {
        refreshed.selected_index = index;
    }

    refreshed.selected_index = refreshed
        .selected_index
        .min(refreshed.entries.len().saturating_sub(1));
    refreshed.prev_selected_index = refreshed.selected_index;
    refreshed.time_since_selection_change = 0.0;
    refreshed.wheel_offset_from_selection = 0.0;

    if let Some(MusicWheelEntry::Song(song)) = refreshed.entries.get(refreshed.selected_index) {
        let mut restored_p1 = false;
        if let Some(hash) = selected_hash_p1.as_deref()
            && let Some(index) = song.steps_index_for_chart_hash(target_chart_type, hash)
        {
            refreshed.selected_steps_index = index;
            if index < STANDARD_DIFFICULTY_COUNT {
                refreshed.preferred_difficulty_index = index;
            }
            restored_p1 = true;
        }
        if !restored_p1
            && song
                .chart_for_steps_index(target_chart_type, old_steps_index_p1)
                .is_some()
        {
            refreshed.selected_steps_index = old_steps_index_p1;
        } else if !restored_p1
            && let Some(index) =
                song.best_steps_index(target_chart_type, refreshed.preferred_difficulty_index)
        {
            refreshed.selected_steps_index = index;
        }

        let mut restored_p2 = false;
        if let Some(hash) = selected_hash_p2.as_deref()
            && let Some(index) = song.steps_index_for_chart_hash(target_chart_type, hash)
        {
            refreshed.p2_selected_steps_index = index;
            if index < STANDARD_DIFFICULTY_COUNT {
                refreshed.p2_preferred_difficulty_index = index;
            }
            restored_p2 = true;
        }
        if !restored_p2
            && song
                .chart_for_steps_index(target_chart_type, old_steps_index_p2)
                .is_some()
        {
            refreshed.p2_selected_steps_index = old_steps_index_p2;
        } else if !restored_p2
            && let Some(index) =
                song.best_steps_index(target_chart_type, refreshed.p2_preferred_difficulty_index)
        {
            refreshed.p2_selected_steps_index = index;
        }
    }

    trigger_immediate_refresh(&mut refreshed);
    *state = refreshed;
}

pub fn finish_song_deletion(state: &mut State, result: Result<Vec<SongPack>, String>) {
    match result {
        Ok(song_packs) => {
            state.song_delete_prompt = None;
            refresh_after_reload(state, song_packs);
        }
        Err(error) => {
            if let Some(prompt) = state.song_delete_prompt.as_mut() {
                prompt.pending = false;
                prompt.error = Some(
                    tr_fmt("SelectMusic", "SongDeletionFailed", &[("error", &error)]).to_string(),
                );
            }
        }
    }
}

fn refresh_after_style_switch(state: &mut State) {
    let sort_mode = state.sort_mode;
    let active_playlist_id = state.active_playlist_id.clone();
    let active_color_index = state.active_color_index;
    let session_elapsed = state.session_elapsed;
    let gameplay_elapsed = state.gameplay_elapsed;
    let pending_audio = std::mem::take(&mut state.pending_audio);
    let pending_profile = std::mem::take(&mut state.pending_profile);
    let audio_playback = state.audio_playback;
    let arrow_bounce_offset = state.arrow_bounce_offset;
    let policy = state.policy;
    let scoreboxes = state.scoreboxes.clone();
    let scorebox_presentation = state.scorebox_presentation.clone();
    let unlock_downloads_available = state.unlock_downloads_available;
    let ready_song_reload_dirs = std::mem::take(&mut state.ready_song_reload_dirs);
    // The worker and its channels outlive this rebuild, so the request counter
    // has to as well; restarting it at 0 would make in-flight results look
    // current again.
    let song_search_generation = state.song_search_generation;
    let song_packs = std::mem::take(&mut state.song_packs);
    let init_view = SelectMusicInitView {
        songs_root: state.songs_root.clone(),
        song_scan_roots: state.song_scan_roots.clone(),
        courses_root: state.courses_root.clone(),
        song_packs,
        playlists: state.playlist_views.clone(),
        history: state.history.clone(),
        session: state.session,
        profiles: state.profiles.clone(),
        profile_picker: state.profile_picker.clone(),
        last_played: state.last_played.clone(),
        favorites: state.favorites.clone(),
        known_packs: state.known_packs.clone(),
        policy,
    };

    let mut refreshed = init(init_view);
    refreshed.active_color_index = active_color_index;
    refreshed.active_playlist_id = active_playlist_id;
    sync_elapsed(&mut refreshed, session_elapsed, gameplay_elapsed);
    refreshed.pending_audio = pending_audio;
    refreshed.pending_profile = pending_profile;
    refreshed.audio_playback = audio_playback;
    refreshed.arrow_bounce_offset = arrow_bounce_offset;
    refreshed.policy = policy;
    refreshed.sync_graph_mode = state.sync_graph_mode;
    refreshed.sync_graph_orientation = state.sync_graph_orientation;
    refreshed.sync_graph_origin = state.sync_graph_origin;
    refreshed.sync_confidence_percent = state.sync_confidence_percent;
    refreshed.scoreboxes = scoreboxes;
    refreshed.scorebox_presentation = scorebox_presentation;
    refreshed.scorebox_cycle_clocks = state.scorebox_cycle_clocks.clone();
    refreshed.scorebox_fetch_phase = state.scorebox_fetch_phase;
    refreshed.unlock_downloads_available = unlock_downloads_available;
    refreshed.ready_song_reload_dirs = ready_song_reload_dirs;
    refreshed.song_search_generation = song_search_generation;

    requests::carry_over(state, &mut refreshed);
    if sort_mode != refreshed.sort_mode {
        apply_wheel_sort(&mut refreshed, sort_mode);
    }

    trigger_immediate_refresh(&mut refreshed);
    *state = refreshed;
}

fn select_music_menu_move(state: &mut State, delta: isize) -> bool {
    if !move_select_music_menu(state, delta) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

fn srpg_shop_move(state: &mut State, delta: isize) -> bool {
    if !select_music_menu::move_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        delta,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

fn srpg_shop_page(state: &mut State, direction: isize) -> bool {
    if !select_music_menu::page_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        direction,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

fn update_overlay_nav_hold(state: &mut State) {
    let Some(dir) = state.overlay_nav_held_direction else {
        return;
    };
    let Some(held_since) = state.overlay_nav_held_since else {
        clear_overlay_nav_hold(state);
        return;
    };
    let Some(last_at) = state.overlay_nav_last_scrolled_at else {
        clear_overlay_nav_hold(state);
        return;
    };

    let overlay_active = state.select_music_menu.is_visible()
        || srpg_shop_overlay_visible(state)
        || state.song_search.is_open();
    if !overlay_active {
        clear_overlay_nav_hold(state);
        return;
    }

    let accelerated = state.srpg_tab_held && srpg_shop_overlay_visible(state);
    let hold_delay = if accelerated {
        OVERLAY_NAV_INITIAL_HOLD_DELAY / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_INITIAL_HOLD_DELAY
    };
    let repeat_interval = if accelerated {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL
    };
    let now = Instant::now();
    if now.duration_since(held_since) < hold_delay || now.duration_since(last_at) < repeat_interval
    {
        return;
    }

    let moved = if srpg_shop_overlay_visible(state) {
        srpg_shop_move(state, overlay_nav_delta(dir))
    } else if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        select_music_menu::song_search_move(open, overlay_nav_delta(dir))
    } else {
        select_music_menu_move(state, overlay_nav_delta(dir))
    };
    if moved {
        state.overlay_nav_last_scrolled_at = Some(now);
    }
}

#[inline(always)]
const fn steps_index_for_side(
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    selected_steps_index: usize,
    p2_selected_steps_index: usize,
) -> usize {
    match (play_style, side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => p2_selected_steps_index,
        _ => selected_steps_index,
    }
}

const fn set_steps_index_for_side(
    state: &mut State,
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    steps_index: usize,
) {
    if matches!(
        (play_style, side),
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                | profile_data::PlayStyle::Couple
                | profile_data::PlayStyle::PumpCouple
                | profile_data::PlayStyle::Routine
                | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2
        )
    ) {
        state.p2_selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.p2_preferred_difficulty_index = steps_index;
        }
    } else {
        state.selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.preferred_difficulty_index = steps_index;
        }
    }
}

pub const fn arena_joined_sides(state: &State) -> [bool; 2] {
    state.session.joined
}

pub fn hard_tech_arena_selection(
    state: &State,
    cmod: [bool; 2],
) -> Option<(bool, [Option<u32>; 2])> {
    use deadsync_score::hard_tech_arena::{PACK, cmod_penalty};
    if !preview_hotkey_allowed(state) {
        return None;
    }
    let Some(song) = focused_song(state)
        .filter(|song| deadsync_simfile::event_intro::song_pack_group(song) == Some(PACK))
    else {
        return Some((false, [None; 2]));
    };
    let penalties = std::array::from_fn(|i| {
        if !cmod[i] {
            return None;
        }
        let hash = selected_chart_hash(state, song, profile_data::player_side_for_index(i))?;
        cmod_penalty(hash)
    });
    Some((true, penalties))
}

fn selected_chart_hash_for_side(
    state: &State,
    song: &SongData,
    side: profile_data::PlayerSide,
) -> Option<String> {
    selected_chart_hash(state, song, side).map(str::to_owned)
}

fn selected_chart_hash<'a>(
    state: &State,
    song: &'a SongData,
    side: profile_data::PlayerSide,
) -> Option<&'a str> {
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = steps_index_for_side(
        state.session.play_style,
        side,
        state.selected_steps_index,
        state.p2_selected_steps_index,
    );
    song.chart_for_steps_index(target_chart_type, steps_index)
        .map(|c| c.short_hash.as_str())
}

fn show_leaderboard_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };

    let chart_hash_p1 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P1);
    let chart_hash_p2 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P2);
    if let Some(overlay) = select_music_menu::show_leaderboard_overlay(
        chart_hash_p1,
        chart_hash_p2,
        state.scoreboxes.clone(),
    ) {
        state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
        state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
        state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
        state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
        state.sync_overlay = SyncOverlayState::Hidden;
        pack_sync::hide_overlay(state);
        state.profile_switch_overlay = None;
        hide_test_input_overlay(state);
        state.leaderboard = overlay;
        clear_preview(state);
    }
}

fn show_downloads_overlay(state: &mut State) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.downloads_overlay = select_music_menu::show_downloads_overlay();
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    clear_preview(state);
}

fn show_srpg_shop_overlay(state: &mut State, side: profile_data::PlayerSide) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.srpg_tab_held = false;
    state.srpg_shop_overlay = select_music_menu::show_srpg_shop_overlay(side);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
    );
    clear_preview(state);
}

fn show_replay_overlay(state: &mut State) {
    if !state.policy.replays {
        return;
    }
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let side = state.session.player_side;
    let Some(chart_hash) = selected_chart_hash_for_side(state, song, side) else {
        return;
    };
    if chart_hash.trim().is_empty() {
        return;
    }
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::LoadMachineReplays {
            chart_hash,
            max_entries: select_music_menu::REPLAY_MAX_ENTRIES,
        },
    );
    clear_preview(state);
}

pub fn sync_machine_replays(state: &mut State, entries: Vec<score_data::MachineReplayEntry>) {
    state.replay_overlay = select_music_menu::begin_replay_overlay(entries);
}

fn handle_lobby_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let outcome = lobby_overlay::handle_input(
        &mut state.lobby_overlay,
        ev,
        &state.lobby_session.runtime_view().snapshot,
    );
    apply_lobby_input_outcome(state, outcome)
}

fn handle_lobby_overlay_raw_key(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
) -> ThemeEffect {
    let outcome = lobby_overlay::handle_raw_key(&mut state.lobby_overlay, key, text);
    apply_lobby_input_outcome(state, outcome)
}

fn apply_lobby_input_outcome(
    state: &mut State,
    outcome: lobby_overlay::InputOutcome,
) -> ThemeEffect {
    queue_lobby_sounds(state);
    match outcome {
        lobby_overlay::InputOutcome::None => {}
        lobby_overlay::InputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        lobby_overlay::InputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        lobby_overlay::InputOutcome::ConnectRequested
        | lobby_overlay::InputOutcome::SearchRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search),
            );
        }
        lobby_overlay::InputOutcome::CreateRequested(password) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Create {
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::JoinRequested { code, password } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Join {
                    code,
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::LeaveRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Leave),
            );
        }
    }
    ThemeEffect::None
}

#[inline(always)]
fn hide_sync_overlay(state: &mut State) {
    if matches!(
        &state.sync_overlay,
        SyncOverlayState::NullOrDie(overlay)
            if overlay.phase == NullOrDieOverlayPhase::Running
    ) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::CancelAnalysis(
                crate::SimplyLoveSyncOwner::SelectMusicSong,
            ),
        );
    }
    state.sync_overlay = SyncOverlayState::Hidden;
}

#[inline(always)]
const fn selected_steps_index_for_sync(state: &State) -> usize {
    match (state.session.play_style, state.session.player_side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => state.p2_selected_steps_index,
        _ => state.selected_steps_index,
    }
}

fn debug_screen_name(screen_name: &str) -> String {
    let screen_name = screen_name.trim();
    if screen_name.is_empty() || screen_name.eq_ignore_ascii_case("NoScreen") {
        return "NoScreen".to_string();
    }
    screen_name
        .strip_prefix("Screen")
        .unwrap_or(screen_name)
        .to_string()
}

const fn local_lobby_players(session: SelectMusicSessionView) -> LocalLobbyPlayers {
    LocalLobbyPlayers {
        joined: session.joined,
        player_side: session.player_side,
    }
}

fn set_lobby_notice(state: &mut State, text: impl Into<String>) {
    state.lobby_notice_text = Some(text.into());
    state.lobby_notice_time_left = 2.5;
}


fn sync_chart_label(chart: &ChartData) -> String {
    lobby_selection::chart_label(chart)
}

pub(crate) fn selected_chart_ix_for_sync(
    song: &SongData,
    chart_type: &str,
    steps_index: usize,
) -> Option<usize> {
    let standard = song.standard_chart_indices(chart_type);
    let edits = song.edit_chart_indices_sorted(chart_type);
    chart_ix_for_steps_index(&standard, steps_index, edits.as_slice())
}

fn local_lobby_song_selection(state: &State) -> LocalSongSelection {
    LocalSongSelection {
        play_style: state.session.play_style,
        player_side: state.session.player_side,
        music_rate: state.session.music_rate,
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        preferred_steps: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
    }
}

fn build_local_lobby_song_info(state: &State) -> Option<lobby_data::LobbySongInfo> {
    let song = focused_song(state)?;
    lobby_selection::local_song_info(song.as_ref(), local_lobby_song_selection(state))
}

fn apply_remote_lobby_song_selection(
    state: &mut State,
    song_info: &lobby_data::LobbySongInfo,
) -> bool {
    let Some(target_song) = lobby_selection::resolve_remote_song(
        song_info.song_path.as_str(),
        state.group_entries.iter().filter_map(|entry| match entry {
            MusicWheelEntry::Song(song) => Some(song),
            _ => None,
        }),
        &state.song_packs,
    ) else {
        return false;
    };

    let old_song_path = selected_song_arc(state)
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
    let old_rate = state.session.music_rate;
    focus_song_from_search(state, &target_song);

    let options = lobby_selection::remote_song_options(
        target_song.as_ref(),
        song_info,
        local_lobby_song_selection(state),
        old_rate,
    );
    if let Some(chart) = options.chart {
        let (selected_steps, preferred_difficulty) = if chart.player_index == 1 {
            (
                &mut state.p2_selected_steps_index,
                &mut state.p2_preferred_difficulty_index,
            )
        } else {
            (
                &mut state.selected_steps_index,
                &mut state.preferred_difficulty_index,
            )
        };
        *selected_steps = chart.steps_index;
        if let Some(index) = chart.preferred_difficulty_index {
            *preferred_difficulty = index;
        }
    }
    if let Some(rate) = options.music_rate {
        set_music_rate(state, rate);
    }

    state.prev_selected_index = state.selected_index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.step_artist_cycle_base = state.session_elapsed;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;

    if options.should_clear_preview(old_song_path.as_deref(), target_song.as_ref()) {
        clear_preview(state);
    }

    true
}

fn publish_lobby_confirmed_song_selection(state: &mut State) {
    let snapshot = &state.lobby_session.runtime_view().snapshot;
    let Some(song_info) = lobby_selection::confirmed_song_to_publish(
        snapshot,
        local_lobby_players(state.session),
        || build_local_lobby_song_info(state),
    ) else {
        return;
    };

    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::SelectSong(song_info)),
    );
}

fn sync_lobby_select_music(state: &mut State) {
    let snapshot = std::sync::Arc::clone(&state.lobby_session.runtime_view().snapshot);
    sync_lobby_select_music_with(state, &snapshot);
}

fn sync_lobby_select_music_with(state: &mut State, snapshot: &lobby_data::Snapshot) {
    let step = state
        .lobby_session
        .prepare_selection_sync(snapshot, state.wheel_content_generation);
    if let Some(presence) = step.presence {
        queue_online(
            state,
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::UpdateMachineState {
                screen_name: presence.screen_name,
                ready: presence.ready,
            }),
        );
    }

    let Some(song_info) = step.remote_to_apply else {
        return;
    };
    let outcome = if apply_remote_lobby_song_selection(state, song_info) {
        RemoteSelectionOutcome::Resolved
    } else {
        let matched_path = lobby_selection::resolve_remote_song(
            song_info.song_path.as_str(),
            state.group_entries.iter().filter_map(|entry| match entry {
                MusicWheelEntry::Song(song) => Some(song),
                _ => None,
            }),
            &state.song_packs,
        )
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
        let players = snapshot
            .joined_lobby
            .as_ref()
            .map_or(&[][..], |joined| joined.players.as_slice());
        let player_screens = players
            .iter()
            .map(|player| {
                format!(
                    "{}={}",
                    player.label,
                    debug_screen_name(player.screen_name.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        warn!(
            "Lobby remote song could not be resolved locally: remote_path='{}' matched_path={:?} local_selected={:?} screens=[{}]",
            song_info.song_path,
            matched_path,
            build_local_lobby_song_info(state).map(|song| song.song_path),
            player_screens,
        );
        RemoteSelectionOutcome::Unresolved
    };
    state.lobby_session.record_selection_attempt(
        song_info,
        state.wheel_content_generation,
        outcome,
    );
}

fn select_music_lobby_lock_text(state: &State) -> Option<String> {
    match state
        .lobby_session
        .wait_reason(local_lobby_players(state.session))?
    {
        LobbyWaitReason::Reconnecting => state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .clone(),
        LobbyWaitReason::WaitingForGameplay => {
            Some(tr("Lobby", "WaitingForPlayersGameplay").to_string())
        }
        LobbyWaitReason::WaitingForEvaluation => {
            Some(tr("Lobby", "WaitingForPlayersEvaluation").to_string())
        }
        LobbyWaitReason::WaitingForSync => Some(tr("Lobby", "WaitingForSync").to_string()),
    }
}

fn select_music_lobby_status_text(state: &State) -> Option<String> {
    if let Some(text) = state.lobby_notice_text.clone() {
        return Some(text);
    }
    let mut text = select_music_lobby_lock_text(state)?;
    text.push('\n');
    if let Some(elapsed) = state.lobby_session.disconnect_hold_elapsed() {
        let remaining =
            (state.lobby_session.runtime_view().disconnect_hold_seconds - elapsed).ceil() as i32;
        let remaining = remaining.max(0);
        i18n::tr_fmt_into(
            &mut text,
            "Lobby",
            "DisconnectHoldingFormat",
            &[
                ("remaining", &remaining.to_string()),
                ("s", if remaining == 1 { "" } else { "s" }),
            ],
        );
    } else {
        text.push_str(&tr("Lobby", "DisconnectBasicPrompt"));
    }
    Some(text)
}

#[inline(always)]
fn sync_kernel_row(kind: crate::SimplyLoveSyncKernel) -> [f64; 5] {
    if kind == crate::SimplyLoveSyncKernel::Loudest {
        [1.0, 3.0, 10.0, 3.0, 1.0]
    } else {
        [1.0, 1.0, 0.0, -1.0, -1.0]
    }
}

fn sync_convolution_from_digest_sums(
    col_sums: &[f64],
    kind: crate::SimplyLoveSyncKernel,
) -> Vec<f64> {
    let cols = col_sums.len();
    if cols == 0 {
        return Vec::new();
    }
    let kernel = sync_kernel_row(kind);
    let mut out = vec![0.0; cols];
    for (c, out_val) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (k, &weight) in kernel.iter().enumerate() {
            let cc = (c as isize - k as isize + 2).rem_euclid(cols as isize) as usize;
            sum = col_sums[cc].mul_add(weight, sum);
        }
        *out_val = sum * 5.0;
    }
    out
}

fn sync_peak_bias_ms(convolution: &[f64], times_ms: &[f64], edge_discard: usize) -> Option<f64> {
    if convolution.is_empty() {
        return None;
    }
    let edge = edge_discard.min(convolution.len().saturating_sub(1) / 2);
    if convolution.len() <= edge.saturating_mul(2) {
        return None;
    }
    let mut peak_ix = edge;
    let mut peak_val = f64::NEG_INFINITY;
    for (i, &value) in convolution
        .iter()
        .enumerate()
        .skip(edge)
        .take(convolution.len().saturating_sub(edge * 2))
    {
        if value > peak_val {
            peak_val = value;
            peak_ix = i;
        }
    }
    if times_ms.len() == convolution.len() {
        times_ms.get(peak_ix).copied()
    } else {
        let half = (convolution.len() / 2) as isize;
        Some((peak_ix as isize - half) as f64)
    }
}

#[inline(always)]
fn sync_apply_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    overlay
        .final_bias_ms
        .map(|bias_ms| -(bias_ms as f32) * 0.001)
        .filter(|v| v.is_finite())
}

#[inline(always)]
fn sync_delta_seconds_to_bias_ms(delta_seconds: f32) -> f64 {
    -f64::from(delta_seconds) * 1000.0
}

fn suggested_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    if overlay.phase != NullOrDieOverlayPhase::Ready {
        return None;
    }
    sync_apply_delta_seconds(overlay)
}

fn combined_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> f32 {
    let suggested = suggested_sync_delta_seconds(overlay).unwrap_or(0.0);
    suggested + overlay.manual_delta_seconds
}

fn combined_sync_quantized_delta(overlay: &NullOrDieOverlayData) -> f32 {
    sync_quantized_offset(combined_sync_delta_seconds(overlay))
}

fn combined_sync_has_change(overlay: &NullOrDieOverlayData) -> bool {
    combined_sync_quantized_delta(overlay).abs() >= 0.000_005
}

fn sync_marker_bias_ms(overlay: &NullOrDieOverlayData) -> Option<f64> {
    let combined = combined_sync_delta_seconds(overlay);
    if combined.abs() >= 0.000_001 {
        Some(sync_delta_seconds_to_bias_ms(combined))
    } else {
        overlay.preview_bias_ms
    }
}

#[inline(always)]
fn sync_quantized_offset(v: f32) -> f32 {
    (v / 0.000_01).round() * 0.000_01
}

/// Rounds a candidate sync delta to the nearest whole millisecond. Used at
/// apply time for the Sync Song overlay so that the value committed to the
/// simfile lands on a clean 1 ms boundary, even though the LEFT/RIGHT
/// movement behavior accumulates at 0.01 ms granularity for a smooth feel
/// while nudging.
#[inline(always)]
fn sync_round_to_ms(v: f32) -> f32 {
    (v * 1_000.0).round() / 1_000.0
}

fn sync_song_hold_tick_interval(hold_elapsed: Duration) -> Duration {
    // Each tier fires a single 1 ms nudge at this interval. Effective speeds
    // mirror the legacy 0.01 ms × 30 Hz ramp: 0.3 / 3 / 15 / 30 / 60 ms/sec.
    let secs = hold_elapsed.as_secs_f32();
    if secs < 0.5 {
        Duration::from_nanos(3_333_333_333) // ~0.3 Hz → 0.3 ms/sec
    } else if secs < 1.5 {
        Duration::from_nanos(333_333_333) // ~3 Hz → 3 ms/sec
    } else if secs < 3.0 {
        Duration::from_nanos(66_666_667) // ~15 Hz → 15 ms/sec
    } else if secs < 5.0 {
        Duration::from_nanos(33_333_333) // ~30 Hz → 30 ms/sec
    } else {
        Duration::from_nanos(16_666_667) // ~60 Hz → 60 ms/sec
    }
}

fn apply_sync_song_manual_nudge(overlay: &mut NullOrDieOverlayData, delta_seconds: f32) {
    overlay.manual_delta_seconds += delta_seconds;
    overlay.invalidate_presentation();
}

fn begin_sync_song_hold(overlay: &mut NullOrDieOverlayData, dir: i8) {
    let now = Instant::now();
    overlay.nav_held_dir = Some(dir);
    overlay.nav_held_since = Some(now);
    overlay.nav_last_tick_at = Some(now);
    overlay.nav_last_sfx_at = Some(now);
}

const fn clear_sync_song_hold(overlay: &mut NullOrDieOverlayData) {
    overlay.nav_held_dir = None;
    overlay.nav_held_since = None;
    overlay.nav_last_tick_at = None;
    overlay.nav_last_sfx_at = None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfirmAction {
    Confirm,
    Edit,
    Discard,
}

impl ConfirmAction {
    const ALL: [Self; 3] = [Self::Edit, Self::Confirm, Self::Discard];

    const fn index(self) -> usize {
        match self {
            Self::Edit => 0,
            Self::Confirm => 1,
            Self::Discard => 2,
        }
    }

    fn step(self, dir: i8) -> Self {
        let next = (self.index() as i32 + i32::from(dir)).clamp(0, 2) as usize;
        Self::ALL[next]
    }
}

fn enter_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        return;
    }
    // Default to the Confirm button (now the middle of [Edit] [Confirm]
    // [Discard]) so SELECT-SELECT activates the most likely intent: apply
    // the change and close. LEFT navigates to Edit (return to nudging),
    // RIGHT to Discard.
    overlay.confirm_selection = Some(ConfirmAction::Confirm);
    overlay.invalidate_presentation();
    // Cancel any in-progress LEFT/RIGHT nudge ramp so it can't keep mutating
    // the sync delta after the user has switched modes.
    clear_sync_song_hold(overlay);
}

fn exit_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        overlay.invalidate_presentation();
    }
    overlay.confirm_selection = None;
    clear_sync_song_hold(overlay);
}

#[derive(Default)]
struct SyncTickOutcome {
    play_hold_sfx: bool,
}

fn tick_sync_song_hold(overlay: &mut NullOrDieOverlayData) -> SyncTickOutcome {
    let mut outcome = SyncTickOutcome::default();
    if !matches!(
        overlay.phase,
        NullOrDieOverlayPhase::Ready
            | NullOrDieOverlayPhase::Failed
            | NullOrDieOverlayPhase::AnalysisUnavailable
    ) {
        clear_sync_song_hold(overlay);
        exit_confirm_mode(overlay);
        return outcome;
    }

    // While the user is reviewing in Confirm mode, LEFT/RIGHT navigates
    // buttons rather than nudging — never let an in-flight ramp keep
    // applying nudges to the sync delta in the background.
    if overlay.confirm_selection.is_some() {
        clear_sync_song_hold(overlay);
        return outcome;
    }

    if let Some(dir) = overlay.nav_held_dir {
        let (Some(held_since), Some(last_tick)) =
            (overlay.nav_held_since, overlay.nav_last_tick_at)
        else {
            clear_sync_song_hold(overlay);
            return outcome;
        };

        let now = Instant::now();
        let hold_elapsed = now.saturating_duration_since(held_since);
        let mut nav_should_sfx = false;
        let tick_interval = sync_song_hold_tick_interval(hold_elapsed);
        if hold_elapsed >= SYNC_SONG_HOLD_INITIAL_DELAY
            && now.saturating_duration_since(last_tick) >= tick_interval
        {
            let step = SYNC_SONG_TAP_STEP_SECONDS * f32::from(dir);
            apply_sync_song_manual_nudge(overlay, step);
            overlay.nav_last_tick_at = Some(now);

            nav_should_sfx = match overlay.nav_last_sfx_at {
                None => true,
                Some(t) => now.saturating_duration_since(t) >= SYNC_SONG_HOLD_SFX_INTERVAL,
            };
            if nav_should_sfx {
                overlay.nav_last_sfx_at = Some(now);
            }
        }
        outcome.play_hold_sfx = nav_should_sfx;
    }

    outcome
}

fn sync_action_label_short(apply_ms: f32) -> Arc<str> {
    let magnitude = apply_ms.abs();
    if magnitude < 0.5 {
        tr("SelectMusic", "SyncActionNoChange")
    } else if apply_ms > 0.0 {
        tr("SelectMusic", "SyncActionAdvanceShort")
    } else {
        tr("SelectMusic", "SyncActionDelayShort")
    }
}

enum SyncStatusLine {
    Plain(Arc<str>),
    Labeled { label: Arc<str>, value: Arc<str> },
}

fn build_sync_status_lines(overlay: &NullOrDieOverlayData) -> Vec<SyncStatusLine> {
    let manual_q_seconds = sync_quantized_offset(overlay.manual_delta_seconds);
    let manual_q_ms = manual_q_seconds * 1000.0;
    let has_manual = manual_q_ms.abs() >= 0.001;

    let labeled = |label_key: &str, value: Arc<str>| -> SyncStatusLine {
        SyncStatusLine::Labeled {
            label: tr("SelectMusic", label_key),
            value,
        }
    };

    match overlay.phase {
        NullOrDieOverlayPhase::Running => {
            let progress = match overlay.total_beats.max(overlay.beats_processed) {
                0 => tr("SelectMusic", "BeatZero"),
                total => tr_fmt(
                    "SelectMusic",
                    "BeatProgress",
                    &[
                        ("current", &overlay.beats_processed.min(total).to_string()),
                        ("total", &total.to_string()),
                    ],
                ),
            };
            let line = match sync_beat_rate(overlay) {
                Some(rate) => {
                    let rate_text = tr_fmt(
                        "SelectMusic",
                        "SyncBeatRate",
                        &[("rate", &rate.to_string())],
                    );
                    Arc::from(format!("{progress}  ·  {rate_text}"))
                }
                None => progress,
            };
            vec![SyncStatusLine::Plain(line)]
        }
        NullOrDieOverlayPhase::Ready => {
            let suggested_seconds = sync_apply_delta_seconds(overlay).unwrap_or(0.0);
            let suggested_ms = suggested_seconds * 1000.0;
            let confidence_pct = sync_confidence_percent(overlay.final_confidence);
            let total_seconds = suggested_seconds + manual_q_seconds;
            let apply_ms = sync_round_to_ms(total_seconds) * 1000.0;

            vec![
                labeled(
                    "SyncRowLabelSuggested",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithConfidence",
                        &[
                            ("ms", &format!("{suggested_ms:+.2}")),
                            ("confidence", &confidence_pct.to_string()),
                        ],
                    ),
                ),
                labeled(
                    "SyncRowLabelManual",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueMs",
                        &[("ms", &format!("{manual_q_ms:+.2}"))],
                    ),
                ),
                labeled(
                    "SyncRowLabelAdjust",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithAction",
                        &[
                            ("ms", &format!("{apply_ms:+.0}")),
                            ("action", &sync_action_label_short(apply_ms)),
                        ],
                    ),
                ),
            ]
        }
        NullOrDieOverlayPhase::Failed => {
            let err: Arc<str> = overlay
                .error_text
                .as_deref()
                .map(Arc::from)
                .unwrap_or_else(|| tr("SelectMusic", "UnknownSyncError"));
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    SyncStatusLine::Plain(err),
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(err)]
            }
        }
        NullOrDieOverlayPhase::AnalysisUnavailable => {
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(tr(
                    "SelectMusic",
                    "SyncAnalysisUnavailable",
                ))]
            }
        }
    }
}

#[inline(always)]
fn sync_confidence_percent(confidence: Option<f64>) -> u32 {
    (confidence.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32
}

fn sync_low_confidence_warning(confidence: Option<f64>, threshold: f64) -> Option<String> {
    let confidence = confidence?;
    if confidence >= threshold {
        return None;
    }
    let confidence_pct = sync_confidence_percent(Some(confidence));
    let threshold_pct = (threshold.clamp(0.0, 1.0) * 100.0).round() as u32;
    Some(
        tr_fmt(
            "SelectMusic",
            "SyncLowConfidenceWarning",
            &[
                ("confidence_pct", &confidence_pct.to_string()),
                ("threshold_pct", &threshold_pct.to_string()),
            ],
        )
        .to_string(),
    )
}

fn sync_graph_label(overlay: &NullOrDieOverlayData) -> Arc<str> {
    if overlay.graph_mode == SyncGraphMode::PostKernelFingerprint
        && (overlay.post_rows == 0
            || overlay.post_kernel.len() != overlay.post_rows.saturating_mul(overlay.cols))
    {
        tr("SelectMusic", "PostKernelBuilding")
    } else {
        Arc::from(overlay.graph_mode.label())
    }
}

#[inline(always)]
fn manual_sync_has_change(overlay: &ManualSyncOverlayData) -> bool {
    sync_quantized_offset(overlay.delta_seconds).abs() >= 0.000_1
}

fn sync_direction(delta: f32) -> &'static str {
    if delta > 0.0 { "earlier" } else { "later" }
}

fn sync_overlay_title(overlay: &ManualSyncOverlayData) -> std::sync::Arc<str> {
    match overlay.target {
        ManualSyncTarget::Pack { .. } => tr("SelectMusic", "ManualSyncPackTitle"),
    }
}

fn sync_overlay_subtitle(overlay: &ManualSyncOverlayData) -> String {
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => tr_fmt(
            "SelectMusic",
            "ManualSyncPackSubtitle",
            &[
                ("pack", pack_name),
                ("count", &unique_sync_paths(simfile_paths).len().to_string()),
            ],
        )
        .to_string(),
    }
}

fn sync_overlay_change_line(overlay: &ManualSyncOverlayData) -> Option<String> {
    let delta = sync_quantized_offset(overlay.delta_seconds);
    if delta.abs() < 0.000_1 {
        return None;
    }
    let direction = sync_direction(delta);
    match &overlay.target {
        ManualSyncTarget::Pack { .. } => Some(format!(
            "Pack offsets move by {delta:+.3} (notes {direction})"
        )),
    }
}

fn sync_overlay_prompt_text(overlay: &ManualSyncOverlayData) -> String {
    let Some(change_line) = sync_overlay_change_line(overlay) else {
        return tr("SelectMusic", "ManualSyncNoChange").to_string();
    };

    let mut prompt = String::with_capacity(256);
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => {
            prompt.push_str(&tr_fmt(
                "SelectMusic",
                "ManualSyncPackFilesLine",
                &[("count", &unique_sync_paths(simfile_paths).len().to_string())],
            ));
            prompt.push('\n');
            prompt.push_str(pack_name);
            prompt.push_str(":\n\n");
        }
    }
    prompt.push_str(&change_line);
    prompt.push_str("\n\n");
    prompt.push_str(&tr("SelectMusic", "SyncSaveQuestion"));
    prompt.push('\n');
    prompt.push_str(&tr("SelectMusic", "SyncDiscardWarning"));
    prompt
}

fn unique_sync_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut unique = Vec::with_capacity(paths.len());
    for path in paths {
        if !unique.iter().any(|known| known == path) {
            unique.push(path.clone());
        }
    }
    unique
}

fn selected_pack_sync_paths(state: &State, target_pack_key: &str) -> Vec<PathBuf> {
    let mut current_pack_key: Option<&str> = None;
    let mut paths = Vec::new();
    for entry in state.group_entries.iter() {
        match entry {
            MusicWheelEntry::PackHeader {
                name,
                pack_key: entry_pack_key,
                ..
            } => {
                current_pack_key = Some(entry_pack_key.as_deref().unwrap_or_else(|| name.as_ref()));
            }
            MusicWheelEntry::Song(song) if current_pack_key == Some(target_pack_key) => {
                paths.push(song.simfile_path.clone());
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    unique_sync_paths(&paths)
}

fn prepare_sync_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
}

fn sync_overlay_apply_beat(
    overlay: &mut NullOrDieOverlayData,
    beat_seq: usize,
    row: Vec<f64>,
    freq_delta: Option<Vec<f64>>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    if let Some(freq_delta) = freq_delta
        && overlay.phase == NullOrDieOverlayPhase::Running
        && overlay.cols > 0
        && overlay.freq_rows > 0
        && freq_delta.len() == overlay.freq_rows.saturating_mul(overlay.cols)
    {
        if overlay.freq_domain.len() != freq_delta.len() {
            overlay.freq_domain.resize(freq_delta.len(), 0.0);
        }
        for (sum, value) in overlay.freq_domain.iter_mut().zip(freq_delta) {
            *sum += value;
        }
        refresh.heat();
    }

    if overlay.phase != NullOrDieOverlayPhase::Running
        || overlay.kernel_target != crate::SimplyLoveSyncKernelTarget::Digest
        || overlay.cols == 0
        || row.len() != overlay.cols
    {
        return;
    }

    overlay.beats_processed = overlay.beats_processed.max(beat_seq + 1);
    overlay.digest_rows = overlay.beats_processed;
    overlay.beat_digest.extend_from_slice(row.as_slice());
    for (sum, value) in overlay.digest_col_sums.iter_mut().zip(row.iter().copied()) {
        *sum += value;
    }
    overlay.convolution =
        sync_convolution_from_digest_sums(&overlay.digest_col_sums, overlay.kernel_type);
    overlay.preview_bias_ms = sync_peak_bias_ms(
        &overlay.convolution,
        &overlay.times_ms,
        overlay.edge_discard,
    );
    refresh.meshes();
}

fn sync_overlay_apply_event(
    overlay: &mut NullOrDieOverlayData,
    event: crate::SimplyLoveSyncStreamEvent,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match event {
        crate::SimplyLoveSyncStreamEvent::Init {
            cols,
            freq_rows,
            planned_beats,
            kernel_target,
            kernel,
            times_ms,
        } => {
            overlay.cols = cols;
            overlay.freq_rows = freq_rows;
            overlay.total_beats = planned_beats;
            overlay.digest_rows = 0;
            overlay.times_ms = times_ms;
            overlay.freq_domain.clear();
            overlay.beat_digest.clear();
            overlay.kernel_target = kernel_target;
            overlay.kernel_type = kernel;
            overlay.digest_col_sums = vec![0.0; cols];
            overlay.post_rows = 0;
            overlay.post_kernel.clear();
            overlay.convolution.clear();
            overlay.curve_mesh = None;
            overlay.beats_processed = 0;
            overlay.preview_bias_ms = None;
        }
        crate::SimplyLoveSyncStreamEvent::Beat {
            beat_seq,
            digest_row,
            freq_delta,
        } => sync_overlay_apply_beat(overlay, beat_seq, digest_row, freq_delta, refresh),
        crate::SimplyLoveSyncStreamEvent::Convolution {
            rows,
            post_kernel,
            convolution,
            edge_discard,
        } => {
            overlay.post_rows = rows;
            overlay.post_kernel = post_kernel;
            overlay.convolution = convolution;
            overlay.edge_discard = edge_discard;
            overlay.preview_bias_ms = sync_peak_bias_ms(
                &overlay.convolution,
                &overlay.times_ms,
                overlay.edge_discard,
            );
            refresh.meshes();
        }
        crate::SimplyLoveSyncStreamEvent::Done(estimate) => {
            overlay.final_bias_ms = Some(estimate.bias_ms);
            overlay.final_confidence = Some(estimate.confidence);
        }
    }
}

fn sync_overlay_apply_result(
    overlay: &mut NullOrDieOverlayData,
    result: Result<crate::SimplyLoveSyncSongResult, String>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match result {
        Ok(result) => {
            overlay.result_cached = result.cached;
            if overlay.times_ms.is_empty() {
                overlay.times_ms.clone_from(&result.plot.times_ms);
                overlay.cols = result.plot.cols;
            }
            overlay.freq_rows = result.plot.freq_rows;
            overlay.freq_domain.clone_from(&result.plot.freq_domain);
            overlay.total_beats = overlay.total_beats.max(result.plot.digest_rows);
            overlay.beats_processed = overlay.beats_processed.max(result.plot.digest_rows);
            if overlay.beat_digest.len() != result.plot.beat_digest.len() {
                overlay.beat_digest.clone_from(&result.plot.beat_digest);
            }
            overlay.digest_rows = result.plot.digest_rows;
            overlay.post_rows = result.plot.post_rows;
            overlay.post_kernel.clone_from(&result.plot.post_kernel);
            if overlay.convolution.is_empty() {
                overlay.convolution.clone_from(&result.plot.convolution);
                overlay.edge_discard = result.plot.edge_discard;
            }
            overlay.final_bias_ms = Some(result.estimate.bias_ms);
            overlay.final_confidence = Some(result.estimate.confidence);
            if overlay.preview_bias_ms.is_none() {
                overlay.preview_bias_ms = sync_peak_bias_ms(
                    &overlay.convolution,
                    &overlay.times_ms,
                    overlay.edge_discard,
                );
            }
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Ready);
            refresh.meshes();
        }
        Err(err) => {
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
            overlay.error_text = Some(err);
        }
    }
}

fn apply_song_sync_events(
    overlay: &mut NullOrDieOverlayData,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    let has_events = !events.is_empty();
    let mut refresh = NullOrDieOverlayRefresh::default();
    for event in events.drain(..) {
        match event {
            crate::SimplyLoveSyncEvent::SongStream(event) => {
                sync_overlay_apply_event(overlay, event, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::SongFinished(result) => {
                sync_overlay_apply_result(overlay, result, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::RowStarted { .. }
            | crate::SimplyLoveSyncEvent::RowInit { .. }
            | crate::SimplyLoveSyncEvent::RowBeat { .. }
            | crate::SimplyLoveSyncEvent::RowCached { .. }
            | crate::SimplyLoveSyncEvent::RowFinished { .. }
            | crate::SimplyLoveSyncEvent::BatchSaveFinished { .. }
            | crate::SimplyLoveSyncEvent::Finished => {}
            crate::SimplyLoveSyncEvent::Disconnected => {
                if overlay.phase == NullOrDieOverlayPhase::Running {
                    set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
                    overlay.error_text =
                        Some(tr("SelectMusic", "SyncWorkerDisconnected").to_string());
                }
            }
        }
    }
    refresh.flush(overlay);
    if has_events {
        overlay.invalidate_presentation();
    }
}

pub fn apply_sync_analysis_events(
    state: &mut State,
    owner: crate::SimplyLoveSyncOwner,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    match owner {
        crate::SimplyLoveSyncOwner::SelectMusicSong => {
            if let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay {
                apply_song_sync_events(overlay, events);
            } else {
                events.clear();
            }
        }
        crate::SimplyLoveSyncOwner::SelectMusicPack => {
            for event in events.drain(..) {
                crate::screens::pack_sync::apply_event(&mut state.pack_sync_overlay, event);
            }
        }
        crate::SimplyLoveSyncOwner::OptionsPack
        | crate::SimplyLoveSyncOwner::ContentBrowserPack => {
            events.clear();
        }
    }
}

fn show_sync_song_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let song = song.clone();
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = selected_steps_index_for_sync(state);
    let chart_ix = selected_chart_ix_for_sync(song.as_ref(), target_chart_type, steps_index);
    let chart = chart_ix.and_then(|ix| song.charts.get(ix));
    let chart_label = chart.map(sync_chart_label).unwrap_or_default();

    prepare_sync_overlay(state);

    let graph_mode = state.sync_graph_mode;
    let graph_orientation = state.sync_graph_orientation;
    let graph_origin = state.sync_graph_origin;
    let confidence_threshold = f64::from(state.sync_confidence_percent) / 100.0;

    let simfile_path = song.simfile_path.clone();
    let song_title = song.display_full_title(false);

    let phase = if let (Some(chart_ix), Some(_)) = (chart_ix, chart) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::StartAnalysis {
                owner: crate::SimplyLoveSyncOwner::SelectMusicSong,
                targets: vec![crate::SimplyLoveSyncTarget {
                    song: song.clone(),
                    chart_ix,
                }],
                emit_freq_delta: matches!(graph_mode, SyncGraphMode::Frequency),
            },
        );
        NullOrDieOverlayPhase::Running
    } else {
        NullOrDieOverlayPhase::AnalysisUnavailable
    };

    state.sync_overlay = SyncOverlayState::NullOrDie(Box::new(NullOrDieOverlayData {
        simfile_path,
        song_title,
        chart_label,
        kernel_target: crate::SimplyLoveSyncKernelTarget::Digest,
        kernel_type: crate::SimplyLoveSyncKernel::Rising,
        graph_mode,
        graph_orientation,
        graph_origin,
        confidence_threshold,
        cols: 0,
        freq_rows: 0,
        total_beats: 0,
        digest_rows: 0,
        times_ms: Vec::new(),
        freq_domain: Vec::new(),
        beat_digest: Vec::new(),
        digest_col_sums: Vec::new(),
        post_rows: 0,
        post_kernel: Vec::new(),
        convolution: Vec::new(),
        curve_mesh: None,
        edge_discard: 2,
        beats_processed: 0,
        preview_bias_ms: None,
        final_bias_ms: None,
        final_confidence: None,
        result_cached: false,
        phase,
        phase_changed_at: Instant::now(),
        error_text: None,
        manual_delta_seconds: 0.0,
        nav_held_dir: None,
        nav_held_since: None,
        nav_last_tick_at: None,
        nav_last_sfx_at: None,
        confirm_selection: None,
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }));
}

fn show_sync_pack_overlay(state: &mut State) {
    let Some(MusicWheelEntry::PackHeader { name, pack_key, .. }) =
        state.entries.get(state.selected_index)
    else {
        return;
    };
    let pack_name = name.to_string();
    let pack_key = pack_key.as_deref().unwrap_or_else(|| name.as_ref());
    let simfile_paths = selected_pack_sync_paths(state, pack_key);
    if simfile_paths.is_empty() {
        return;
    }
    prepare_sync_overlay(state);
    state.sync_overlay = SyncOverlayState::Manual(ManualSyncOverlayData {
        target: ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        },
        delta_seconds: 0.0,
        yes_selected: true,
    });
}

fn sync_overlay_apply_action(overlay: &ManualSyncOverlayData) -> Option<ThemeEffect> {
    if !overlay.yes_selected || !manual_sync_has_change(overlay) {
        return None;
    }
    let delta_seconds = sync_quantized_offset(overlay.delta_seconds);
    match &overlay.target {
        ManualSyncTarget::Pack { simfile_paths, .. } => {
            let changes = unique_sync_paths(simfile_paths)
                .into_iter()
                .map(|simfile_path| SongOffsetSyncChange {
                    simfile_path,
                    delta_seconds,
                })
                .collect::<Vec<_>>();
            (!changes.is_empty()).then_some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Sync(
                    crate::SimplyLoveSyncRequest::ApplySongOffsetBatch {
                        owner: crate::SimplyLoveSyncOwner::SelectMusicPack,
                        changes,
                    },
                ),
            ))
        }
    }
}

fn handle_manual_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }

    let mut close_overlay = false;
    let mut apply_action = None;
    let mut play_change = false;
    let mut play_start = false;

    {
        let SyncOverlayState::Manual(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                overlay.delta_seconds += SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                overlay.delta_seconds -= SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up => {
                if !overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = true;
                    play_change = true;
                }
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down => {
                if overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = false;
                    play_change = true;
                }
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                apply_action = sync_overlay_apply_action(overlay);
                close_overlay = true;
                play_start = true;
            }
            VirtualAction::p1_back
            | VirtualAction::p2_back
            | VirtualAction::p1_select
            | VirtualAction::p2_select => {
                close_overlay = true;
                play_start = true;
            }
            _ => {}
        }
    }

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    apply_action.unwrap_or(ThemeEffect::None)
}

fn handle_null_or_die_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    let mut close_overlay = false;
    let mut apply_sync: Option<(PathBuf, f32)> = None;
    let mut play_change = false;
    let mut play_start = false;
    let mut play_unjoin = false;

    {
        let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };

        if !ev.pressed {
            match ev.action {
                VirtualAction::p1_left
                | VirtualAction::p1_menu_left
                | VirtualAction::p2_left
                | VirtualAction::p2_menu_left => {
                    if overlay.nav_held_dir == Some(1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                VirtualAction::p1_right
                | VirtualAction::p1_menu_right
                | VirtualAction::p2_right
                | VirtualAction::p2_menu_right => {
                    if overlay.nav_held_dir == Some(-1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                _ => {}
            }
        } else {
            match overlay.phase {
                NullOrDieOverlayPhase::Running => match ev.action {
                    VirtualAction::p1_start
                    | VirtualAction::p2_start
                    | VirtualAction::p1_back
                    | VirtualAction::p2_back
                    | VirtualAction::p1_select
                    | VirtualAction::p2_select => {
                        close_overlay = true;
                        play_start = true;
                    }
                    _ => {}
                },
                NullOrDieOverlayPhase::Ready
                | NullOrDieOverlayPhase::Failed
                | NullOrDieOverlayPhase::AnalysisUnavailable => match overlay.confirm_selection {
                    Some(selected) => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            let next = selected.step(-1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            let next = selected.step(1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => match selected {
                            ConfirmAction::Confirm => {
                                if combined_sync_has_change(overlay) {
                                    // Movement accumulated at 0.01 ms
                                    // granularity for fine-grained feel, but
                                    // commit to the simfile in clean whole-ms
                                    // increments — sub-ms precision is below
                                    // the audible threshold and below typical
                                    // frame timing, so the rounded value is
                                    // what the player actually experiences.
                                    let delta_seconds =
                                        sync_round_to_ms(combined_sync_quantized_delta(overlay));
                                    if delta_seconds.is_finite() && delta_seconds.abs() >= 0.000_5 {
                                        apply_sync =
                                            Some((overlay.simfile_path.clone(), delta_seconds));
                                    }
                                }
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_start = true;
                            }
                            ConfirmAction::Edit => {
                                exit_confirm_mode(overlay);
                                play_start = true;
                            }
                            ConfirmAction::Discard => {
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_unjoin = true;
                            }
                        },
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            // BACK in Confirm mode now cancels the entire
                            // overlay (matching the on-screen "BACK: CANCEL"
                            // hint) — discarding any pending manual nudge
                            // without applying it.
                            exit_confirm_mode(overlay);
                            close_overlay = true;
                            play_unjoin = true;
                        }
                        _ => {}
                    },
                    None => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            apply_sync_song_manual_nudge(overlay, SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, 1);
                            play_change = true;
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            apply_sync_song_manual_nudge(overlay, -SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, -1);
                            play_change = true;
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => {
                            // Always enter Confirm mode on SELECT/START so the
                            // user reaches a consistent review surface
                            // regardless of whether they nudged the offset.
                            // The Confirm button's apply path re-validates
                            // the delta and is a safe no-op when there is
                            // nothing to apply.
                            enter_confirm_mode(overlay);
                            play_start = true;
                        }
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            close_overlay = true;
                            play_start = true;
                        }
                        _ => {}
                    },
                },
            }
        }
    }

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if play_unjoin {
        queue_sfx(state, "assets/sounds/unjoin.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    if let Some((simfile_path, delta_seconds)) = apply_sync {
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
            crate::SimplyLoveSyncRequest::ApplySongOffset {
                simfile_path,
                delta_seconds,
            },
        ));
    }
    ThemeEffect::None
}

fn handle_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match &state.sync_overlay {
        SyncOverlayState::Hidden => ThemeEffect::None,
        SyncOverlayState::Manual(_) => handle_manual_sync_overlay_input(state, ev),
        SyncOverlayState::NullOrDie(_) => handle_null_or_die_overlay_input(state, ev),
    }
}

fn switch_single_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);

    let new_style = match (state.session.play_style.is_pump(), new_style.is_double()) {
        (true, true) => profile_data::PlayStyle::PumpDouble,
        (true, false) => profile_data::PlayStyle::PumpSingle,
        (false, true) => profile_data::PlayStyle::Double,
        (false, false) => profile_data::PlayStyle::Single,
    };

    let p1_joined = state.session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = state.session.side_joined(profile_data::PlayerSide::P2);
    let side = match (p1_joined, p2_joined) {
        (true, false) => profile_data::PlayerSide::P1,
        (false, true) => profile_data::PlayerSide::P2,
        _ => state.session.player_side,
    };
    let joined = match side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    set_session(state, new_style, side, joined);
    finish_style_switch(state);
}

/// Simply Love's SortMenu ChangeStyle between the styles both joined players
/// share; `new_style` names the dance style and follows the current game.
fn switch_two_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);
    let new_style = match (state.session.play_style.is_pump(), new_style) {
        (false, style) => style,
        (true, profile_data::PlayStyle::Routine) => profile_data::PlayStyle::PumpRoutine,
        (true, profile_data::PlayStyle::Couple) => profile_data::PlayStyle::PumpCouple,
        (true, _) => profile_data::PlayStyle::PumpVersus,
    };
    let side = state.session.player_side;
    set_session(state, new_style, side, [true, true]);
    finish_style_switch(state);
}

fn finish_style_switch(state: &mut State) {
    refresh_after_style_switch(state);
    // The style switch remaps which profile each pad uses, so re-resolve both
    // pads (the controller recomputes each pad's active marker). The refresh
    // rebuilt `state`, but the markers are mirrored from the app controller each
    // frame, so they aren't lost.
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 0 });
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 1 });
    state.selection_animation_timer = 0.0;
    state.scorebox_cycle_clocks = Default::default();
    state.scorebox_fetch_phase = Default::default();
    deadlib_present::runtime::clear_all();
}

fn handle_leaderboard_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_leaderboard_input(&mut state.leaderboard, ev) {
        select_music_menu::LeaderboardInputOutcome::ChangedPane => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::None => {}
    }

    ThemeEffect::None
}

fn handle_downloads_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let total = state.downloads.len();
    match select_music_menu::handle_downloads_input(&mut state.downloads_overlay, ev, total) {
        select_music_menu::DownloadsInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::DownloadsInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::DownloadsInputOutcome::None => {}
    }

    ThemeEffect::None
}

fn handle_downloads_overlay_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
    if !downloads_overlay_visible(state) {
        return false;
    }
    let Some(key) = key else {
        return false;
    };
    if key.code != KeyCode::F5 {
        return false;
    }
    if key.pressed
        && !key.repeat
        && state
            .downloads
            .iter()
            .any(|download| download.complete && download.error_message.is_some())
    {
        queue_sfx(state, "assets/sounds/start.ogg");
        queue_online(state, crate::SimplyLoveOnlineRequest::RetryUnlockDownloads);
    }
    true
}

fn handle_srpg_shop_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }
    let dir = overlay_ud_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }
    let outcome = select_music_menu::handle_srpg_shop_input(
        &mut state.srpg_shop_overlay,
        ev,
        &state.srpg_shop_snapshot,
    );
    match outcome {
        select_music_menu::SrpgShopInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
        select_music_menu::SrpgShopInputOutcome::Closed => {
            state.srpg_tab_held = false;
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::SrpgShopInputOutcome::Refresh(side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
            );
        }
        select_music_menu::SrpgShopInputOutcome::Download { shop_id, name, url } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock { shop_id, name, url },
            );
        }
        select_music_menu::SrpgShopInputOutcome::DownloadAll { shop_id, downloads } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            for download in downloads {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock {
                        shop_id,
                        name: download.name,
                        url: download.url,
                    },
                );
            }
        }
        select_music_menu::SrpgShopInputOutcome::Purchase {
            shop_id,
            item_id,
            type_id,
        } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::PurchaseSrpgShopItem {
                    shop_id,
                    item_id,
                    type_id,
                },
            );
        }
        select_music_menu::SrpgShopInputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
    }
    ThemeEffect::None
}

fn handle_replay_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_replay_input(&mut state.replay_overlay, ev) {
        select_music_menu::ReplayInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::StartGameplay(payload) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::StartReplay(payload))
        }
        select_music_menu::ReplayInputOutcome::None => ThemeEffect::None,
    }
}

fn handle_profile_switch_overlay_input(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    append_pending_runtime(state, ThemeEffect::None, effects);
    let Some(overlay) = &mut state.profile_switch_overlay else {
        return ThemeEffect::None;
    };
    let outcome = profile_boxes::handle_input(overlay, ev, effects);
    match outcome {
        profile_boxes::InputOutcome::Selected => {
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
        }
        profile_boxes::InputOutcome::Cancelled(_) => {
            let was_late_join = state.profile_switch_overlay_is_late_join;
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
            if was_late_join {
                // Cancelled mid-set join: revert to the single-player session
                // state so the late-joiner is fully unjoined again. No menu
                // to restore — the overlay was opened directly from a Start
                // press, not from the quick menu.
                cancel_late_join_session(state);
                queue_sfx(state, "assets/sounds/unjoin.ogg");
            } else {
                restore_select_music_menu_after_profile_overlay(state);
            }
        }
        profile_boxes::InputOutcome::Continue => {}
    }
    ThemeEffect::None
}

/// Revert the session to single-player after a late-join was cancelled from
/// the profile-switch overlay. Mirrors the inverse of `try_handle_late_join`.
fn cancel_late_join_session(state: &mut State) {
    let staying_side = state.session.player_side;
    let joined = match staying_side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    let style = if state.session.play_style.is_pump() {
        profile_data::PlayStyle::PumpSingle
    } else {
        profile_data::PlayStyle::Single
    };
    set_session(state, style, staying_side, joined);
}

fn handle_test_input_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    test_input::apply_virtual_input(&mut state.test_input_overlay, ev);
    let close_side = match ev.action {
        VirtualAction::p1_start | VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_start | VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
        _ => None,
    };
    if ev.pressed && close_side.is_some_and(|side| state.session.side_joined(side)) {
        hide_test_input_overlay(state);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    ThemeEffect::None
}

fn handle_pad_config_overlay_input(state: &mut State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    // Start drills into Advanced and Back steps back out of it, all handled
    // inside pad_config. Only a Back at the top (simple) level closes the
    // overlay, and only from a joined side.
    match pad_config::apply_edit(&mut state.pad_config_overlay, ev, fine) {
        pad_config::EditResult::ExitToParent => {
            let close_side = match ev.action {
                VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
                VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
                _ => None,
            };
            if close_side.is_some_and(|side| state.session.side_joined(side)) {
                hide_pad_config_overlay(state);
                queue_sfx(state, "assets/sounds/start.ogg");
            }
        }
        pad_config::EditResult::SaveRequested => perform_pad_profile_save(state),
        pad_config::EditResult::ApplyProfile => perform_pad_profile_apply(state),
        pad_config::EditResult::SetDefaultProfile => perform_pad_profile_set_default(state),
        pad_config::EditResult::Handled => {
            // Select opens the Profiles management list. begin_profiles self-gates
            // on `save_available` (set by the app: in-session SMX pad).
            if ev.pressed
                && matches!(
                    ev.action,
                    VirtualAction::p1_select | VirtualAction::p2_select
                )
            {
                pad_config::begin_profiles(&mut state.pad_config_overlay);
            }
        }
    }
    ThemeEffect::None
}

/// Request a recalled preset/saved config for the connected SMX pad on a side.
/// Shell reports successful hardware writes through `smx_pad_profile_events`.
fn request_pad_profile_recall(state: &mut State, p2: bool, preset: bool, name: &str) -> bool {
    // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2 per the
    // pad→player assignment): P1 -> slot 0, P2 -> slot 1.
    let slot = usize::from(p2);
    if !state.smx_pads[slot].connected {
        return false;
    }
    let request = if preset {
        crate::SimplyLoveHardwareRequest::ApplySmxPadPreset {
            pad: slot,
            name: name.to_owned(),
        }
    } else {
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig {
            pad: slot,
            name: name.to_owned(),
        }
    };
    queue_hardware(state, request);
    true
}

/// Pure decision behind [`refresh_sibling_pad_list`]: given the edited `slot`
/// and the sibling slot's presence, return the intent to queue for the sibling
/// — or `None` when the sibling isn't present. Kept free of the global
/// SMX/session reads so it can be unit-tested.
fn sibling_refresh_intent(
    slot: usize,
    sibling_connected: bool,
    reresolve: bool,
) -> Option<PadConfigIntent> {
    if slot >= 2 || !sibling_connected {
        return None;
    }
    let other = 1 - slot;
    Some(if reresolve {
        PadConfigIntent::Invalidate { pad: other }
    } else {
        PadConfigIntent::RefreshList { pad: other }
    })
}

/// After a management edit to the machine's `padconfig.ini`, queue a refresh
/// for the *other* pad slot — the store is machine-global, so every edit is
/// visible to both pads. The config list is cached per pad slot, so without
/// this a config added/renamed/deleted via one pad stays invisible in the
/// sibling pad's list until something else invalidates it. `reresolve` picks
/// the stronger `Invalidate` (re-resolve + rebuild) for edits that can change
/// what the sibling should apply (delete); otherwise a list-only
/// `RefreshList`.
fn refresh_sibling_pad_list(state: &mut State, slot: usize, reresolve: bool) {
    let connected = slot < 2 && state.smx_pads[1 - slot].connected;
    if let Some(intent) = sibling_refresh_intent(slot, connected, reresolve) {
        state.pad_config_intents.push(intent);
    }
}

/// Handle a confirmed save box: rename an existing config, or capture the
/// cursor pad's live tuning as a new named config in the machine-global store.
/// SMX pads only.
fn perform_pad_profile_save(state: &mut State) {
    let Some(draft) = pad_config::take_save(&mut state.pad_config_overlay) else {
        return;
    };
    let name = draft.name.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let Some(device) = pad_config::selected_device(&state.pad_config_overlay) else {
        return;
    };
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return;
    }
    let slot = device.index;
    let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
        return;
    };
    // Rename: just relabel the existing config (and honor the default toggle,
    // scoped to the pad being edited).
    if let Some(old) = draft.rename_of {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::RenameSmxPadConfig {
                serial,
                old_name: old.clone(),
                new_name: name.clone(),
                set_default: draft.set_default,
            },
        );
        let pad = slot;
        if draft.set_default {
            // New default → re-resolve (applies it) and rebuild the list.
            state
                .pad_config_intents
                .push(PadConfigIntent::Invalidate { pad });
        } else {
            // Name changed but the applied config didn't → rebuild the list only.
            state
                .pad_config_intents
                .push(PadConfigIntent::RefreshList { pad });
            // If the renamed config was the active one, keep the marker following
            // it (checked against the mirror; the override updates the controller).
            if state.smx_applied[pad]
                .as_ref()
                .is_some_and(|a| !a.preset && a.name == old)
            {
                state.pad_config_intents.push(PadConfigIntent::Override {
                    pad,
                    applied: AppliedPadConfig {
                        preset: false,
                        name,
                    },
                });
            }
        }
        // The rename changed a name the sibling pad also lists; refresh its
        // cached copy so it doesn't show the stale name.
        refresh_sibling_pad_list(state, slot, false);
        queue_sfx(state, "assets/sounds/start.ogg");
        return;
    }
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: draft.set_default,
            overwrite: false,
        },
    );
}

/// Resolve the profiles-list cursor to `(config_name, smx_slot)` for the
/// management actions. `None` unless the cursor pad is an in-session SMX pad
/// and the cursor is on a saved config (not "save new").
fn pad_overlay_profile_target(state: &State) -> Option<(String, usize)> {
    let device = pad_config::selected_device(&state.pad_config_overlay)?;
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return None;
    }
    let name = pad_config::selected_profile_name(&state.pad_config_overlay)?;
    Some((name, device.index))
}

fn perform_pad_profile_apply(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig { pad: slot, name },
    );
}

/// Overwrite the cursor config with the pad's current live tuning, keeping its
/// name / default / serial. Lets the user re-capture into an existing profile
/// without retyping the name.
fn perform_pad_profile_overwrite(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: false,
            overwrite: true,
        },
    );
}

fn perform_pad_profile_set_default(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        // Default is per pad: make this config the default for the cursor pad.
        let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
            return;
        };
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::SetSmxPadConfigDefault { serial, name },
        );
        // A default change doesn't move the resolve signature, so ask the
        // controller to re-resolve (applies the new default + refreshes marker).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

fn perform_pad_profile_delete(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::DeleteSmxPadConfig { name },
        );
        // It may have been this pad's active/default config; re-resolve so the
        // controller falls back (and the marker updates).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        // The delete removes the config for every pad; the sibling re-resolves
        // too in case it was that pad's default.
        refresh_sibling_pad_list(state, slot, true);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

fn handle_select_music_menu_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let dir = overlay_nav_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }

    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return ThemeEffect::None;
    };

    let outcome = select_music_menu::handle_input(menu_state, ev);
    match outcome {
        select_music_menu::InputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::Moved => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ToggleCategory(toggled_cat) => {
            let lists = build_select_music_menu(state);
            if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
                menu_state.rebuild_entries(lists);
                let toggled_idx = menu_state
                    .cached_entries
                    .iter()
                    .position(|entry| {
                        matches!(
                            entry,
                            select_music_menu::Entry::CategoryHeader { category, .. }
                                if *category == toggled_cat
                        )
                    })
                    .unwrap_or(0);
                menu_state.selected_index = toggled_idx;
                menu_state.prev_selected_index = toggled_idx;
                menu_state.last_move_dir = 0;
                menu_state.focus_anim_elapsed = select_music_menu::FOCUS_TWEEN_SECONDS;
            }
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ActivateAction(action, side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            dispatch_menu_action(state, action, side)
        }
        select_music_menu::InputOutcome::Close => {
            queue_sfx(state, "assets/sounds/start.ogg");
            hide_select_music_menu(state);
            ThemeEffect::None
        }
    }
}

fn dispatch_menu_action(
    state: &mut State,
    action: select_music_menu::Action,
    side: profile_data::PlayerSide,
) -> ThemeEffect {
    match action {
        select_music_menu::Action::BackToMain => {
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortBySeries => apply_menu_sort(state, WheelSortMode::Series),
        select_music_menu::Action::SortByGroup => apply_menu_sort(state, WheelSortMode::Group),
        select_music_menu::Action::SortByTitle => apply_menu_sort(state, WheelSortMode::Title),
        select_music_menu::Action::SortByArtist => apply_menu_sort(state, WheelSortMode::Artist),
        select_music_menu::Action::SortByBpm => apply_menu_sort(state, WheelSortMode::Bpm),
        select_music_menu::Action::SortByLength => apply_menu_sort(state, WheelSortMode::Length),
        select_music_menu::Action::SortByMeter => apply_menu_sort(state, WheelSortMode::Meter),
        select_music_menu::Action::SortByPopularity => {
            apply_menu_sort(state, WheelSortMode::Popularity)
        }
        select_music_menu::Action::SortByRecent => apply_menu_sort(state, WheelSortMode::Recent),
        select_music_menu::Action::SortByGenre => apply_menu_sort(state, WheelSortMode::Genre),
        select_music_menu::Action::SortByTopGrades => {
            apply_menu_sort(state, WheelSortMode::TopGrades)
        }
        select_music_menu::Action::SortByPopularityP1 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByPopularityP2 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP1 => {
            apply_wheel_sort(state, WheelSortMode::RecentP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP2 => {
            apply_wheel_sort(state, WheelSortMode::RecentP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP1 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP2 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayNextRequest => {
            // Nothing playable: stay in the menu, whose label says why.
            if requests::play_next(state) {
                hide_select_music_menu(state);
            }
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleRequests => {
            // The menu relabels when the server's answer comes back.
            if let Some(open) = requests::toggled_open(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::SetOpen { open },
                    ),
                );
            }
            ThemeEffect::None
        }
        select_music_menu::Action::CancelRequest => {
            if let Some(id) = requests::cancel_highlighted(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::Remove { id },
                    ),
                );
            }
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::RequestlineStatus => ThemeEffect::None,
        select_music_menu::Action::SortByPlaylist(id) => {
            state.active_playlist_id = Some(id);
            apply_wheel_sort(state, WheelSortMode::Playlist);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleFavorite => {
            toggle_favorite_for_selected_entry(state, side);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByFavorites => {
            apply_wheel_sort(state, WheelSortMode::Favorites(side));
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToSingle => {
            switch_single_player_style(state, profile_data::PlayStyle::Single);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToDouble => {
            switch_single_player_style(state, profile_data::PlayStyle::Double);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToVersus => {
            switch_two_player_style(state, profile_data::PlayStyle::Versus);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToRoutine => {
            switch_two_player_style(state, profile_data::PlayStyle::Routine);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToCouple => {
            switch_two_player_style(state, profile_data::PlayStyle::Couple);
            ThemeEffect::None
        }
        select_music_menu::Action::HardTechArena => {
            hide_select_music_menu(state);
            state.hard_tech_arena_requested = true;
            ThemeEffect::None
        }
        select_music_menu::Action::TestInput => {
            hide_select_music_menu(state);
            show_test_input_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ConfigurePads => {
            hide_select_music_menu(state);
            show_pad_config_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ApplyPadProfile {
            p2, preset, name, ..
        } => {
            hide_select_music_menu(state);
            let _ = request_pad_profile_recall(state, p2, preset, &name);
            ThemeEffect::None
        }
        select_music_menu::Action::SongSearch => {
            hide_select_music_menu(state);
            open_song_search(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchProfile => {
            show_profile_switch_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ReloadSongsCourses => {
            hide_select_music_menu(state);
            start_reload_songs_and_courses(state)
        }
        select_music_menu::Action::ShowLobbies => {
            hide_select_music_menu(state);
            show_lobby_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ViewDownloads => {
            hide_select_music_menu(state);
            show_downloads_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SrpgShop => {
            hide_select_music_menu(state);
            show_srpg_shop_overlay(state, side);
            ThemeEffect::None
        }
        select_music_menu::Action::NullOrDiePack => {
            hide_select_music_menu(state);
            pack_sync::show_from_selected(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncSong => {
            hide_select_music_menu(state);
            show_sync_song_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncPack => {
            hide_select_music_menu(state);
            show_sync_pack_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayReplay => {
            hide_select_music_menu(state);
            show_replay_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PracticeMode => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(Screen::Practice)
        }
        select_music_menu::Action::ShowLeaderboard => {
            hide_select_music_menu(state);
            show_leaderboard_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ShowSetSummary => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(crate::screens::Screen::EvaluationSummary)
        }
    }
}

fn apply_menu_sort(state: &mut State, sort: WheelSortMode) -> ThemeEffect {
    apply_wheel_sort(state, sort);
    hide_select_music_menu(state);
    if !state.policy.interaction.remember_last_sort {
        return ThemeEffect::None;
    }
    let Some(sort) = saved_sort(sort) else {
        return ThemeEffect::None;
    };
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Config(
        crate::SimplyLoveConfigRequest::SelectMusic(
            crate::SimplyLoveSelectMusicConfigRequest::LastSort(sort),
        ),
    ))
}

fn handle_song_search_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if state.song_search.is_hidden() {
        return ThemeEffect::None;
    }
    // Keyboard goes through the raw key path; only pad actions drive it here.
    if ev.source == InputSource::Keyboard {
        return ThemeEffect::None;
    }
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    // Vertical: move the highlight (with hold-to-repeat).
    if let Some(dir) = overlay_ud_dir(ev.action) {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
        start_overlay_nav_hold(state, dir);
        if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            let _ = select_music_menu::song_search_move(open, overlay_nav_delta(dir));
        }
        return ThemeEffect::None;
    }

    if !ev.pressed {
        return ThemeEffect::None;
    }

    // Horizontal: toggle the search scope (Songs <-> Packs).
    if overlay_horizontal(ev.action) {
        clear_overlay_nav_hold(state);
        toggle_song_search_scope(state);
        return ThemeEffect::None;
    }

    clear_overlay_nav_hold(state);
    match ev.action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            commit_song_search(state);
        }
        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            cancel_song_search(state);
        }
        _ => {}
    }
    ThemeEffect::None
}

fn collapse_expanded_pack(state: &mut State, pack: Arc<str>) {
    debug!("Up+Down combo: Collapsing pack '{pack}'.");
    rebuild_displayed_entries(state);
    if let Some(new_sel) = state
        .entries
        .iter()
        .position(|entry| entry.section_key() == Some(pack.as_ref()))
    {
        state.selected_index = new_sel;
        state.prev_selected_index = new_sel;
        state.time_since_selection_change = 0.0;
        // Clear delayed chart-driven panels immediately on folder close.
        state.displayed_chart_p1 = None;
        state.displayed_chart_p2 = None;
    }
}

fn close_open_section_one_level(state: &mut State) {
    if state.chance_lock_velocity.is_some() {
        return;
    }
    if let Some(pack) = state.expanded_pack_name.take() {
        collapse_expanded_pack(state, pack);
        return;
    }
    let Some(series) = state.expanded_series_name.take() else {
        return;
    };
    debug!("Up+Down combo: Collapsing series '{series}'.");
    rebuild_displayed_entries(state);
    if let Some(new_sel) = state.entries.iter().position(|entry| {
        matches!(
            entry,
            MusicWheelEntry::PackHeader {
                name,
                pack_key: None,
                parent_series: Some(_),
                ..
            } if name.as_ref() == series.as_ref()
        )
    }) {
        state.selected_index = new_sel;
        state.prev_selected_index = new_sel;
        state.time_since_selection_change = 0.0;
        state.displayed_chart_p1 = None;
        state.displayed_chart_p2 = None;
    }
}

/// Steps `side`'s chart selection to the adjacent playable chart (easier =
/// toward the top of the steps list) with the easier/harder sound, shared by
/// the double-tap Up/Down and Select+Left/Right paths. No-op on pack headers
/// or when no playable chart exists in that direction.
fn step_difficulty_for_side(state: &mut State, side: profile_data::PlayerSide, easier: bool) {
    let play_style = state.session.play_style;
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Random(WheelRandomAction::Reveal)) => {
            let last = STANDARD_DIFFICULTY_COUNT - 1;
            let preferred = steps_index_for_side(
                play_style,
                side,
                state.preferred_difficulty_index,
                state.p2_preferred_difficulty_index,
            )
            .min(last);
            let next = if easier {
                preferred.saturating_sub(1)
            } else {
                (preferred + 1).min(last)
            };
            if next != preferred {
                set_steps_index_for_side(state, play_style, side, next);
                queue_difficulty_sound(state, easier);
            }
            return;
        }
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => prepare_portal_song(state),
        _ => {}
    }
    let Some(song) = focused_song(state) else {
        return;
    };
    let target_chart_type = play_style.chart_type();
    let list_len = song.steps_len(target_chart_type);
    let cur = steps_index_for_side(
        play_style,
        side,
        state.selected_steps_index,
        state.p2_selected_steps_index,
    )
    .min(list_len.saturating_sub(1));

    let mut new_idx = None;
    if easier {
        for i in (0..cur).rev() {
            if song.chart_for_steps_index(target_chart_type, i).is_some() {
                new_idx = Some(i);
                break;
            }
        }
    } else {
        for i in (cur + 1)..list_len {
            if song.chart_for_steps_index(target_chart_type, i).is_some() {
                new_idx = Some(i);
                break;
            }
        }
    }

    if let Some(new_idx) = new_idx {
        set_steps_index_for_side(state, play_style, side, new_idx);
        state.step_artist_cycle_base = state.session_elapsed;
        queue_difficulty_sound(state, easier);
    }
}

fn queue_difficulty_sound(state: &mut State, easier: bool) {
    let cue = if easier {
        "assets/sounds/easier.ogg"
    } else {
        "assets/sounds/harder.ogg"
    };
    queue_sfx(state, cue);
}

pub fn handle_pad_dir(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
    effects: &mut Vec<ThemeEffect>,
) {
    let effect = handle_pad_dir_impl(state, side, dir, pressed, timestamp, None);
    append_pending_runtime(state, effect, effects);
}

fn handle_pad_dir_event(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    ev: &InputEvent,
) -> ThemeEffect {
    handle_pad_dir_impl(
        state,
        side,
        dir,
        ev.pressed,
        ev.timestamp,
        Some(InputId::from_event(ev)),
    )
}

fn handle_pad_dir_impl(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
    input: Option<InputId>,
) -> ThemeEffect {
    if let Some(nav_dir) = wheel_lr_dir(dir) {
        let side_idx = profile_data::player_side_index(side);
        let dir_idx = usize::from(nav_dir == NavDirection::Right);
        let held = &mut state.wheel_nav_pressed[side_idx][dir_idx];
        let already_held =
            input.is_some() && held.as_ref().is_some_and(|press| press.input == input);
        if pressed {
            if held.is_none() {
                *held = Some(WheelNavPress { input, timestamp });
            }
        } else {
            if input.is_some() && held.as_ref().is_none_or(|press| press.input != input) {
                return ThemeEffect::None;
            }
            *held = None;
        }
        sync_wheel_nav_chord(state);
        let select_held = match side {
            profile_data::PlayerSide::P1 => state.p1_select_held,
            profile_data::PlayerSide::P2 => state.p2_select_held,
        };
        if try_change_difficulty_with_select(
            state,
            side,
            select_held,
            nav_dir == NavDirection::Left,
            // A single physical edge may have both gameplay and menu bindings.
            pressed && !already_held,
        ) {
            return ThemeEffect::None;
        }
    }
    let exit_code_entered =
        pressed && wheel_lr_dir(dir).is_some_and(|dir| state.exit_code.check(side, dir, timestamp));

    #[inline(always)]
    fn finish(state: &mut State, exit_code_entered: bool) -> ThemeEffect {
        if exit_code_entered {
            begin_exit_prompt(state);
        }
        ThemeEffect::None
    }

    if pressed {
        match dir {
            PadDir::Right => {
                // Simply Love [ScreenSelectMusic]: CodeSortList4 = "Left-Right".
                if try_open_select_music_menu(state) {
                    return finish(state, exit_code_entered);
                }
                if state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                    == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                {
                    // ITGmania: the newly pressed opposite direction steps once,
                    // then automatic hold scrolling stops while both are down.
                    music_wheel_change(state, 1, WheelChangeSound::Immediate);
                    clear_nav_hold(state);
                    return finish(state, exit_code_entered);
                }
                if state.nav_key_held_direction == Some(NavDirection::Right) {
                    return finish(state, exit_code_entered);
                }
                music_wheel_change(state, 1, WheelChangeSound::Immediate);
                start_nav_hold(state, NavDirection::Right);
            }
            PadDir::Left => {
                if try_open_select_music_menu(state) {
                    return finish(state, exit_code_entered);
                }
                if state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                    == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                {
                    // ITGmania: the newly pressed opposite direction steps once,
                    // then automatic hold scrolling stops while both are down.
                    music_wheel_change(state, -1, WheelChangeSound::Immediate);
                    clear_nav_hold(state);
                    return finish(state, exit_code_entered);
                }
                if state.nav_key_held_direction == Some(NavDirection::Left) {
                    return finish(state, exit_code_entered);
                }
                music_wheel_change(state, -1, WheelChangeSound::Immediate);
                start_nav_hold(state, NavDirection::Left);
            }
            PadDir::Up | PadDir::Down => {
                let is_up = matches!(dir, PadDir::Up);
                if matches!(
                    state.entries.get(state.selected_index),
                    Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_))
                ) {
                    let now = timestamp;

                    if state.last_steps_nav_dir_p1 == Some(dir)
                        && state
                            .last_steps_nav_time_p1
                            .is_some_and(|t| now.duration_since(t) < DOUBLE_TAP_WINDOW)
                    {
                        step_difficulty_for_side(state, profile_data::PlayerSide::P1, is_up);
                        state.last_steps_nav_dir_p1 = None;
                        state.last_steps_nav_time_p1 = None;
                    } else {
                        state.last_steps_nav_dir_p1 = Some(dir);
                        state.last_steps_nav_time_p1 = Some(now);
                    }
                }

                state.chord_mask_p1 |= chord_bit(dir);
                if is_up {
                    state.p1_chord_up_pressed_at = Some(timestamp);
                } else {
                    state.p1_chord_down_pressed_at = Some(timestamp);
                }

                if state.chord_mask_p1 & (CHORD_UP | CHORD_DOWN) == (CHORD_UP | CHORD_DOWN)
                    && chord_times_are_simultaneous(
                        state.p1_chord_up_pressed_at,
                        state.p1_chord_down_pressed_at,
                    )
                {
                    close_open_section_one_level(state);
                }
            }
        }
    } else {
        match dir {
            PadDir::Up => {
                state.chord_mask_p1 &= !CHORD_UP;
                state.p1_chord_up_pressed_at = None;
            }
            PadDir::Down => {
                state.chord_mask_p1 &= !CHORD_DOWN;
                state.p1_chord_down_pressed_at = None;
            }
            PadDir::Left | PadDir::Right => {
                if state.menu_chord_mask == 0
                    && let Some(held_dir) = state.nav_key_held_direction
                    && nav_hold_started(state)
                    && state.wheel_offset_from_selection.abs() < MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD
                {
                    music_wheel_change(
                        state,
                        if held_dir == NavDirection::Left {
                            -1
                        } else {
                            1
                        },
                        WheelChangeSound::Silent,
                    );
                }
                resume_wheel_nav_hold(state);
            }
        }
    }
    finish(state, exit_code_entered)
}

fn handle_pad_dir_p2(
    state: &mut State,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
) -> ThemeEffect {
    if !(matches!(dir, PadDir::Up | PadDir::Down)) {
        return ThemeEffect::None;
    }
    if pressed {
        let is_up = matches!(dir, PadDir::Up);
        if matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_))
        ) {
            let now = timestamp;

            if state.last_steps_nav_dir_p2 == Some(dir)
                && state
                    .last_steps_nav_time_p2
                    .is_some_and(|t| now.duration_since(t) < DOUBLE_TAP_WINDOW)
            {
                step_difficulty_for_side(state, profile_data::PlayerSide::P2, is_up);
                state.last_steps_nav_dir_p2 = None;
                state.last_steps_nav_time_p2 = None;
            } else {
                state.last_steps_nav_dir_p2 = Some(dir);
                state.last_steps_nav_time_p2 = Some(now);
            }
        }

        state.chord_mask_p2 |= chord_bit(dir);
        if is_up {
            state.p2_chord_up_pressed_at = Some(timestamp);
        } else {
            state.p2_chord_down_pressed_at = Some(timestamp);
        }

        if state.chord_mask_p2 & (CHORD_UP | CHORD_DOWN) == (CHORD_UP | CHORD_DOWN)
            && chord_times_are_simultaneous(
                state.p2_chord_up_pressed_at,
                state.p2_chord_down_pressed_at,
            )
        {
            close_open_section_one_level(state);
        }
    } else {
        match dir {
            PadDir::Up => {
                state.chord_mask_p2 &= !CHORD_UP;
                state.p2_chord_up_pressed_at = None;
            }
            PadDir::Down => {
                state.chord_mask_p2 &= !CHORD_DOWN;
                state.p2_chord_down_pressed_at = None;
            }
            _ => {}
        }
    }
    ThemeEffect::None
}

pub fn handle_confirm(state: &mut State, effects: &mut Vec<ThemeEffect>) {
    let effect = handle_confirm_impl(state);
    append_pending_runtime(state, effect, effects);
}

fn handle_confirm_impl(state: &mut State) -> ThemeEffect {
    clear_nav_hold(state);
    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        return ThemeEffect::None;
    }
    if state.entries.is_empty() {
        queue_sfx(state, "assets/sounds/expand.ogg");
        return ThemeEffect::None;
    }
    match state.entries.get(state.selected_index).cloned() {
        Some(MusicWheelEntry::Song(song)) => confirm_song(state, song),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => {
            prepare_portal_song(state);
            if let Some(song) = focused_song(state).cloned() {
                confirm_song(state, song)
            } else {
                ThemeEffect::None
            }
        }
        Some(MusicWheelEntry::Random(WheelRandomAction::Reveal)) => {
            if let Some(song) = choose_random_song(state, WheelRandomAction::Reveal) {
                focus_song_from_search(state, &song);
                select_wheel_steps(state, &song);
                state.wheel_offset_from_selection = 0.3;
                state.chance_lock_velocity = Some(0.0);
                state.wheel_change_sound_handled = true;
                queue_sfx(state, "assets/sounds/start.ogg");
            }
            ThemeEffect::None
        }
        Some(entry @ MusicWheelEntry::PackHeader { .. }) if entry.is_series_header() => {
            let MusicWheelEntry::PackHeader { name, .. } = entry else {
                unreachable!();
            };
            queue_sfx(state, "assets/sounds/expand.ogg");
            if state.expanded_series_name.as_deref() == Some(name.as_ref()) {
                state.expanded_series_name = None;
            } else {
                state.expanded_series_name = Some(Arc::clone(&name));
            }
            state.expanded_pack_name = None;
            rebuild_displayed_entries(state);
            state.selected_index = state
                .entries
                .iter()
                .position(|entry| {
                    matches!(
                        entry,
                        MusicWheelEntry::PackHeader {
                            name: header_name,
                            pack_key: None,
                            parent_series: Some(_),
                            ..
                        } if header_name == &name
                    )
                })
                .unwrap_or(0);
            state.prev_selected_index = state.selected_index;
            state.time_since_selection_change = 0.0;
            ThemeEffect::None
        }
        Some(MusicWheelEntry::PackHeader {
            name,
            pack_key,
            parent_series,
            ..
        }) => {
            queue_sfx(state, "assets/sounds/expand.ogg");
            let target = pack_key
                .as_ref()
                .map_or_else(|| Arc::clone(&name), Arc::clone);
            if state.policy.interaction.new_pack_mode == NewPackMode::OpenPack
                && state.new_pack_names.remove(target.as_ref())
            {
                let profile_ids = joined_local_profile_ids(state.session, &state.profiles);
                for (idx, profile_id) in state.profiles.local_profile_ids.iter().enumerate() {
                    if profile_id.as_ref().is_some_and(|id| {
                        profile_ids
                            .iter()
                            .any(|profile_id| profile_id == id.as_ref())
                    }) {
                        state.known_packs.names[idx].insert(target.to_string());
                    }
                }
                if !profile_ids.is_empty() {
                    queue_profile(
                        state,
                        crate::SimplyLoveProfileRequest::MarkPacksKnown {
                            profile_ids,
                            pack_names: vec![target.to_string()],
                        },
                    );
                }
            }
            if state.expanded_pack_name.as_deref() == Some(target.as_ref()) {
                state.expanded_pack_name = None;
            } else {
                // ITGmania's SetOpenSections clears the parent when a
                // top-level pack opens and preserves it for a child pack.
                state.expanded_series_name = parent_series;
                state.expanded_pack_name = Some(Arc::clone(&target));
            }
            rebuild_displayed_entries(state);
            if let Some(new_sel) = state
                .entries
                .iter()
                .position(|entry| entry.section_key() == Some(target.as_ref()))
            {
                state.selected_index = new_sel;
            } else {
                state.selected_index = 0;
            }
            state.prev_selected_index = state.selected_index;
            state.time_since_selection_change = 0.0;
            ThemeEffect::None
        }
        None => ThemeEffect::None,
    }
}

fn confirm_song(state: &mut State, song: Arc<SongData>) -> ThemeEffect {
    publish_lobby_confirmed_song_selection(state);
    queue_sfx(state, "assets/sounds/start.ogg");
    if state.policy.media.show_previews && !state.preview_music_muted {
        sync_preview_song(
            state,
            Some(&song),
            state.policy.media.preview_loop,
            state.policy.media.preview_starts_immediately,
        );
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
        SongLaunchRequest::Confirm(song_choice(state, song)),
    ))
}

/// Maps a raw keyboard press to a Select Music menu action using the
/// user-configurable shortcut keys. Only fires on the main music wheel
/// (sort menu and song search hidden), ignores key repeats, and yields to
/// any mapped player/menu input so wheel navigation keeps priority. The
/// Practice Mode shortcut additionally requires a song (not a pack header)
/// to be selected, mirroring the sort-menu availability rule.
fn configurable_shortcut_action(
    state: &State,
    key: Option<&RawKeyboardEvent>,
) -> Option<select_music_menu::Action> {
    let key = key?;
    if !key.pressed || key.repeat || key_bound_to_player_input(key) {
        return None;
    }
    if !matches!(state.select_music_menu, select_music_menu::State::Hidden)
        || !matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        || !matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        || !matches!(
            state.downloads_overlay,
            select_music_menu::DownloadsOverlayState::Hidden
        )
        || !matches!(
            state.srpg_shop_overlay,
            select_music_menu::SrpgShopOverlayState::Hidden
        )
        || !preview_mute_allowed(state)
    {
        return None;
    }
    let shortcuts = state.policy.interaction;
    let code = key.code;
    if code == shortcuts.practice_shortcut {
        // Practice Mode is only available with a song (not a pack header)
        // selected. When unavailable, fall through so a duplicate key mapping
        // can still match another shortcut.
        let has_song_selected = matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_))
        );
        if has_song_selected {
            return Some(select_music_menu::Action::PracticeMode);
        }
    }
    if code == shortcuts.song_search_shortcut {
        return Some(select_music_menu::Action::SongSearch);
    }
    if code == shortcuts.reload_shortcut {
        return Some(select_music_menu::Action::ReloadSongsCourses);
    }
    if code == shortcuts.test_input_shortcut {
        return Some(select_music_menu::Action::TestInput);
    }
    None
}

fn handle_mute_hotkey(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    resume_immediately: bool,
) -> bool {
    let Some(key) = key else {
        return false;
    };
    if key.pressed
        && key.code == KeyCode::KeyM
        && !key.repeat
        && !key_bound_to_player_input(key)
        && preview_hotkey_allowed(state)
    {
        toggle_preview_mute(state, resume_immediately);
        return true;
    }
    false
}

pub fn handle_player_options_mute_hotkey(
    state: &mut State,
    key: &RawKeyboardEvent,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let consumed = handle_mute_hotkey(state, Some(key), true);
    let start_len = effects.len();
    append_pending_runtime(state, ThemeEffect::None, effects);
    consumed || effects.len() != start_len
}

#[inline(always)]
fn key_bound_to_player_input(key: &RawKeyboardEvent) -> bool {
    with_keymap(|km| keymap_has_player_input(km, key))
}

#[inline(always)]
fn keymap_has_player_input(km: &Keymap, key: &RawKeyboardEvent) -> bool {
    km.raw_key_event_has_action(key, |action| !action.is_system())
}

#[inline(always)]
const fn take_song_search_ignored_text(state: &mut State) -> bool {
    if !state.song_search_ignore_next_text {
        return false;
    }
    state.song_search_ignore_next_text = false;
    true
}

/// Keyboard input for the open overlay, which owns every key while visible.
/// Control keys arrive via `key`, typed characters via `text`.
fn handle_song_search_raw_key(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
) -> ThemeInputResult {
    if let Some(key) = key {
        // The opening shortcut is spent once a key reaches the open overlay. If
        // that key emitted no text the latch would otherwise survive and eat the
        // first character the user actually types.
        if key.pressed {
            state.song_search_ignore_next_text = false;
        }
        // Word delete, handled before the chord guard below claims the modifier.
        if key.pressed && key.code == KeyCode::Backspace && (ctrl_held || alt_held) {
            let mut changed = false;
            if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                changed = select_music_menu::song_search_delete_word(open);
            }
            if changed {
                rebuild_song_search_matches(state);
            }
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // Leave chords such as Cmd+Tab to the OS: don't read them, don't consume
        // them. Shift is exempt because Shift+Tab is ours.
        if ctrl_held || alt_held || logo_held {
            return ThemeInputResult::ignored();
        }
        if key.pressed {
            match key.code {
                KeyCode::Escape => {
                    cancel_song_search(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::Backspace => {
                    let mut changed = false;
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        changed = select_music_menu::song_search_backspace(open);
                    }
                    if changed {
                        rebuild_song_search_matches(state);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                // Tab completes; Shift+Tab switches scope.
                KeyCode::Tab => {
                    if shift_held {
                        toggle_song_search_scope(state);
                    } else {
                        accept_song_search_ghost(state);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowRight => {
                    accept_song_search_ghost(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowUp => {
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        let _ = select_music_menu::song_search_move(open, -1);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowDown => {
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        let _ = select_music_menu::song_search_move(open, 1);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    commit_song_search(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                _ => {}
            }
        }
        // Consume every other key so nothing leaks to virtual actions while open.
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if let Some(text) = text {
        // Never type Ctrl-modified text, such as the redelivered chord that
        // opened this, nor the text a configurable shortcut emits as it opens.
        // Take the latch either way so a Ctrl chord cannot leave it set for a
        // later keystroke.
        let ignored = take_song_search_ignored_text(state);
        if ctrl_held || ignored {
            return ThemeInputResult::ignored();
        }
        if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            // Named keys carry text too (Enter is "\r"), and those add nothing.
            // Re-ranking anyway would reset the highlight the user just moved.
            if select_music_menu::song_search_add_text(open, text) {
                rebuild_song_search_matches(state);
            }
        }
        return ThemeInputResult::ignored();
    }

    ThemeInputResult::consumed(ThemeEffect::None)
}

pub fn handle_raw_key_event(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let result = handle_raw_key_event_impl(state, key, text, false, false, false, false);
    finish_raw_key_result(state, result, effects)
}

pub fn handle_raw_key_event_with_modifiers(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let result =
        handle_raw_key_event_impl(state, key, text, ctrl_held, shift_held, alt_held, logo_held);
    finish_raw_key_result(state, result, effects)
}

fn finish_raw_key_result(
    state: &mut State,
    result: ThemeInputResult,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let start_len = effects.len();
    append_pending_runtime(state, result.effect, effects);
    result.consumed || effects.len() != start_len
}

fn handle_srpg_shop_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
    if !srpg_shop_overlay_visible(state) {
        state.srpg_tab_held = false;
        return false;
    }
    let Some(key) = key else {
        return false;
    };
    match key.code {
        KeyCode::Tab => {
            state.srpg_tab_held = key.pressed;
            true
        }
        KeyCode::PageUp | KeyCode::PageDown => {
            if key.pressed && !key.repeat {
                let direction = if key.code == KeyCode::PageUp { -1 } else { 1 };
                srpg_shop_page(state, direction);
            }
            true
        }
        _ => false,
    }
}

fn handle_raw_key_event_impl(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
) -> ThemeInputResult {
    if state.chance_lock_velocity.is_some() {
        return ThemeInputResult::ignored();
    }
    if handle_srpg_shop_raw_key(state, key) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }
    if state.reload_ui.is_some() {
        return ThemeInputResult::ignored();
    }
    if state.song_delete_prompt.is_some() {
        return ThemeInputResult::ignored();
    }

    if !matches!(
        state.pack_sync_overlay,
        crate::screens::pack_sync::OverlayState::Hidden
    ) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            pack_sync::hide_overlay(state);
            state.song_search_ignore_next_back_select = true;
        }
        return ThemeInputResult::ignored();
    }

    if !matches!(state.sync_overlay, SyncOverlayState::Hidden) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            // Escape always closes the sync overlay outright, even from
            // Confirm mode. The two-press Confirm→Edit→close behavior is
            // still available via the gamepad BACK / virtual-action path.
            hide_sync_overlay(state);
            state.song_search_ignore_next_back_select = true;
        }
        return ThemeInputResult::ignored();
    }

    if !matches!(
        state.replay_overlay,
        select_music_menu::ReplayOverlayState::Hidden
    ) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
            state.song_search_ignore_next_back_select = true;
            return ThemeInputResult::ignored();
        }
        return ThemeInputResult::ignored();
    }
    if state.pad_config_overlay_visible {
        // While the save name box is open, raw keys type the name (and keyboard
        // Enter/Esc confirm/cancel). Otherwise editing is virtual-action driven.
        if pad_config::is_saving(&state.pad_config_overlay) {
            match key {
                // Key-code path: Esc cancels, Enter confirms, Backspace deletes.
                Some(k) if k.pressed => match k.code {
                    KeyCode::Escape => {
                        let _ = pad_config::take_save(&mut state.pad_config_overlay);
                    }
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        if pad_config::save_name_nonempty(&state.pad_config_overlay) {
                            perform_pad_profile_save(state);
                        }
                    }
                    KeyCode::Backspace => {
                        pad_config::save_key_input(&mut state.pad_config_overlay, true, None);
                    }
                    // Up/Down toggle the "set as default" flag (the virtual-action
                    // path can't see them — we consume every key while typing).
                    KeyCode::ArrowUp | KeyCode::ArrowDown if !k.repeat => {
                        pad_config::toggle_save_default(&mut state.pad_config_overlay);
                    }
                    _ => {}
                },
                Some(_) => {}
                // Text path (key == None): typed characters for the name.
                None => {
                    pad_config::save_key_input(&mut state.pad_config_overlay, false, text);
                }
            }
            // Consume so this key isn't ALSO mapped to a virtual action and
            // re-processed (which would leak Enter/Back through to the pad UI).
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // `0` tares the focused threshold(s) to the live reading, like Up+Down.
        if let Some(k) = key
            && pad_config::handle_raw_key_event_with_modifiers(&mut state.pad_config_overlay, k, shift_held)
        {
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // Profiles management list: navigation / apply / set-default come through
        // virtual actions (handled in apply_edit); rename and delete are
        // keyboard-only (no spare gamepad buttons) and handled here.
        if pad_config::is_profiles_mode(&state.pad_config_overlay) {
            if let Some(k) = key
                && k.pressed
                && !k.repeat
            {
                match k.code {
                    KeyCode::KeyR => {
                        pad_config::begin_rename(&mut state.pad_config_overlay);
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    KeyCode::Delete => {
                        if pad_config::delete_key(&mut state.pad_config_overlay) {
                            perform_pad_profile_delete(state);
                        }
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    KeyCode::KeyO => {
                        perform_pad_profile_overwrite(state);
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    _ => {}
                }
            }
            return ThemeInputResult::ignored();
        }
        return ThemeInputResult::ignored();
    }
    if state.test_input_overlay_visible {
        if let Some(key) = key {
            test_input::apply_raw_key_event(&mut state.test_input_overlay, key);
        }
        return ThemeInputResult::ignored();
    }
    if state.profile_switch_overlay.is_some() {
        return ThemeInputResult::ignored();
    }
    if !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden) {
        let effect = handle_lobby_overlay_raw_key(state, key, text);
        return if matches!(effect, ThemeEffect::None) {
            ThemeInputResult::ignored()
        } else {
            ThemeInputResult::consumed(effect)
        };
    }

    if handle_downloads_overlay_raw_key(state, key) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if handle_mute_hotkey(state, key, false) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if state
        .lobby_session
        .wait_reason(local_lobby_players(state.session))
        .is_some()
    {
        return ThemeInputResult::ignored();
    }

    // While the live search overlay is open it owns keyboard input.
    if state.song_search.is_open() {
        return handle_song_search_raw_key(
            state, key, text, ctrl_held, shift_held, alt_held, logo_held,
        );
    }

    // Swallow the text emitted by the shortcut key that just opened the overlay.
    if key.is_none() && text.is_some() && take_song_search_ignored_text(state) {
        return ThemeInputResult::ignored();
    }

    // Matches the Player Options setting search. Gated on `keyboard_features`
    // so keyboard-less cabinets never reach it.
    if state.policy.keyboard_features
        && ctrl_held
        && key.is_some_and(|k| k.pressed && !k.repeat && k.code == KeyCode::KeyF)
    {
        open_song_search(state);
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if !key.is_some_and(|key| key.pressed) {
        return ThemeInputResult::ignored();
    }
    if let Some(key) = key
        && ctrl_held
        && key.code == KeyCode::Backspace
        && !key.repeat
        && begin_song_delete_prompt(state)
    {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }
    if let Some(action) = configurable_shortcut_action(state, key) {
        let ignore_open_text = matches!(action, select_music_menu::Action::SongSearch);
        // Consume the key even when the dispatched action schedules no work,
        // so a successful raw shortcut stays single-action.
        let side = state.session.player_side;
        let effect = dispatch_menu_action(state, action, side);
        if ignore_open_text && state.song_search.is_open() {
            state.song_search_ignore_next_text = true;
        }
        return ThemeInputResult::consumed(effect);
    }
    if let Some(key) = key
        && ctrl_held
        && shift_held
        && key.code == KeyCode::KeyR
        && key.pressed
        && !key.repeat
        && state.policy.keyboard_features
        && !key_bound_to_player_input(key)
        && let Some(effect) = reload_selected_song(state)
    {
        return ThemeInputResult::consumed(effect);
    }
    if let Some(key) = key
        && key.code == KeyCode::F7
        && !key_bound_to_player_input(key)
    {
        let target_chart_type = state.session.play_style.chart_type();
        if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index)
            && let Some(chart) =
                song.chart_for_steps_index(target_chart_type, state.selected_steps_index)
        {
            return ThemeInputResult::consumed(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Online(
                    crate::SimplyLoveOnlineRequest::FetchGrade(chart.short_hash.clone()),
                ),
            ));
        }
    }
    ThemeInputResult::ignored()
}

pub fn handle_raw_pad_event(state: &mut State, pad_event: &PadEvent) {
    if !state.test_input_overlay_visible {
        return;
    }
    test_input::apply_raw_pad_event(&mut state.test_input_overlay, pad_event);
}

pub fn handle_input(
    state: &mut State,
    ev: &InputEvent,
    fine: bool,
    effects: &mut Vec<ThemeEffect>,
) {
    let game_action = ev.action;
    let mut menu_ev = *ev;
    if !state.pad_config_overlay_visible && !state.test_input_overlay_visible {
        let game = if state.session.play_style.is_pump() {
            GameFlag::Pump
        } else {
            GameFlag::Dance
        };
        menu_ev.action =
            screen_input::menu_action(ev.action, game, state.policy.dedicated_menu_only);
    }
    let effect = handle_input_impl(state, &menu_ev, fine, game_action, effects);
    append_pending_runtime(state, effect, effects);
}

fn handle_input_impl(
    state: &mut State,
    ev: &InputEvent,
    fine: bool,
    game_action: VirtualAction,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    update_select_hold_state(state, ev);

    // The Configure Pads overlay is a focused modal: handle its input first, so
    // the pre-overlay logic (e.g. the ignore-next-back/select swallow used when
    // closing menus) can't eat the overlay's first Select/Back press.
    if state.pad_config_overlay_visible {
        return handle_pad_config_overlay_input(state, ev, fine);
    }

    if state.reload_ui.is_some() {
        return ThemeEffect::None;
    }

    if state.song_delete_prompt.is_some() {
        return handle_song_delete_prompt_input(state, ev);
    }

    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        if ev.pressed
            && matches!(ev.action, VirtualAction::p1_start | VirtualAction::p2_start)
            && state.song_launch_prompt == SongLaunchPrompt::OfferOptions
        {
            queue_sfx(state, "assets/sounds/start.ogg");
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                SongLaunchRequest::PlayerOptions,
            ));
        }
        return ThemeEffect::None;
    }

    if matches!(
        state.song_search,
        select_music_menu::SongSearchState::Hidden
    ) && state.song_search_ignore_next_back_select
    {
        if matches!(
            ev.action,
            VirtualAction::p1_back
                | VirtualAction::p2_back
                | VirtualAction::p1_select
                | VirtualAction::p2_select
        ) {
            state.song_search_ignore_next_back_select = false;
            if ev.pressed {
                return ThemeEffect::None;
            }
        } else if ev.pressed {
            state.song_search_ignore_next_back_select = false;
        }
    }

    if !matches!(
        state.song_search,
        select_music_menu::SongSearchState::Hidden
    ) {
        return handle_song_search_input(state, ev);
    }

    if !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden) {
        return handle_lobby_overlay_input(state, ev);
    }

    if !matches!(
        state.pack_sync_overlay,
        crate::screens::pack_sync::OverlayState::Hidden
    ) {
        append_pending_runtime(state, ThemeEffect::None, effects);
        pack_sync::handle_input(state, ev, effects);
        return ThemeEffect::None;
    }

    if !matches!(state.sync_overlay, SyncOverlayState::Hidden) {
        return handle_sync_overlay_input(state, ev);
    }

    if !matches!(
        state.replay_overlay,
        select_music_menu::ReplayOverlayState::Hidden
    ) {
        return handle_replay_overlay_input(state, ev);
    }
    if state.test_input_overlay_visible {
        return handle_test_input_overlay_input(state, ev);
    }
    if state.profile_switch_overlay.is_some() {
        return handle_profile_switch_overlay_input(state, ev, effects);
    }

    let local_players = local_lobby_players(state.session);
    if state.lobby_session.handle_input(local_players, ev) {
        return ThemeEffect::None;
    }

    if state.exit_prompt != ExitPromptState::None {
        return handle_exit_prompt_input(state, ev);
    }

    if !matches!(
        state.leaderboard,
        select_music_menu::LeaderboardOverlayState::Hidden
    ) {
        return handle_leaderboard_input(state, ev);
    }

    if !matches!(
        state.downloads_overlay,
        select_music_menu::DownloadsOverlayState::Hidden
    ) {
        return handle_downloads_overlay_input(state, ev);
    }

    if !matches!(
        state.srpg_shop_overlay,
        select_music_menu::SrpgShopOverlayState::Hidden
    ) {
        return handle_srpg_shop_overlay_input(state, ev);
    }

    if state.select_music_menu.is_visible() {
        return handle_select_music_menu_input(state, ev);
    }

    if ev.pressed
        && let Some(side) = state.favorite_code.check(game_action, ev.timestamp)
    {
        toggle_favorite_for_selected_entry(state, side);
    }

    reset_exit_code_on_non_lr_press(state, ev);
    let only_dedicated_menu_buttons = state.policy.dedicated_menu_only;

    let play_style = state.session.play_style;
    if play_style.is_versus() {
        return match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Left, ev)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Right, ev)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p1_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p1_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            VirtualAction::p1_select if ev.pressed => {
                register_pattern_info_select(
                    &mut state.pattern_info,
                    profile_data::PlayerSide::P1,
                    ev.timestamp,
                );
                ThemeEffect::None
            }

            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Left, ev)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Right, ev)
            }
            VirtualAction::p2_up | VirtualAction::p2_menu_up => {
                handle_pad_dir_p2(state, PadDir::Up, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_down | VirtualAction::p2_menu_down => {
                handle_pad_dir_p2(state, PadDir::Down, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p2_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            VirtualAction::p2_select if ev.pressed => {
                register_pattern_info_select(
                    &mut state.pattern_info,
                    profile_data::PlayerSide::P2,
                    ev.timestamp,
                );
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    match state.session.player_side {
        profile_data::PlayerSide::P2 => match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Left, ev)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Right, ev)
            }
            VirtualAction::p2_up | VirtualAction::p2_menu_up => {
                handle_pad_dir_p2(state, PadDir::Up, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_down | VirtualAction::p2_menu_down => {
                handle_pad_dir_p2(state, PadDir::Down, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p2_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
        profile_data::PlayerSide::P1 => match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Left, ev)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Right, ev)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p1_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p1_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
    }
}

fn process_smx_pad_profile_events(state: &mut State) {
    for event in std::mem::take(&mut state.smx_pad_profile_events) {
        match event {
            SmxPadProfileEvent::Applied { pad, preset, name } => {
                state.pad_config_intents.push(PadConfigIntent::Override {
                    pad,
                    applied: AppliedPadConfig { preset, name },
                });
            }
            SmxPadProfileEvent::Captured {
                pad,
                name,
                overwrite,
            } => {
                if overwrite {
                    state
                        .pad_config_intents
                        .push(PadConfigIntent::Invalidate { pad });
                } else {
                    state
                        .pad_config_intents
                        .push(PadConfigIntent::RefreshList { pad });
                    state.pad_config_intents.push(PadConfigIntent::Override {
                        pad,
                        applied: AppliedPadConfig {
                            preset: false,
                            name,
                        },
                    });
                    refresh_sibling_pad_list(state, pad, false);
                }
            }
        }
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

fn take_ready_song_reload_dirs(state: &mut State) -> Vec<PathBuf> {
    if srpg_shop_overlay_visible(state) {
        Vec::new()
    } else {
        std::mem::take(&mut state.ready_song_reload_dirs)
    }
}

pub fn update(state: &mut State, dt: f32, smx: &SmxAssignmentView, effects: &mut Vec<ThemeEffect>) {
    if state.pad_config_overlay_visible {
        // Hold-to-repeat for the pad editor's Up/Down/Left/Right.
        pad_config::update(&mut state.pad_config_overlay, dt);
    }
    let effect = update_impl(state, dt, smx);
    append_pending_runtime(state, effect, effects);
}

fn update_impl(state: &mut State, dt: f32, smx: &SmxAssignmentView) -> ThemeEffect {
    // The derived clone reallocates every string, so copy only on change.
    if state.smx_pads != smx.pads {
        state.smx_pads.clone_from(&smx.pads);
    }
    process_smx_pad_profile_events(state);
    let local_players = local_lobby_players(state.session);
    let lobby_locked = state.lobby_session.wait_reason(local_players).is_some();
    if state.lobby_notice_time_left > 0.0 {
        state.lobby_notice_time_left = (state.lobby_notice_time_left - dt.max(0.0)).max(0.0);
        if state.lobby_notice_time_left <= 0.0 {
            state.lobby_notice_text = None;
        }
    }
    if lobby_locked {
        clear_menu_chord(state);
        clear_p1_ud_chord(state);
        clear_p2_ud_chord(state);
        clear_overlay_nav_hold(state);
        clear_nav_hold(state);
        state.last_steps_nav_dir_p1 = None;
        state.last_steps_nav_time_p1 = None;
        state.last_steps_nav_dir_p2 = None;
        state.last_steps_nav_time_p2 = None;
    }
    let lobby_update = state.lobby_session.update(local_players);
    if lobby_update.disconnect_requested {
        queue_online(
            state,
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Disconnect),
        );
        set_lobby_notice(state, "Disconnected from lobby.");
    }

    if state.reload_ui.is_some() {
        let completed_song_packs = state
            .reload_ui
            .as_mut()
            .and_then(|reload| reload.done.then(|| reload.song_packs.take()))
            .flatten();
        if let Some(song_packs) = completed_song_packs {
            state.reload_ui = None;
            refresh_after_reload(state, song_packs);
        }
        return ThemeEffect::None;
    }

    if select_music_menu::update_song_search(&mut state.song_search, dt) {
        update_overlay_nav_hold(state);
        return ThemeEffect::None;
    }
    lobby_overlay::update_overlay(
        &mut state.lobby_overlay,
        dt,
        &state.lobby_session.runtime_view().snapshot,
    );
    queue_lobby_sounds(state);
    if pack_sync::poll(state) {
        if crate::screens::pack_sync::update(&mut state.pack_sync_overlay, dt) {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        return ThemeEffect::None;
    }
    if let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay {
        let outcome = tick_sync_song_hold(overlay);
        if outcome.play_hold_sfx {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        return ThemeEffect::None;
    }
    if matches!(state.sync_overlay, SyncOverlayState::Manual(_)) {
        return ThemeEffect::None;
    }
    if select_music_menu::update_replay_overlay(&mut state.replay_overlay, dt) {
        return ThemeEffect::None;
    }
    if let Some(overlay) = state.profile_switch_overlay.as_mut() {
        profile_boxes::update(overlay, dt);
        return ThemeEffect::None;
    }
    let reload_dirs = take_ready_song_reload_dirs(state);
    if !reload_dirs.is_empty() {
        return start_reload_song_dirs(state, reload_dirs);
    }

    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        return ThemeEffect::None;
    }

    if let ExitPromptState::Active {
        elapsed,
        switch_from,
        switch_elapsed,
        ..
    } = &mut state.exit_prompt
    {
        let dt = dt.max(0.0);
        *elapsed += dt;
        if switch_from.is_some() {
            *switch_elapsed += dt;
            if *switch_elapsed >= SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS {
                *switch_from = None;
                *switch_elapsed = 0.0;
            }
        }
    }

    select_music_menu::update_leaderboard_overlay(&mut state.leaderboard, dt);
    let download_count = state.downloads.len();
    select_music_menu::update_downloads_overlay(&mut state.downloads_overlay, download_count);
    select_music_menu::update_srpg_shop_overlay(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
    );

    state.time_since_selection_change += dt;
    if dt > 0.0 {
        state.selection_animation_timer += dt;
        if state.cdtitle_spin_elapsed < CDTITLE_SPIN_SECONDS {
            state.cdtitle_spin_elapsed =
                (state.cdtitle_spin_elapsed + dt).min(CDTITLE_SPIN_SECONDS);
        }
        state.cdtitle_anim_elapsed += dt;
        if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu
            && menu_state.focus_anim_elapsed < select_music_menu::FOCUS_TWEEN_SECONDS
        {
            menu_state.focus_anim_elapsed =
                (menu_state.focus_anim_elapsed + dt).min(select_music_menu::FOCUS_TWEEN_SECONDS);
        }
    }
    if state.select_music_menu.is_visible() || srpg_shop_overlay_visible(state) {
        update_overlay_nav_hold(state);
    }

    let wheel_moving = state.chance_lock_velocity.is_none() && advance_nav_hold(state, dt);
    if let Some(velocity) = &mut state.chance_lock_velocity
        && dt > 0.0
    {
        let dt = dt.clamp(0.0, 0.1);
        let offset = state.wheel_offset_from_selection.clamp(-0.3, 0.3);
        *velocity = (*velocity - 7.0 * offset) * (1.0 - 4.0 * dt);
        let offset = velocity.mul_add(dt, offset).clamp(-0.3, 0.3);
        if offset.abs() < 0.01 && velocity.abs() < 0.01 {
            *velocity = 0.0;
            state.wheel_offset_from_selection = 0.0;
        } else {
            state.wheel_offset_from_selection = offset;
        }
    } else if wheel_moving {
        match state.nav_key_held_direction {
            Some(dir) => music_wheel_update_hold_scroll(state, dt, dir),
            None => music_wheel_settle_offset(state, dt),
        }
    } else {
        music_wheel_settle_offset(state, dt);
    }

    let selection_changed = state.selected_index != state.prev_selected_index;
    let wheel_change_handled = std::mem::take(&mut state.wheel_change_sound_handled);
    if wheel_change_sound_due(
        &mut state.fast_wheel_sound_elapsed,
        wheel_moving && !state.entries.is_empty(),
        state.policy.interaction.wheel_switch_speed,
        dt,
    ) || selection_changed && !wheel_change_handled {
        queue_audio(state, AudioRequest::PlayUiCue(deadsync_theme::UiCue::Wheel));
    }
    if selection_changed {
        state.prev_selected_index = state.selected_index;
        state.time_since_selection_change = 0.0;
        state.step_artist_cycle_base = state.session_elapsed;
        state.cdtitle_spin_elapsed = 0.0;
        state.cdtitle_anim_elapsed = 0.0;

        if focused_song(state).is_none() {
            state.displayed_chart_p1 = None;
            state.displayed_chart_p2 = None;
        }

        if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned()
        {
            select_wheel_steps(state, song.as_ref());
        }
    }

    if matches!(
        state.entries.get(state.selected_index),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal))
    ) && allow_gs_fetch_for_selection(state)
    {
        prepare_portal_song(state);
    }
    let selected_song_for_cache = focused_song(state).cloned();
    if let Some(song) = selected_song_for_cache {
        let play_style = state.session.play_style;
        ensure_chart_cache_for_song(
            state,
            &song,
            play_style.chart_type(),
            play_style.is_versus(),
        );
    }

    sync_lobby_select_music(state);

    let overlays_block_delayed_updates = delayed_selection_updates_blocked(state);
    if overlays_block_delayed_updates && state.currently_playing_preview_song.is_some() {
        clear_preview(state);
    }

    maybe_clear_selected_pack_on_score(state, state.policy.interaction.new_pack_mode);

    // Keep banner/CDTitle aligned to the restored wheel selection even while
    // overlays are visible; only preview/GS fetches are paused under overlays.
    let selected_song = focused_song(state).cloned();
    clear_stale_preview(
        state,
        selected_song.as_ref(),
        state.policy.media.show_previews
            && !state.preview_music_muted
            && allow_gs_fetch_for_selection(state),
    );

    let selected_pack_banner = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.as_ref(),
        _ => None,
    };
    let new_banner = if state.policy.media.show_banners {
        selected_song
            .as_deref()
            .and_then(|song| song.banner_path.as_deref())
            .or_else(|| selected_pack_banner.map(Arc::as_ref))
    } else {
        None
    };
    let new_cdtitle = if state.policy.media.show_cdtitles {
        selected_song
            .as_deref()
            .and_then(|song| song.cdtitle_path.as_deref())
    } else {
        None
    };
    let new_folder_stats_banner_source = if state.policy.media.show_folder_stats {
        selected_group_header_for_folder_stats(state).and_then(|(_, _, path)| path)
    } else {
        None
    };
    let new_folder_stats_banner = new_folder_stats_banner_source.map(Arc::as_ref);
    let wheel_item_bg_layout = music_wheel::wheel_bg_layout(
        state.wheel_content_generation,
        state.entries.len(),
        state.selected_index,
        state.wheel_offset_from_selection,
        state.policy.media.song_select_bg_mode,
    );
    let wheel_item_bg_layout_changed = state.wheel_item_bg_layout != Some(wheel_item_bg_layout);

    if state
        .last_requested_banner_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_banner
    {
        state.last_requested_banner_source = if !state.policy.media.show_banners {
            None
        } else if let Some(song) = selected_song
            .as_ref()
            .filter(|song| song.banner_path.is_some())
        {
            Some(MediaPathSource::SongBanner(song.clone()))
        } else {
            selected_pack_banner.cloned().map(MediaPathSource::Shared)
        };
        state.banner_high_quality_requested = false;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(new_banner.map(Path::to_path_buf)),
        ));
    }
    if new_banner.is_some()
        && !state.banner_high_quality_requested
        && state.nav_key_held_direction.is_none()
        && state.wheel_offset_from_selection.abs() < 0.0001
    {
        state.banner_high_quality_requested = true;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(new_banner.map(Path::to_path_buf)),
        ));
    }
    if state
        .last_requested_cdtitle_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_cdtitle
    {
        if new_cdtitle.is_some() {
            state.cdtitle_spin_elapsed = 0.0;
            state.cdtitle_anim_elapsed = 0.0;
        }
        state.last_requested_cdtitle_source = if state.policy.media.show_cdtitles {
            selected_song
                .as_ref()
                .filter(|song| song.cdtitle_path.is_some())
                .cloned()
                .map(MediaPathSource::SongCdTitle)
        } else {
            None
        };
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::CdTitle(new_cdtitle.map(Path::to_path_buf)),
        ));
    }
    if state
        .last_requested_folder_stats_banner_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_folder_stats_banner
    {
        let request_path = new_folder_stats_banner.map(Path::to_path_buf);
        let retained_source = new_folder_stats_banner_source
            .cloned()
            .map(MediaPathSource::Shared);
        state.last_requested_folder_stats_banner_source = retained_source;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::PackBanner(request_path),
        ));
    }
    if wheel_item_bg_layout_changed {
        state.wheel_item_bg_layout = Some(wheel_item_bg_layout);
        if !music_wheel::visible_song_select_bg_paths_match(
            &state.entries,
            state.selected_index,
            state.wheel_offset_from_selection,
            state.policy.media.song_select_bg_mode,
            &state.last_requested_wheel_item_bg_paths,
        ) {
            let new_wheel_item_bg_paths = music_wheel::visible_song_select_bg_paths(
                &state.entries,
                state.selected_index,
                state.wheel_offset_from_selection,
                state.policy.media.song_select_bg_mode,
            );
            state.wheel_item_bg_revision += 1;
            state.wheel_item_bg_texture_keys.clear();
            state
                .wheel_item_bg_texture_keys
                .reserve(new_wheel_item_bg_paths.len());
            state.wheel_item_bg_texture_keys.extend(
                new_wheel_item_bg_paths
                    .iter()
                    .map(|path| Arc::<str>::from(path.to_string_lossy().as_ref())),
            );
            state
                .last_requested_wheel_item_bg_paths
                .clone_from(&new_wheel_item_bg_paths);
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::WheelItemBackgrounds(new_wheel_item_bg_paths),
            ));
        }
    }

    if overlays_block_delayed_updates {
        return ThemeEffect::None;
    }

    // --- Delayed Updates ---
    if state.policy.media.show_previews
        && !state.preview_music_muted
        && allow_gs_fetch_for_selection(state)
    {
        sync_preview_song(
            state,
            selected_song.as_ref(),
            state.policy.media.preview_loop,
            state.policy.media.preview_starts_immediately,
        );
    } else if state.currently_playing_preview_song.is_some() {
        clear_preview(state);
    }

    let mut pending_effect =
        maybe_prewarm_replaygain_for_pack(state, state.policy.media.replay_gain);

    if allow_gs_fetch_for_selection(state) {
        let play_style = state.session.play_style;
        let target_chart_type = play_style.chart_type();
        let presentation = state.policy.presentation;
        let show_select_music_leaderboards =
            presentation.show_scorebox && presentation.scorebox_cycle_enabled;

        if let Some(song) = selected_song.as_ref() {
            let is_versus = play_style.is_versus();
            ensure_chart_cache_for_song(state, song, target_chart_type, is_versus);

            if !displayed_chart_matches(
                state.displayed_chart_p1.as_ref(),
                song,
                state.cached_chart_ix_p1,
            ) {
                state.displayed_chart_p1 =
                    state.cached_chart_ix_p1.map(|chart_ix| DisplayedChart {
                        song: song.clone(),
                        chart_ix,
                    });
            }
            let desired_hash_p1 = state
                .cached_chart_ix_p1
                .map(|ix| song.charts[ix].short_hash.as_str());

            if state.last_requested_chart_hash.as_deref() != desired_hash_p1 {
                state.last_requested_chart_hash = desired_hash_p1.map(str::to_string);
                return prepend_pending_effect(
                    pending_effect,
                    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                        crate::SimplyLoveMediaRequest::DensityGraph {
                            slot: DensityGraphSlot::SelectMusicP1,
                            chart_opt: state.cached_chart_ix_p1.map(|ix| {
                                let c = &song.charts[ix];
                                DensityGraphSource {
                                    max_nps: c.max_nps,
                                    measure_nps_vec: c.measure_nps_vec.clone(),
                                    measure_seconds_vec: c.measure_seconds_vec.clone(),
                                    first_second: c.first_second,
                                    last_second: song.precise_last_second(),
                                }
                            }),
                        },
                    )),
                );
            }

            if is_versus {
                if !displayed_chart_matches(
                    state.displayed_chart_p2.as_ref(),
                    song,
                    state.cached_chart_ix_p2,
                ) {
                    state.displayed_chart_p2 =
                        state.cached_chart_ix_p2.map(|chart_ix| DisplayedChart {
                            song: song.clone(),
                            chart_ix,
                        });
                }
                let desired_hash_p2 = state
                    .cached_chart_ix_p2
                    .map(|ix| song.charts[ix].short_hash.as_str());

                if show_select_music_leaderboards {
                    let online_active = state.scoreboxes
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)]
                    .online_active;
                    if let Some(effect) = maybe_refresh_select_music_leaderboard(
                        &mut state.last_refreshed_leaderboard_hash_p2,
                        profile_data::PlayerSide::P2,
                        desired_hash_p2,
                        online_active,
                    ) {
                        pending_effect =
                            Some(prepend_pending_effect(pending_effect.take(), effect));
                    }
                }
                if state.last_requested_chart_hash_p2.as_deref() != desired_hash_p2 {
                    state.last_requested_chart_hash_p2 = desired_hash_p2.map(str::to_string);
                    return prepend_pending_effect(
                        pending_effect,
                        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                            crate::SimplyLoveMediaRequest::DensityGraph {
                                slot: DensityGraphSlot::SelectMusicP2,
                                chart_opt: state.cached_chart_ix_p2.map(|ix| {
                                    let c = &song.charts[ix];
                                    DensityGraphSource {
                                        max_nps: c.max_nps,
                                        measure_nps_vec: c.measure_nps_vec.clone(),
                                        measure_seconds_vec: c.measure_seconds_vec.clone(),
                                        first_second: c.first_second,
                                        last_second: song.precise_last_second(),
                                    }
                                }),
                            },
                        )),
                    );
                }
            } else {
                state.displayed_chart_p2 = None;
            }
            if show_select_music_leaderboards {
                let primary_side = if is_versus {
                    profile_data::PlayerSide::P1
                } else {
                    state.session.player_side
                };
                let online_active = state.scoreboxes
                    [profile_data::player_side_index(primary_side)]
                .online_active;
                if let Some(effect) = maybe_refresh_select_music_leaderboard(
                    &mut state.last_refreshed_leaderboard_hash,
                    primary_side,
                    desired_hash_p1,
                    online_active,
                ) {
                    pending_effect = Some(prepend_pending_effect(pending_effect.take(), effect));
                }
            }
        } else {
            state.displayed_chart_p1 = None;
            state.displayed_chart_p2 = None;
            state.cached_song = None;
            state.cached_chart_ix_p1 = None;
            state.cached_chart_ix_p2 = None;
            state.cached_edits = None;
            state.cached_standard_chart_ixs = [None; NUM_STANDARD_DIFFICULTIES];
        }
    }

    pending_effect.unwrap_or(ThemeEffect::None)
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}

pub fn trigger_immediate_refresh(state: &mut State) {
    state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.banner_high_quality_requested = false;
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
}

pub fn refresh_from_song_packs(state: &mut State, song_packs: Vec<SongPack>) {
    refresh_after_reload(state, song_packs);
}

pub fn release_chance_lock(state: &mut State) {
    if state.chance_lock_velocity.take().is_some() {
        state.wheel_offset_from_selection = 0.0;
        clear_nav_hold(state);
    }
}

pub fn reset_preview_after_gameplay(state: &mut State, history: SelectMusicHistoryView) {
    release_chance_lock(state);
    state.history = history;
    state.folder_stats.clear_summaries();
    state.panels.get_mut().folder_stats = Panel::default();
    let was_recent_sort = state.sort_mode == WheelSortMode::Recent;
    let was_popularity_sort = state.sort_mode == WheelSortMode::Popularity;
    refresh_recent_cache(state);
    refresh_popularity_cache(state);
    if was_recent_sort {
        state.sort_mode = WheelSortMode::Group;
        apply_wheel_sort(state, WheelSortMode::Recent);
    } else if was_popularity_sort {
        state.sort_mode = WheelSortMode::Group;
        apply_wheel_sort(state, WheelSortMode::Popularity);
    }
    state.currently_playing_preview_song = None;
    state.currently_playing_preview_start_sec = None;
    state.currently_playing_preview_length_sec = None;
    state.music_wheel_moved = false;
    // Treat evaluation -> SelectMusic like a fresh chart visit so the existing
    // scorebox snapshot stays visible while the current chart is refreshed.
    state.last_refreshed_leaderboard_hash = None;
    state.last_refreshed_leaderboard_hash_p2 = None;
    trigger_immediate_refresh(state);
}

pub fn prime_displayed_chart_data(state: &mut State) {
    let Some(song) = focused_song(state) else {
        state.displayed_chart_p1 = None;
        state.displayed_chart_p2 = None;
        return;
    };
    let song = song.clone();
    let play_style = state.session.play_style;
    let target_chart_type = play_style.chart_type();
    let is_versus = play_style.is_versus();
    ensure_chart_cache_for_song(state, &song, target_chart_type, is_versus);

    state.displayed_chart_p1 = state.cached_chart_ix_p1.map(|chart_ix| DisplayedChart {
        song: song.clone(),
        chart_ix,
    });
    state.displayed_chart_p2 = state
        .cached_chart_ix_p2
        .map(|chart_ix| DisplayedChart { song, chart_ix });
}

#[inline(always)]
pub fn allows_late_join(state: &State) -> bool {
    state.reload_ui.is_none()
        && state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && state.select_music_menu.is_hidden()
        && matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        && matches!(
            state.replay_overlay,
            select_music_menu::ReplayOverlayState::Hidden
        )
        && matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        && state.profile_switch_overlay.is_none()
        && !state.test_input_overlay_visible
        && !state.pad_config_overlay_visible
}

pub fn sync_song_launch_prompt(state: &mut State, prompt: SongLaunchPrompt) {
    state.song_launch_prompt = prompt;
}

pub fn stop_song_launch_preview(state: &mut State, effects: &mut Vec<ThemeEffect>) {
    clear_preview(state);
    append_pending_runtime(state, ThemeEffect::None, effects);
}

// Fast non-allocating formatters where possible
fn format_padded_time(seconds: f32) -> Arc<str> {
    let s = if !seconds.is_finite() || seconds < 0.0 {
        0_u64
    } else {
        seconds as u64
    };
    let key = s.min(u64::from(u32::MAX)) as u32;
    cached_last_text(&PADDED_TIME_LAST, key, || format_padded_time_hashed(key))
}

fn format_padded_time_hashed(key: u32) -> Arc<str> {
    cached_text(&PADDED_TIME_CACHE, key, TEXT_CACHE_LIMIT, || {
        let s = u64::from(key);
        let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
        if s < 3600 {
            format!("{m:02}:{sec:02}")
        } else if s < 36000 {
            format!("{h}:{m:02}:{sec:02}")
        } else {
            format!("{h:02}:{m:02}:{sec:02}")
        }
    })
}

fn format_chart_length(seconds: i32) -> Arc<str> {
    let key = seconds.max(0);
    cached_last_text(&CHART_LENGTH_LAST, key, || format_chart_length_hashed(key))
}

fn format_chart_length_hashed(key: i32) -> Arc<str> {
    cached_text(&CHART_LENGTH_CACHE, key, TEXT_CACHE_LIMIT, || {
        let s = key as u64;
        let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    })
}

#[inline(always)]
fn allow_gs_fetch_for_selection(state: &State) -> bool {
    (state.chance_lock_velocity.is_some()
        || (state.nav_key_held_direction.is_none()
            && state.wheel_offset_from_selection.abs() < 0.0001))
        && state.time_since_selection_change >= PREVIEW_DELAY_SECONDS
}

#[inline(always)]
const fn delayed_selection_updates_blocked(state: &State) -> bool {
    state.song_delete_prompt.is_some()
        || state.select_music_menu.is_visible()
        || !matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        || !matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        || !matches!(
            state.downloads_overlay,
            select_music_menu::DownloadsOverlayState::Hidden
        )
        || !matches!(
            state.srpg_shop_overlay,
            select_music_menu::SrpgShopOverlayState::Hidden
        )
        || !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden)
        || !matches!(
            state.pack_sync_overlay,
            crate::screens::pack_sync::OverlayState::Hidden
        )
        || !matches!(state.sync_overlay, SyncOverlayState::Hidden)
        || !matches!(
            state.replay_overlay,
            select_music_menu::ReplayOverlayState::Hidden
        )
        || state.profile_switch_overlay.is_some()
        || state.test_input_overlay_visible
        || state.pad_config_overlay_visible
}

#[inline(always)]
fn maybe_refresh_select_music_leaderboard(
    last_refreshed_hash: &mut Option<String>,
    side: profile_data::PlayerSide,
    chart_hash: Option<&str>,
    online_active: bool,
) -> Option<ThemeEffect> {
    let Some(chart_hash) = chart_hash else {
        return None;
    };
    if last_refreshed_hash.as_deref() == Some(chart_hash) || !online_active {
        return None;
    }
    *last_refreshed_hash = Some(chart_hash.to_string());
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Online(
            crate::SimplyLoveOnlineRequest::RefreshPlayerLeaderboard {
                chart_hash: chart_hash.to_string(),
                side,
                max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
            },
        ),
    ))
}

fn step_artist_values(chart: &ChartData) -> ([&str; 3], usize) {
    let candidates: [&str; 3] = [
        chart.step_artist.as_str(),
        chart.description.as_str(),
        chart.chart_name.as_str(),
    ];
    let mut non_empty = [""; 3];
    let mut count = 0usize;
    for s in candidates {
        if !s.trim().is_empty() && !non_empty[..count].contains(&s) {
            non_empty[count] = s;
            count += 1;
        }
    }
    (non_empty, count)
}

fn step_artist_cycle(elapsed: f32) -> usize {
    (elapsed / STEP_ARTIST_CYCLE_SECONDS).floor().max(0.0) as usize
}

/// Selects the step artist display text for a chart, cycling through non-empty
/// values of [`step_artist`, description, `chart_name`] every 2 seconds, matching
/// Simply Love / `ITGMania` behavior.
fn step_artist_cycle_text(chart: &ChartData, cycle_elapsed: f32) -> &str {
    let (non_empty, count) = step_artist_values(chart);
    match count {
        0 => "",
        1 => non_empty[0],
        n => {
            let idx = step_artist_cycle(cycle_elapsed) % n;
            non_empty[idx]
        }
    }
}

fn step_artist_expanded_text(chart: &ChartData) -> (Arc<str>, usize) {
    let (values, count) = step_artist_values(chart);
    if count == 0 {
        return (cached_str_ref(""), 0);
    }
    let mut text = String::with_capacity(values.iter().take(count).map(|s| s.len() + 1).sum());
    for value in values.iter().take(count) {
        text.push_str(value);
        text.push('\n');
    }
    (cached_str_ref(&text), count)
}

fn push_sl_select_music_bg_flash(actors: &mut Vec<Actor>, selection_animation_timer: f32) {
    if selection_animation_timer > SL_BG_FLASH_TOTAL_SECONDS {
        return;
    }
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(-98):
        sleep(SL_BG_FLASH_SLEEP_SECONDS):
        linear(SL_BG_FLASH_FADE_SECONDS): alpha(0.0):
        linear(0.0): visible(false)
    ));
}

fn push_sl_select_music_wheel_cascade_mask(
    actors: &mut Vec<Actor>,
    selection_animation_timer: f32,
) {
    if selection_animation_timer > SL_WHEEL_CASCADE_TOTAL_SECONDS {
        return;
    }
    let n = SL_WHEEL_CASCADE_NUM_VISIBLE_ITEMS;
    let count = SL_WHEEL_CASCADE_ITEM_COUNT;
    actors.reserve(count * 2);

    let slot_spacing = screen_height() / n as f32;
    let item_half_h = slot_spacing * 0.5;
    let x = screen_width().mul_add(0.25, screen_center_x());
    let w = screen_width() * 0.5;

    for i in 1..=count {
        let t_sleep = i as f32 * SL_WHEEL_CASCADE_DELAY_STEP_SECONDS;
        let y_base = slot_spacing * i as f32;

        // upper half mask
        actors.push(act!(quad:
            tweensalt(i):
            align(0.5, 0.5):
            xy(x, SL_WHEEL_CASCADE_ROW_Y_UPPER + y_base):
            zoomto(w, item_half_h):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(SL_WHEEL_CASCADE_Z):
            cropbottom(0.0):
            sleep(t_sleep):
            linear(SL_WHEEL_CASCADE_REVEAL_SECONDS): cropbottom(1.0): alpha(SL_WHEEL_CASCADE_FINAL_ALPHA):
            linear(0.0): visible(false)
        ));

        // lower half mask
        actors.push(act!(quad:
            tweensalt(i):
            align(0.5, 0.5):
            xy(x, SL_WHEEL_CASCADE_ROW_Y_LOWER + y_base):
            zoomto(w, item_half_h):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(SL_WHEEL_CASCADE_Z):
            croptop(0.0):
            sleep(t_sleep):
            linear(SL_WHEEL_CASCADE_REVEAL_SECONDS): croptop(1.0): alpha(SL_WHEEL_CASCADE_FINAL_ALPHA):
            linear(0.0): visible(false)
        ));
    }
}

#[cfg(test)]
fn test_folder_stats_song(index: usize) -> Arc<SongData> {
    let mut song = (*test_media_song(index)).clone();
    song.banner_path = None;
    song.background_path = None;
    song.cdtitle_path = None;
    song.charts = STANDARD_DIFFICULTY_NAMES
        .iter()
        .enumerate()
        .map(|(difficulty_index, difficulty)| ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: (*difficulty).to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 9,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: format!("test-{index:04}-{difficulty_index}"),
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
            has_note_data: true,
            has_chart_attacks: false,
            possible_grade_points: 0,
            holds_total: 0,
            rolls_total: 0,
            mines_total: 0,
            display_bpm: None,
            min_bpm: 120.0,
            max_bpm: 120.0,
        })
        .collect();
    Arc::new(song)
}

#[cfg(test)]
fn test_media_song(index: usize) -> Arc<SongData> {
    Arc::new(SongData {
        simfile_path: PathBuf::from(format!("Songs/Test/Song{index}/song.ssc")),
        title: format!("Media test song {index}"),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: "Test".to_string(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: Some(PathBuf::from(format!("Songs/Bench/Song{index}/banner.png"))),
        background_path: Some(PathBuf::from(format!(
            "Songs/Bench/Song{index}/background.png"
        ))),
        background_changes: Vec::new(),
        background_layer2_changes: Vec::new(),
        foreground_changes: Vec::new(),
        background_lua_changes: Vec::new(),
        foreground_lua_changes: Vec::new(),
        has_lua: false,
        cdtitle_path: Some(PathBuf::from(format!(
            "Songs/Bench/Song{index}/cdtitle.png"
        ))),
        music_path: None,
        display_bpm: "120".to_string(),
        offset: 0.0,
        sample_start: None,
        sample_length: None,
        min_bpm: 120.0,
        max_bpm: 120.0,
        normalized_bpms: "120".to_string(),
        song_timing: None,
        music_length_seconds: 120.0,
        first_second: 0.0,
        total_length_seconds: 120,
        precise_last_second_seconds: 120.0,
        precise_note_first_second_seconds: None,
        precise_note_last_second_seconds: Some(120.0),
        last_second_hint: 0.0,
        charts: Vec::new(),
    })
}

fn push_folder_stats_overlay(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    side: profile_data::PlayerSide,
    display_name: &str,
    target_chart_type: &str,
    chart: Option<&ChartData>,
    preferred_difficulty_index: usize,
    is_versus: bool,
) {
    if !state.session.side_joined(side)
        || state.session.side_guest(side)
        || display_name.trim().is_empty()
    {
        return;
    }
    let Some((pack_index, group_name, _)) = selected_group_header_for_folder_stats(state) else {
        return;
    };
    let difficulty = chart
        .map(|c| c.difficulty.as_str())
        .unwrap_or_else(|| folder_stats_preferred_difficulty(preferred_difficulty_index));
    let summary =
        build_folder_stats_summary(state, pack_index, side, target_chart_type, difficulty);

    let not_wide = screen_width() / screen_height().max(1.0) < 16.0 / 9.0;
    let source_w = if not_wide { 314.0 } else { 418.0 };
    let source_h = if not_wide { 123.0 } else { 164.0 };
    let scale = 0.45;
    let frame_w = source_w * scale;
    let frame_h = source_h * scale;
    let x = if is_versus && side == profile_data::PlayerSide::P1 {
        screen_center_x() * 1.305
    } else {
        screen_center_x() * 1.77
    };
    let y = screen_center_y() * 0.3;
    let cx = frame_w * 0.5;
    let cy = frame_h * 0.5;
    let sx = |local_x: f32| local_x.mul_add(scale, cx);
    let sy = |local_y: f32| local_y.mul_add(scale, cy);
    let accent = color::decorative_rgba(state.active_color_index);
    let font_key = machine_font_key(state.policy.machine_font, FontRole::Normal);

    let mut children = Vec::with_capacity(18);
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize((source_w + 2.0) * scale, (source_h + 2.0) * scale):
        z(120):
        diffuse(accent[0], accent[1], accent[2], accent[3])
    ));
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize(frame_w, frame_h):
        z(121):
        diffuse(0.0, 0.0, 0.0, 1.0)
    ));
    if let Some(key) = state.folder_stats.packs[pack_index]
        .banner_texture_key
        .as_ref()
        && asset_manager.has_texture_key(key)
    {
        children.push(act!(sprite(Arc::clone(key)):
            align(0.5, 0.5):
            xy(cx, cy):
            setsize(frame_w, frame_h):
            z(122)
        ));
    }
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize(frame_w, frame_h):
        z(123):
        diffuse(0.0, 0.0, 0.0, 0.8)
    ));

    let folder_zoom = if not_wide { 1.5 } else { 2.0 } * scale;
    let folder_y = if not_wide { -50.0 } else { -60.0 };
    children.push(act!(text:
        font(font_key):
        settext(cached_str_ref(group_name)):
        align(0.5, 0.5):
        xy(cx, sy(folder_y)):
        maxwidth(200.0):
        zoom(folder_zoom):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));
    children.push(act!(text:
        font(font_key):
        settext(cached_str_ref(display_name)):
        align(0.5, 0.5):
        xy(cx, sy(-20.0)):
        maxwidth(200.0):
        zoom(folder_zoom):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));

    let total_text = Arc::<str>::from(format!(
        "Total {}: {}/{}",
        score_data::folder_stats_difficulty_label(difficulty),
        summary.passes,
        summary.count_charts
    ));
    children.push(act!(text:
        font(font_key):
        settext(total_text):
        align(0.5, 0.5):
        xy(cx, sy(15.0)):
        zoom((if not_wide { 0.94 } else { 1.25 }) * scale):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));

    if summary.best_grade > 0 {
        let best_grade = f32::from(summary.best_grade);
        let column_w = if not_wide {
            310.0 / best_grade
        } else {
            400.0 / best_grade
        };
        let grade_y = if not_wide { 45.0 } else { 52.0 };
        let count_dx = if not_wide { 15.0 } else { 20.0 };
        let icon_dx = if not_wide { -15.0 } else { -20.0 };
        let count_zoom = if not_wide { 1.05 } else { 1.4 } * scale;
        let icon_zoom = if not_wide { 0.38 } else { 0.5 } * scale;
        for bucket in 0..score_data::FOLDER_STATS_STAR_BUCKETS {
            let required_grade = (score_data::FOLDER_STATS_STAR_BUCKETS - bucket) as u8;
            if summary.best_grade < required_grade {
                continue;
            }
            let column_ix =
                bucket as f32 - (score_data::FOLDER_STATS_STAR_BUCKETS as f32 - best_grade) + 0.5;
            let base_x = -(column_w * best_grade * 0.5) + column_w * column_ix;
            children.push(act!(text:
                font(font_key):
                settext(cached_u32_text(summary.star_counts[bucket])):
                align(0.5, 0.5):
                xy(sx(base_x + count_dx), sy(grade_y)):
                zoom(count_zoom):
                z(124):
                diffuse(1.0, 1.0, 1.0, 1.0)
            ));
            let mut grade_actor = act!(sprite("grades/grades 1x19.png"):
                align(0.5, 0.5):
                xy(sx(base_x + icon_dx), sy(grade_y)):
                zoom(icon_zoom):
                z(124):
                visible(true)
            );
            if let Actor::Sprite { cell, .. } = &mut grade_actor {
                *cell = Some((bucket as u32, u32::MAX));
            }
            children.push(grade_actor);
        }
    }

    actors.push(Actor::Frame {
        align: [0.0, 0.0],
        offset: [x - frame_w * 0.5, y - frame_h * 0.5],
        size: [SizeSpec::Px(frame_w), SizeSpec::Px(frame_h)],
        background: None,
        z: 118,
        children,
    });
}

#[inline(always)]
const fn solo_runtime_side(
    play_style: profile_data::PlayStyle,
    session_side: profile_data::PlayerSide,
) -> profile_data::PlayerSide {
    if profile_data::runtime_player_is_p2(play_style, session_side) {
        profile_data::PlayerSide::P2
    } else {
        profile_data::PlayerSide::P1
    }
}

#[inline(always)]
fn selected_chart_cache_matches(state: &State, play_style: profile_data::PlayStyle) -> bool {
    let Some(song) = focused_song(state) else {
        return false;
    };
    state
        .cached_song
        .as_ref()
        .is_some_and(|cached_song| Arc::ptr_eq(cached_song, song))
        && state.cached_chart_type == play_style.chart_type()
}

fn immediate_selected_charts(
    state: &State,
    play_style: profile_data::PlayStyle,
) -> [Option<&ChartData>; 2] {
    let Some(song) = focused_song(state) else {
        return [None, None];
    };
    if !selected_chart_cache_matches(state, play_style) {
        return [None, None];
    }
    let p1 = state
        .cached_chart_ix_p1
        .and_then(|chart_ix| song.charts.get(chart_ix));
    let p2 = play_style
        .is_versus()
        .then(|| {
            state
                .cached_chart_ix_p2
                .and_then(|chart_ix| song.charts.get(chart_ix))
        })
        .flatten();
    [p1, p2]
}

/// Compact exact identity for the inputs used to build the fixed wheel
/// request. Score/profile generations remain shell-owned and are checked
/// alongside this token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicWheelRuntimeToken {
    content_generation: u64,
    selected_index: usize,
    preferred_difficulty: [usize; 2],
    cached_chart_ix: [Option<usize>; 2],
    chart_cache_matches: bool,
    play_style: profile_data::PlayStyle,
    fetch_allowed: bool,
    policy: crate::views::SelectMusicWheelPolicyView,
    show_golf_pars: bool,
}

pub fn music_wheel_runtime_token(state: &State) -> MusicWheelRuntimeToken {
    let play_style = state.session.play_style;
    MusicWheelRuntimeToken {
        content_generation: state.wheel_content_generation,
        selected_index: state.selected_index,
        preferred_difficulty: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        cached_chart_ix: [state.cached_chart_ix_p1, state.cached_chart_ix_p2],
        chart_cache_matches: selected_chart_cache_matches(state, play_style),
        play_style,
        fetch_allowed: allow_gs_fetch_for_selection(state),
        policy: state.policy.wheel,
        show_golf_pars: state.policy.presentation.show_golf_pars,
    }
}

pub fn scorebox_runtime_request(state: &State) -> SelectMusicScoreboxRequest<'_> {
    let charts = immediate_selected_charts(state, state.session.play_style);
    SelectMusicScoreboxRequest {
        chart_hashes: charts.map(|chart| chart.map(|chart| chart.short_hash.as_str())),
        leaderboards_allowed: allow_gs_fetch_for_selection(state),
        max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
    }
}

pub fn leaderboard_runtime_request(state: &State) -> Option<SelectMusicLeaderboardRequest<'_>> {
    select_music_menu::leaderboard_runtime_request(&state.leaderboard)
}

pub fn music_wheel_runtime_request(state: &State) -> MusicWheelRuntimeRequest<'_> {
    let policy = state.policy.wheel;
    let play_style = state.session.play_style;
    let charts = immediate_selected_charts(state, play_style);
    let slots = music_wheel::runtime_slot_requests(
        &state.entries,
        state.selected_index,
        charts,
        [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        play_style,
        Some(&state.wheel_song_meta),
        music_wheel::WheelSlotOptions {
            sort_meter: meter_sort_section_meter(
                state.sort_mode,
                state.expanded_pack_name.as_deref(),
            ),
            show_golf_pars: state.policy.presentation.show_golf_pars,
        },
    );
    let (selected_chart_hashes, selected_is_srpg, selected_is_itl) =
        match slots[MUSIC_WHEEL_SLOT_COUNT / 2] {
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes,
                is_srpg_event,
                is_itl_event,
                ..
            } => (chart_hashes, is_srpg_event, is_itl_event),
            _ => ([None, None], false, false),
        };
    let (fetch_itl_rank, fetch_itl_score, fetch_srpg_score) = music_wheel::itl_fetch_flags(
        allow_gs_fetch_for_selection(state),
        policy.itl_rank_mode,
        policy.score_mode,
        selected_is_srpg,
        selected_is_itl,
    );
    let sides = std::array::from_fn(|side_idx| MusicWheelSideRuntimeRequest {
        chart_hash: selected_chart_hashes[side_idx],
        fetch_itl_rank,
        fetch_itl_score,
        fetch_srpg_score,
    });
    let rank_source = match policy.itl_rank_mode {
        deadsync_config::theme::SelectMusicItlRankMode::None => MusicWheelRankSource::None,
        deadsync_config::theme::SelectMusicItlRankMode::Chart => MusicWheelRankSource::Chart,
        deadsync_config::theme::SelectMusicItlRankMode::Overall => MusicWheelRankSource::Overall,
    };
    MusicWheelRuntimeRequest {
        read_scores: policy.show_grades || policy.show_lamps,
        rank_source,
        score_mode: policy.score_mode,
        score_type: policy.score_type,
        show_failed_scores: policy.show_failed_scores,
        sides,
        slots,
    }
}

#[inline(always)]
fn banner_texture_key(state: &State) -> Arc<str> {
    if state.policy.media.show_banners {
        state.current_banner_key.clone()
    } else {
        fallback_banner_key(state.active_color_index)
    }
}

fn push_flat_breakdown_child(
    out: &mut Vec<Actor>,
    mut actor: Actor,
    parent_x: f32,
    parent_y: f32,
    parent_z: i16,
) {
    match &mut actor {
        Actor::Sprite { offset, z, .. }
        | Actor::Text { offset, z, .. }
        | Actor::Mesh { offset, z, .. } => {
            offset[0] += parent_x;
            offset[1] += parent_y;
            *z = parent_z.saturating_add(*z);
        }
        _ => unreachable!("breakdown panels only contain sprite, text, and mesh children"),
    }
    out.push(actor);
}

fn push_heart_rates(
    actors: &mut Vec<Actor>,
    view: heart_rate::HeartRateView,
    elapsed: f32,
    solo_side: profile_data::PlayerSide,
    is_versus: bool,
    chart_info_cx: f32,
    panel_w: f32,
    single_pattern_y: f32,
) {
    if !is_wide() {
        return;
    }
    let slots = [
        Some((
            if is_versus {
                profile_data::PlayerSide::P1
            } else {
                solo_side
            },
            if is_versus {
                screen_center_y() + 23.0
            } else {
                single_pattern_y
            },
        )),
        is_versus.then_some((profile_data::PlayerSide::P2, screen_center_y() + 111.0)),
    ];
    let panel_left = panel_w.mul_add(-0.5, chart_info_cx);
    // The BPM text extends to the right of the heart, so offset the anchor to
    // center the complete three-digit readout within the left gutter.
    let x = (panel_left * 0.5 - 11.0).max(12.0);
    for (side, y) in slots.into_iter().flatten() {
        let reading = view.players[profile_data::player_side_index(side)];
        if reading.configured && reading.connected {
            heart_rate::push(
                actors,
                reading,
                heart_rate::text(reading.bpm),
                elapsed,
                x,
                y,
                0.8,
                121,
            );
        }
    }
}

#[cfg(test)]
mod select_heart_rate_tests {
    use super::push_heart_rates;
    use crate::screens::components::shared::heart_rate::{HeartRatePlayerView, HeartRateView};
    use deadlib_present::actors::Actor;
    use deadlib_present::space::{
        Metrics, screen_center_x, set_current_metrics, set_current_window_px,
    };
    use deadsync_profile::PlayerSide;

    const CONNECTED: HeartRatePlayerView = HeartRatePlayerView {
        configured: true,
        connected: true,
        bpm: Some(108),
        max_heart_rate: 190,
    };

    #[test]
    fn connected_monitor_renders_left_of_wide_pattern_panel() {
        set_current_metrics(Metrics::centered(768.0, 480.0));
        set_current_window_px(768, 480);
        let mut actors = Vec::new();
        let chart_info_cx = screen_center_x() - 187.0;
        push_heart_rates(
            &mut actors,
            HeartRateView {
                players: [CONNECTED, HeartRatePlayerView::default()],
            },
            1.0,
            PlayerSide::P1,
            false,
            chart_info_cx,
            286.0,
            351.0,
        );

        assert_eq!(actors.len(), 2);
        let Actor::Sprite { offset, .. } = &actors[0] else {
            panic!("heart-rate readout should start with its heart sprite");
        };
        assert!((offset[0] - 16.0).abs() < 0.001);
        assert!(offset[0] < 286.0f32.mul_add(-0.5, chart_info_cx));
    }

    #[test]
    fn monitor_stays_hidden_on_four_three_and_when_disconnected() {
        let mut actors = Vec::new();
        let view = HeartRateView {
            players: [CONNECTED, HeartRatePlayerView::default()],
        };
        set_current_metrics(Metrics::centered(640.0, 480.0));
        set_current_window_px(640, 480);
        push_heart_rates(
            &mut actors,
            view,
            1.0,
            PlayerSide::P1,
            false,
            138.0,
            276.0,
            351.0,
        );
        assert!(actors.is_empty());

        set_current_metrics(Metrics::centered(854.0, 480.0));
        set_current_window_px(854, 480);
        let disconnected = HeartRateView {
            players: [
                HeartRatePlayerView {
                    connected: false,
                    ..CONNECTED
                },
                HeartRatePlayerView::default(),
            ],
        };
        push_heart_rates(
            &mut actors,
            disconnected,
            1.0,
            PlayerSide::P1,
            false,
            240.0,
            286.0,
            351.0,
        );
        assert!(actors.is_empty());
    }
}

/// The selected wheel row and its charts. The addresses belong to songs that the
/// panel holds on to.
#[derive(Clone, Copy, PartialEq)]
struct PanelSelection {
    wheel_content_generation: u64,
    entries: (usize, usize),
    selected_index: usize,
    focused_song: usize,
    charts: [usize; 2],
    preferred_difficulty: [usize; 2],
}

impl PanelSelection {
    fn new(state: &State, charts: [Option<&ChartData>; 2]) -> Self {
        Self {
            wheel_content_generation: state.wheel_content_generation,
            entries: (address(state.entries.as_slice()), state.entries.len()),
            selected_index: state.selected_index,
            focused_song: focused_song(state).map_or(0, |song| address(&**song)),
            charts: charts.map(|chart| chart.map_or(0, address)),
            preferred_difficulty: [
                state.preferred_difficulty_index,
                state.p2_preferred_difficulty_index,
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct HeaderInput {
    screen: PanelScreen,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    session: SelectMusicSessionView,
    names: [usize; 2],
    avatars: [usize; 2],
    chip: Option<request_chip::RequestChip>,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
    timers: [Option<u64>; 2],
    stage_number: Option<usize>,
    banner: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct FolderStatsInput {
    screen: PanelScreen,
    selection: PanelSelection,
    session: SelectMusicSessionView,
    names: [usize; 2],
    sort_mode: WheelSortMode,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
}

/// One side of the pane under the chart panels.
#[derive(Clone, Copy, PartialEq)]
struct PaneScoresInput {
    presentation: u64,
    online_active: bool,
    show_ex_score: bool,
    chart_matches: bool,
    within_loading_grace: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct ChartPanelsInput {
    screen: PanelScreen,
    selection: PanelSelection,
    session: SelectMusicSessionView,
    presentation: crate::views::SelectMusicPresentationPolicyView,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
    random_bpm_cycle: Option<u32>,
    step_artist_cycle: usize,
    displayed_charts: [Option<(usize, usize)>; 2],
    graphs: [usize; 2],
    markers: [bool; 2],
    pattern_info: [bool; 2],
    allow_gs_fetch: bool,
    scores: [PaneScoresInput; 2],
}

#[derive(Clone, Copy, PartialEq)]
struct WheelInput {
    screen: PanelScreen,
    selection: PanelSelection,
    session: SelectMusicSessionView,
    presentation: crate::views::SelectMusicPresentationPolicyView,
    policy: crate::views::SelectMusicWheelPolicyView,
    song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode,
    active_color_index: i32,
    machine_font: deadsync_config::theme::MachineFont,
    chart_cache: (usize, &'static str, usize),
    selected_steps: [usize; 2],
    offset_from_selection: f32,
    sort_mode: WheelSortMode,
    runtime_revision: u64,
    item_bg_revision: u64,
    expanded: [usize; 2],
    new_packs: usize,
}

/// The parts of this screen that mostly stand still. Each is composed again only
/// when its input changes.
#[derive(Default)]
struct SelectMusicPanels {
    header: Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    folder_stats: Panel<FolderStatsInput, (SelectMusicProfileView, Option<Arc<SongData>>)>,
    charts: Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    wheel: Panel<WheelInput, WheelHold, music_wheel::Pulse>,
}

type ChartPanelsHold = (
    Option<Arc<SongData>>,
    [Option<DisplayedChart>; 2],
    [Option<Arc<[MeshVertex]>>; 2],
);
type WheelHold = ([Option<Arc<SongData>>; 2], [Option<Arc<str>>; 2]);

fn step_artist_expanded(state: &State) -> bool {
    !state.session.play_style.is_versus()
        && matches!(
            state.policy.presentation.step_artist_box_mode,
            deadsync_config::theme::SelectMusicStepArtistBoxMode::Expanded
        )
}

fn chart_panel_width() -> f32 {
    if is_wide() { 286.0 } else { 276.0 }
}

fn chart_panel_center_x() -> f32 {
    screen_center_x() - 182.0 - if is_wide() { 5.0 } else { 0.0 }
}

fn chart_graph_left() -> f32 {
    0.5f32.mul_add(-chart_panel_width(), chart_panel_center_x())
}

fn single_pattern_panel_y(step_artist_expanded: bool, is_p2_single: bool) -> f32 {
    screen_center_y()
        + if step_artist_expanded {
            if is_p2_single { 28.0 } else { 120.0 }
        } else if is_p2_single {
            23.0
        } else {
            111.0
        }
}

fn steps_list_center() -> [f32; 2] {
    [screen_center_x() - 26.0, screen_center_y() + 67.0]
}

fn selected_difficulty_rows(
    state: &State,
) -> (
    [SelectMusicDifficultyRow<'_>; SELECT_MUSIC_DIFFICULTY_ROWS],
    [usize; MAX_PLAYERS],
) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song),
        _ => None,
    };
    difficulty_rows(state, song)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(256);
    state.labels.borrow_mut().sync();
    let side = state.session.player_side;
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, side);
    let is_p2_single = profile_data::is_single_p2_side(play_style, side);
    let is_versus = play_style.is_versus();
    let charts = immediate_selected_charts(state, play_style);
    let screen = PanelScreen::current(asset_manager);
    let selection = PanelSelection::new(state, charts);
    let panels = &mut *state.panels.borrow_mut();

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy: visual_policy.music_selection_background(),
        },
    );
    push_sl_select_music_bg_flash(actors, state.selection_animation_timer);

    push_header_panel(
        &mut panels.header,
        actors,
        state,
        asset_manager,
        screen,
        stage_number,
        visual_policy,
    );
    push_cdtitle(actors, state, asset_manager);
    push_music_rate_banner(actors, state.session.music_rate);
    if state.policy.media.show_folder_stats {
        panels.folder_stats.push(
            actors,
            FolderStatsInput {
                screen,
                selection,
                session: state.session,
                names: state
                    .profiles
                    .display_names
                    .each_ref()
                    .map(|name| address(&**name)),
                sort_mode: state.sort_mode,
                active_color_index: state.active_color_index,
                machine_font: state.policy.machine_font,
            },
            || (state.profiles.clone(), focused_song(state).cloned()),
            |actors, _| push_folder_stats(actors, state, asset_manager, charts),
            |(), _| {},
        );
    }
    push_chart_panels_panel(
        &mut panels.charts,
        actors,
        state,
        asset_manager,
        screen,
        selection,
        charts,
    );
    push_heart_rates(
        actors,
        state.heart_rate_view,
        state.session_elapsed,
        solo_side,
        is_versus,
        chart_panel_center_x(),
        chart_panel_width(),
        single_pattern_panel_y(step_artist_expanded(state), is_p2_single),
    );

    let selection_animation_beat = selection_anim_beat(state);
    push_wheel_panel(
        &mut panels.wheel,
        actors,
        state,
        screen,
        selection,
        selection_animation_beat,
    );
    push_sl_select_music_wheel_cascade_mask(actors, state.selection_animation_timer);
    push_scoreboxes(actors, state, charts);
    push_difficulty_arrows(actors, state, selection_animation_beat);

    push_select_music_overlays(actors, state, asset_manager, visual_policy, true, None);
}

fn push_header_panel(
    panel: &mut Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let presentation = state.policy.presentation;
    let profiles = &state.profiles;
    let chip = requests::chip(state);
    let banner = banner_texture_key(state);
    let input = HeaderInput {
        screen,
        visual_policy,
        session: state.session,
        names: profiles
            .display_names
            .each_ref()
            .map(|name| address(&**name)),
        avatars: profiles
            .avatar_texture_keys
            .each_ref()
            .map(|key| key.as_deref().map_or(0, address)),
        chip: chip.map(request_chip::RequestChip::at_rest),
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        timers: [
            Some(state.session_timer.second()),
            presentation
                .show_gameplay_timer
                .then(|| state.gameplay_timer.second()),
        ],
        stage_number: presentation.show_stage_display.then_some(stage_number),
        banner: address(&*banner),
    };
    panel.push(
        actors,
        input,
        || (profiles.clone(), Arc::clone(&banner)),
        |actors, _| {
            push_header(
                actors,
                state,
                asset_manager,
                stage_number,
                visual_policy,
                chip,
                &banner,
            );
        },
        |(), _| {},
    );
}

/// The bars, the pending-requests chip, the timers, the pads and the banner.
fn push_header(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    chip: Option<request_chip::RequestChip>,
    banner: &Arc<str>,
) {
    let labels = state.labels.borrow();
    let presentation = state.policy.presentation;
    let players = std::array::from_fn(|idx| screen_bars::Player {
        joined: state.session.joined[idx],
        guest: state.session.guest[idx],
        display_name: &state.profiles.display_names[idx],
        avatar_texture_key: state.profiles.avatar_texture_keys[idx].as_deref(),
    });
    screen_bars::push(actors, labels.title.as_ref(), players, visual_policy);
    if let Some(chip) = chip {
        screen_bars::push_request_chip(
            actors,
            players,
            chip,
            color::simply_love_rgba(state.active_color_index),
            asset_manager,
        );
    }

    // Timer (zmod parity: optional gameplay timer to the right of session timer).
    actors.push(timers::build_session(
        &state.session_timer,
        state.policy.machine_font,
    ));
    if presentation.show_stage_display {
        actors.push(screen_bars::build_stage_display(
            stage_number,
            state.policy.machine_font,
        ));
    }
    if presentation.show_gameplay_timer {
        actors.push(timers::build_gameplay(
            &state.gameplay_timer,
            state.policy.machine_font,
        ));
    }

    // Pads
    {
        actors.push(mode_pads::build_label("DS", state.policy.machine_font));
        actors.extend(mode_pads::build(
            state.session.play_style,
            state.session.joined,
        ));
    }

    // Banner
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    actors.push(shared_banner::sprite(
        Arc::clone(banner),
        banner_cx,
        banner_cy,
        BANNER_NATIVE_WIDTH,
        BANNER_NATIVE_HEIGHT,
        banner_zoom,
        51,
    ));
}

fn banner_layout() -> [f32; 3] {
    if is_wide() {
        [0.7655, screen_center_x() - 170.0, 96.0]
    } else {
        [0.75, screen_center_x() - 166.0, 96.0]
    }
}

fn push_cdtitle(actors: &mut Vec<Actor>, state: &State, asset_manager: &dyn AssetView) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if state.policy.media.show_cdtitles
        && let Some(cdtitle_key) = state.current_cdtitle_key.as_ref()
        && asset_manager.has_texture_key(cdtitle_key)
        && let Some(tex) = deadlib_assets::texture_dims(cdtitle_key)
    {
        let (cols, rows) = deadlib_assets::sprite_sheet_dims(cdtitle_key);
        let cols = cols.max(1);
        let rows = rows.max(1);
        let frame_w = (tex.w.max(1) as f32) / cols as f32;
        let frame_h = (tex.h.max(1) as f32) / rows as f32;
        let dim1 = frame_w.max(frame_h);
        let dim2 = frame_w.min(frame_h).max(1.0);
        let ratio = (dim1 / dim2).max(CDTITLE_RATIO_MIN);
        let to_scale = dim1.max(1.0);
        let cdtitle_x = CDTITLE_OFFSET_X.mul_add(banner_zoom, banner_cx);
        let cdtitle_y = CDTITLE_OFFSET_Y.mul_add(banner_zoom, banner_cy);
        let cdtitle_zoom = (CDTITLE_ZOOM_BASE / to_scale) * ratio * banner_zoom;
        let cdtitle_rot =
            360.0 * (state.cdtitle_spin_elapsed / CDTITLE_SPIN_SECONDS).clamp(0.0, 1.0);
        let total_frames = cols.saturating_mul(rows).max(1);
        let cdtitle_frame = if total_frames > 1 {
            ((state.cdtitle_anim_elapsed / CDTITLE_FRAME_DELAY_SECONDS)
                .floor()
                .max(0.0) as u32)
                % total_frames
        } else {
            0
        };
        actors.push(act!(sprite(cdtitle_key.clone()): align(0.5, 0.5): xy(cdtitle_x, cdtitle_y): zoom(cdtitle_zoom): rotationy(cdtitle_rot): setstate(cdtitle_frame): z(101)));
    }
}

fn push_music_rate_banner(actors: &mut Vec<Actor>, music_rate: f32) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if (music_rate - 1.0).abs() > 0.001 {
        let text = cached_music_rate_banner_text(music_rate);
        actors.push(act!(quad: align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): setsize(BANNER_NATIVE_WIDTH * banner_zoom, 14.0 * banner_zoom): z(52): diffuse(0.117, 0.156, 0.184, 0.8)));
        actors.push(act!(text: font("miso"): settext(text): align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): zoom(0.85 * banner_zoom): shadowlength(1.0): z(53): diffuse(1.0, 1.0, 1.0, 1.0)));
    }
}

fn push_folder_stats(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    [immediate_chart_p1, immediate_chart_p2]: [Option<&ChartData>; 2],
) {
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let target_chart_type = play_style.chart_type();
    if is_versus {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P1,
            state.profiles.display_name(profile_data::PlayerSide::P1),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            true,
        );
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P2,
            state.profiles.display_name(profile_data::PlayerSide::P2),
            target_chart_type,
            immediate_chart_p2,
            state.p2_preferred_difficulty_index,
            true,
        );
    } else {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            solo_side,
            state.profiles.display_name(solo_side),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            false,
        );
    }
}

/// Places a preview marker built on an earlier frame.
fn move_preview_marker(actor: &mut Actor, marker: Option<PreviewMarker>, graph_left: f32) {
    if let (Some(marker), Actor::Sprite { offset, size, .. }) = (marker, actor) {
        offset[0] = marker.x + graph_left;
        size[0] = SizeSpec::Px(marker.width);
    }
}

fn push_chart_panels_panel(
    panel: &mut Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    selection: PanelSelection,
    charts: [Option<&ChartData>; 2],
) {
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let displayed = [
        state.displayed_chart_p1.as_ref(),
        state.displayed_chart_p2.as_ref(),
    ];
    let graphs = [&state.current_graph_mesh, &state.current_graph_mesh_p2];
    let preview_sec = if state.policy.media.show_preview_marker {
        preview_song_sec(state)
    } else {
        None
    };
    let markers = displayed.map(|chart| preview_marker(chart, preview_sec, chart_panel_width()));
    let solo_side = solo_runtime_side(state.session.play_style, state.session.player_side);
    let input = ChartPanelsInput {
        screen,
        selection,
        session: state.session,
        presentation: state.policy.presentation,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        random_bpm_cycle: charts[0]
            .is_some_and(|chart| matches!(chart.display_bpm, Some(ChartDisplayBpm::Random)))
            .then(|| random_bpm_cycle(state.session_elapsed)),
        step_artist_cycle: step_artist_cycle(state.session_elapsed - state.step_artist_cycle_base),
        displayed_charts: displayed
            .map(|chart| chart.map(|chart| (address(&*chart.song), chart.chart_ix))),
        graphs: graphs.map(|graph| graph.as_deref().map_or(0, address)),
        markers: markers.map(|marker| marker.is_some()),
        pattern_info: state.pattern_info.visible,
        allow_gs_fetch,
        scores: std::array::from_fn(|side_index| {
            let runtime = &state.scoreboxes[side_index];
            let chart = if state.session.play_style.is_versus() {
                charts[side_index]
            } else if side_index == profile_data::player_side_index(solo_side) {
                charts[0]
            } else {
                None
            };
            PaneScoresInput {
                presentation: state.scorebox_presentation[side_index].revision(),
                online_active: runtime.online_active,
                show_ex_score: runtime.show_ex_score,
                chart_matches: runtime.chart_hash.as_deref()
                    == chart.map(|chart| chart.short_hash.as_str()),
                within_loading_grace: state.scorebox_fetch_phase[side_index]
                    .within_loading_grace(state.selection_animation_timer),
            }
        }),
    };
    let graph_left = chart_graph_left();
    panel.push(
        actors,
        input,
        || {
            (
                focused_song(state).cloned(),
                displayed.map(Option::<&DisplayedChart>::cloned),
                graphs.map(Clone::clone),
            )
        },
        |actors, moving| {
            push_chart_panels(actors, moving, state, asset_manager, charts, markers);
        },
        |&side, actor| move_preview_marker(actor, markers[side], graph_left),
    );
}

/// The song and chart panels left of the wheel. `moving` names the preview
/// markers by their index.
fn push_chart_panels(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<usize>,
    state: &State,
    asset_manager: &dyn AssetView,
    [immediate_chart_p1, immediate_chart_p2]: [Option<&ChartData>; 2],
    markers: [Option<PreviewMarker>; 2],
) {
    let labels = state.labels.borrow();
    let side = state.session.player_side;
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, side);
    let is_p2_solo = solo_side == profile_data::PlayerSide::P2;
    let is_p2_single = profile_data::is_single_p2_side(play_style, side);
    let is_versus = play_style.is_versus();
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let presentation = state.policy.presentation;
    let music_rate = state.session.music_rate;
    let preferred_idx_p1 = state
        .preferred_difficulty_index
        .min(STANDARD_DIFFICULTY_COUNT.saturating_sub(1));
    let sel_col_p1 = color::difficulty_rgba_with_scheme(
        immediate_chart_p1.map_or(STANDARD_DIFFICULTY_NAMES[preferred_idx_p1], |chart| {
            chart.difficulty.as_str()
        }),
        state.active_color_index,
        presentation.difficulty_color_scheme,
    );

    let preferred_idx_p2 = state
        .p2_preferred_difficulty_index
        .min(STANDARD_DIFFICULTY_COUNT.saturating_sub(1));
    let sel_col_p2 = color::difficulty_rgba_with_scheme(
        immediate_chart_p2.map_or(STANDARD_DIFFICULTY_NAMES[preferred_idx_p2], |chart| {
            chart.difficulty.as_str()
        }),
        state.active_color_index,
        presentation.difficulty_color_scheme,
    );

    // Info Box
    let (box_w, frame_x, frame_y) = if is_wide() {
        (320.0, screen_center_x() - 170.0, screen_center_y() - 55.0)
    } else {
        (310.0, screen_center_x() - 165.0, screen_center_y() - 55.0)
    };
    let entry_opt = state.entries.get(state.selected_index);
    let (artist, bpm, len_text): (Arc<str>, Arc<str>, Arc<str>) = match entry_opt {
        Some(MusicWheelEntry::Song(s)) => {
            let bpm = match immediate_chart_p1.and_then(|c| c.display_bpm.as_ref()) {
                Some(ChartDisplayBpm::Random) => random_bpm_cycle_text(state.session_elapsed),
                _ => {
                    format_bpm_with_rate(s.chart_display_bpm_range(immediate_chart_p1), music_rate)
                }
            };
            (
                cached_str_ref(s.artist.as_str()),
                bpm,
                format_chart_length((song_music_length(s) / music_rate) as i32),
            )
        }
        Some(entry @ MusicWheelEntry::PackHeader { .. }) if entry.is_series_header() => {
            (cached_str_ref(""), cached_str_ref(""), cached_str_ref(""))
        }
        Some(MusicWheelEntry::PackHeader { original_index, .. }) => {
            let total_sec = state
                .pack_total_seconds_by_index
                .get(*original_index)
                .copied()
                .unwrap_or(0.0);
            (
                cached_str_ref(""),
                cached_str_ref(""),
                format_padded_time((total_sec / f64::from(music_rate)) as f32),
            )
        }
        Some(MusicWheelEntry::Random(_)) | None => {
            (cached_str_ref(""), cached_str_ref(""), cached_str_ref(""))
        }
    };

    let info_box_children = state
        .info_box_actor_cache
        .borrow_mut()
        .resolve(box_w, &labels, artist, bpm, len_text);
    actors.push(Actor::SharedFrame {
        align: [0.0, 0.0],
        offset: [frame_x, frame_y],
        size: [SizeSpec::Px(box_w), SizeSpec::Px(50.0)],
        children: info_box_children,
        background: None,
        z: 51,
        tint: [1.0; 4],
        blend: None,
    });

    // Chart Stats & Graph

    let disp_chart_p1 = state
        .displayed_chart_p1
        .as_ref()
        .and_then(|d| d.song.charts.get(d.chart_ix));
    let disp_chart_p2 = state
        .displayed_chart_p2
        .as_ref()
        .and_then(|d| d.song.charts.get(d.chart_ix));

    let cycle_elapsed = state.session_elapsed - state.step_artist_cycle_base;

    let step_artist_expanded = step_artist_expanded(state);
    let step_artist_layout = if step_artist_expanded {
        step_artist_bar::StepArtistBarLayout::Expanded
    } else {
        step_artist_bar::StepArtistBarLayout::Legacy
    };
    let (step_artist, step_artist_lines) = if step_artist_expanded {
        immediate_chart_p1
            .map(step_artist_expanded_text)
            .unwrap_or_else(|| (cached_str_ref(""), 0))
    } else {
        (
            cached_str_ref(
                immediate_chart_p1.map_or("", |c| step_artist_cycle_text(c, cycle_elapsed)),
            ),
            0,
        )
    };
    let (steps, jumps, holds, mines, hands, rolls, meter) =
        chart_panel_stats(immediate_chart_p1, entry_opt);

    let step_artist_p2 =
        cached_str_ref(immediate_chart_p2.map_or("", |c| step_artist_cycle_text(c, cycle_elapsed)));

    let (steps_p2, jumps_p2, holds_p2, mines_p2, hands_p2, rolls_p2, meter_p2) =
        chart_panel_stats(immediate_chart_p2, entry_opt);

    // Step Artist & Steps
    let base_y = 0.5f32.mul_add(-(screen_height() / 28.0), screen_center_y() - 9.0);
    let mut push_step_artist =
        |y_cen: f32,
         x0: f32,
         sel_col: [f32; 4],
         step_artist: Arc<str>,
         line_count: usize,
         layout: step_artist_bar::StepArtistBarLayout| {
            step_artist_bar::push(
                actors,
                step_artist_bar::StepArtistBarParams {
                    x0,
                    center_y: y_cen,
                    layout,
                    expanded_line_count: line_count,
                    accent_color: sel_col,
                    z_base: 120,
                    label_text: labels.steps.clone().into(),
                    label_max_width: 40.0,
                    artist_text: step_artist.into(),
                    artist_x_offset: 75.0,
                    artist_max_width: 124.0,
                    artist_color: [0.0, 0.0, 0.0, 1.0],
                },
            );
        };

    if is_versus {
        let x0_p1 = if is_wide() {
            screen_center_x() - 355.5
        } else {
            screen_center_x() - 345.5
        };
        push_step_artist(
            base_y,
            x0_p1,
            sel_col_p1,
            step_artist,
            0,
            step_artist_bar::StepArtistBarLayout::Legacy,
        );
        push_step_artist(
            base_y + 88.0,
            screen_center_x() - 244.0,
            sel_col_p2,
            step_artist_p2,
            0,
            step_artist_bar::StepArtistBarLayout::Legacy,
        );
    } else {
        let y_cen = if step_artist_expanded {
            screen_center_y() - 18.0 + if is_p2_single { 88.0 } else { 0.0 }
        } else {
            base_y + if is_p2_single { 88.0 } else { 0.0 }
        };
        let step_artist_x0 = if is_p2_single && step_artist_expanded {
            screen_center_x() - 260.0
        } else if is_p2_single {
            screen_center_x() - 244.0
        } else if is_wide() {
            screen_center_x() - 355.5
        } else {
            screen_center_x() - 345.5
        };
        push_step_artist(
            y_cen,
            step_artist_x0,
            sel_col_p1,
            step_artist,
            step_artist_lines,
            step_artist_layout,
        );
    }

    // Density Graph
    let panel_w = chart_panel_width();
    let graph_h = 64.0_f32;
    let graph_body_h = 47.0_f32;
    let chart_info_cx = chart_panel_center_x();
    let graph_left = chart_graph_left();
    let breakdown_style = presentation.breakdown_style;
    let pattern_info_mode = presentation.pattern_info_mode;
    let mut push_breakdown_panel = |out: &mut Vec<Actor>,
                                graph_cy: f32,
                                is_p2_layout: bool,
                                graph_mesh: Option<Arc<[MeshVertex]>>,
                                marker_side: usize,
                                displayed: Option<&DisplayedChart>| {
        let graph_top = graph_cy - 32.0;
        let push_child = |out: &mut Vec<Actor>, actor: Actor| {
            push_flat_breakdown_child(out, actor, graph_left, graph_top, 51);
        };
        push_child(
            out,
            act!(quad: align(0.0, 0.0): xy(0.0, 0.0): setsize(panel_w, graph_h): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])),
        );

        if let Some(displayed) = displayed
            && let Some(c) = displayed.song.charts.get(displayed.chart_ix)
        {
            let scaled_peak_nps = if music_rate.is_finite() {
                c.max_nps * f64::from(music_rate)
            } else {
                c.max_nps
            };
            let scaled_matrix_rating = state
                .matrix_rating_cache
                .borrow_mut()
                .resolve(displayed, c, music_rate);
            let peak = cached_chart_info_text(
                presentation.chart_info_peak_nps,
                presentation.chart_info_effective_bpm,
                presentation.chart_info_matrix_rating,
                c.meter,
                scaled_peak_nps,
                scaled_matrix_rating,
            );
            // Match Simply Love's minimization loop (0 -> 3) based on rendered width.
            let bd_text = asset_manager
                .with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |miso_font| -> Option<Arc<str>> {
                        let text_zoom = 0.8;
                        let max_allowed_logical_width = panel_w / text_zoom;
                        let (detailed_breakdown, partial_breakdown, simple_breakdown) =
                            match breakdown_style {
                                BreakdownStyle::Sl => (
                                    &c.detailed_breakdown,
                                    &c.partial_breakdown,
                                    &c.simple_breakdown,
                                ),
                                BreakdownStyle::Sn => (
                                    &c.sn_detailed_breakdown,
                                    &c.sn_partial_breakdown,
                                    &c.sn_simple_breakdown,
                                ),
                            };
                        let fits = |text: &str| {
                            (font::measure_line_width_logical(miso_font, text, all_fonts) as f32)
                                <= max_allowed_logical_width
                        };

                        if fits(detailed_breakdown) {
                            Some(cached_str_ref(detailed_breakdown))
                        } else if fits(partial_breakdown) {
                            Some(cached_str_ref(partial_breakdown))
                        } else if fits(simple_breakdown) {
                            Some(cached_str_ref(simple_breakdown))
                        } else {
                            Some(cached_total_label_text(c.total_streams))
                        }
                    })
                })
                .flatten()
                .unwrap_or_else(|| match breakdown_style {
                    BreakdownStyle::Sl => cached_str_ref(&c.simple_breakdown),
                    BreakdownStyle::Sn => cached_str_ref(&c.sn_simple_breakdown),
                });

            let peak_x = panel_w * 0.5 + if is_p2_layout { -136.0 } else { 60.0 };
            if let Some(mesh) = graph_mesh
                && !mesh.is_empty()
            {
                push_child(
                    out,
                    Actor::Mesh {
                        align: [0.0, 0.0],
                        offset: [0.0, 0.0],
                        size: [SizeSpec::Px(panel_w), SizeSpec::Px(graph_h)],
                        tint: [1.0; 4],
                        vertices: mesh,
                        vertex_color_encoding: Default::default(),
                        visible: true,
                        blend: BlendMode::Alpha,
                        z: 0,
                    },
                );
            }
            if let Some(marker) = markers[marker_side] {
                moving.next(out, marker_side);
                push_child(
                    out,
                    act!(quad:
                        align(0.0, 0.0):
                        xy(marker.x, 0.0):
                        setsize(marker.width, graph_h):
                        diffuse(1.0, 1.0, 1.0, 1.0):
                        fadeleft(1.0 / 3.0):
                        faderight(1.0 / 3.0):
                        z(1)
                    ),
                );
            }
            let peak_y = if step_artist_expanded { -50.0 } else { -9.0 };
            push_child(
                out,
                act!(text: font("miso"): settext(peak): align(0.0, 0.5): xy(peak_x, peak_y): zoom(0.8): diffuse(1.0, 1.0, 1.0, 1.0): z(2)),
            );
            push_child(
                out,
                act!(quad: align(0.0, 0.0): xy(0.0, graph_body_h): setsize(panel_w, graph_h - graph_body_h): diffuse(0.0, 0.0, 0.0, 0.5): z(2)),
            );
            push_child(
                out,
                act!(text: font("miso"): settext(bd_text): align(0.5, 0.5): xy(panel_w * 0.5, 55.5): zoom(0.8): maxwidth(panel_w): z(2)),
            );
        }
    };

    if presentation.show_breakdown {
        if is_versus {
            if !state.pattern_info.visible[0] {
                push_breakdown_panel(
                    actors,
                    screen_center_y() + 23.0,
                    false,
                    state.current_graph_mesh.clone(),
                    0,
                    state.displayed_chart_p1.as_ref(),
                );
            }
            if !state.pattern_info.visible[1] {
                push_breakdown_panel(
                    actors,
                    screen_center_y() + 111.0,
                    true,
                    state.current_graph_mesh_p2.clone(),
                    1,
                    state.displayed_chart_p2.as_ref(),
                );
            }
        } else {
            let graph_cy = screen_center_y()
                + if step_artist_expanded {
                    if is_p2_single { 150.0 } else { 62.0 }
                } else if is_p2_single {
                    111.0
                } else {
                    23.0
                };
            push_breakdown_panel(
                actors,
                graph_cy,
                is_p2_single,
                state.current_graph_mesh.clone(),
                0,
                state.displayed_chart_p1.as_ref(),
            );
        }
    }

    // Pane Display
    let pane_layout = select_pane::layout();
    let scorebox_cycle_enabled = presentation.scorebox_cycle_enabled;
    let pane_top = pane_layout.pane_top;
    let tz = pane_layout.text_zoom;
    let cols = pane_layout.cols;
    let rows = pane_layout.rows;

    let push_pane = |out: &mut Vec<Actor>,
                     pane_cx: f32,
                     sel_col: [f32; 4],
                     side: profile_data::PlayerSide,
                     steps: Arc<str>,
                     mines: Arc<str>,
                     jumps: Arc<str>,
                     hands: Arc<str>,
                     holds: Arc<str>,
                     rolls: Arc<str>,
                     meter: Arc<str>,
                     chart: Option<&ChartData>| {
        let scorebox_runtime = &state.scoreboxes[profile_data::player_side_index(side)];
        let online_active = scorebox_runtime.online_active;
        let show_rivals = online_active && presentation.show_scorebox && scorebox_cycle_enabled;
        let show_ex_score = scorebox_runtime.show_ex_score;

        let chart_hash = chart.map(|c| c.short_hash.as_str());
        let scorebox_side_idx = profile_data::player_side_index(side);
        let gs_view = state.scorebox_presentation[scorebox_side_idx].view(
            scorebox_runtime.chart_hash.as_deref() == chart_hash,
            allow_gs_fetch && show_rivals,
            state.scorebox_fetch_phase[scorebox_side_idx]
                .within_loading_grace(state.selection_animation_timer),
        );
        select_pane::push_base(
            out,
            select_pane::StatsPaneParams {
                machine_font: state.policy.machine_font,
                pane_cx,
                accent_color: sel_col,
                values: select_pane::StatsValues {
                    steps,
                    mines,
                    jumps,
                    hands,
                    holds,
                    rolls,
                },
                meter: (!show_rivals).then_some(meter),
            },
        );

        if show_rivals {
            // Simply Love PaneDisplay order: Machine/World first, then Player.
            let lines = [
                (
                    Arc::clone(&gs_view.machine_name),
                    Arc::clone(&gs_view.machine_score),
                ),
                (
                    Arc::clone(&gs_view.player_name),
                    Arc::clone(&gs_view.player_score),
                ),
            ];
            for (i, (name, pct)) in lines.into_iter().enumerate() {
                out.push(act!(text: font("miso"): settext(name): align(0.5, 0.5): xy(50.0f32.mul_add(-tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                out.push(act!(text: font("miso"): settext(pct): align(1.0, 0.5): xy(25.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
            }
            out.push(act!(text: font("miso"): settext(Arc::clone(&gs_view.mode_label)): align(0.5, 0.5): xy(pane_cx + cols[2] - 15.0, pane_top + rows[2]): maxwidth(90.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0): horizalign(center)));
            if gs_view.show_rivals {
                for (i, (name, pct)) in gs_view.rivals.iter().enumerate() {
                    out.push(act!(text: font("miso"): settext(Arc::clone(name)): align(0.5, 0.5): xy(50.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                    out.push(act!(text: font("miso"): settext(Arc::clone(pct)): align(1.0, 0.5): xy(125.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                }
            }
        } else {
            let lines = [
                (
                    Arc::clone(&gs_view.machine_name),
                    Arc::clone(&gs_view.machine_score),
                ),
                (
                    Arc::clone(&gs_view.player_name),
                    Arc::clone(&gs_view.player_score),
                ),
            ];
            for (i, (name, score)) in lines.into_iter().enumerate() {
                out.push(act!(text: font("miso"): settext(name): align(0.5, 0.5): xy(50.0f32.mul_add(-tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                out.push(act!(text: font("miso"): settext(score): align(1.0, 0.5): xy(25.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
            }
            let score_label = if show_ex_score {
                &labels.ex_score
            } else {
                &labels.itg_score
            };
            out.push(act!(text: font("miso"): settext(score_label): align(0.5, 0.5): xy(pane_cx + cols[2] - 15.0, pane_top + rows[2]): maxwidth(90.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0): horizalign(center)));
        }
    };

    if is_versus {
        push_pane(
            actors,
            screen_width().mul_add(0.25, -5.0),
            sel_col_p1,
            profile_data::PlayerSide::P1,
            steps,
            mines,
            jumps,
            hands,
            holds,
            rolls,
            meter,
            immediate_chart_p1,
        );
        push_pane(
            actors,
            screen_width().mul_add(0.75, 5.0),
            sel_col_p2,
            profile_data::PlayerSide::P2,
            steps_p2,
            mines_p2,
            jumps_p2,
            hands_p2,
            holds_p2,
            rolls_p2,
            meter_p2,
            immediate_chart_p2,
        );
    } else {
        let pane_cx = if is_p2_solo {
            screen_width().mul_add(0.75, 5.0)
        } else {
            screen_width().mul_add(0.25, -5.0)
        };
        push_pane(
            actors,
            pane_cx,
            sel_col_p1,
            solo_side,
            steps,
            mines,
            jumps,
            hands,
            holds,
            rolls,
            meter,
            immediate_chart_p1,
        );
    }

    let single_pattern_y = single_pattern_panel_y(step_artist_expanded, is_p2_single);
    let single_pattern_h = if step_artist_expanded {
        graph_h - 10.0
    } else {
        graph_h
    };
    let pattern_panels = if is_versus {
        [
            state.pattern_info.visible[0].then_some((
                chart_info_cx,
                screen_center_y() + 23.0,
                graph_h,
                disp_chart_p1,
                false,
            )),
            state.pattern_info.visible[1].then_some((
                chart_info_cx,
                screen_center_y() + 111.0,
                graph_h,
                disp_chart_p2,
                false,
            )),
        ]
    } else {
        [
            Some((
                chart_info_cx,
                single_pattern_y,
                single_pattern_h,
                disp_chart_p1,
                step_artist_expanded,
            )),
            None,
        ]
    };
    for (pat_cx, pat_cy, pat_h, disp_chart_p1, step_artist_expanded) in
        pattern_panels.into_iter().flatten()
    {
        actors.push(act!(quad: align(0.5, 0.5): xy(pat_cx, pat_cy): setsize(panel_w, pat_h): z(120): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])));
        if show_stamina_panel(pattern_info_mode, disp_chart_p1) {
            let (
                boxes,
                anchors,
                staircases,
                sweeps,
                towers,
                triangles,
                doritos,
                hip_breakers,
                copters,
                spirals,
                mono_value,
                candles_value,
                total_stream,
            ): (
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
            ) = if let Some(c) = disp_chart_p1 {
                (
                    cached_u32_text(c.stamina_counts.boxes),
                    cached_u32_text(c.stamina_counts.anchors),
                    cached_u32_text(c.stamina_counts.staircases),
                    cached_u32_text(c.stamina_counts.sweeps),
                    cached_u32_text(c.stamina_counts.towers),
                    cached_u32_text(c.stamina_counts.triangles),
                    cached_u32_text(c.stamina_counts.doritos),
                    cached_u32_text(c.stamina_counts.hip_breakers),
                    cached_u32_text(c.stamina_counts.copters),
                    cached_u32_text(c.stamina_counts.spirals),
                    cached_stamina_mono_text(c.stamina_counts.mono_percent),
                    cached_stamina_candles_text(c.stamina_counts.candle_percent),
                    cached_stream_total_text(c.total_streams, chart_stream_percent(c)),
                )
            } else {
                (
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_stamina_mono_text(0.0),
                    cached_stamina_candles_text(0.0),
                    cached_stream_total_text(0, 0.0),
                )
            };

            let panel_left = pat_cx - panel_w * 0.5;
            let col_w1 = panel_w / 3.0;
            let col_w2 = panel_w / 3.0;
            let col_w3 = panel_w / 3.0;
            let col1_left = panel_left + 4.0;
            let col2_left = col1_left + col_w1;
            let col3_left = col2_left + col_w2;

            let stamina_row_step = 14.5;
            let stamina_zoom = 0.85;
            let stamina_base_y = pat_cy - 21.75;

            let push_pattern_line = |actors: &mut Vec<Actor>,
                                     col_left: f32,
                                     col_w: f32,
                                     num_right_x: f32,
                                     row: usize,
                                     num: &Arc<str>,
                                     label: &Arc<str>| {
                let y = (row as f32).mul_add(stamina_row_step, stamina_base_y);
                let label_x = num_right_x + 3.0;
                let num_w = (num_right_x - col_left).max(8.0);
                let label_w = (col_left + col_w - label_x - 2.0).max(8.0);
                actors.push(act!(text: font("miso"): settext(num): align(1.0, 0.5): horizalign(right): xy(num_right_x, y): maxwidth(num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
                actors.push(act!(text: font("miso"): settext(label): align(0.0, 0.5): horizalign(left): xy(label_x, y): maxwidth(label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            };

            let num_anchor_frac = 0.31;
            let col1_num_x = col1_left + col_w1 * num_anchor_frac;
            let col2_num_x = col2_left + col_w2 * num_anchor_frac;
            let col3_num_x = col3_left + col_w3 * num_anchor_frac;

            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                0,
                &boxes,
                &labels.boxes,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                1,
                &anchors,
                &labels.anchors,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                2,
                &staircases,
                &labels.staircases,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                3,
                &sweeps,
                &labels.sweeps,
            );

            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                0,
                &triangles,
                &labels.triangles,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                1,
                &hip_breakers,
                &labels.hip_breakers,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                2,
                &doritos,
                &labels.doritos,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                3,
                &towers,
                &labels.towers,
            );

            push_pattern_line(
                actors,
                col3_left,
                col_w3,
                col3_num_x,
                0,
                &spirals,
                &labels.spirals,
            );
            push_pattern_line(
                actors,
                col3_left,
                col_w3,
                col3_num_x,
                1,
                &copters,
                &labels.copters,
            );

            let col3_label_x = col3_num_x + 3.0;
            let col3_num_w = (col3_num_x - col3_left).max(8.0);
            let col3_label_w = (col3_left + col_w3 - col3_label_x - 2.0).max(8.0);
            let relaxed_num_w = col3_num_w * 1.65;

            let mono_y = 2.0f32.mul_add(stamina_row_step, stamina_base_y);
            actors.push(act!(text: font("miso"): settext(mono_value): align(1.0, 0.5): horizalign(right): xy(col3_num_x, mono_y): maxwidth(relaxed_num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            actors.push(act!(text: font("miso"): settext(candles_value): align(0.0, 0.5): horizalign(left): xy(col3_label_x, mono_y): maxwidth(col3_label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));

            let stream_y = 3.0f32.mul_add(stamina_row_step, stamina_base_y);
            actors.push(act!(text: font("miso"): settext(total_stream): align(1.0, 0.5): horizalign(right): xy(col3_num_x, stream_y): maxwidth(relaxed_num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            actors.push(act!(text: font("miso"): settext(&labels.total_stream): align(0.0, 0.5): horizalign(left): xy(col3_label_x, stream_y): maxwidth(col3_label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
        } else {
            let (cross, foot, side, jack, brack, stream): (
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
            ) = if let Some(c) = disp_chart_p1 {
                (
                    cached_u32_text(c.tech_counts.crossovers),
                    cached_u32_text(c.tech_counts.footswitches),
                    cached_u32_text(c.tech_counts.sideswitches),
                    cached_u32_text(c.tech_counts.jacks),
                    cached_u32_text(c.tech_counts.brackets),
                    if c.total_measures > 0 {
                        cached_tech_stream_text(
                            c.total_streams,
                            c.total_measures,
                            chart_stream_percent(c),
                        )
                    } else {
                        Arc::<str>::from("None (0.0%)")
                    },
                )
            } else {
                (
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_str_ref("None (0.0%)"),
                )
            };

            let p_v_x = pat_cx - panel_w * 0.5 + if step_artist_expanded { 40.0 } else { 39.0 };
            let p_l_x = pat_cx - panel_w * 0.5 + if step_artist_expanded { 50.0 } else { 48.0 };
            let p_base_y = pat_cy - 18.0;
            let tech_col_spacing = if step_artist_expanded { 150.0 } else { 148.0 };
            let tech_row_step = if step_artist_expanded { 17.0 } else { 19.0 };
            let tech_value_zoom = if step_artist_expanded { 0.7 } else { 0.78 };
            let tech_label_zoom = if step_artist_expanded { 0.8 } else { 0.78 };
            let items: [(Arc<str>, &Arc<str>, u8, u8, Option<f32>); 6] = [
                (cross, &labels.crossovers, 0_u8, 0_u8, None),
                (foot, &labels.footswitches, 1_u8, 0_u8, None),
                (side, &labels.sideswitches, 0_u8, 1_u8, None),
                (jack, &labels.jacks, 1_u8, 1_u8, None),
                (brack, &labels.brackets, 0_u8, 2_u8, None),
                (stream, &labels.total_stream, 1_u8, 2_u8, Some(100.0)),
            ];

            for (val, lbl, c, r, mw) in items {
                let y = f32::from(r).mul_add(tech_row_step, p_base_y);
                let vx = f32::from(c).mul_add(tech_col_spacing, p_v_x);
                let lx = f32::from(c).mul_add(tech_col_spacing, p_l_x);
                match mw {
                    Some(w) => actors.push(act!(text: font("miso"): settext(val): align(1.0, 0.5): horizalign(right): xy(vx, y): maxwidth(w): zoom(tech_value_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0))),
                    None => actors.push(act!(text: font("miso"): settext(val): align(1.0, 0.5): horizalign(right): xy(vx, y): zoom(tech_value_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0))),
                }
                actors.push(act!(text: font("miso"): settext(lbl): align(0.0, 0.5): horizalign(left): xy(lx, y): zoom(tech_label_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            }
        }
    }
}

fn push_wheel_panel(
    panel: &mut Panel<WheelInput, WheelHold, music_wheel::Pulse>,
    actors: &mut Vec<Actor>,
    state: &State,
    screen: PanelScreen,
    selection: PanelSelection,
    selection_animation_beat: f32,
) {
    let expanded = [&state.expanded_series_name, &state.expanded_pack_name];
    let input = WheelInput {
        screen,
        selection,
        session: state.session,
        presentation: state.policy.presentation,
        policy: state.policy.wheel,
        song_select_bg_mode: state.policy.media.song_select_bg_mode,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        chart_cache: (
            state.cached_song.as_deref().map_or(0, address),
            state.cached_chart_type,
            state
                .cached_edits
                .as_ref()
                .map_or(0, |edits| edits.indices.len()),
        ),
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        offset_from_selection: state.wheel_offset_from_selection,
        sort_mode: state.sort_mode,
        runtime_revision: state.music_wheel_revision,
        item_bg_revision: state.wheel_item_bg_revision,
        expanded: expanded.map(|name| name.as_deref().map_or(0, address)),
        // Names only ever leave this set while the screen is open.
        new_packs: state.new_pack_names.len(),
    };
    let clock =
        music_wheel::PulseClock::at(state.selection_animation_timer, selection_animation_beat);
    panel.push(
        actors,
        input,
        || {
            (
                [focused_song(state).cloned(), state.cached_song.clone()],
                expanded.map(Clone::clone),
            )
        },
        |actors, moving| {
            push_steps_and_wheel(actors, moving, state, selection_animation_beat, &clock);
        },
        |pulse, actor| pulse.update(&clock, actor),
    );
}

fn push_steps_and_wheel(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<music_wheel::Pulse>,
    state: &State,
    selection_animation_beat: f32,
    clock: &music_wheel::PulseClock,
) {
    let presentation = state.policy.presentation;
    // Steps Display List
    let [lst_cx, lst_cy] = steps_list_center();
    actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy): setsize(32.0, 152.0): z(120): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])));

    let (difficulty_rows, _) = selected_difficulty_rows(state);
    for (slot, row) in difficulty_rows.into_iter().enumerate() {
        let y = (slot as i32 - 2) as f32 * 30.0;
        actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy + y): setsize(28.0, 28.0): z(121): diffuse(0.059, 0.059, 0.059, 1.0)));
        if let Some(chart) = row.chart {
            let c = color::difficulty_rgba_with_scheme(
                &chart.difficulty,
                state.active_color_index,
                presentation.difficulty_color_scheme,
            );
            actors.push(act!(text: font(machine_font_key(state.policy.machine_font, FontRole::Header)): settext(cached_u32_text(chart.meter)): align(0.5, 0.5): xy(lst_cx, lst_cy + y): zoom(0.45): z(122): diffuse(c[0], c[1], c[2], 1.0)));
        }
    }

    // Music Wheel
    music_wheel::push_moving(
        actors,
        &music_wheel::MusicWheelParams {
            machine_font: state.policy.machine_font,
            entries: &state.entries,
            selected_index: state.selected_index,
            position_offset_from_selection: state.wheel_offset_from_selection,
            selection_animation_timer: state.selection_animation_timer,
            selection_animation_beat,
            color_pack_headers: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            ),
            pack_color_indices: Some(&state.pack_color_indices),
            song_box_color: None,
            song_text_color: None,
            song_text_color_overrides: None,
            show_pack_sync: presentation.pack_ini_offsets,
            show_golf_pars: presentation.show_golf_pars,
            show_music_wheel_grades: state.policy.wheel.show_grades,
            show_music_wheel_lamps: state.policy.wheel.show_lamps,
            itl_rank_mode: state.policy.wheel.itl_rank_mode,
            show_itl_points: state.policy.wheel.show_itl_points,
            song_select_bg_mode: state.policy.media.song_select_bg_mode,
            song_select_bg_paths: &state.last_requested_wheel_item_bg_paths,
            song_select_bg_texture_keys: &state.wheel_item_bg_texture_keys,
            expanded_series_name: state.expanded_series_name.as_deref(),
            expanded_pack_name: state.expanded_pack_name.as_deref(),
            new_pack_names: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            )
            .then_some(&state.new_pack_names),
            default_sync_offset: presentation.default_sync_offset,
            runtime: &state.music_wheel,
        },
        clock,
        moving,
    );
}

fn push_scoreboxes(actors: &mut Vec<Actor>, state: &State, charts: [Option<&ChartData>; 2]) {
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let selected_chart_hashes = charts.map(|chart| chart.map(|chart| chart.short_hash.as_str()));
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let presentation = state.policy.presentation;
    // GrooveStats scorebox placement.
    // Auto keeps the current layout, including pane placement for both-GS versus.
    // StepPane forces the scorebox into the pane area whenever it is shown.
    let scorebox_cycle_enabled = presentation.scorebox_cycle_enabled;
    if presentation.show_scorebox && scorebox_cycle_enabled {
        let pane_layout = select_pane::layout();
        let scorebox_zoom = widescale(0.95, 1.0);
        let scorebox_side_inset = 320.0;
        let fit_scorebox_x = |center_x: f32, zoom: f32| {
            let screen_w = screen_width();
            let half_w = crate::scorebox::SCOREBOX_W * zoom * 0.5;
            if screen_w <= half_w * 2.0 {
                screen_w * 0.5
            } else {
                center_x.clamp(half_w, screen_w - half_w)
            }
        };
        let scorebox_center_wheel = fit_scorebox_x(
            screen_width().mul_add(0.25, -5.0) + scorebox_side_inset,
            scorebox_zoom,
        );
        let footer_top = screen_height() - 32.0;
        let scorebox_center_y_p1_single = footer_top - 44.0;
        let tech_box_bottom_y = screen_center_y() + 111.0 + 32.0;
        let pane_to_tech_gap = pane_layout.pane_top - tech_box_bottom_y;
        let scorebox_center_y_above_pane =
            40.0f32.mul_add(-scorebox_zoom, pane_layout.pane_top) - pane_to_tech_gap;
        let p1_online = state.scoreboxes
            [profile_data::player_side_index(profile_data::PlayerSide::P1)]
        .online_active;
        let p2_online = state.scoreboxes
            [profile_data::player_side_index(profile_data::PlayerSide::P2)]
        .online_active;
        let both_online_versus = is_versus && p1_online && p2_online;
        let force_step_pane = presentation.scorebox_in_step_pane;
        let use_pane_scorebox =
            both_online_versus || force_step_pane || (is_versus && !is_wide());
        let mut push_scorebox = |side: profile_data::PlayerSide,
                                 center_x: f32,
                                 center_y: f32,
                                 zoom: f32,
                                 z_boost: i16| {
            let chart_hash =
                if allow_gs_fetch && presentation.show_scorebox && scorebox_cycle_enabled {
                    let slot = profile_data::runtime_player_index(play_style, side);
                    selected_chart_hashes[slot]
                } else {
                    None
                };
            let runtime = &state.scoreboxes[profile_data::player_side_index(side)];
            let start = actors.len();
            gs_scorebox::push_select_music_scorebox_actors(
                actors,
                runtime,
                chart_hash,
                presentation.show_scorebox && scorebox_cycle_enabled,
                center_x,
                center_y,
                zoom,
                state.scorebox_cycle_clocks[profile_data::player_side_index(side)]
                    .elapsed_seconds(state.selection_animation_timer),
                gs_scorebox::SelectMusicScoreboxFetch::at(
                    state.scorebox_fetch_phase[profile_data::player_side_index(side)],
                    state.selection_animation_timer,
                ),
            );
            if z_boost != 0 && actors.len() > start {
                let children = actors.split_off(start);
                actors.push(Actor::Frame {
                    align: [0.0, 0.0],
                    offset: [0.0, 0.0],
                    size: [SizeSpec::Fill, SizeSpec::Fill],
                    background: None,
                    z: z_boost,
                    children,
                });
            }
        };
        let pane_scorebox_zoom = widescale(0.60, 0.64);
        let pane_scorebox_width = 162.0 * pane_scorebox_zoom;
        let pane_scorebox_center_y = pane_layout.pane_height.mul_add(0.5, pane_layout.pane_top);
        let pane_right_inset = 4.0;
        let pane_box_center_x = |pane_cx: f32| {
            fit_scorebox_x(
                pane_layout.pane_width.mul_add(0.5, pane_cx)
                    - pane_scorebox_width * 0.5
                    - pane_right_inset,
                pane_scorebox_zoom,
            )
        };

        if use_pane_scorebox {
            if is_versus {
                push_scorebox(
                    profile_data::PlayerSide::P1,
                    pane_box_center_x(screen_width().mul_add(0.25, -5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
                push_scorebox(
                    profile_data::PlayerSide::P2,
                    pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
            } else if solo_side == profile_data::PlayerSide::P2 {
                push_scorebox(
                    profile_data::PlayerSide::P2,
                    pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
            } else {
                push_scorebox(
                    profile_data::PlayerSide::P1,
                    pane_box_center_x(screen_width().mul_add(0.25, -5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
            }
        } else if is_versus {
            // A sole scorebox belongs beside the wheel; the opposite slot overlaps chart UI.
            let sole_online_side = match (p1_online, p2_online) {
                (true, false) => Some(profile_data::PlayerSide::P1),
                (false, true) => Some(profile_data::PlayerSide::P2),
                _ => None,
            };
            if let Some(side) = sole_online_side {
                push_scorebox(
                    side,
                    scorebox_center_wheel,
                    scorebox_center_y_above_pane,
                    scorebox_zoom,
                    0,
                );
            }
        } else if solo_side == profile_data::PlayerSide::P2 {
            push_scorebox(
                profile_data::PlayerSide::P2,
                scorebox_center_wheel,
                scorebox_center_y_above_pane,
                scorebox_zoom,
                0,
            );
        } else {
            push_scorebox(
                profile_data::PlayerSide::P1,
                scorebox_center_wheel,
                scorebox_center_y_p1_single,
                scorebox_zoom,
                0,
            );
        }
    }
}

fn push_difficulty_arrows(actors: &mut Vec<Actor>, state: &State, selection_animation_beat: f32) {
    let play_style = state.session.play_style;
    let is_versus = play_style.is_versus();
    let is_p2_solo =
        solo_runtime_side(play_style, state.session.player_side) == profile_data::PlayerSide::P2;
    // Bouncing Arrow (SL parity: bounce + effectperiod(1) + effectoffset(-10*GlobalOffsetSeconds))
    let bounce = sl_arrow_bounce01(selection_animation_beat, state.arrow_bounce_offset);
    let dx_p1 = -3.0 * bounce;
    let dx_p2 = 3.0 * bounce;
    const VISIBLE_STEPS_SLOTS: usize = SELECT_MUSIC_DIFFICULTY_ROWS;
    let [lst_cx, lst_cy] = steps_list_center();
    let (difficulty_rows, [sel_p1, sel_p2]) = selected_difficulty_rows(state);
    let top_index = difficulty_rows[0].step_index;
    if is_versus {
        let slot_p1 = (sel_p1.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let y_p1 = ((slot_p1 as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(screen_center_x() - 53.0 + dx_p1, y_p1):
            rotationz(0.0):
            zoom(0.575):
            z(122)
        ));

        let slot_p2 = (sel_p2.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let y_p2 = ((slot_p2 as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(lst_cx + 8.0 + dx_p2, y_p2):
            rotationz(180.0):
            zoom(0.575):
            z(122)
        ));
    } else {
        let arrow_slot = (sel_p1.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let arrow_y = ((arrow_slot as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        let (arrow_x0, arrow_dx, arrow_rot) = if is_p2_solo {
            let x0 = lst_cx + 8.0;
            (x0, dx_p2, 180.0)
        } else {
            (screen_center_x() - 53.0, dx_p1, 0.0)
        };
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(arrow_x0 + arrow_dx, arrow_y):
            rotationz(arrow_rot):
            zoom(0.575):
            z(122)
        ));
    }
}

/// Draw the existing auxiliary screens over whichever wheel layout the shell mounted.
pub fn push_select_music_overlays(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    show_launch_prompt: bool,
    profile_picker_renderer: Option<
        fn(&mut Vec<Actor>, deadsync_theme::profile_picker::ProfilePickerScreenView<'_>, bool),
    >,
) {
    if let Some(reload) = &state.reload_ui {
        push_reload_overlay(actors, reload, state.active_color_index);
        return;
    }

    if select_music_menu::push_song_search_overlay(
        actors,
        &state.song_search,
        state.active_color_index,
        state.policy.machine_font,
        asset_manager,
    ) {
        return;
    }
    if let Some(overlay) = state.profile_switch_overlay.as_ref() {
        if let Some(render) = profile_picker_renderer {
            profile_boxes::with_screen_view(overlay, 1.0, |view| render(actors, view, true));
            return;
        }
        actors.push(act!(quad:
            align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.8):
            z(1450)
        ));
        profile_boxes::push_box_actors_with_z(
            actors,
            overlay,
            asset_manager,
            1.0,
            1451,
            visual_policy,
        );
        return;
    }
    if select_music_menu::push_replay_overlay(
        actors,
        &state.replay_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if pack_sync::push_overlay(
        actors,
        &state.pack_sync_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if push_sync_overlay(
        actors,
        &state.sync_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if state.pad_config_overlay_visible {
        actors.push(act!(quad:
            align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.7):
            z(1451)
        ));
        pad_config::push_content(actors, &state.pad_config_overlay, true);
        return;
    }
    if state.test_input_overlay_visible {
        let play_style = state.session.play_style;
        let (mut show_p1, mut show_p2, pad_spacing) = match play_style {
            profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble => {
                (true, true, 105.0)
            }
            profile_data::PlayStyle::Single
            | profile_data::PlayStyle::Versus
            | profile_data::PlayStyle::PumpSingle
            | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => (
                state.session.side_joined(profile_data::PlayerSide::P1),
                state.session.side_joined(profile_data::PlayerSide::P2),
                125.0,
            ),
        };
        if !show_p1 && !show_p2 {
            match state.session.player_side {
                profile_data::PlayerSide::P1 => show_p1 = true,
                profile_data::PlayerSide::P2 => show_p2 = true,
            }
        }
        test_input::push_select_music_overlay(
            actors,
            &state.test_input_overlay,
            if play_style.is_pump() {
                GameFlag::Pump
            } else {
                GameFlag::Dance
            },
            state.active_color_index,
            show_p1,
            show_p2,
            pad_spacing,
        );
        return;
    }
    if lobby_overlay::push_overlay(
        actors,
        &state.lobby_overlay,
        state.active_color_index,
        &state.lobby_session.runtime_view().snapshot,
        state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .as_deref(),
        state.policy.machine_font,
    ) {
        return;
    }

    if let Some(joined) = state
        .lobby_session
        .runtime_view()
        .snapshot
        .joined_lobby
        .as_ref()
    {
        let mut cache = state.lobby_hud_cache.borrow_mut();
        lobby_hud::push_cached_panel(
            actors,
            &mut cache,
            lobby_hud::CachedRenderParams {
                screen_name: "ScreenSelectMusic",
                joined,
                z: 1288,
                show_song_info: true,
                status_text: None,
                joined_sides: state.session.joined,
                player_side: state.session.player_side,
            },
        );
    }

    if let select_music_menu::State::Visible(ref menu_state) = state.select_music_menu {
        select_music_menu::push_overlay(
            actors,
            select_music_menu::RenderParams {
                machine_font: state.policy.machine_font,
                entries: &menu_state.cached_entries,
                selected_index: menu_state.selected_index,
                prev_selected_index: menu_state.prev_selected_index,
                last_move_dir: menu_state.last_move_dir,
                focus_anim_elapsed: menu_state.focus_anim_elapsed,
                selected_color: color::simply_love_rgba(state.active_color_index),
            },
        );
    }

    select_music_menu::push_leaderboard_overlay(
        actors,
        &state.leaderboard,
        state.policy.machine_font,
    );
    select_music_menu::push_downloads_overlay(
        actors,
        &state.downloads_overlay,
        state.active_color_index,
        &state.downloads,
        state.policy.machine_font,
    );
    select_music_menu::push_srpg_shop_overlay(
        actors,
        &state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        state.policy.machine_font,
    );

    let lobby_status_text = select_music_lobby_status_text(state);
    if let Some(text) = lobby_status_text {
        actors.push(act!(text:
            font("miso"):
            settext(text):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_height() - 78.0):
            zoom(0.9):
            diffuse(1.0, 0.92, 0.35, 1.0):
            z(1300):
            horizalign(center)
        ));
    }

    // Simply Love ScreenSelectMusic out transition: "Press &START; for options"
    if show_launch_prompt && state.song_launch_prompt != SongLaunchPrompt::Hidden {
        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.0):
            cropbottom(1.0):
            fadebottom(0.5):
            z(1400):
            linear(TRANSITION_OUT_DURATION): cropbottom(-0.5): alpha(1.0)
        ));

        match state.song_launch_prompt {
            SongLaunchPrompt::OfferOptions => {
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "PressStartForOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401)
                ));
            }
            SongLaunchPrompt::EnteringOptions => {
                // Fade out "Press Start for options"
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "PressStartForOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401):
                    linear(ENTERING_OPTIONS_FADE_OUT_SECONDS): alpha(0.0)
                ));

                // Fade in "Entering Options..." after 0.1s hibernate
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "EnteringOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 0.0):
                    z(1401):
                    sleep(ENTERING_OPTIONS_FADE_OUT_SECONDS + ENTERING_OPTIONS_HIBERNATE_SECONDS):
                    linear(ENTERING_OPTIONS_FADE_IN_SECONDS): alpha(1.0):
                    sleep(ENTERING_OPTIONS_HOLD_SECONDS)
                ));
            }
            SongLaunchPrompt::Hidden => {}
        }
    }

    // Simply Love "Exit from Event Mode" prompt overlay.
    if let ExitPromptState::Active {
        elapsed,
        active_choice,
        switch_from,
        switch_elapsed,
    } = state.exit_prompt
    {
        let choices_alpha = if elapsed <= SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS {
            0.0
        } else {
            ((elapsed - SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS) / SL_EXIT_PROMPT_CHOICES_FADE_SECONDS)
                .clamp(0.0, 1.0)
        };
        let p2_color = color::simply_love_rgba(state.active_color_index - 2);

        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, SL_EXIT_PROMPT_BG_ALPHA):
            z(1500)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(tr("SelectMusic", "ExitGamePrompt")):
            align(0.5, 0.0):
            xy(screen_center_x(), screen_center_y() + SL_EXIT_PROMPT_PROMPT_Y_OFFSET):
            zoom(SL_EXIT_PROMPT_PROMPT_ZOOM):
            maxwidth(420.0):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(1501):
            horizalign(center)
        ));

        let zoom_no = exit_prompt_choice_zoom(0, active_choice, switch_from, switch_elapsed);
        let zoom_yes = exit_prompt_choice_zoom(1, active_choice, switch_from, switch_elapsed);
        let cx = screen_center_x();
        push_exit_prompt_choice(
            actors,
            cx - SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            tr("Common", "No"),
            tr("SelectMusic", "KeepPlayingInfo"),
            active_choice == 0,
            zoom_no,
            p2_color,
            choices_alpha,
            1502,
            state.policy.machine_font,
        );
        push_exit_prompt_choice(
            actors,
            cx + SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            tr("Common", "Yes"),
            tr("SelectMusic", "FinishedInfo"),
            active_choice == 1,
            zoom_yes,
            p2_color,
            choices_alpha,
            1502,
            state.policy.machine_font,
        );
    }

    push_song_delete_prompt(actors, state);
}

fn push_song_delete_prompt(actors: &mut Vec<Actor>, state: &State) {
    let Some(prompt) = state.song_delete_prompt.as_ref() else {
        return;
    };
    let cx = screen_center_x();
    let cy = screen_center_y();
    let pane_w = 720.0_f32.min(screen_width() - 40.0);
    let pane_h = 260.0;
    let accent = color::simply_love_rgba(state.active_color_index);
    let question = tr_fmt(
        "SelectMusic",
        "PermanentlyDeleteSong",
        &[("title", &prompt.title), ("path", &prompt.directory)],
    );

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.9):
        z(SONG_DELETE_PROMPT_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SONG_DELETE_PROMPT_Z + 1)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(question):
        align(0.5, 0.5):
        xy(cx, cy - 70.0):
        zoom(0.92):
        maxwidth(pane_w - 52.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SONG_DELETE_PROMPT_Z + 2):
        horizalign(center)
    ));

    let no_x = cx - 100.0;
    let yes_x = cx + 100.0;
    let choice_x = if prompt.yes_selected { yes_x } else { no_x };
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(choice_x, cy + 30.0):
        zoomto(150.0, 42.0):
        diffuse(accent[0], accent[1], accent[2], 1.0):
        z(SONG_DELETE_PROMPT_Z + 2)
    ));
    for (label, x) in [(tr("Common", "No"), no_x), (tr("Common", "Yes"), yes_x)] {
        actors.push(act!(text:
            font(machine_font_key(state.policy.machine_font, FontRole::Header)):
            settext(label):
            align(0.5, 0.5):
            xy(x, cy + 30.0):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SONG_DELETE_PROMPT_Z + 3):
            horizalign(center)
        ));
    }

    let status = if prompt.pending {
        tr("SelectMusic", "SongDeletionPending")
    } else if let Some(error) = prompt.error.as_deref() {
        Arc::from(error)
    } else {
        tr("SelectMusic", "SongDeletionHelp")
    };
    let status_color = if prompt.error.is_some() {
        [1.0, 0.3, 0.3, 1.0]
    } else {
        [0.85, 0.85, 0.85, 1.0]
    };
    actors.push(act!(text:
        font("miso"):
        settext(status):
        align(0.5, 0.5):
        xy(cx, cy + 92.0):
        zoom(0.72):
        maxwidth(pane_w - 40.0):
        diffuse(status_color[0], status_color[1], status_color[2], status_color[3]):
        z(SONG_DELETE_PROMPT_Z + 3):
        horizalign(center)
    ));
}

pub fn get_actors(state: &State, asset_manager: &dyn AssetView, stage_number: usize) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(256);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        stage_number,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

fn handle_song_delete_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed
        || state
            .song_delete_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.pending)
    {
        return ThemeEffect::None;
    }
    match ev.action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            if let Some(prompt) = state.song_delete_prompt.as_mut() {
                prompt.yes_selected = !prompt.yes_selected;
                prompt.error = None;
            }
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }
        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            queue_sfx(state, "assets/sounds/start.ogg");
            close_song_delete_prompt(state);
            ThemeEffect::None
        }
        VirtualAction::p1_start | VirtualAction::p2_start => {
            queue_sfx(state, "assets/sounds/start.ogg");
            let Some(prompt) = state.song_delete_prompt.as_mut() else {
                return ThemeEffect::None;
            };
            if !prompt.yes_selected {
                close_song_delete_prompt(state);
                return ThemeEffect::None;
            }
            prompt.pending = true;
            prompt.error = None;
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::DeleteSong {
                    simfile_path: prompt.simfile_path.clone(),
                },
            ))
        }
        _ => ThemeEffect::None,
    }
}

#[inline(always)]
fn begin_exit_prompt(state: &mut State) {
    state.exit_prompt = ExitPromptState::Active {
        elapsed: 0.0,
        active_choice: 0,
        switch_from: None,
        switch_elapsed: 0.0,
    };
    // Match SL's `MusicWheel:Move(0)` intent: stop any ongoing hold-scroll.
    clear_menu_chord(state);
    clear_nav_hold(state);
    state.exit_code = ExitCodeTracker::default();
}

#[inline(always)]
fn exit_prompt_choice_zoom(
    choice: u8,
    active_choice: u8,
    switch_from: Option<u8>,
    switch_elapsed: f32,
) -> f32 {
    #[inline(always)]
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        (b - a).mul_add(t, a)
    }

    if let Some(from) = switch_from {
        let t = (switch_elapsed / SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS).clamp(0.0, 1.0);
        if choice == from {
            return lerp(SL_EXIT_PROMPT_ACTIVE_ZOOM, SL_EXIT_PROMPT_INACTIVE_ZOOM, t);
        }
        if choice == active_choice {
            return lerp(SL_EXIT_PROMPT_INACTIVE_ZOOM, SL_EXIT_PROMPT_ACTIVE_ZOOM, t);
        }
    }

    [SL_EXIT_PROMPT_INACTIVE_ZOOM, SL_EXIT_PROMPT_ACTIVE_ZOOM][usize::from(choice == active_choice)]
}

#[allow(clippy::too_many_arguments)]
fn push_exit_prompt_choice(
    out: &mut Vec<Actor>,
    cx: f32,
    cy: f32,
    label: std::sync::Arc<str>,
    info: std::sync::Arc<str>,
    active: bool,
    choice_zoom: f32,
    active_rgba: [f32; 4],
    alpha: f32,
    z: i16,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let mut rgba = [1.0; 4];
    if active {
        rgba = active_rgba;
    }
    rgba[3] *= alpha;

    out.push(act!(text:
        align(0.5, 0.5):
        xy(cx, cy):
        font(machine_font_key(machine_font, FontRole::Header)):
        zoom(SL_EXIT_PROMPT_LABEL_ZOOM * choice_zoom):
        settext(label):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(z):
        horizalign(center)
    ));
    out.push(act!(text:
        align(0.5, 0.5):
        xy(cx, SL_EXIT_PROMPT_INFO_Y_OFFSET.mul_add(choice_zoom, cy)):
        font("miso"):
        zoom(SL_EXIT_PROMPT_INFO_ZOOM * choice_zoom):
        settext(info):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(z):
        horizalign(center)
    ));
}

fn handle_exit_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }
    let ExitPromptState::Active { active_choice, .. } = state.exit_prompt else {
        return ThemeEffect::None;
    };

    match ev.action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            let ExitPromptState::Active {
                active_choice,
                switch_from,
                switch_elapsed,
                ..
            } = &mut state.exit_prompt
            else {
                return ThemeEffect::None;
            };
            let prev = *active_choice;
            *active_choice = 1 - prev;
            *switch_from = Some(prev);
            *switch_elapsed = 0.0;
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }

        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            queue_sfx(state, "assets/sounds/start.ogg");
            state.exit_prompt = ExitPromptState::None;
            ThemeEffect::None
        }

        VirtualAction::p1_start | VirtualAction::p2_start => {
            queue_sfx(state, "assets/sounds/start.ogg");
            state.exit_prompt = ExitPromptState::None;
            if active_choice == 1 {
                ThemeEffect::Navigate(Screen::Menu)
            } else {
                ThemeEffect::None
            }
        }

        _ => ThemeEffect::None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fallback_banner_key_preserves_color_cycle() {
        assert_eq!(super::resolve_wheel_banner(None, false, 0).as_ref(), "banner1.png");
        assert_eq!(super::resolve_wheel_banner(None, true, -1).as_ref(), "banner1.png");
        assert_eq!(super::resolve_wheel_banner(None, false, -1).as_ref(), "banner12.png");
    }

    #[test]
    fn density_graph_wrapper_handles_missing_and_populated_charts() {
        assert!(super::build_density_graph_mesh(None, false).is_none());
        let source = super::DensityGraphSource {
            max_nps: 8.0,
            measure_nps_vec: vec![2.0, 8.0, 4.0],
            measure_seconds_vec: vec![0.0, 1.0, 2.0],
            first_second: 0.0,
            last_second: 2.0,
        };

        assert!(super::build_density_graph_mesh(Some(source), true).is_some());
    }

    use super::{
        PREVIEW_DELAY_SECONDS, SyncGraphCols, WheelSortMode, append_pending_runtime,
        banner_texture_key, build_displayed_entries,
        build_playlist_entries_from_text, build_playlist_song_lookup, build_sync_heat_image,
        current_preview_path, delayed_selection_updates_blocked, dispatch_menu_action,
        first_song_entry_index, handle_downloads_overlay_raw_key,
        handle_profile_switch_overlay_input, init_placeholder, keymap_has_player_input,
        maybe_prewarm_replaygain_for_pack, maybe_refresh_select_music_leaderboard,
        prepend_pending_effect, profile_boxes, reset_preview_after_gameplay,
        select_music_lobby_lock_text, solo_runtime_side,
        steps_index_for_side, sync_beat_axis_rows, sync_beat_marker_rows, sync_beat_row_y,
        sync_bias_axis_pos, sync_graph_cols, sync_low_confidence_warning,
        sync_overlay_graph_size,
    };

    #[test]
    fn replay_selection_emits_the_selected_recording_with_its_start_cue() {
        use super::{AudioRequest, ThemeEffect, score_data, select_music_menu};
        use crate::SimplyLoveRuntimeRequest;
        use deadsync_core::input::InputSource;
        use deadsync_input::{InputEvent, VirtualAction};
        use std::time::Instant;

        let mut state = select_lr_state(
            deadsync_profile::PlayStyle::Single,
            deadsync_profile::PlayerSide::P1,
        );
        let replay = vec![score_data::ReplayEdge {
            event_music_time_ns: 15,
            lane_index: 0,
            pressed: true,
            source: InputSource::Keyboard,
        }];
        let edge_storage = replay.as_ptr();
        super::sync_machine_replays(
            &mut state,
            vec![score_data::MachineReplayEntry {
                rank: 1,
                name: "AAA".into(),
                score: 9876.0,
                date: String::new(),
                is_fail: false,
                replay_beat0_time_ns: 10,
                replay,
            }],
        );
        select_music_menu::update_replay_overlay(
            &mut state.replay_overlay,
            select_music_menu::REPLAY_INPUT_LOCK_SECONDS,
        );
        let now = Instant::now();
        let event = InputEvent::new(
            VirtualAction::p1_start,
            0,
            true,
            InputSource::Keyboard,
            now,
            0,
            now,
            now,
        );
        let effect = super::handle_replay_overlay_input(&mut state, &event);
        let mut effects = Vec::new();
        append_pending_runtime(&mut state, effect, &mut effects);
        let [
            ..,
            ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Audio(AudioRequest::PlaySfx(
                "assets/sounds/start.ogg",
            ))),
            ThemeEffect::Runtime(SimplyLoveRuntimeRequest::StartReplay(request)),
        ] = effects.as_slice() else {
            panic!("expected a start cue followed by the replay request");
        };
        assert!(matches!(
            state.replay_overlay,
            select_music_menu::ReplayOverlayState::Hidden
        ));
        assert_eq!(request.replay.as_ptr(), edge_storage);
        assert_eq!(request.replay_beat0_time_ns, 10);
    }

    #[test]
    fn music_wheel_caps_held_fast_scroll_sounds_but_not_individual_taps() {
        let mut elapsed = super::MUSIC_WHEEL_SOUND_INTERVAL;
        // A fast hold can advance the wheel every frame, but its sound is
        // timer-driven at 15 Hz and remains audible without an item change.
        let mut clicks = 0;
        for _ in 0..120 {
            clicks += usize::from(super::wheel_change_sound_due(
                &mut elapsed,
                true,
                30,
                1.0 / 120.0,
            ));
        }
        assert_eq!(clicks, 15);
        assert!(!super::wheel_change_sound_due(&mut elapsed, true, 30, 0.0));

        // Per-item and discrete sounds are generated at the selection event.
        assert!(!super::wheel_change_sound_due(&mut elapsed, true, 10, 0.05));
        assert!(!super::wheel_change_sound_due(&mut elapsed, false, 30, 0.01));
    }

    #[test]
    fn wheel_taps_play_per_event_and_hold_release_spindown_is_silent() {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P1,
        );
        state.pending_audio.clear();
        super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Immediate);
        super::music_wheel_change(&mut state, -1, super::WheelChangeSound::Immediate);
        assert_eq!(state.selected_index, 1);
        assert_eq!(state.pending_audio.len(), 2, "both taps must click before update");
        assert!(state.wheel_change_sound_handled);

        // A one-entry wheel still registers a directional click.
        state.pending_audio.clear();
        state.entries.truncate(1);
        state.selected_index = 0;
        state.prev_selected_index = 0;
        super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Immediate);
        assert_eq!(state.pending_audio.len(), 1);

        // Low-speed held scrolling clicks on each item; fast scrolling leaves
        // them to the independent 15 Hz sound timer.
        state.pending_audio.clear();
        state.policy.interaction.wheel_switch_speed = 10;
        super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Automatic);
        assert_eq!(state.pending_audio.len(), 1);
        state.pending_audio.clear();
        state.policy.interaction.wheel_switch_speed = 30;
        super::music_wheel_change(&mut state, 1, super::WheelChangeSound::Automatic);
        assert!(state.pending_audio.is_empty());
        super::music_wheel_change(&mut state, -1, super::WheelChangeSound::Silent);
        assert!(state.pending_audio.is_empty(), "spin-down must not click");
    }
    use crate::screens::components::select_music::music_wheel;
    use crate::views::ProfilePickerView;
    use crate::{SimplyLoveEffect as ThemeEffect, SimplyLoveInputResult as ThemeInputResult};
    use deadlib_platform::input::{KeyCode, PadDir, RawKeyboardEvent};
    use deadlib_present::actors::Actor;
    use deadsync_chart::{SongData, SongPack, SyncPref};
    use deadsync_config::null_or_die::GraphOrigin;
    use deadsync_config::theme::{
        SelectMusicSeriesSource, SelectMusicSort, SelectMusicWheelStyle, SyncGraphMode,
    };
    use deadsync_core::input::InputSource;
    use deadsync_input::{InputBinding, InputEvent, Keymap, VirtualAction};
    use deadsync_online::lobbies as lobby_data;
    use deadsync_profile as profile_data;
    use null_or_die::GraphOrientation;
    use deadlib_hash::FxHashSet;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn raw_key(code: KeyCode, pressed: bool, repeat: bool) -> RawKeyboardEvent {
        RawKeyboardEvent {
            code,
            pressed,
            repeat,
            timestamp: Instant::now(),
            host_nanos: 0,
        }
    }

    fn collected_effect(mut effects: Vec<ThemeEffect>) -> ThemeEffect {
        match effects.len() {
            0 => ThemeEffect::None,
            1 => effects.pop().expect("one collected effect"),
            _ => ThemeEffect::Batch(effects),
        }
    }

    fn append_pending(state: &mut super::State, effect: ThemeEffect) -> ThemeEffect {
        let mut effects = Vec::new();
        super::append_pending_runtime(state, effect, &mut effects);
        collected_effect(effects)
    }

    fn handle_confirm(state: &mut super::State) -> ThemeEffect {
        let mut effects = Vec::new();
        super::handle_confirm(state, &mut effects);
        collected_effect(effects)
    }

    fn handle_pad_dir(
        state: &mut super::State,
        side: profile_data::PlayerSide,
        dir: PadDir,
        pressed: bool,
        timestamp: Instant,
    ) -> ThemeEffect {
        let mut effects = Vec::new();
        super::handle_pad_dir(state, side, dir, pressed, timestamp, &mut effects);
        collected_effect(effects)
    }

    fn handle_input(state: &mut super::State, ev: &InputEvent, fine: bool) -> ThemeEffect {
        let mut effects = Vec::new();
        super::handle_input(state, ev, fine, &mut effects);
        collected_effect(effects)
    }

    fn update(
        state: &mut super::State,
        dt: f32,
        smx: &deadsync_theme::views::SmxAssignmentView,
    ) -> ThemeEffect {
        let mut effects = Vec::new();
        super::update(state, dt, smx, &mut effects);
        collected_effect(effects)
    }

    fn open_late_join_profile_overlay(
        state: &mut super::State,
        side: profile_data::PlayerSide,
    ) -> ThemeEffect {
        let mut effects = Vec::new();
        super::open_late_join_profile_overlay(state, side, &mut effects);
        collected_effect(effects)
    }

    fn handle_player_options_mute_hotkey(
        state: &mut super::State,
        key: &RawKeyboardEvent,
    ) -> ThemeInputResult {
        let mut effects = Vec::new();
        let consumed = super::handle_player_options_mute_hotkey(state, key, &mut effects);
        ThemeInputResult {
            consumed,
            effect: collected_effect(effects),
        }
    }

    fn handle_raw_key_event(
        state: &mut super::State,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
    ) -> ThemeInputResult {
        let mut effects = Vec::new();
        let consumed = super::handle_raw_key_event(state, key, text, &mut effects);
        ThemeInputResult {
            consumed,
            effect: collected_effect(effects),
        }
    }

    fn handle_raw_key_event_with_modifiers(
        state: &mut super::State,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
    ) -> ThemeInputResult {
        let mut effects = Vec::new();
        let consumed = super::handle_raw_key_event_with_modifiers(
            state,
            key,
            text,
            ctrl_held,
            shift_held,
            alt_held,
            logo_held,
            &mut effects,
        );
        ThemeInputResult {
            consumed,
            effect: collected_effect(effects),
        }
    }

    #[test]
    fn elapsed_sync_retains_timer_text_until_the_visible_second_changes() {
        let mut state = init_placeholder();
        super::sync_elapsed(&mut state, 125.1, 3_600.0);
        let session_text = state.session_timer.text().to_owned();

        assert_eq!(super::elapsed_times(&state), (125.1, 3_600.0));
        assert_eq!(session_text, "02:05");
        assert_eq!(state.gameplay_timer.text(), "1:00:00");

        super::sync_elapsed(&mut state, 125.9, 3_600.9);
        assert_eq!(state.session_timer.text(), session_text);

        super::sync_elapsed(&mut state, 126.0, 3_601.0);
        assert_eq!(state.session_timer.text(), "02:06");
        assert_ne!(state.session_timer.text(), session_text);
    }

    /// A loaded GrooveStats board, so the scorebox draws the GrooveStats logo
    /// the placement tests locate it by. A loading pane belongs to no service
    /// and draws no logo.
    fn ready_gs_leaderboards() -> deadsync_score::CachedPlayerLeaderboardData {
        deadsync_score::CachedPlayerLeaderboardData {
            loading: false,
            error: None,
            data: Some(Arc::new(deadsync_score::PlayerLeaderboardData {
                panes: vec![deadsync_score::LeaderboardPane {
                    name: "GrooveStats".to_string(),
                    entries: vec![deadsync_score::LeaderboardEntry {
                        rank: 1,
                        name: "PerfectTaste".to_string(),
                        machine_tag: None,
                        score: 9999.0,
                        date: String::new(),
                        is_rival: false,
                        is_self: false,
                        is_fail: false,
                    }],
                    is_ex: false,
                    disabled: false,
                    personalized: true,
                    arrowcloud_kind: None,
                }],
                srpg_self_score: None,
                itl_self_score: None,
                itl_self_rank: None,
            })),
        }
    }

    fn texture_offset(actor: &Actor, key: &str) -> Option<[f32; 2]> {
        match actor {
            Actor::Sprite { source, offset, .. } if source.texture_key() == Some(key) => {
                Some(*offset)
            }
            Actor::Frame { children, .. } => {
                children.iter().find_map(|actor| texture_offset(actor, key))
            }
            _ => None,
        }
    }

    fn actor_has_text(actor: &Actor, expected: &str) -> bool {
        match actor {
            Actor::Text { content, .. } => content.as_str() == expected,
            Actor::Frame { children, .. } => {
                children.iter().any(|actor| actor_has_text(actor, expected))
            }
            _ => false,
        }
    }

    #[test]
    fn scorebox_presentation_hides_records_until_chart_snapshot_matches() {
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::Single;
        state.session.player_side = profile_data::PlayerSide::P1;
        state.session.joined = [true, false];
        state.selected_steps_index = 0;

        let song = super::test_folder_stats_song(0);
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);
        let current_hash =
            super::immediate_selected_charts(&state, profile_data::PlayStyle::Single)[0]
                .expect("test song should have a selected chart")
                .short_hash
                .clone();
        let scorebox = |chart_hash: String| deadsync_theme::views::ScoreboxSideView {
            joined: true,
            chart_hash: Some(chart_hash),
            machine_itg: Some(deadsync_theme::views::ScoreboxMachineView {
                name: "LEAK".to_string(),
                score_10000: 9999.0,
                failed: false,
            }),
            local_itg: Some(deadsync_theme::views::ScoreboxLocalView {
                score_10000: 9876.0,
                failed: false,
            }),
            ..Default::default()
        };

        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                scoreboxes: Some([
                    scorebox("previous-chart".to_string()),
                    deadsync_theme::views::ScoreboxSideView::default(),
                ]),
                ..Default::default()
            },
        );
        let stale_actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
        assert!(
            !stale_actors
                .iter()
                .any(|actor| actor_has_text(actor, "LEAK"))
        );
        assert!(
            !stale_actors
                .iter()
                .any(|actor| actor_has_text(actor, "99.99%"))
        );
        let stale = super::select_music_view(&state, 1, None).players[0];
        assert!(stale.chart.is_some());
        assert!(stale.local_records.machine.is_none());
        assert!(stale.local_records.personal.is_none());

        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                scoreboxes: Some([
                    scorebox(current_hash.clone()),
                    deadsync_theme::views::ScoreboxSideView::default(),
                ]),
                ..Default::default()
            },
        );
        let matched_actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
        assert!(
            matched_actors
                .iter()
                .any(|actor| actor_has_text(actor, "LEAK"))
        );
        assert!(
            matched_actors
                .iter()
                .any(|actor| actor_has_text(actor, "99.99%"))
        );

        state.session.player_side = profile_data::PlayerSide::P2;
        state.session.joined = [false, true];
        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                scoreboxes: Some([scorebox(current_hash.clone()), scorebox(current_hash)]),
                ..Default::default()
            },
        );
        let [p1, p2] = super::select_music_view(&state, 1, None).players;
        assert!(p1.chart.is_none());
        assert!(p1.local_records.machine.is_none());
        assert_eq!(p2.local_records.machine.unwrap().name, "LEAK");
        assert_eq!(p2.local_records.personal.unwrap().percent(), 98.76);
    }

    fn versus_scorebox_state(
        incumbent: profile_data::PlayerSide,
        gs_sides: [bool; 2],
    ) -> super::State {
        let song = super::test_folder_stats_song(0);
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::Versus;
        state.session.player_side = incumbent;
        state.session.joined = [true, true];
        state.session.guest = gs_sides.map(|active| !active);
        state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
        state.policy.presentation.show_scorebox = true;
        state.policy.presentation.scorebox_cycle_enabled = true;
        state.policy.presentation.scorebox_in_step_pane = false;
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", true);

        for side_idx in 0..2 {
            if !gs_sides[side_idx] {
                continue;
            }
            let chart_hash =
                super::immediate_selected_charts(&state, profile_data::PlayStyle::Versus)[side_idx]
                    .expect("versus test song should have a chart for each side")
                    .short_hash
                    .clone();
            state.scoreboxes[side_idx] = deadsync_theme::views::ScoreboxSideView {
                joined: true,
                chart_hash: Some(chart_hash),
                online_active: true,
                leaderboards: Some(ready_gs_leaderboards()),
                ..Default::default()
            };
        }
        state
    }

    #[test]
    fn chart_info_formats_rate_scaled_peak_nps_and_matrix_rating() {
        let profile = [deadsync_chart::MatrixRatingInput {
            effective_bpm: 180.0,
            measures: 32,
        }];
        let rate = 1.25f32;
        let matrix_rating = deadsync_simfile::matrix::matrix_rating_at_rate(10.0, &profile, rate);
        let text = super::cached_chart_info_text(
            true,
            false,
            true,
            11,
            10.0 * f64::from(rate),
            matrix_rating,
        );

        assert_eq!(
            text.as_ref(),
            format!("PNPS: 12.5 | MR: {matrix_rating:.2}")
        );
    }

    #[test]
    fn matrix_rating_cache_reuses_chart_and_rate_result() {
        let mut song = (*super::test_folder_stats_song(0)).clone();
        song.charts[0].matrix_rating = 10.0;
        song.charts[0].matrix_profile = Box::new([
            deadsync_chart::MatrixRatingInput {
                effective_bpm: 180.0,
                measures: 32,
            },
            deadsync_chart::MatrixRatingInput {
                effective_bpm: 300.0,
                measures: 12,
            },
        ]);
        let displayed = super::DisplayedChart {
            song: Arc::new(song),
            chart_ix: 0,
        };
        let chart = &displayed.song.charts[0];
        let mut cache = super::MatrixRatingCache::default();

        let first = cache.resolve(&displayed, chart, 1.25);
        assert_eq!(cache.next, 1);
        assert_eq!(cache.resolve(&displayed, chart, 1.25), first);
        assert_eq!(cache.next, 1, "cache hit should not replace an entry");
        assert_eq!(
            first,
            deadsync_simfile::matrix::matrix_rating_at_rate(
                chart.matrix_rating,
                &chart.matrix_profile,
                1.25,
            )
        );
        assert_ne!(cache.resolve(&displayed, chart, 1.5), first);
        assert_eq!(cache.next, 0);
    }

    fn song_search_query(state: &super::State) -> Option<&str> {
        match &state.song_search {
            super::select_music_menu::SongSearchState::Open(open) => Some(open.query.as_str()),
            _ => None,
        }
    }

    fn song_search_scope(
        state: &super::State,
    ) -> Option<super::select_music_menu::SongSearchScope> {
        match &state.song_search {
            super::select_music_menu::SongSearchState::Open(open) => Some(open.scope),
            _ => None,
        }
    }

    #[test]
    fn enabled_srpg_shop_is_available_without_srpg10_visuals() {
        let mut state = init_placeholder();
        state.policy.interaction.show_srpg_shop = true;
        state.policy.interaction.srpg10_visuals = false;

        let menu = super::build_select_music_menu(&state);

        assert!(
            menu.advanced
                .iter()
                .any(|item| item.action == super::select_music_menu::Action::SrpgShop)
        );
    }

    #[test]
    fn hard_tech_arena_menu_is_opt_in() {
        use super::select_music_menu::Action;
        let mut state = init_placeholder();
        let has_item = |state: &super::State| {
            super::build_select_music_menu(state).standalone.iter()
                .any(|item| matches!(item.action, Action::HardTechArena))
        };
        assert!(!has_item(&state));
        state.hard_tech_arena_enabled = true;
        assert!(has_item(&state));
        let _ = super::dispatch_menu_action(&mut state, Action::HardTechArena, profile_data::PlayerSide::P2);
        assert!(state.hard_tech_arena_requested);
        assert!(state.select_music_menu.is_hidden());
    }

    #[test]
    fn two_joined_players_change_style_like_simply_love_sort_menu() {
        use super::select_music_menu::Action;
        let styles = |play_style| {
            let mut state = init_placeholder();
            state.session.play_style = play_style;
            state.session.joined = [true, true];
            super::build_select_music_menu(&state)
                .styles
                .unwrap_or_default()
                .into_iter()
                .map(|item| (item.action, item.bottom_label.to_string()))
                .collect::<Vec<_>>()
        };
        for (versus, couple, routine) in [
            (
                profile_data::PlayStyle::Versus,
                profile_data::PlayStyle::Couple,
                profile_data::PlayStyle::Routine,
            ),
            (
                profile_data::PlayStyle::PumpVersus,
                profile_data::PlayStyle::PumpCouple,
                profile_data::PlayStyle::PumpRoutine,
            ),
        ] {
            let couples = (Action::SwitchToRoutine, "Couples".to_string());
            let half_couple = (Action::SwitchToCouple, "Half Couple".to_string());
            let to_versus = (Action::SwitchToVersus, "Versus".to_string());
            assert_eq!(styles(versus), [couples.clone(), half_couple.clone()]);
            assert_eq!(styles(couple), [to_versus.clone(), couples]);
            assert_eq!(styles(routine), [to_versus, half_couple]);
        }
    }

    #[test]
    fn disabled_srpg_shop_stays_hidden_with_srpg10_visuals() {
        let mut state = init_placeholder();
        state.policy.interaction.show_srpg_shop = false;
        state.policy.interaction.srpg10_visuals = true;

        let menu = super::build_select_music_menu(&state);

        assert!(
            menu.advanced
                .iter()
                .all(|item| item.action != super::select_music_menu::Action::SrpgShop)
        );
    }

    #[test]
    fn select_music_intro_stops_after_tweens_finish() {
        deadlib_present::runtime::clear_all();
        let mut actors = Vec::new();

        super::push_sl_select_music_bg_flash(&mut actors, 0.0);
        super::push_sl_select_music_wheel_cascade_mask(&mut actors, 0.0);
        assert_eq!(actors.len(), 27);

        actors.clear();
        super::push_sl_select_music_bg_flash(&mut actors, super::SL_WHEEL_CASCADE_TOTAL_SECONDS);
        super::push_sl_select_music_wheel_cascade_mask(
            &mut actors,
            super::SL_WHEEL_CASCADE_TOTAL_SECONDS,
        );
        assert_eq!(actors.len(), 27);

        actors.clear();
        super::push_sl_select_music_bg_flash(
            &mut actors,
            super::SL_WHEEL_CASCADE_TOTAL_SECONDS + 0.001,
        );
        super::push_sl_select_music_wheel_cascade_mask(
            &mut actors,
            super::SL_WHEEL_CASCADE_TOTAL_SECONDS + 0.001,
        );
        assert_eq!(actors.len(), 1);

        actors.clear();
        super::push_sl_select_music_bg_flash(&mut actors, super::SL_BG_FLASH_TOTAL_SECONDS);
        super::push_sl_select_music_wheel_cascade_mask(
            &mut actors,
            super::SL_BG_FLASH_TOTAL_SECONDS,
        );
        assert_eq!(actors.len(), 1);

        actors.clear();
        super::push_sl_select_music_bg_flash(&mut actors, super::SL_BG_FLASH_TOTAL_SECONDS + 0.001);
        super::push_sl_select_music_wheel_cascade_mask(
            &mut actors,
            super::SL_BG_FLASH_TOTAL_SECONDS + 0.001,
        );
        assert!(actors.is_empty());
        deadlib_present::runtime::clear_all();
    }

    #[test]
    fn banner_texture_key_preserves_dynamic_and_fallback_selection() {
        let mut state = init_placeholder();
        state.current_banner_key = Arc::<str>::from("dynamic/banner-key");
        state.policy.media.show_banners = true;

        let dynamic = banner_texture_key(&state);
        assert_eq!(dynamic.as_ref(), "dynamic/banner-key");
        assert!(Arc::ptr_eq(&dynamic, &state.current_banner_key));

        state.policy.media.show_banners = false;
        state.active_color_index = -1;
        let fallback_a = banner_texture_key(&state);
        let fallback_b = banner_texture_key(&state);
        assert_eq!(fallback_a.as_ref(), "banner12.png");
        assert!(Arc::ptr_eq(&fallback_a, &fallback_b));
    }

    #[test]
    fn shared_select_music_view_keeps_the_focused_song_and_stage_prompt() {
        use super::MusicWheelEntry;

        let mut state = init_placeholder();
        let selected = test_song("First chart");
        state.entries = vec![
            MusicWheelEntry::PackHeader {
                name: Arc::from("Pack"),
                original_index: 0,
                banner_path: None,
                song_count: 2,
                pack_key: Some(Arc::from("Pack")),
                parent_series: None,
            },
            MusicWheelEntry::Song(Arc::clone(&selected)),
            MusicWheelEntry::Song(test_song("Second chart")),
        ];
        state.selected_index = 1;
        state.selected_steps_index = 3;
        state.session.joined = [false, true];
        state.expanded_pack_name = Some(Arc::from("Pack"));
        state.current_banner_key = Arc::from("selected/banner");
        state.policy.media.show_banners = true;
        state.policy.presentation.show_stage_display = true;
        super::sync_song_launch_prompt(&mut state, super::SongLaunchPrompt::OfferOptions);

        let view = super::select_music_view(&state, 4, Some(&state.current_banner_key));
        let center = super::SELECT_MUSIC_WHEEL_ROWS / 2;
        assert_eq!(view.rows[0].unwrap().title, "Second chart");
        assert_eq!(view.rows[1].unwrap().title, "Pack");
        assert!(view.rows[center - 1].unwrap().expanded);
        assert_eq!(view.rows[center].unwrap().title, "First chart");
        assert_eq!(view.rows[center + 1].unwrap().title, "Second chart");
        assert_eq!(view.song.unwrap().title, selected.title);
        assert_eq!(view.stage_number, Some(4));
        assert_eq!(view.prompt, super::SelectMusicPrompt::OfferOptions);
        assert!(view.players[1].joined);
        assert_eq!(view.players[1].step_index, 3);
        assert!(Arc::ptr_eq(view.banner_texture.unwrap(), &state.current_banner_key));

        state.test_input_overlay_visible = true;
        let unrelated: Arc<str> = Arc::from("other/banner");
        let view = super::select_music_view(&state, 4, Some(&unrelated));
        assert_eq!(view.prompt, super::SelectMusicPrompt::Hidden);
        assert!(view.banner_texture.is_none());
    }

    #[test]
    fn info_box_cache_preserves_children_and_refreshes_changed_content() {
        let mut cache = super::InfoBoxActorCache::default();
        let labels = super::SelectMusicLabels::load();
        let first = cache.resolve(
            320.0,
            &labels,
            Arc::from("Artist A"),
            Arc::from("120"),
            Arc::from("2:00"),
        );
        let expected = super::build_info_box_children(
            cache
                .key
                .as_ref()
                .expect("cache should retain its input key"),
            320.0,
        );
        assert_eq!(format!("{expected:?}"), format!("{:?}", first.as_ref()));

        let repeated = cache.resolve(
            320.0,
            &labels,
            Arc::from("Artist A"),
            Arc::from("120"),
            Arc::from("2:00"),
        );
        assert!(Arc::ptr_eq(&first, &repeated));

        let changed = cache.resolve(
            320.0,
            &labels,
            Arc::from("Artist B"),
            Arc::from("120"),
            Arc::from("2:00"),
        );
        assert!(!Arc::ptr_eq(&first, &changed));
    }

    #[test]
    fn info_text_front_cache_preserves_hits_changes_and_normalization() {
        let first = super::format_chart_length(197);
        let repeated = super::format_chart_length(197);
        assert!(Arc::ptr_eq(&first, &repeated));
        assert_eq!(first, super::format_chart_length_hashed(197));

        let changed = super::format_chart_length(198);
        assert_ne!(first, changed);
        assert_eq!(changed, super::format_chart_length_hashed(198));
        assert_eq!(
            super::format_bpm_with_rate(Some((128.0, 184.0)), f32::NAN),
            super::format_bpm_with_rate_hashed(128.0, 184.0, 1.0),
        );
        assert_eq!(
            super::format_padded_time(-10.0),
            super::format_padded_time_hashed(0),
        );
    }

    #[test]
    fn flattened_breakdown_children_preserve_parent_offset_and_z() {
        let mut actors = Vec::new();
        super::push_flat_breakdown_child(
            &mut actors,
            crate::act!(quad: align(0.0, 0.0): xy(4.0, 6.0): setsize(8.0, 10.0): z(2)),
            100.0,
            200.0,
            51,
        );
        let deadlib_present::actors::Actor::Sprite { offset, z, .. } = &actors[0] else {
            panic!("flattened quad should remain a sprite actor");
        };
        assert_eq!(*offset, [104.0, 206.0]);
        assert_eq!(*z, 53);
    }

    #[test]
    fn downloads_overlay_f5_queues_failed_retry() {
        let mut state = init_placeholder();
        state.downloads_overlay = super::select_music_menu::show_downloads_overlay();
        state.downloads.push(crate::views::SelectMusicDownloadView {
            name: "Timed Out Unlock".to_string(),
            current_bytes: 512,
            total_bytes: 1_024,
            complete: true,
            error_message: Some("timed out".to_string()),
        });

        let consumed =
            handle_downloads_overlay_raw_key(&mut state, Some(&raw_key(KeyCode::F5, true, false)));
        assert!(consumed);
        assert!(matches!(
            state.pending_online.as_slice(),
            [crate::SimplyLoveOnlineRequest::RetryUnlockDownloads]
        ));

        state.pending_online.clear();
        let consumed =
            handle_downloads_overlay_raw_key(&mut state, Some(&raw_key(KeyCode::F5, true, true)));
        assert!(consumed);
        assert!(state.pending_online.is_empty());
    }

    #[test]
    fn solo_runtime_side_tracks_double_p2_runtime_side() {
        assert_eq!(
            solo_runtime_side(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P1
            ),
            profile_data::PlayerSide::P1
        );
        assert_eq!(
            solo_runtime_side(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P2
            ),
            profile_data::PlayerSide::P2
        );
        assert_eq!(
            solo_runtime_side(
                profile_data::PlayStyle::Double,
                profile_data::PlayerSide::P1
            ),
            profile_data::PlayerSide::P1
        );
        assert_eq!(
            solo_runtime_side(
                profile_data::PlayStyle::Double,
                profile_data::PlayerSide::P2
            ),
            profile_data::PlayerSide::P2
        );
    }

    #[test]
    fn pattern_info_select_code_matches_itgmania_timing() {
        let start = Instant::now();
        let mut state = super::PatternInfoState::default();

        assert!(!super::register_pattern_info_select(
            &mut state,
            profile_data::PlayerSide::P1,
            start,
        ));
        assert!(!super::register_pattern_info_select(
            &mut state,
            profile_data::PlayerSide::P1,
            start + Duration::from_millis(601),
        ));
        assert!(!state.visible[0]);

        // The 0.6s boundary is inclusive, and the newest press remains in the
        // queue so each subsequent quick press matches the preceding one.
        assert!(super::register_pattern_info_select(
            &mut state,
            profile_data::PlayerSide::P1,
            start + Duration::from_millis(1201),
        ));
        assert!(state.visible[0]);
        assert!(super::register_pattern_info_select(
            &mut state,
            profile_data::PlayerSide::P1,
            start + Duration::from_millis(1801),
        ));
        assert!(!state.visible[0]);
        assert!(!state.visible[1]);
    }

    #[test]
    fn pattern_info_select_code_is_per_player() {
        let start = Instant::now();
        let mut state = super::PatternInfoState::default();

        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            assert!(!super::register_pattern_info_select(
                &mut state, side, start,
            ));
        }
        assert!(super::register_pattern_info_select(
            &mut state,
            profile_data::PlayerSide::P2,
            start + Duration::from_millis(300),
        ));

        assert_eq!(state.visible, [false, true]);
    }

    fn input_event(action: VirtualAction, source: InputSource, pressed: bool) -> InputEvent {
        input_event_at(action, source, 0, pressed, Instant::now())
    }

    fn input_event_at(
        action: VirtualAction,
        source: InputSource,
        input_slot: u32,
        pressed: bool,
        timestamp: Instant,
    ) -> InputEvent {
        InputEvent {
            action,
            input_slot,
            pressed,
            source,
            timestamp,
            timestamp_host_nanos: 0,
            stored_at: timestamp,
            emitted_at: timestamp,
        }
    }

    fn assert_stop_then_consume(result: ThemeInputResult) {
        assert!(result.consumed);
        assert!(matches!(
            result.effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::StopMusic
            ))
        ));
    }

    fn assert_ignored(result: ThemeInputResult) {
        assert!(!result.consumed);
        assert!(matches!(result.effect, ThemeEffect::None));
    }

    /// The key was swallowed without scheduling any work, which is how the open
    /// song search overlay reports that it owns the keyboard.
    fn assert_consumed_quiet(result: ThemeInputResult) {
        assert!(result.consumed);
        assert!(matches!(result.effect, ThemeEffect::None));
    }

    /// Opening the song-search overlay also queues an off-thread ranking request,
    /// so the consumed result carries stop-music followed by the search request.
    fn assert_stop_search_consume(result: ThemeInputResult) {
        assert!(result.consumed);
        let ThemeEffect::Batch(effects) = result.effect else {
            panic!("expected stop-music + search request on the consumed input");
        };
        assert!(
            matches!(
                effects.as_slice(),
                [
                    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                        deadsync_theme::AudioRequest::StopMusic
                    )),
                    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_)),
                ]
            ),
            "unexpected open-search effect batch: {effects:?}"
        );
    }

    /// A rebuild-triggering search edit (typing) queues an off-thread ranking
    /// request, so the returned effect is either that request or `None` when the
    /// edit changed nothing. Typed text is only reported as consumed when it
    /// scheduled that request.
    fn assert_search_request_or_none(result: ThemeInputResult) {
        match result.effect {
            ThemeEffect::None => assert!(
                !result.consumed,
                "typed text that changed nothing must not be consumed"
            ),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_)) => {
                assert!(result.consumed, "a queued search request counts as work");
            }
            other => panic!("expected a search request or none, got {other:?}"),
        }
    }

    /// A rebuild-triggering action that also consumes input (Tab complete,
    /// Shift+Tab scope toggle, Backspace) consumes the key and carries the
    /// search request, or no effect at all when nothing rebuilt.
    fn assert_search_then_consume(result: ThemeInputResult) {
        assert!(result.consumed);
        assert!(
            matches!(
                result.effect,
                ThemeEffect::None
                    | ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(_))
            ),
            "expected consume (with optional search), got {:?}",
            result.effect
        );
    }

    #[test]
    fn embedded_profile_consumer_preserves_sound_before_selection() {
        crate::tests::init_paths();
        let mut state = init_placeholder();
        let mut overlay = profile_boxes::init(ProfilePickerView::default());
        profile_boxes::set_fast_switch(&mut overlay, true);
        profile_boxes::set_joined(&mut overlay, true, false);
        state.profile_switch_overlay = Some(overlay);
        let mut effects = Vec::with_capacity(2);

        let effect = handle_profile_switch_overlay_input(
            &mut state,
            &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
            &mut effects,
        );
        append_pending_runtime(&mut state, effect, &mut effects);

        assert!(state.profile_switch_overlay.is_none());
        assert_eq!(effects.len(), 2);
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/start.ogg"
        ));
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::Select {
                    fast_switch: true,
                    ..
                }
            ))
        ));
    }

    #[test]
    fn embedded_profile_consumer_forwards_sound_only_effects() {
        crate::tests::init_paths();
        let mut overlay = profile_boxes::init(ProfilePickerView::default());
        profile_boxes::set_joined(&mut overlay, false, false);
        let mut effects = Vec::with_capacity(1);
        let outcome = profile_boxes::handle_input(
            &mut overlay,
            &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
            &mut effects,
        );

        assert_eq!(outcome, profile_boxes::InputOutcome::Continue);
        assert!(matches!(
            effects.as_slice(),
            [ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            ))] if *path == "assets/sounds/start.ogg"
        ));
    }

    #[test]
    fn embedded_profile_consumer_suppresses_cancel_navigation() {
        crate::tests::init_paths();
        let mut state = init_placeholder();
        let mut overlay = profile_boxes::init(ProfilePickerView::default());
        profile_boxes::set_fast_switch(&mut overlay, true);
        profile_boxes::set_joined(&mut overlay, false, false);
        state.profile_switch_overlay = Some(overlay);
        let mut effects = Vec::with_capacity(1);

        let effect = handle_profile_switch_overlay_input(
            &mut state,
            &input_event(VirtualAction::p1_back, InputSource::Keyboard, true),
            &mut effects,
        );
        append_pending_runtime(&mut state, effect, &mut effects);

        assert!(state.profile_switch_overlay.is_none());
        assert!(effects.is_empty());
    }

    fn late_join_chart_state(
        style: profile_data::PlayStyle,
        active_side: profile_data::PlayerSide,
        difficulties: &[&str],
        selected_steps: usize,
    ) -> super::State {
        let mut song = (*super::test_folder_stats_song(0)).clone();
        let template = song.charts[0].clone();
        song.charts = difficulties
            .iter()
            .enumerate()
            .map(|(index, difficulty)| {
                let mut chart = template.clone();
                chart.chart_type = style.chart_type().to_string();
                chart.difficulty = (*difficulty).to_string();
                chart.description = format!("Chart {index}");
                chart.short_hash = format!("join-{index}");
                chart.music_path = Some(PathBuf::from("Songs/Join/music.ogg"));
                chart.max_nps = 4.0 * (index + 1) as f64;
                chart.measure_nps_vec = vec![chart.max_nps];
                chart.measure_seconds_vec = vec![0.0];
                chart
            })
            .collect();
        let mut incompatible = template;
        incompatible.chart_type = "dance-double".to_string();
        song.charts.push(incompatible);

        let mut state = init_placeholder();
        state.session.play_style = style;
        state.session.player_side = active_side;
        state.session.joined = [
            active_side == profile_data::PlayerSide::P1,
            active_side == profile_data::PlayerSide::P2,
        ];
        state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
        state.selected_index = 0;
        state.selected_steps_index = selected_steps;
        state.preferred_difficulty_index = 4;
        state.p2_selected_steps_index = 2;
        state.p2_preferred_difficulty_index = 2;
        state.policy.media.show_previews = false;
        super::prime_displayed_chart_data(&mut state);
        state
    }

    fn assert_late_join_charts_and_density(state: &mut super::State, expected: [usize; 2]) {
        assert_eq!(
            [state.selected_steps_index, state.p2_selected_steps_index],
            expected
        );
        let super::MusicWheelEntry::Song(song) = &state.entries[state.selected_index] else {
            panic!("expected selected song");
        };
        let song = song.clone();
        let charts = expected.map(|index| {
            song.chart_for_steps_index(state.session.play_style.chart_type(), index)
                .expect("selection must resolve to a compatible chart")
        });
        for (displayed, chart) in [
            state.displayed_chart_p1.as_ref(),
            state.displayed_chart_p2.as_ref(),
        ]
        .into_iter()
        .zip(charts)
        {
            let displayed = displayed.expect("chart details must be available immediately");
            assert_eq!(
                displayed.song.charts[displayed.chart_ix].short_hash,
                chart.short_hash
            );
        }

        let mut graphs = [None, None];
        for _ in 0..12 {
            let mut effects = Vec::new();
            super::update(
                state,
                1.0 / 60.0,
                &super::SmxAssignmentView::default(),
                &mut effects,
            );
            for effect in effects {
                if let ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                    crate::SimplyLoveMediaRequest::DensityGraph { slot, chart_opt },
                )) = effect
                {
                    let index = match slot {
                        super::DensityGraphSlot::SelectMusicP1 => 0,
                        super::DensityGraphSlot::SelectMusicP2 => 1,
                    };
                    graphs[index] = chart_opt;
                }
            }
            if graphs.iter().all(Option::is_some) {
                break;
            }
        }
        for (graph, chart) in graphs.into_iter().zip(charts) {
            let graph = graph.expect("density must refresh without moving the wheel");
            assert!(!graph.measure_nps_vec.is_empty());
            assert_eq!(graph.max_nps, chart.max_nps);
            assert_eq!(graph.measure_nps_vec, chart.measure_nps_vec);
            assert_eq!(graph.measure_seconds_vec, chart.measure_seconds_vec);
        }
        assert_eq!(
            [state.selected_steps_index, state.p2_selected_steps_index],
            expected
        );
    }

    #[test]
    fn late_join_guest_uses_first_playable_chart_and_retains_expert() {
        use profile_data::{PlayStyle, PlayerSide};
        for (single, versus) in [
            (PlayStyle::Single, PlayStyle::Versus),
            (PlayStyle::PumpSingle, PlayStyle::PumpVersus),
        ] {
            for active_side in [PlayerSide::P1, PlayerSide::P2] {
                for (difficulties, first) in [
                    (&["Challenge"][..], 4),
                    (&["Hard", "Challenge"][..], 3),
                    (&["Easy", "Challenge"][..], 1),
                ] {
                    for preferred in [2, 4] {
                        let mut state = late_join_chart_state(single, active_side, difficulties, 4);
                        let join_side = if active_side == PlayerSide::P1 {
                            PlayerSide::P2
                        } else {
                            PlayerSide::P1
                        };
                        let joined = super::SelectMusicSessionView {
                            play_style: versus,
                            joined: [true, true],
                            ..state.session
                        };
                        super::apply_player_join(&mut state, joined, join_side, [preferred; 2]);
                        let expected = if active_side == PlayerSide::P1 {
                            [4, first]
                        } else {
                            [first, 4]
                        };
                        assert_late_join_charts_and_density(&mut state, expected);

                        // Confirming the already assigned Guest profile must not
                        // replace either current chart with its saved preference.
                        super::apply_profile_preferences(&mut state, [None, None]);
                        assert_late_join_charts_and_density(&mut state, expected);
                        let incumbent_preferred = if active_side == PlayerSide::P1 {
                            state.preferred_difficulty_index
                        } else {
                            state.p2_preferred_difficulty_index
                        };
                        assert_eq!(incumbent_preferred, 4);
                    }
                }
            }
        }
    }

    #[test]
    fn late_join_retains_selected_edit_and_supports_edit_only_song() {
        use profile_data::{PlayStyle, PlayerSide};
        for active_side in [PlayerSide::P1, PlayerSide::P2] {
            let mut state =
                late_join_chart_state(PlayStyle::Single, active_side, &["Edit", "Edit"], 6);
            let join_side = if active_side == PlayerSide::P1 {
                PlayerSide::P2
            } else {
                PlayerSide::P1
            };
            let joined = super::SelectMusicSessionView {
                play_style: PlayStyle::Versus,
                joined: [true, true],
                ..state.session
            };
            super::apply_player_join(&mut state, joined, join_side, [2; 2]);
            super::apply_profile_preferences(&mut state, [None, None]);
            let expected = if active_side == PlayerSide::P1 {
                [6, 5]
            } else {
                [5, 6]
            };
            assert_late_join_charts_and_density(&mut state, expected);
        }
    }

    #[test]
    fn late_join_changed_profile_resolves_missing_preference_without_resetting_partner() {
        use profile_data::{PlayStyle, PlayerSide};
        for active_side in [PlayerSide::P1, PlayerSide::P2] {
            let mut state = late_join_chart_state(
                PlayStyle::Single,
                active_side,
                &["Easy", "Hard", "Challenge"],
                4,
            );
            let join_side = if active_side == PlayerSide::P1 {
                PlayerSide::P2
            } else {
                PlayerSide::P1
            };
            let joined = super::SelectMusicSessionView {
                play_style: PlayStyle::Versus,
                joined: [true, true],
                ..state.session
            };
            super::apply_player_join(&mut state, joined, join_side, [2; 2]);
            let preferences = if join_side == PlayerSide::P1 {
                [Some(2), None]
            } else {
                [None, Some(2)]
            };
            super::apply_profile_preferences(&mut state, preferences);
            // Missing Medium is equally far from Easy and Hard: the first wins.
            let expected = if active_side == PlayerSide::P1 {
                [4, 1]
            } else {
                [1, 4]
            };
            assert_late_join_charts_and_density(&mut state, expected);
        }
    }

    #[test]
    fn late_join_profile_selection_emits_fast_request() {
        crate::tests::init_paths();
        let joining_side = profile_data::PlayerSide::P2;
        let mut overlay = profile_boxes::init_late_join(
            ProfilePickerView::default(),
            joining_side,
            std::array::from_fn(|_| profile_data::ActiveProfile::Guest),
        );
        profile_boxes::set_fast_switch(&mut overlay, true);
        profile_boxes::enter_late_join(&mut overlay, joining_side);

        let mut effects = Vec::with_capacity(2);
        let outcome = profile_boxes::handle_input(
            &mut overlay,
            &input_event(VirtualAction::p2_start, InputSource::Keyboard, true),
            &mut effects,
        );
        assert_eq!(outcome, profile_boxes::InputOutcome::Selected);
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::Select {
                    p1_joined: true,
                    p2_joined: true,
                    fast_switch: true,
                    ..
                }
            ))
        ));
    }

    #[test]
    fn opening_late_join_returns_its_preview_stop_request() {
        crate::tests::init_paths();
        let mut state = init_placeholder();

        let effect = open_late_join_profile_overlay(&mut state, profile_data::PlayerSide::P2);

        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::StopMusic
            ))
        ));
        assert!(state.pending_audio.is_empty());
        assert!(state.profile_switch_overlay.is_some());
    }

    fn test_song(title: &str) -> Arc<SongData> {
        Arc::new(SongData {
            simfile_path: PathBuf::from(format!("{title}.ssc")),
            title: title.to_string(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: None,
            background_path: None,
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

    fn test_song_with_music(title: &str, path: &str) -> Arc<SongData> {
        let mut song = (*test_song(title)).clone();
        song.music_path = Some(PathBuf::from(path));
        Arc::new(song)
    }

    fn folder_stats_state() -> super::State {
        let song = super::test_folder_stats_song(0);
        let entries = vec![
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Folder Stats Pack"),
                original_index: 0,
                banner_path: Some(Arc::from(PathBuf::from("folder-stats.png"))),
                song_count: 1,
                pack_key: Some(Arc::from("folder-stats-pack")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(song.clone()),
        ];
        let hard_hash = song.charts[3].short_hash.clone();
        let mut state = init_placeholder();
        state.all_entries = entries.clone().into();
        state.group_entries = entries.clone().into();
        state.folder_stats = super::FolderStatsCache::new(&entries);
        state.entries = entries;
        state.selected_index = 1;
        state.sort_mode = WheelSortMode::Group;
        state.history.sides[0].available = true;
        state.history.sides[0].cached_scores.push((
            hard_hash,
            deadsync_score::CachedScore {
                grade: deadsync_score::Grade::Tier02,
                score_percent: 0.95,
                lamp_index: None,
                lamp_judge_count: None,
            },
        ));
        state
    }

    #[test]
    fn folder_stats_index_resolves_header_and_song_without_scanning() {
        let mut state = folder_stats_state();

        let (song_pack, song_name, song_banner) =
            super::selected_group_header_for_folder_stats(&state).expect("song pack");
        assert_eq!(song_pack, 0);
        assert_eq!(song_name, "Folder Stats Pack");
        assert_eq!(
            song_banner.map(Arc::as_ref),
            Some(Path::new("folder-stats.png"))
        );
        assert_eq!(
            state.folder_stats.packs[0].banner_texture_key.as_deref(),
            Some("folder-stats.png")
        );
        assert_eq!(state.folder_stats.packs[0].entry_range, 1..2);

        state.selected_index = 0;
        let (header_pack, header_name, _) =
            super::selected_group_header_for_folder_stats(&state).expect("header pack");
        assert_eq!(header_pack, song_pack);
        assert_eq!(header_name, "Folder Stats Pack");
    }

    #[test]
    fn folder_stats_text_keeps_zmod_maxwidth_before_frame_scale() {
        let mut state = folder_stats_state();
        state.session.guest[0] = false;
        let mut actors = Vec::new();

        super::push_folder_stats_overlay(
            &mut actors,
            &state,
            &deadlib_assets::AssetManager::<()>::new(),
            profile_data::PlayerSide::P1,
            "Rairly",
            "dance-single",
            None,
            3,
            false,
        );

        let deadlib_present::actors::Actor::Frame { children, .. } = &actors[0] else {
            panic!("folder stats should be an actor frame");
        };
        for expected in ["Folder Stats Pack", "Rairly"] {
            let deadlib_present::actors::Actor::Text {
                max_width,
                max_w_pre_zoom,
                ..
            } = children
                .iter()
                .find(|actor| {
                    matches!(
                        actor,
                        deadlib_present::actors::Actor::Text { content, .. }
                            if content.as_str() == expected
                    )
                })
                .expect("folder and profile names should be rendered")
            else {
                unreachable!();
            };
            assert_eq!(*max_width, Some(200.0));
            assert!(*max_w_pre_zoom);
        }
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn folder_stats_renders_imported_quints_after_history_refresh() {
        use deadsync_online::arrowcloud::scores_from_retrieve_entry_map;

        let mut state = folder_stats_state();
        state.session.guest[0] = false;
        let assets = deadlib_assets::AssetManager::<()>::new();
        // Arrow-Cloud/theme v20260901.2, PerPlayer/FolderStats.lua: show
        // columns from the best earned grade down to one star, including quints.
        for (ex_percent, star_counts, sprite_states) in [
            (99.99, [0, 1, 0, 0, 0], [1, 2, 3, 4].as_slice()),
            (100.0, [1, 0, 0, 0, 0], [0, 1, 2, 3, 4].as_slice()),
        ] {
            let wire = serde_json::json!({
                "3": {"score": "100.00", "grade": "Quad"},
                "2": {"score": ex_percent}
            }).to_string();
            let imported = deadlib_serialize::json::decode_str(&wire).unwrap();
            let score = scores_from_retrieve_entry_map(&imported)
                .to_cached_itg_score()
                .unwrap();
            let mut history = state.history.clone();
            history.sides[0].cached_scores[0].1 = score;
            reset_preview_after_gameplay(&mut state, history);

            let summary = super::build_folder_stats_summary(
                &state,
                0,
                profile_data::PlayerSide::P1,
                "dance-single",
                "Hard",
            );
            assert_eq!(summary.count_charts, 1);
            assert_eq!(summary.passes, 1);
            assert_eq!(summary.star_counts, star_counts);

            let mut actors = Vec::new();
            super::push_folder_stats_overlay(
                &mut actors,
                &state,
                &assets,
                profile_data::PlayerSide::P1,
                "Player",
                "dance-single",
                None,
                3,
                false,
            );
            let Actor::Frame { children, .. } = &actors[0] else {
                panic!("folder stats should be an actor frame");
            };
            let grade_cells: Vec<_> = children
                .iter()
                .filter_map(|actor| match actor {
                    Actor::Sprite {
                        source,
                        cell: Some((cell, _)),
                        visible: true,
                        ..
                    } if source.texture_key() == Some("grades/grades 1x19.png") => Some(*cell),
                    _ => None,
                })
                .collect();
            assert_eq!(grade_cells, sprite_states);
            let grade_counts: Vec<u32> = children
                .iter()
                .filter_map(|actor| match actor {
                    Actor::Text { content, .. } => content.as_str().parse().ok(),
                    _ => None,
                })
                .collect();
            let expected_counts: Vec<_> = sprite_states
                .iter()
                .map(|&cell| star_counts[cell as usize])
                .collect();
            assert_eq!(grade_counts, expected_counts);
            assert!(children.iter().any(|actor| matches!(
                actor,
                Actor::Text { content, .. } if content.as_str() == "Total Hard: 1/1"
            )));
        }
    }

    #[test]
    fn folder_stats_summary_memoizes_and_invalidates_with_history() {
        let mut state = folder_stats_state();

        let summary = super::build_folder_stats_summary(
            &state,
            0,
            profile_data::PlayerSide::P1,
            "dance-single",
            "Hard",
        );
        assert_eq!(summary.count_charts, 1);
        assert_eq!(summary.passes, 1);
        assert_eq!(
            state.folder_stats.summaries.borrow()[0].by_side_chart[0][0].len(),
            1
        );
        assert_eq!(
            super::build_folder_stats_summary(
                &state,
                0,
                profile_data::PlayerSide::P1,
                "dance-single",
                "Hard",
            ),
            summary
        );

        let mut history = crate::views::SelectMusicHistoryView::default();
        history.sides[0].available = true;
        reset_preview_after_gameplay(&mut state, history);
        assert!(state.folder_stats.summaries.borrow()[0].by_side_chart[0][0].is_empty());
        let refreshed = super::build_folder_stats_summary(
            &state,
            0,
            profile_data::PlayerSide::P1,
            "dance-single",
            "Hard",
        );
        assert_eq!(refreshed.count_charts, 1);
        assert_eq!(refreshed.passes, 0);

        // Pump styles reuse their summaries instead of rescanning every frame.
        for (index, chart_type) in [(2, "pump-single"), (3, "pump-double")] {
            let pump = super::build_folder_stats_summary(
                &state,
                0,
                profile_data::PlayerSide::P1,
                chart_type,
                "Hard",
            );
            assert_eq!(
                state.folder_stats.summaries.borrow()[0].by_side_chart[0][index].get("Hard"),
                Some(&pump)
            );
        }
    }

    fn test_running_sync_overlay() -> super::NullOrDieOverlayData {
        let cols = 2;
        let digest_rows = 2;
        super::NullOrDieOverlayData {
            simfile_path: PathBuf::from("song.ssc"),
            song_title: "Sync Test".to_string(),
            chart_label: "Hard".to_string(),
            kernel_target: crate::SimplyLoveSyncKernelTarget::Digest,
            kernel_type: crate::SimplyLoveSyncKernel::Rising,
            graph_mode: deadsync_config::theme::SyncGraphMode::PostKernelFingerprint,
            graph_orientation: null_or_die::GraphOrientation::Vertical,
            graph_origin: deadsync_config::null_or_die::GraphOrigin::Bottom,
            confidence_threshold: 0.8,
            cols,
            freq_rows: 0,
            total_beats: digest_rows,
            digest_rows,
            times_ms: Vec::new(),
            freq_domain: Vec::new(),
            beat_digest: vec![0.1, 0.2, 0.3, 0.4],
            digest_col_sums: Vec::new(),
            post_rows: 0,
            post_kernel: Vec::new(),
            convolution: Vec::new(),
            curve_mesh: None,
            edge_discard: 2,
            beats_processed: digest_rows,
            preview_bias_ms: Some(0.0),
            final_bias_ms: None,
            final_confidence: None,
            result_cached: false,
            phase: super::NullOrDieOverlayPhase::Running,
            phase_changed_at: Instant::now(),
            error_text: None,
            manual_delta_seconds: 0.0,
            nav_held_dir: None,
            nav_held_since: None,
            nav_last_tick_at: None,
            nav_last_sfx_at: None,
            confirm_selection: None,
            presentation_revision: 0,
            presentation: std::cell::RefCell::new(None),
        }
    }

    fn render_null_or_die_overlay(overlay: &super::NullOrDieOverlayData) -> Vec<Actor> {
        let mut actors = Vec::with_capacity(36);
        super::push_null_or_die_overlay(
            &mut actors,
            overlay,
            0,
            deadsync_config::theme::MachineFont::Wendy,
        );
        actors
    }

    fn test_song_in_pack(pack: &str, song_dir: &str, title: &str) -> Arc<SongData> {
        Arc::new(SongData {
            simfile_path: PathBuf::from(format!("/songs/{pack}/{song_dir}/song.ssc")),
            title: title.to_string(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: None,
            background_path: None,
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

    #[test]
    fn lobby_song_path_omits_filesystem_series() {
        let mut song = (*test_song_in_pack("Pack", "Song", "Nested Song")).clone();
        song.simfile_path = PathBuf::from("/songs/Series/Pack/Song/chart.sm");

        assert_eq!(
            super::lobby_song_path(&song, &[PathBuf::from("/songs")]).as_deref(),
            Some("Pack/Song")
        );
    }

    #[test]
    fn replaygain_prewarm_emits_once_and_precedes_later_media() {
        let mut song_a = (*test_song("Song A1")).clone();
        song_a.music_path = Some(PathBuf::from("Pack A/Song A1/music.ogg"));
        let mut song_b = (*test_song("Song A2")).clone();
        song_b.music_path = Some(PathBuf::from("Pack A/Song A2/music.ogg"));

        let mut state = init_placeholder();
        state.expanded_pack_name = Some(Arc::from("Pack A"));
        state.group_entries = vec![
            header("Pack A", 0, 2, Some("Pack A")),
            super::MusicWheelEntry::Song(Arc::new(song_a)),
            super::MusicWheelEntry::Song(Arc::new(song_b)),
        ]
        .into();

        let prewarm = maybe_prewarm_replaygain_for_pack(&mut state, true)
            .expect("expanded pack should request ReplayGain prewarming");
        let later = ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(None),
        ));
        let ThemeEffect::Batch(effects) = prepend_pending_effect(Some(prewarm), later) else {
            panic!("prewarm and later media work should be batched");
        };
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PrewarmReplayGain(paths)
            )) if paths == &[
                PathBuf::from("Pack A/Song A1/music.ogg"),
                PathBuf::from("Pack A/Song A2/music.ogg"),
            ]
        ));
        assert!(matches!(
            effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::Banner(None)
            ))
        ));
        assert!(maybe_prewarm_replaygain_for_pack(&mut state, true).is_none());
    }

    #[test]
    fn confirm_preview_uses_shell_prepared_media_policy() {
        let mut song = (*test_song("Preview Song")).clone();
        song.music_path = Some(PathBuf::from("Pack/Preview Song/music.ogg"));
        song.music_length_seconds = 30.0;
        song.total_length_seconds = 30;
        let song = Arc::new(song);

        let mut disabled = init_placeholder();
        disabled.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        let ThemeEffect::Batch(effects) = handle_confirm(&mut disabled) else {
            panic!("expected the start sound and a confirmed song");
        };
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::PlaySfx(_)
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                    super::SongLaunchRequest::Confirm(choice)
                )),
            ] if Arc::ptr_eq(&choice.song, &song)
        ));
        assert!(disabled.currently_playing_preview_song.is_none());

        let mut enabled = init_placeholder();
        enabled.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        enabled.policy.media.show_previews = true;
        enabled.policy.media.preview_loop = true;
        enabled.policy.media.preview_starts_immediately = true;
        let ThemeEffect::Batch(effects) = handle_confirm(&mut enabled) else {
            panic!("start sound and prepared preview request should be batched");
        };
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(_)
            ))
        ));
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlayMusic { looping: true, .. }
            ))
        ));
        assert_eq!(
            current_preview_path(&enabled),
            Some(Path::new("Pack/Preview Song/music.ogg"))
        );
        let Some(current_song) = enabled.currently_playing_preview_song.as_ref() else {
            panic!("preview should retain the selected wheel song");
        };
        assert!(Arc::ptr_eq(current_song, &song));
    }

    #[test]
    fn scorebox_sync_tracks_the_fetch_phase_per_side() {
        fn side(
            hash: &str,
            leaderboards: deadsync_score::CachedPlayerLeaderboardData,
        ) -> deadsync_theme::views::ScoreboxSideView {
            deadsync_theme::views::ScoreboxSideView {
                joined: true,
                chart_hash: Some(hash.to_string()),
                online_active: true,
                leaderboards: Some(leaderboards),
                ..Default::default()
            }
        }
        fn sync(state: &mut super::State, p1: deadsync_theme::views::ScoreboxSideView) {
            super::sync_runtime_view(
                state,
                crate::views::SelectMusicRuntimeView {
                    scoreboxes: Some([p1, deadsync_theme::views::ScoreboxSideView::default()]),
                    ..Default::default()
                },
            );
        }
        let loading = deadsync_score::CachedPlayerLeaderboardData::loading;

        let mut state = init_placeholder();
        state.selection_animation_timer = 2.0;
        sync(&mut state, side("a", loading()));
        assert_eq!(state.scorebox_fetch_phase[0].loading_since, Some(2.0));
        assert!(state.scorebox_fetch_phase[0].within_loading_grace(2.1));
        assert_eq!(state.scorebox_fetch_phase[1], Default::default());

        state.selection_animation_timer = 2.2;
        sync(&mut state, side("a", ready_gs_leaderboards()));
        assert_eq!(state.scorebox_fetch_phase[0].ready_at, Some(2.2));
        assert_eq!(state.scorebox_fetch_phase[0].reveal_alpha(2.2), 0.0);
        assert_eq!(state.scorebox_fetch_phase[0].reveal_alpha(3.0), 1.0);

        state.selection_animation_timer = 9.0;
        sync(&mut state, side("b", loading()));
        assert_eq!(
            state.scorebox_fetch_phase[0],
            crate::scorebox::ScoreboxFetchPhase {
                loading_since: Some(9.0),
                ready_at: None,
            }
        );

        state.selection_animation_timer = 9.1;
        sync(&mut state, side("c", ready_gs_leaderboards()));
        assert_eq!(
            state.scorebox_fetch_phase[0],
            crate::scorebox::ScoreboxFetchPhase::default(),
            "a cached chart arrives ready and does not fade in"
        );
    }

    #[test]
    fn leaderboard_refresh_emits_once_when_groovestats_is_active() {
        let mut last_hash = None;
        assert!(
            maybe_refresh_select_music_leaderboard(
                &mut last_hash,
                profile_data::PlayerSide::P1,
                Some("inactive"),
                false,
            )
            .is_none()
        );
        assert!(last_hash.is_none());

        let effect = maybe_refresh_select_music_leaderboard(
            &mut last_hash,
            profile_data::PlayerSide::P1,
            Some("chart"),
            true,
        )
        .expect("active GrooveStats should request a leaderboard refresh");
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                crate::SimplyLoveOnlineRequest::RefreshPlayerLeaderboard {
                    chart_hash,
                    side: profile_data::PlayerSide::P1,
                    max_entries: 13,
                }
            )) if chart_hash == "chart"
        ));
        assert_eq!(last_hash.as_deref(), Some("chart"));
        assert!(
            maybe_refresh_select_music_leaderboard(
                &mut last_hash,
                profile_data::PlayerSide::P1,
                Some("chart"),
                true,
            )
            .is_none()
        );
    }

    #[test]
    fn gs_scorebox_remains_visible_at_cabinet_aspect_ratio() {
        use deadlib_present::space::{
            Metrics, screen_width, set_current_metrics, set_current_window_px,
        };

        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::Single;
        state.session.player_side = profile_data::PlayerSide::P1;
        state.session.joined = [true, false];
        state.selected_steps_index = 0;
        state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
        state.policy.presentation.show_scorebox = true;
        state.policy.presentation.scorebox_cycle_enabled = true;

        let song = super::test_folder_stats_song(0);
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);
        let chart_hash = super::immediate_selected_charts(&state, profile_data::PlayStyle::Single)
            [0]
        .expect("test song should have a selected chart")
        .short_hash
        .clone();
        state.scoreboxes[0] = deadsync_theme::views::ScoreboxSideView {
            joined: true,
            chart_hash: Some(chart_hash),
            online_active: true,
            leaderboards: Some(ready_gs_leaderboards()),
            ..Default::default()
        };

        set_current_window_px(3_686, 2_560);
        set_current_metrics(Metrics::centered(691.125, 480.0));
        let logical_width = screen_width();
        let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
        let gs_logo = actors
            .iter()
            .find_map(|actor| texture_offset(actor, "GrooveStats.png"));
        set_current_window_px(854, 480);
        set_current_metrics(Metrics::centered(854.0, 480.0));

        let [x, _] = gs_logo.expect("narrow Select Music should still construct the GS box");
        assert!(
            (0.0..=logical_width).contains(&x),
            "GS box center {x} should fit within logical width {logical_width}"
        );
    }

    #[test]
    fn sole_versus_gs_scorebox_stays_on_wheel_side() {
        use deadlib_present::space::{
            Metrics, screen_center_x, set_current_metrics, set_current_window_px,
        };

        set_current_window_px(854, 480);
        set_current_metrics(Metrics::centered(854.0, 480.0));
        let wheel_side_min_x = screen_center_x();

        for incumbent in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            for gs_side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
                let side_idx = profile_data::player_side_index(gs_side);
                let state = versus_scorebox_state(incumbent, [side_idx == 0, side_idx == 1]);

                let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
                let [x, _] = actors
                    .iter()
                    .find_map(|actor| texture_offset(actor, "GrooveStats.png"))
                    .expect("the sole active GS side should construct a scorebox");
                assert!(
                    x > wheel_side_min_x,
                    "incumbent {incumbent:?}, GS side {gs_side:?} placed scorebox at {x}"
                );
            }
        }
    }

    #[test]
    fn dual_versus_gs_scoreboxes_stay_in_player_panes() {
        use deadlib_present::space::{
            Metrics, screen_center_x, set_current_metrics, set_current_window_px,
        };

        set_current_window_px(854, 480);
        set_current_metrics(Metrics::centered(854.0, 480.0));
        let center_x = screen_center_x();
        let state = versus_scorebox_state(profile_data::PlayerSide::P1, [true, true]);
        let actors = super::get_actors(&state, &deadlib_assets::AssetManager::<()>::new(), 1);
        let mut logo_xs: Vec<_> = actors
            .iter()
            .filter_map(|actor| texture_offset(actor, "GrooveStats.png"))
            .map(|[x, _]| x)
            .collect();
        logo_xs.sort_by(f32::total_cmp);

        assert_eq!(logo_xs.len(), 2);
        assert!(logo_xs[0] < center_x);
        assert!(logo_xs[1] > center_x);
    }

    #[test]
    fn queued_audio_preserves_sfx_play_stop_and_follow_up_order() {
        let mut state = init_placeholder();
        super::queue_sfx(&mut state, "assets/sounds/change.ogg");
        let mut song = (*test_song("Preview Song")).clone();
        song.music_path = Some(PathBuf::from("Pack/Preview Song/music.ogg"));
        song.sample_start = Some(3.0);
        song.sample_length = Some(12.0);
        song.music_length_seconds = 60.0;
        let song = Arc::new(song);
        super::sync_preview_song(&mut state, Some(&song), true, true);
        super::clear_preview(&mut state);
        let later = ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(None),
        ));

        let ThemeEffect::Batch(effects) = append_pending(&mut state, later) else {
            panic!("queued audio and later work should be batched");
        };
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/change.ogg"
        ));
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlayMusic {
                    path,
                    cut,
                    looping: true,
                    rate,
                }
            )) if path == &PathBuf::from("Pack/Preview Song/music.ogg")
                && (cut.start_sec - 3.0).abs() <= f64::EPSILON
                && (cut.length_sec - 12.0).abs() <= f64::EPSILON
                && rate.is_finite()
                && *rate > 0.0
        ));
        assert!(matches!(
            effects[2],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::StopMusic
            ))
        ));
        assert!(matches!(
            effects[3],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::Banner(None)
            ))
        ));
        assert!(state.pending_audio.is_empty());
    }

    #[test]
    fn pending_runtime_drains_flat_in_contract_order_and_retains_capacity() {
        let mut state = init_placeholder();
        state
            .pending_profile
            .push(crate::SimplyLoveProfileRequest::SetMusicRate(1.25));
        state
            .pending_hardware
            .push(crate::SimplyLoveHardwareRequest::ReenableSmxAutoLights);
        state
            .pending_audio
            .push(deadsync_theme::AudioRequest::StopMusic);
        state
            .pending_sync
            .push(crate::SimplyLoveSyncRequest::CancelAnalysis(
                crate::SimplyLoveSyncOwner::SelectMusicSong,
            ));
        state
            .pending_online
            .push(crate::SimplyLoveOnlineRequest::Reinitialize);
        let capacities = [
            state.pending_profile.capacity(),
            state.pending_hardware.capacity(),
            state.pending_audio.capacity(),
            state.pending_sync.capacity(),
            state.pending_online.capacity(),
        ];
        let mut effects = Vec::with_capacity(8);

        super::append_pending_runtime(
            &mut state,
            ThemeEffect::Navigate(super::Screen::Menu),
            &mut effects,
        );

        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::SetMusicRate(rate)
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Hardware(
                    crate::SimplyLoveHardwareRequest::ReenableSmxAutoLights
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::StopMusic
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                    crate::SimplyLoveSyncRequest::CancelAnalysis(
                        crate::SimplyLoveSyncOwner::SelectMusicSong
                    )
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                    crate::SimplyLoveOnlineRequest::Reinitialize
                )),
                ThemeEffect::Navigate(super::Screen::Menu),
            ] if (*rate - 1.25).abs() <= f32::EPSILON
        ));
        assert_eq!(
            [
                state.pending_profile.capacity(),
                state.pending_hardware.capacity(),
                state.pending_audio.capacity(),
                state.pending_sync.capacity(),
                state.pending_online.capacity(),
            ],
            capacities
        );
        assert!(
            state.pending_profile.is_empty()
                && state.pending_hardware.is_empty()
                && state.pending_audio.is_empty()
                && state.pending_sync.is_empty()
                && state.pending_online.is_empty()
        );
    }

    #[test]
    fn session_change_updates_local_view_before_shell_persistence() {
        let mut state = init_placeholder();
        super::set_session(
            &mut state,
            profile_data::PlayStyle::Double,
            profile_data::PlayerSide::P2,
            [false, true],
        );
        super::queue_sfx(&mut state, "assets/sounds/start.ogg");

        assert_eq!(state.session.play_style, profile_data::PlayStyle::Double);
        assert_eq!(state.session.player_side, profile_data::PlayerSide::P2);
        assert_eq!(state.session.joined, [false, true]);

        let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
            panic!("profile persistence should precede the queued sound");
        };
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::SetSession {
                        play_style: profile_data::PlayStyle::Double,
                        player_side: profile_data::PlayerSide::P2,
                        joined: [false, true],
                    }
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::PlaySfx(path)
                )),
            ] if *path == "assets/sounds/start.ogg"
        ));
        assert!(state.pending_profile.is_empty());
    }

    #[test]
    fn music_rate_change_updates_local_view_and_queues_shell_persistence() {
        let mut state = init_placeholder();
        super::set_music_rate(&mut state, 1.25);

        assert_eq!(state.session.music_rate, 1.25);
        assert!(matches!(
            append_pending(&mut state, ThemeEffect::None),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::SetMusicRate(rate)
            )) if (rate - 1.25).abs() <= f32::EPSILON
        ));
        assert!(state.pending_profile.is_empty());
    }

    #[test]
    fn pack_favorite_updates_local_view_before_shell_persistence() {
        let mut state = init_placeholder();
        state.profiles.local_profile_ids[0] = Some("alice".into());
        state.entries = vec![super::MusicWheelEntry::PackHeader {
            name: Arc::from("Pack A"),
            original_index: 0,
            banner_path: None,
            song_count: 1,
            pack_key: Some(Arc::from("Pack A")),
            parent_series: None,
        }];

        super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P1);

        assert!(state.favorites.pack_names[0].contains("Pack A"));
        let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
            panic!("favorite persistence should precede its sound");
        };
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::TogglePackFavorite { side, pack_name }
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::PlaySfx(path)
                )),
            ] if *side == profile_data::PlayerSide::P1
                && pack_name == "Pack A"
                && *path == "assets/sounds/start.ogg"
        ));
    }

    #[test]
    fn series_favorite_updates_local_view_before_shell_persistence() {
        let mut state = init_placeholder();
        state.profiles.local_profile_ids[0] = Some("alice".into());
        state.entries = vec![super::MusicWheelEntry::PackHeader {
            name: Arc::from("ITG Series"),
            original_index: 0,
            banner_path: None,
            song_count: 3,
            pack_key: None,
            parent_series: Some(Arc::from("ITG Series")),
        }];

        let menu = super::build_select_music_menu(&state);
        assert!(
            menu.standalone
                .iter()
                .any(|item| { item.action == super::select_music_menu::Action::ToggleFavorite })
        );

        super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P1);

        assert!(state.favorites.series_names[0].contains("ITG Series"));
        assert!(state.favorites.pack_names[0].is_empty());
        let ThemeEffect::Batch(effects) = append_pending(&mut state, ThemeEffect::None) else {
            panic!("favorite persistence should precede its sound");
        };
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::ToggleSeriesFavorite { side, series_name }
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::PlaySfx(path)
                )),
            ] if *side == profile_data::PlayerSide::P1
                && series_name == "ITG Series"
                && *path == "assets/sounds/start.ogg"
        ));
    }

    #[test]
    fn chart_favorite_uses_player_chart_and_toggles_off() {
        let song = super::test_folder_stats_song(0);
        let p1_hash = song.charts[1].short_hash.clone();
        let p2_hash = song.charts[3].short_hash.clone();
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::Versus;
        state.profiles.local_profile_ids[1] = Some("bob".into());
        state.entries = vec![super::MusicWheelEntry::Song(song)];
        state.selected_steps_index = 1;
        state.p2_selected_steps_index = 3;

        super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P2);

        assert!(!state.favorites.chart_hashes[1].contains(&p1_hash));
        assert!(state.favorites.chart_hashes[1].contains(&p2_hash));

        super::toggle_favorite_for_selected_entry(&mut state, profile_data::PlayerSide::P2);

        assert!(!state.favorites.chart_hashes[1].contains(&p2_hash));
        assert!(matches!(
            state.pending_audio.as_slice(),
            [
                deadsync_theme::AudioRequest::PlaySfx(added),
                deadsync_theme::AudioRequest::PlaySfx(removed),
            ] if *added == "assets/sounds/start.ogg"
                && *removed == "assets/sounds/common_invalid.ogg"
        ));
    }

    #[test]
    fn open_pack_mode_seeds_empty_history_through_shell_request() {
        let profiles = crate::views::SelectMusicProfileView {
            local_profile_ids: [Some("alice".into()), None],
            ..Default::default()
        };
        let mut known = profile_data::KnownPackSnapshot::default();
        let (new_packs, requests) = super::sync_new_pack_names(
            &["alice".to_string()],
            vec!["Pack A".to_string(), "Pack B".to_string()],
            &FxHashSet::default(),
            deadsync_config::theme::NewPackMode::OpenPack,
            &profiles,
            &mut known,
        );

        assert!(new_packs.is_empty());
        assert_eq!(known.names[0].len(), 2);
        assert!(matches!(
            requests.as_slice(),
            [crate::SimplyLoveProfileRequest::MarkPacksKnown {
                profile_ids,
                pack_names,
            }] if profile_ids == &["alice"] && pack_names == &["Pack A", "Pack B"]
        ));
    }

    #[test]
    fn lobby_action_emits_sound_before_shell_request() {
        let mut state = init_placeholder();
        let effect = super::apply_lobby_input_outcome(
            &mut state,
            super::lobby_overlay::InputOutcome::SearchRequested,
        );
        let ThemeEffect::Batch(effects) = append_pending(&mut state, effect) else {
            panic!("lobby sound and shell request should be batched");
        };
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/start.ogg"
        ));
        assert!(matches!(
            effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search)
            ))
        ));
    }

    #[test]
    fn preview_time_uses_shell_music_position() {
        let mut state = init_placeholder();
        state.currently_playing_preview_start_sec = Some(10.0);
        state.currently_playing_preview_length_sec = Some(8.0);
        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                session: Some(crate::views::SelectMusicSessionView {
                    play_style: profile_data::PlayStyle::Versus,
                    player_side: profile_data::PlayerSide::P2,
                    joined: [true, true],
                    guest: [false, true],
                    music_rate: 1.25,
                }),
                profiles: Some(crate::views::SelectMusicProfileView {
                    display_names: ["Alice".into(), "Bob".into()],
                    avatar_texture_keys: [Some("alice-avatar".into()), None],
                    local_profile_ids: [Some("alice".into()), None],
                }),
                favorites: None,
                pad_profiles: Some([
                    vec![crate::views::SelectMusicPadProfileView {
                        name: "Tournament".to_string(),
                        is_default: true,
                    }],
                    Vec::new(),
                ]),
                audio_playback: deadsync_theme::views::AudioPlaybackView {
                    music_position_seconds: 12.5,
                },
                lobby: Some(crate::views::SimplyLoveLobbyRuntimeView {
                    snapshot: Arc::new(deadsync_online::lobbies::Snapshot {
                        connection: deadsync_online::lobbies::ConnectionState::Connected,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                downloads: Some(vec![crate::views::SelectMusicDownloadView {
                    name: "Unlock Pack".to_string(),
                    current_bytes: 512,
                    total_bytes: 1024,
                    complete: false,
                    error_message: None,
                }]),
                srpg_shop: Some(Arc::new(deadsync_online::srpg_shop::SrpgShopSnapshot {
                    phase: deadsync_online::srpg_shop::SrpgShopPhase::Ready,
                    ..Default::default()
                })),
                requestline: None,
                settings: Some(crate::views::SelectMusicSettingsView {
                    arrow_bounce_offset: -0.25,
                    policy: crate::views::SelectMusicPolicyView {
                        machine_font: deadsync_config::theme::MachineFont::Mega,
                        media: crate::views::SelectMusicMediaPolicyView {
                            show_previews: true,
                            replay_gain: true,
                            ..Default::default()
                        },
                        wheel: crate::views::SelectMusicWheelPolicyView {
                            show_grades: true,
                            itl_rank_mode: deadsync_config::theme::SelectMusicItlRankMode::Overall,
                            ..Default::default()
                        },
                        interaction: crate::views::SelectMusicInteractionPolicyView {
                            show_random_entries: false,
                            song_search_shortcut: KeyCode::KeyQ,
                            ..Default::default()
                        },
                        presentation: crate::views::SelectMusicPresentationPolicyView {
                            show_stage_display: false,
                            breakdown_style: deadsync_config::theme::BreakdownStyle::Sn,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    sync_graph_mode: deadsync_config::theme::SyncGraphMode::Frequency,
                    sync_graph_orientation: null_or_die::GraphOrientation::Horizontal,
                    sync_graph_origin: deadsync_config::null_or_die::GraphOrigin::Top,
                    sync_confidence_percent: 75,
                }),
                music_wheel: Some(crate::views::MusicWheelRuntimeView {
                    translated_titles: true,
                    ..Default::default()
                }),
                scoreboxes: Some([
                    deadsync_theme::views::ScoreboxSideView {
                        online_active: true,
                        ..Default::default()
                    },
                    deadsync_theme::views::ScoreboxSideView::default(),
                ]),
                leaderboard: Some(crate::views::SelectMusicLeaderboardView::default()),
                unlock_downloads_available: Some(true),
                ready_song_reload_dirs: Some(vec![std::path::PathBuf::from("Songs/Unlocks")]),
            },
        );
        assert!(state.scoreboxes[0].online_active);
        assert!(!state.scoreboxes[1].online_active);
        assert!(state.unlock_downloads_available);
        assert_eq!(state.downloads.len(), 1);
        assert_eq!(state.ready_song_reload_dirs.len(), 1);
        assert_eq!(
            state.sync_graph_mode,
            deadsync_config::theme::SyncGraphMode::Frequency
        );
        assert_eq!(
            state.sync_graph_orientation,
            null_or_die::GraphOrientation::Horizontal
        );
        assert_eq!(
            state.sync_graph_origin,
            deadsync_config::null_or_die::GraphOrigin::Top
        );
        assert_eq!(state.sync_confidence_percent, 75);
        assert_eq!(state.session.play_style, profile_data::PlayStyle::Versus);
        assert_eq!(state.session.player_side, profile_data::PlayerSide::P2);
        assert_eq!(state.session.joined, [true, true]);
        assert_eq!(state.session.guest, [false, true]);
        assert_eq!(state.session.music_rate, 1.25);
        assert_eq!(
            state
                .profiles
                .display_names
                .each_ref()
                .map(std::convert::AsRef::as_ref),
            ["Alice", "Bob"]
        );
        assert_eq!(
            state
                .profiles
                .local_profile_id(profile_data::PlayerSide::P1),
            Some("alice")
        );
        assert_eq!(super::pad_profile_rows(&state, 0)[0].name, "Tournament");
        assert!(super::pad_profile_rows(&state, 0)[0].is_default);
        assert!(state.policy.media.show_previews);
        assert!(state.policy.media.replay_gain);
        assert!(state.policy.wheel.show_grades);
        assert!(state.music_wheel.translated_titles);
        assert_eq!(
            state.policy.wheel.itl_rank_mode,
            deadsync_config::theme::SelectMusicItlRankMode::Overall
        );
        assert_eq!(state.policy.interaction.song_search_shortcut, KeyCode::KeyQ);
        assert!(!state.policy.presentation.show_stage_display);
        assert_eq!(
            state.policy.presentation.breakdown_style,
            deadsync_config::theme::BreakdownStyle::Sn
        );
        assert_eq!(super::preview_song_sec(&state), Some(12.5));

        super::sync_runtime_view(&mut state, crate::views::SelectMusicRuntimeView::default());
        assert!(
            state.music_wheel.translated_titles,
            "unchanged wheel snapshot stays retained"
        );
        assert!(
            state.scoreboxes[0].online_active,
            "unchanged scorebox snapshot stays retained"
        );
        assert_eq!(
            state.session.music_rate, 1.25,
            "unchanged session stays retained"
        );
        assert_eq!(
            state.profiles.display_name(profile_data::PlayerSide::P1),
            "Alice",
            "unchanged profile identity stays retained"
        );
        assert_eq!(
            state.lobby_session.runtime_view().snapshot.connection,
            deadsync_online::lobbies::ConnectionState::Connected,
            "unchanged lobby view stays retained"
        );
        assert_eq!(state.downloads.len(), 1, "unchanged rows stay retained");
        assert_eq!(
            state.srpg_shop_snapshot.phase,
            deadsync_online::srpg_shop::SrpgShopPhase::Ready,
            "unchanged shop snapshot stays retained"
        );
        assert!(
            state.policy.media.show_previews,
            "unchanged config settings stay retained"
        );
        assert!(
            state.unlock_downloads_available,
            "unchanged download availability stays retained"
        );
    }

    #[test]
    fn selection_animation_reuses_cached_bpm_timeline() {
        let mut state = init_placeholder();
        let mut song = (*test_song("timing cache")).clone();
        song.normalized_bpms = "0=120,16=180,48=90,96=200".to_string();
        song.max_bpm = 200.0;
        let song = Arc::new(song);
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        state.selected_index = 0;
        state.currently_playing_preview_start_sec = Some(0.0);
        state.currently_playing_preview_length_sec = Some(30.0);
        state.audio_playback.music_position_seconds = 18.75;

        super::ensure_chart_cache_for_song(&mut state, &song, "dance-single", false);

        let expected = deadsync_simfile::bpm::beat_at_sec_from_bpms(
            &song.normalized_bpms,
            state.audio_playback.music_position_seconds,
        ) as f32;
        assert_eq!(
            super::selection_anim_beat(&state),
            expected
        );
        assert!(
            state
                .cached_song
                .as_ref()
                .is_some_and(|cached| Arc::ptr_eq(cached, &song))
        );
    }

    #[test]
    fn wheel_runtime_token_tracks_selection_and_content_sources() {
        let mut state = init_placeholder();
        let stable = super::music_wheel_runtime_token(&state);
        assert_eq!(stable, super::music_wheel_runtime_token(&state));

        state.policy.presentation.show_golf_pars = true;
        assert_ne!(stable, super::music_wheel_runtime_token(&state));
        state.policy.presentation.show_golf_pars = false;
        assert_eq!(stable, super::music_wheel_runtime_token(&state));

        state.selected_index = 1;
        assert_ne!(stable, super::music_wheel_runtime_token(&state));

        state.selected_index = 0;
        super::rebuild_displayed_entries(&mut state);
        assert_ne!(stable, super::music_wheel_runtime_token(&state));
    }

    #[test]
    fn held_scroll_can_advance_selection_after_runtime_snapshot() {
        let mut state = init_placeholder();
        state.entries = test_entries();
        state.selected_index = 1;
        state.prev_selected_index = 1;
        state.nav_key_held_direction = Some(super::NavDirection::Right);
        state.nav_key_held_elapsed = super::NAV_INITIAL_HOLD_DELAY;
        let before_step = super::music_wheel_runtime_token(&state);

        let _ = super::update_impl(
            &mut state,
            0.1,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );

        assert_eq!(state.selected_index, 2);
        assert_ne!(before_step, super::music_wheel_runtime_token(&state));
    }

    #[test]
    fn sibling_refresh_intent_targets_other_slot() {
        use super::{PadConfigIntent, sibling_refresh_intent};
        // Same profile + connected sibling: save/rename (reresolve=false) refreshes
        // the *other* slot's list; delete (reresolve=true) re-resolves it.
        assert!(matches!(
            sibling_refresh_intent(0, true, false),
            Some(PadConfigIntent::RefreshList { pad: 1 })
        ));
        assert!(matches!(
            sibling_refresh_intent(0, true, true),
            Some(PadConfigIntent::Invalidate { pad: 1 })
        ));
        // Symmetric: editing slot 1 targets slot 0.
        assert!(matches!(
            sibling_refresh_intent(1, true, false),
            Some(PadConfigIntent::RefreshList { pad: 0 })
        ));
    }

    #[test]
    fn sibling_refresh_intent_skips_absent_sibling() {
        use super::sibling_refresh_intent;

        assert!(sibling_refresh_intent(0, false, false).is_none());

        assert!(sibling_refresh_intent(2, true, false).is_none());
    }

    #[test]
    fn pad_profile_recall_emits_shell_hardware_request() {
        let mut state = init_placeholder();
        state.smx_pads[0] = deadsync_theme::views::SmxAssignmentPadView {
            connected: true,
            serial: "PAD1".to_owned(),
            backend_id: "smx".to_owned(),
            ..Default::default()
        };

        assert!(super::request_pad_profile_recall(
            &mut state, false, true, "Medium"
        ));
        assert!(matches!(
            state.pending_hardware.as_slice(),
            [crate::SimplyLoveHardwareRequest::ApplySmxPadPreset { pad: 0, name }]
                if name == "Medium"
        ));
    }

    #[test]
    fn successful_pad_profile_events_update_ui_markers_and_feedback() {
        let mut state = init_placeholder();
        state
            .smx_pad_profile_events
            .push(super::SmxPadProfileEvent::Applied {
                pad: 1,
                preset: false,
                name: "Arcade".to_owned(),
            });

        super::process_smx_pad_profile_events(&mut state);

        assert!(matches!(
            state.pad_config_intents.as_slice(),
            [super::PadConfigIntent::Override { pad: 1, applied }]
                if !applied.preset && applied.name == "Arcade"
        ));
        assert!(matches!(
            state.pending_audio.as_slice(),
            [deadsync_theme::AudioRequest::PlaySfx(path)]
                if *path == "assets/sounds/start.ogg"
        ));
    }

    #[test]
    fn preview_cut_keeps_tiny_sample_length_after_start_fallback() {
        let mut song = (*test_song("sync test")).clone();
        song.music_path = Some(PathBuf::from("sync test.ogg"));
        song.sample_start = Some(17.5);
        song.sample_length = Some(0.001);
        song.music_length_seconds = 17.500_023;
        song.total_length_seconds = 18;
        song.normalized_bpms = "0.000=128.000".to_string();

        let cut = super::compute_preview_cut(&song);

        assert!((cut.start_sec - 7.5).abs() <= 0.0001);
        assert!((cut.length_sec - 0.001).abs() <= 0.000_001);
    }

    #[test]
    fn song_music_length_prefers_audio_and_falls_back() {
        let mut song = (*test_song("length test")).clone();
        song.music_length_seconds = 194.75;
        song.total_length_seconds = 190;

        assert_eq!(super::song_music_length(&song), 194.75);

        song.music_length_seconds = 0.0;
        assert_eq!(super::song_music_length(&song), 190.0);
    }

    #[test]
    fn update_clears_stale_preview_before_asset_request() {
        let mut state = init_placeholder();
        state.policy.media.show_banners = true;
        let mut song = (*test_song("new song")).clone();
        song.music_path = Some(PathBuf::from("new.ogg"));
        song.banner_path = Some(PathBuf::from("new-banner.png"));
        state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
        state.selected_index = 0;
        state.prev_selected_index = 0;
        state.nav_key_held_direction = Some(super::NavDirection::Right);
        state.currently_playing_preview_song = Some(test_song_with_music("old", "old.ogg"));
        state.currently_playing_preview_start_sec = Some(1.0);
        state.currently_playing_preview_length_sec = Some(10.0);

        let action = update(
            &mut state,
            0.016,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );

        let ThemeEffect::Batch(effects) = action else {
            panic!("stale preview stop should precede the banner request");
        };
        assert!(matches!(
            effects.as_slice(),
            [
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::StopMusic
                )),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                    crate::SimplyLoveMediaRequest::Banner(Some(_))
                )),
            ]
        ));
        assert!(state.currently_playing_preview_song.is_none());
        assert_eq!(state.currently_playing_preview_start_sec, None);
        assert_eq!(state.currently_playing_preview_length_sec, None);
    }

    #[test]
    fn media_state_retains_selected_song_source() {
        let mut state = init_placeholder();
        state.policy.media.show_banners = true;
        state.policy.media.show_cdtitles = true;
        let mut song = (*test_song("media source")).clone();
        song.banner_path = Some(PathBuf::from("song-banner.png"));
        song.cdtitle_path = Some(PathBuf::from("song-cdtitle.png"));
        let song = Arc::new(song);
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];

        let banner = update(
            &mut state,
            0.016,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(
            banner,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::Banner(Some(path))
            )) if path == Path::new("song-banner.png")
        ));
        let Some(super::MediaPathSource::SongBanner(retained)) =
            state.last_requested_banner_source.as_ref()
        else {
            panic!("banner state should retain the selected song");
        };
        assert!(Arc::ptr_eq(retained, &song));

        state.banner_high_quality_requested = true;
        let cdtitle = update(
            &mut state,
            0.016,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(
            cdtitle,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::CdTitle(Some(path))
            )) if path == Path::new("song-cdtitle.png")
        ));
        let Some(super::MediaPathSource::SongCdTitle(retained)) =
            state.last_requested_cdtitle_source.as_ref()
        else {
            panic!("CDTitle state should retain the selected song");
        };
        assert!(Arc::ptr_eq(retained, &song));
    }

    #[test]
    fn wheel_bg_layout_gates_stable_path_checks() {
        let mut state = init_placeholder();
        state.policy.media.show_banners = false;
        state.policy.media.show_cdtitles = false;
        state.policy.media.show_folder_stats = false;
        state.policy.media.show_previews = false;
        state.policy.media.song_select_bg_mode =
            deadsync_config::theme::SelectMusicSongSelectBgMode::Banner;
        let mut song = (*test_song("wheel background")).clone();
        song.banner_path = Some(PathBuf::from("song-banner.png"));
        state.entries = vec![super::MusicWheelEntry::Song(Arc::new(song))];
        state.selected_index = 0;
        state.prev_selected_index = 0;

        let first = update(
            &mut state,
            0.016,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(
            first,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::WheelItemBackgrounds(paths)
            )) if paths == [PathBuf::from("song-banner.png")]
        ));
        let settled_layout = state.wheel_item_bg_layout;

        state.wheel_offset_from_selection = 0.25;
        let stable = update(
            &mut state,
            0.0,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(stable, ThemeEffect::None));
        assert_eq!(state.wheel_item_bg_layout, settled_layout);

        state.wheel_offset_from_selection = 0.75;
        let boundary = update(
            &mut state,
            0.0,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(boundary, ThemeEffect::None));
        assert_ne!(state.wheel_item_bg_layout, settled_layout);
        assert_eq!(
            state.last_requested_wheel_item_bg_paths,
            [PathBuf::from("song-banner.png")]
        );
    }

    #[test]
    fn folder_banner_state_retains_group_header_source() {
        let mut state = folder_stats_state();
        state.policy.media.show_banners = false;
        state.policy.media.show_cdtitles = false;
        state.policy.media.show_folder_stats = true;
        state.prev_selected_index = state.selected_index;
        let Some(super::MusicWheelEntry::PackHeader {
            banner_path: Some(banner),
            ..
        }) = state.group_entries.first()
        else {
            panic!("folder fixture should retain a header banner");
        };
        let banner = banner.clone();

        let effect = update(
            &mut state,
            0.016,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::PackBanner(Some(path))
            )) if path == Path::new("folder-stats.png")
        ));
        let Some(super::MediaPathSource::Shared(retained)) =
            state.last_requested_folder_stats_banner_source.as_ref()
        else {
            panic!("folder banner state should retain the header source");
        };
        assert!(Arc::ptr_eq(retained, &banner));
    }

    fn test_entries() -> Vec<super::MusicWheelEntry> {
        vec![
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Pack A"),
                original_index: 0,
                banner_path: None,
                song_count: 2,
                pack_key: Some(Arc::from("Pack A")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(test_song("Song A1")),
            super::MusicWheelEntry::Song(test_song("Song A2")),
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Pack B"),
                original_index: 1,
                banner_path: None,
                song_count: 1,
                pack_key: Some(Arc::from("Pack B")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(test_song("Song B1")),
        ]
    }

    fn test_pack(name: &str, series: &str) -> SongPack {
        test_pack_with_group(name, name, series)
    }

    #[test]
    fn runtime_profile_switch_rebuilds_catalog_for_new_chart_type() {
        for (single_style, double_style, versus_style) in [
            (
                profile_data::PlayStyle::Single,
                profile_data::PlayStyle::Double,
                profile_data::PlayStyle::Versus,
            ),
            (
                profile_data::PlayStyle::PumpSingle,
                profile_data::PlayStyle::PumpDouble,
                profile_data::PlayStyle::PumpVersus,
            ),
        ] {
            let make_song = |index, chart_types: &[&str]| {
                let mut song = (*super::test_folder_stats_song(index)).clone();
                let charts = std::mem::take(&mut song.charts);
                for chart_type in chart_types {
                    song.charts.extend(charts.iter().cloned().map(|mut chart| {
                        chart.chart_type = (*chart_type).to_owned();
                        chart.short_hash = format!("{chart_type}-{}", chart.short_hash);
                        chart
                    }));
                }
                Arc::new(song)
            };
            let single = make_song(0, &[single_style.chart_type()]);
            let double = make_song(1, &[double_style.chart_type()]);
            let mixed = make_song(2, &[single_style.chart_type(), double_style.chart_type()]);
            let mut pack = test_pack("Mixed pack", "");
            pack.songs = vec![single.clone(), double.clone(), mixed.clone()];
            let mut singles_pack = test_pack("Singles-only pack", "");
            singles_pack.songs = vec![single.clone()];
            let mut state = super::init(super::SelectMusicInitView {
                song_packs: vec![pack, singles_pack],
                session: crate::views::SelectMusicSessionView {
                    play_style: double_style,
                    joined: [true, false],
                    ..Default::default()
                },
                ..Default::default()
            });
            super::apply_wheel_sort(&mut state, super::WheelSortMode::Title);
            super::focus_song_from_search(&mut state, &mixed);
            super::sync_elapsed(&mut state, 123.0, 45.0);
            state.selected_steps_index = 2;
            state.p2_selected_steps_index = 3;
            state.song_search_generation = 7;

            // Inline profile selection stays on Select Music and sends a new
            // session snapshot. Exercise both directions without screen entry.
            for (style, joined, expected_song, excluded_song, expected_packs) in [
                (versus_style, [true, true], &single, &double, 2),
                (double_style, [false, true], &double, &single, 1),
            ] {
                let old_entries = Arc::clone(&state.group_entries);
                let session = crate::views::SelectMusicSessionView {
                    play_style: style,
                    player_side: if joined[0] {
                        profile_data::PlayerSide::P1
                    } else {
                        profile_data::PlayerSide::P2
                    },
                    joined,
                    ..state.session
                };
                super::trigger_immediate_refresh(&mut state);
                super::sync_runtime_view(
                    &mut state,
                    crate::views::SelectMusicRuntimeView {
                        session: Some(session),
                        profiles: Some(crate::views::SelectMusicProfileView {
                            local_profile_ids: [Some("alice".into()), Some("bob".into())],
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );

                assert!(!Arc::ptr_eq(&old_entries, &state.group_entries));
                assert!(state.group_entries.iter().any(|entry| matches!(entry,
                    super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, expected_song))));
                assert!(!state.group_entries.iter().any(|entry| matches!(entry,
                    super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, excluded_song))));
                assert_eq!(
                    state
                        .group_entries
                        .iter()
                        .filter(|entry| matches!(entry, super::MusicWheelEntry::PackHeader { .. }))
                        .count(),
                    expected_packs
                );
                assert!(Arc::ptr_eq(
                    &super::selected_song_arc(&state).unwrap(),
                    &mixed
                ));
                assert_eq!(state.sort_mode, super::WheelSortMode::Title);
                assert_eq!(state.session, session);
                assert_eq!(state.profiles.local_profile_ids[1].as_deref(), Some("bob"));
                assert_eq!(
                    [state.selected_steps_index, state.p2_selected_steps_index],
                    [2, 3]
                );
                assert_eq!(
                    (state.session_elapsed, state.gameplay_elapsed),
                    (123.0, 45.0)
                );
                assert_eq!(state.song_search_generation, 7);
            }
        }
    }

    #[test]
    fn runtime_profile_switch_keeps_catalog_when_chart_type_is_unchanged() {
        let song = super::test_folder_stats_song(0);
        let mut pack = test_pack("Test", "");
        pack.songs = vec![song.clone()];
        let mut state = super::init(super::SelectMusicInitView {
            song_packs: vec![pack],
            ..Default::default()
        });
        super::focus_song_from_search(&mut state, &song);
        let entries = Arc::clone(&state.group_entries);
        let session = crate::views::SelectMusicSessionView {
            play_style: profile_data::PlayStyle::Versus,
            joined: [true, true],
            ..state.session
        };
        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                session: Some(session),
                ..Default::default()
            },
        );

        assert!(Arc::ptr_eq(&entries, &state.group_entries));
        assert!(Arc::ptr_eq(
            &super::selected_song_arc(&state).unwrap(),
            &song
        ));
        assert_eq!(state.session, session);
    }

    #[test]
    fn pack_sync_styles_select_music_includes_songs_hidden_by_the_play_style_filter() {
        let single = super::test_folder_stats_song(0);
        let mut double = (*super::test_folder_stats_song(1)).clone();
        let mut pump = (*super::test_folder_stats_song(2)).clone();
        for chart in &mut double.charts {
            chart.chart_type = "dance-double".to_owned();
        }
        for chart in &mut pump.charts {
            chart.chart_type = "pump-double".to_owned();
        }
        let songs = vec![single, Arc::new(double), Arc::new(pump)];
        let mut pack = test_pack("Mixed pack", "");
        pack.songs = songs.clone();
        let mut other = test_pack("Other pack", "");
        other.songs = vec![super::test_folder_stats_song(3)];
        let mut state = super::init(super::SelectMusicInitView {
            song_packs: vec![pack, other],
            ..Default::default()
        });
        assert_eq!(state.session.play_style, profile_data::PlayStyle::Single);
        assert_eq!(
            state
                .group_entries
                .iter()
                .filter(|entry| matches!(entry, super::MusicWheelEntry::Song(_)))
                .count(),
            2
        );
        state.entries = state.group_entries.to_vec();
        state.selected_index = state
            .entries
            .iter()
            .position(|entry| {
                matches!(entry,
                    super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Mixed pack"
                )
            })
            .unwrap();
        state.preferred_difficulty_index = 2;
        super::pack_sync::show_from_selected(&mut state);
        let Some(crate::SimplyLoveSyncRequest::StartAnalysis { owner, targets, .. }) =
            state.pending_sync.pop()
        else {
            panic!("Select Music must queue every song in the pack");
        };
        assert_eq!(owner, crate::SimplyLoveSyncOwner::SelectMusicPack);
        assert_eq!(targets.len(), songs.len());
        for (target, song) in targets.iter().zip(&songs) {
            assert!(Arc::ptr_eq(&target.song, song));
            assert_eq!(target.song.charts[target.chart_ix].difficulty, "Medium");
        }
    }

    fn test_pack_with_group(group_name: &str, name: &str, series: &str) -> SongPack {
        SongPack {
            group_name: group_name.to_string(),
            name: name.to_string(),
            sort_title: name.to_string(),
            translit_title: String::new(),
            series: series.to_string(),
            folder_series: String::new(),
            year: 0,
            sync_pref: SyncPref::Default,
            directory: PathBuf::from(name),
            banner_path: None,
            songs: Vec::new(),
        }
    }

    fn test_playlist_entries() -> Vec<super::MusicWheelEntry> {
        vec![
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Pack A"),
                original_index: 0,
                banner_path: None,
                song_count: 2,
                pack_key: Some(Arc::from("Pack A")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A1", "Alpha")),
            super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A2", "Beta")),
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Pack B"),
                original_index: 1,
                banner_path: None,
                song_count: 1,
                pack_key: Some(Arc::from("Pack B")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(test_song_in_pack("Pack B", "Song B1", "Gamma")),
        ]
    }

    fn header(
        name: &str,
        original_index: usize,
        song_count: usize,
        pack_key: Option<&str>,
    ) -> super::MusicWheelEntry {
        super::MusicWheelEntry::PackHeader {
            name: Arc::from(name),
            original_index,
            banner_path: None,
            song_count,
            pack_key: pack_key.map(Arc::from),
            parent_series: None,
        }
    }

    #[test]
    fn meter_sort_preserves_full_levels_in_folder_names_and_selection() {
        let cases = [
            (8, "8"),
            (99, "99"),
            (100, "100"),
            (195, "195"),
            (1111, "1111"),
            (6339, "6339"),
        ];
        let songs: Vec<_> = cases
            .iter()
            .enumerate()
            .map(|(index, &(meter, _))| {
                let mut song = (*super::test_folder_stats_song(index)).clone();
                song.charts.truncate(2);
                // Edit-only songs still participate in level sort. A second
                // level ensures selection must use the opened folder's meter.
                for (chart, level) in song.charts.iter_mut().zip([1, meter]) {
                    chart.difficulty = "Edit".to_string();
                    chart.meter = level;
                }
                Arc::new(song)
            })
            .collect();
        let group_entries: Vec<_> = songs
            .iter()
            .rev()
            .cloned()
            .map(super::MusicWheelEntry::Song)
            .collect();
        let meter_entries = super::build_meter_grouped_entries(&group_entries, "dance-single");
        let headers: Vec<_> = meter_entries
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::PackHeader {
                    name, song_count, ..
                } => Some((name.as_ref(), *song_count)),
                super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
            })
            .collect();
        assert_eq!(
            headers,
            [
                ("1", 6),
                ("8", 1),
                ("99", 1),
                ("100", 1),
                ("195", 1),
                ("1111", 1),
                ("6339", 1)
            ]
        );

        for ((meter, label), expected_song) in cases.into_iter().zip(&songs) {
            for wheel_style in [SelectMusicWheelStyle::Itg, SelectMusicWheelStyle::Iidx] {
                let entries = super::build_displayed_entries(
                    &meter_entries,
                    None,
                    Some(label),
                    wheel_style,
                    false,
                );
                let visible_songs: Vec<_> = entries
                    .iter()
                    .filter_map(|entry| match entry {
                        super::MusicWheelEntry::Song(song) => Some(song),
                        super::MusicWheelEntry::PackHeader { .. } | super::MusicWheelEntry::Random(_) => None,
                    })
                    .collect();
                assert_eq!(visible_songs.len(), 1, "level {label}");
                assert!(Arc::ptr_eq(visible_songs[0], expected_song));
                let steps_index = expected_song
                    .steps_index_for_meter("dance-single", meter)
                    .expect("folder should select a chart");
                assert_eq!(
                    expected_song
                        .chart_for_steps_index("dance-single", steps_index)
                        .unwrap()
                        .meter,
                    meter,
                );
            }
        }
    }

    #[test]
    fn meter_sort_selects_open_section_chart_without_changing_preferences() {
        let song_with_meters = |index, meters| {
            let mut song = (*super::test_folder_stats_song(index)).clone();
            for (chart, meter) in song.charts.iter_mut().zip(meters) {
                chart.meter = meter;
            }
            Arc::new(song)
        };
        let song_a = song_with_meters(0, [2, 5, 8, 10, 12]);
        let song_b = song_with_meters(1, [3, 8, 9, 11, 13]);
        let group_entries = vec![
            header("Test Pack", 0, 2, Some("Test Pack")),
            super::MusicWheelEntry::Song(song_a.clone()),
            super::MusicWheelEntry::Song(song_b.clone()),
        ];
        let meter_entries = vec![
            header("8", 0, 2, None),
            super::MusicWheelEntry::Song(song_a),
            super::MusicWheelEntry::Song(song_b),
        ];
        let mut state = init_placeholder();
        state.group_entries = group_entries.clone().into();
        state.all_entries = group_entries.clone().into();
        state.entries = group_entries;
        state.meter_entries = meter_entries.into();
        state.selected_index = 1;
        state.prev_selected_index = 1;
        state.selected_steps_index = 4;
        state.preferred_difficulty_index = 4;
        state.p2_selected_steps_index = 3;
        state.p2_preferred_difficulty_index = 3;

        super::apply_wheel_sort(&mut state, WheelSortMode::Meter);

        assert_eq!(state.expanded_pack_name.as_deref(), Some("8"));
        assert_eq!(state.selected_steps_index, 2);
        assert_eq!(state.p2_selected_steps_index, 2);
        assert_eq!(state.preferred_difficulty_index, 4);
        assert_eq!(state.p2_preferred_difficulty_index, 3);

        state.selected_index = 2;
        let _ = super::update_impl(
            &mut state,
            0.0,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );

        assert_eq!(state.selected_steps_index, 1);
        assert_eq!(state.p2_selected_steps_index, 1);
        assert_eq!(state.preferred_difficulty_index, 4);
        assert_eq!(state.p2_preferred_difficulty_index, 3);

        super::apply_wheel_sort(&mut state, WheelSortMode::Group);

        assert_eq!(state.selected_steps_index, 4);
        assert_eq!(state.p2_selected_steps_index, 3);
    }

    fn song_titles(entries: &[super::MusicWheelEntry]) -> Vec<&str> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::Song(song) => Some(song.title.as_str()),
                super::MusicWheelEntry::PackHeader { .. } | super::MusicWheelEntry::Random(_) => None,
            })
            .collect()
    }

    fn select_favorites_menu_item(state: &mut super::State) {
        super::show_select_music_menu(state);
        let super::select_music_menu::State::Visible(menu) = &mut state.select_music_menu else {
            panic!("select music menu should be visible");
        };
        menu.selected_index = menu
            .cached_entries
            .iter()
            .position(|entry| {
                matches!(
                    entry,
                    super::select_music_menu::Entry::StandaloneItem(item)
                        | super::select_music_menu::Entry::CategoryItem(item)
                        if item.action == super::select_music_menu::Action::SortByFavorites
                )
            })
            .expect("Favorites should be available");
    }

    #[test]
    fn favorites_sort_uses_the_side_that_pressed_start() {
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::Versus;
        state.session.joined = [true, true];
        state.group_entries = test_entries().into();
        state.all_entries = Arc::clone(&state.group_entries);
        state.favorites.pack_names[0].insert("Pack A".to_string());
        state.favorites.pack_names[1].insert("Pack B".to_string());
        state.joined_favorites_entries = super::build_favorites_view_entries(
            &state.group_entries,
            &state.series_entries,
            state.session,
            &state.favorites,
        )
        .into();

        select_favorites_menu_item(&mut state);
        let _ = handle_input(
            &mut state,
            &input_event(VirtualAction::p1_start, InputSource::Gamepad, true),
            false,
        );
        assert_eq!(
            state.sort_mode,
            WheelSortMode::Favorites(profile_data::PlayerSide::P1)
        );
        assert_eq!(song_titles(&state.all_entries), ["Song A1", "Song A2"]);

        select_favorites_menu_item(&mut state);
        let _ = handle_input(
            &mut state,
            &input_event(VirtualAction::p2_start, InputSource::Gamepad, true),
            false,
        );
        assert_eq!(
            state.sort_mode,
            WheelSortMode::Favorites(profile_data::PlayerSide::P2)
        );
        assert_eq!(song_titles(&state.all_entries), ["Song B1"]);
    }

    #[test]
    fn favorites_view_includes_favorited_pack_without_empty_bucket() {
        let entries = test_entries();

        let favorites =
            super::build_favorites_view_entries_with(&entries, |key| key == "Pack B", |_| false);

        assert_eq!(favorites.len(), 2);
        assert!(matches!(
            favorites[0],
            super::MusicWheelEntry::PackHeader {
                ref name,
                pack_key: Some(ref key),
                ..
            } if name.as_ref() == "Pack B" && key.as_ref() == "Pack B"
        ));
        assert_eq!(song_titles(&favorites), ["Song B1"]);
    }

    #[test]
    fn favorites_view_includes_every_pack_in_favorited_series() {
        let grouped_entries = test_entries();
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let series_entries = super::build_series_grouped_entries(&grouped_entries, &packs);
        let mut favorites = profile_data::FavoriteSnapshot::default();
        favorites.series_names[0].insert("ITG Series".to_string());
        let session = crate::views::SelectMusicSessionView {
            joined: [true, false],
            ..Default::default()
        };

        let entries = super::build_favorites_view_entries(
            &grouped_entries,
            &series_entries,
            session,
            &favorites,
        );

        let headers = entries
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
                super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(headers, ["Pack A", "Pack B"]);
        assert_eq!(song_titles(&entries), ["Song A1", "Song A2", "Song B1"]);
    }

    #[test]
    fn favorites_view_dedupes_song_favorites_inside_favorited_pack() {
        let entries = test_entries();

        let favorites = super::build_favorites_view_entries_with(
            &entries,
            |key| key == "Pack A",
            |song| song.title == "Song A1",
        );

        assert_eq!(favorites.len(), 3);
        assert!(matches!(
            favorites[0],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
        ));
        assert_eq!(song_titles(&favorites), ["Song A1", "Song A2"]);
    }

    #[test]
    fn favorites_view_ignores_synthetic_headers_for_pack_favorites() {
        let entries = vec![
            header("Pack A", 0, 1, None),
            super::MusicWheelEntry::Song(test_song("Synthetic Song")),
        ];

        let favorites =
            super::build_favorites_view_entries_with(&entries, |key| key == "Pack A", |_| false);

        assert!(favorites.is_empty());
    }

    #[test]
    fn favorites_view_keeps_loose_song_favorites_under_favorites_bucket() {
        let mut entries = test_entries();
        entries.swap(1, 2);

        let favorites = super::build_favorites_view_entries_with(
            &entries,
            |_| false,
            |song| song.title == "Song A1" || song.title == "Song A2",
        );

        assert_eq!(favorites.len(), 3);
        assert!(matches!(
            favorites[0],
            super::MusicWheelEntry::PackHeader {
                ref name,
                pack_key: None,
                ..
            } if name.as_ref() == "Favorites"
        ));
        assert_eq!(song_titles(&favorites), ["Song A1", "Song A2"]);
    }

    #[test]
    fn favorites_view_sorts_pack_names_case_insensitively_with_stable_ties() {
        let entries = vec![
            header("beta", 0, 0, Some("beta")),
            header("Alpha", 1, 0, Some("Alpha")),
            header("alpha", 2, 0, Some("alpha")),
            header("Äther", 3, 0, Some("Äther")),
        ];

        let favorites = super::build_favorites_view_entries_with(&entries, |_| true, |_| false);
        let names = favorites
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
                super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(names, ["Alpha", "alpha", "beta", "Äther"]);
    }

    fn test_lobby_song_info(song_path: &str) -> lobby_data::LobbySongInfo {
        lobby_data::LobbySongInfo {
            song_path: song_path.to_string(),
            title: Some("Song".to_string()),
            artist: Some("Artist".to_string()),
            song_length_seconds: Some(120.0),
            chart_hash: Some("hash".to_string()),
            chart_type: Some("dance-single".to_string()),
            chart_label: Some("Hard".to_string()),
            rate: Some(1.0),
        }
    }

    fn test_lobby_player(screen_name: &str) -> lobby_data::LobbyPlayer {
        lobby_data::LobbyPlayer {
            label: "Remote".to_string(),
            ready: false,
            screen_name: screen_name.to_string(),
            judgments: None,
            score: None,
            ex_score: None,
        }
    }

    fn test_joined_lobby(
        players: Vec<lobby_data::LobbyPlayer>,
        song_info: Option<lobby_data::LobbySongInfo>,
    ) -> lobby_data::JoinedLobby {
        lobby_data::JoinedLobby {
            code: "ABCD".to_string(),
            players,
            song_info,
        }
    }

    #[test]
    fn stable_lobby_hud_reuses_select_music_presentation() {
        let mut state = init_placeholder();
        let joined = test_joined_lobby(
            vec![test_lobby_player("ScreenSelectMusic")],
            Some(test_lobby_song_info("Pack/Song")),
        );
        state
            .lobby_session
            .sync_runtime_view(crate::views::SimplyLoveLobbyRuntimeView {
                snapshot: Arc::new(lobby_data::Snapshot {
                    connection: lobby_data::ConnectionState::Connected,
                    available_lobbies: Vec::new(),
                    joined_lobby: Some(joined),
                    last_status: None,
                }),
                ..Default::default()
            });
        let assets = deadlib_assets::AssetManager::<()>::new();

        let _ = super::get_actors(&state, &assets, 1);
        let _ = super::get_actors(&state, &assets, 1);

        assert_eq!(
            state.lobby_hud_cache.borrow().stats(),
            super::lobby_hud::LobbyHudCacheStats { hits: 1, misses: 1 }
        );
    }

    #[test]
    fn reset_preview_after_gameplay_preserves_selection_and_rearms_refresh() {
        let mut state = init_placeholder();
        state.entries = test_entries();
        state.selected_index = 4;
        state.last_refreshed_leaderboard_hash = Some("abc123".to_string());
        state.last_refreshed_leaderboard_hash_p2 = Some("def456".to_string());

        reset_preview_after_gameplay(&mut state, crate::views::SelectMusicHistoryView::default());

        assert_eq!(state.selected_index, 4);
        assert_eq!(state.last_refreshed_leaderboard_hash, None);
        assert_eq!(state.last_refreshed_leaderboard_hash_p2, None);
        assert_eq!(state.time_since_selection_change, PREVIEW_DELAY_SECONDS);
    }

    #[test]
    fn reset_preview_after_gameplay_preserves_non_group_sort_modes() {
        let mut state = init_placeholder();
        state.sort_mode = WheelSortMode::Title;

        reset_preview_after_gameplay(&mut state, crate::views::SelectMusicHistoryView::default());

        assert_eq!(state.sort_mode, WheelSortMode::Title);
    }

    #[test]
    fn last_used_policy_persists_standard_menu_sorts() {
        let mut state = init_placeholder();
        state.policy.interaction.remember_last_sort = true;

        let effect = dispatch_menu_action(
            &mut state,
            super::select_music_menu::Action::SortByTitle,
            profile_data::PlayerSide::P1,
        );

        assert_eq!(state.sort_mode, WheelSortMode::Title);
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Config(
                crate::SimplyLoveConfigRequest::SelectMusic(
                    crate::SimplyLoveSelectMusicConfigRequest::LastSort(SelectMusicSort::Title)
                )
            ))
        ));
    }

    #[test]
    fn fixed_default_policy_keeps_menu_sorts_session_only() {
        let mut state = init_placeholder();

        let effect = dispatch_menu_action(
            &mut state,
            super::select_music_menu::Action::SortByRecent,
            profile_data::PlayerSide::P1,
        );

        assert_eq!(state.sort_mode, WheelSortMode::Recent);
        assert!(matches!(effect, ThemeEffect::None));
    }

    #[test]
    fn delayed_selection_updates_are_unblocked_on_plain_wheel() {
        let state = init_placeholder();

        assert!(!delayed_selection_updates_blocked(&state));
    }

    #[test]
    fn delayed_selection_updates_stay_blocked_for_lobby_overlay() {
        let mut state = init_placeholder();
        state.lobby_overlay = super::lobby_overlay::show_overlay();

        assert!(delayed_selection_updates_blocked(&state));
    }

    #[test]
    fn delayed_selection_updates_stay_blocked_for_song_search_and_downloads() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        assert!(delayed_selection_updates_blocked(&state));

        state.song_search = super::select_music_menu::SongSearchState::Hidden;
        state.downloads_overlay = super::select_music_menu::show_downloads_overlay();
        assert!(delayed_selection_updates_blocked(&state));
    }

    #[test]
    fn nav_hold_delay_advances_with_logic_dt() {
        let mut state = init_placeholder();
        super::start_nav_hold(&mut state, super::NavDirection::Right);

        assert!(!super::advance_nav_hold(&mut state, 0.249));
        assert!(super::advance_nav_hold(&mut state, 0.002));
    }

    #[test]
    fn srpg_shop_hold_navigation_uses_up_and_down_only() {
        assert_eq!(
            super::overlay_ud_dir(VirtualAction::p1_up),
            Some(super::NavDirection::Left)
        );
        assert_eq!(
            super::overlay_ud_dir(VirtualAction::p2_menu_down),
            Some(super::NavDirection::Right)
        );
        assert_eq!(super::overlay_ud_dir(VirtualAction::p1_left), None);
        assert_eq!(super::overlay_ud_dir(VirtualAction::p2_menu_right), None);
    }

    #[test]
    fn tab_acceleration_tracks_press_and_release_while_shop_is_open() {
        let mut state = init_placeholder();
        state.srpg_shop_overlay =
            super::select_music_menu::show_srpg_shop_overlay(profile_data::PlayerSide::P1);

        super::handle_srpg_shop_raw_key(&mut state, Some(&raw_key(KeyCode::Tab, true, false)));
        assert!(state.srpg_tab_held);

        super::handle_srpg_shop_raw_key(&mut state, Some(&raw_key(KeyCode::Tab, false, false)));
        assert!(!state.srpg_tab_held);
    }

    #[test]
    fn shop_defers_song_reload_until_the_overlay_closes() {
        let mut state = init_placeholder();
        state.ready_song_reload_dirs = vec![PathBuf::from("Stamina RPG 10 - Shops")];
        state.srpg_shop_overlay =
            super::select_music_menu::show_srpg_shop_overlay(profile_data::PlayerSide::P1);

        assert!(super::take_ready_song_reload_dirs(&mut state).is_empty());
        assert_eq!(state.ready_song_reload_dirs.len(), 1);

        super::select_music_menu::hide_srpg_shop_overlay(&mut state.srpg_shop_overlay);
        assert_eq!(
            super::take_ready_song_reload_dirs(&mut state),
            vec![PathBuf::from("Stamina RPG 10 - Shops")]
        );
        assert!(state.ready_song_reload_dirs.is_empty());
    }

    #[test]
    fn ready_song_dirs_cross_typed_shell_reload_request() {
        let mut state = init_placeholder();
        state.songs_root = PathBuf::from("Songs");
        let pack_dirs = vec![PathBuf::from("Songs/Unlocks")];

        let effect = super::start_reload_song_dirs(&mut state, pack_dirs.clone());

        assert!(state.reload_ui.is_some());
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::ReloadSongDirs {
                    songs_root,
                    pack_dirs: requested_dirs,
                }
            )) if songs_root == std::path::Path::new("Songs") && requested_dirs == pack_dirs
        ));
    }

    #[test]
    fn shell_reload_events_drive_progress_and_completed_rebuild() {
        let mut state = init_placeholder();
        assert!(super::begin_reload_ui(&mut state));
        super::sync_reload_events(
            &mut state,
            vec![
                crate::views::SimplyLoveContentReloadEvent::Song {
                    done: 3,
                    total: 8,
                    pack: "Pack".to_owned(),
                    song: "Song".to_owned(),
                },
                crate::views::SimplyLoveContentReloadEvent::Finished {
                    song_packs: Vec::new(),
                },
            ],
        );
        let reload = state
            .reload_ui
            .as_ref()
            .expect("reload chrome should remain");
        assert_eq!((reload.songs_done, reload.songs_total), (3, 8));
        assert_eq!(
            (reload.line2.as_str(), reload.line3.as_str()),
            ("Pack", "Song")
        );

        let effect = super::update_impl(
            &mut state,
            0.0,
            &deadsync_theme::views::SmxAssignmentView::default(),
        );

        assert!(matches!(effect, ThemeEffect::None));
        assert!(state.reload_ui.is_none());
        assert!(state.song_packs.is_empty());
    }

    #[test]
    fn replaygain_progress_replaces_completed_song_scan_progress() {
        let mut state = init_placeholder();
        assert!(super::begin_reload_ui(&mut state));

        super::sync_reload_events(
            &mut state,
            [
                crate::views::SimplyLoveContentReloadEvent::Song {
                    done: 156,
                    total: 156,
                    pack: "Downloaded Pack".to_owned(),
                    song: "Last Song".to_owned(),
                },
                crate::views::SimplyLoveContentReloadEvent::Phase(
                    crate::views::SimplyLoveContentReloadPhase::ReplayGain,
                ),
            ],
        );

        let reload = state.reload_ui.as_ref().expect("reload chrome");
        assert_eq!(super::reload_progress(reload), (0, 0, 0.0));

        super::sync_reload_events(
            &mut state,
            [crate::views::SimplyLoveContentReloadEvent::ReplayGain {
                done: 2,
                total: 10,
                line2: "Downloaded Pack".to_owned(),
                line3: "Analyzed Song".to_owned(),
            }],
        );

        let reload = state.reload_ui.as_ref().expect("reload chrome");
        assert_eq!(super::reload_progress(reload), (2, 10, 0.2));
        assert_eq!(
            (reload.line2.as_str(), reload.line3.as_str()),
            ("Downloaded Pack", "Analyzed Song")
        );
    }

    #[test]
    fn opposite_direction_press_steps_once_then_stops_hold() {
        let mut state = init_placeholder();
        state.entries = test_entries();
        state.selected_index = 2;
        state.prev_selected_index = 2;

        let now = Instant::now();
        handle_pad_dir(
            &mut state,
            profile_data::PlayerSide::P1,
            PadDir::Right,
            true,
            now,
        );
        assert_eq!(state.selected_index, 3);
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Right)
        );

        handle_pad_dir(
            &mut state,
            profile_data::PlayerSide::P1,
            PadDir::Left,
            true,
            now + Duration::from_millis(60),
        );
        assert_eq!(state.selected_index, 2);
        assert_eq!(state.nav_key_held_direction, None);

        handle_pad_dir(
            &mut state,
            profile_data::PlayerSide::P1,
            PadDir::Right,
            false,
            now + Duration::from_millis(70),
        );
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Left)
        );
    }

    fn charted_song_entries() -> Vec<super::MusicWheelEntry> {
        vec![
            super::MusicWheelEntry::PackHeader {
                name: Arc::from("Pack"),
                original_index: 0,
                banner_path: None,
                song_count: 1,
                pack_key: Some(Arc::from("Pack")),
                parent_series: None,
            },
            super::MusicWheelEntry::Song(super::test_folder_stats_song(0)),
        ]
    }

    fn assert_sfx(effects: &[ThemeEffect], expected: &str) {
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                    deadsync_theme::AudioRequest::PlaySfx(path)
                )) if *path == expected
            )),
            "expected {expected} sfx, got {effects:?}"
        );
    }

    fn select_lr_event(
        state: &mut super::State,
        action: VirtualAction,
        slot: u32,
        pressed: bool,
        timestamp: Instant,
        source: InputSource,
    ) -> Vec<ThemeEffect> {
        let mut effects = Vec::new();
        super::handle_input(
            state,
            &input_event_at(action, source, slot, pressed, timestamp),
            false,
            &mut effects,
        );
        effects
    }

    fn select_lr_state(
        style: profile_data::PlayStyle,
        side: profile_data::PlayerSide,
    ) -> super::State {
        let mut state = init_placeholder();
        state.session.play_style = style;
        state.session.player_side = side;
        state.session.joined = if style.is_versus() {
            [true, true]
        } else {
            [
                side == profile_data::PlayerSide::P1,
                side == profile_data::PlayerSide::P2,
            ]
        };
        state.entries = charted_song_entries();
        let mut song = (*super::test_folder_stats_song(0)).clone();
        for chart in &mut song.charts {
            chart.chart_type = style.chart_type().to_owned();
        }
        state.entries[1] = super::MusicWheelEntry::Song(Arc::new(song));
        state.selected_index = 1;
        state.prev_selected_index = 1;
        state.selected_steps_index = 2;
        state.preferred_difficulty_index = 2;
        state.p2_selected_steps_index = 2;
        state.p2_preferred_difficulty_index = 2;
        state
    }

    #[test]
    fn select_left_right_matches_menu_mapping_for_each_style_and_side() {
        use profile_data::{PlayStyle, PlayerSide};
        for style in [
            PlayStyle::Single,
            PlayStyle::Double,
            PlayStyle::Versus,
            PlayStyle::PumpSingle,
            PlayStyle::PumpDouble,
            PlayStyle::PumpVersus,
        ] {
            for side in [PlayerSide::P1, PlayerSide::P2] {
                for dedicated in [false, true] {
                    for source in [InputSource::Keyboard, InputSource::Gamepad] {
                        for menu in [false, true] {
                            let mut state = select_lr_state(style, side);
                            state.policy.dedicated_menu_only = dedicated;
                            let (select, left, right) = match (side, menu) {
                                (PlayerSide::P1, false) => (
                                    VirtualAction::p1_select,
                                    VirtualAction::p1_left,
                                    VirtualAction::p1_right,
                                ),
                                (PlayerSide::P1, true) => (
                                    VirtualAction::p1_select,
                                    VirtualAction::p1_menu_left,
                                    VirtualAction::p1_menu_right,
                                ),
                                (PlayerSide::P2, false) => (
                                    VirtualAction::p2_select,
                                    VirtualAction::p2_left,
                                    VirtualAction::p2_right,
                                ),
                                (PlayerSide::P2, true) => (
                                    VirtualAction::p2_select,
                                    VirtualAction::p2_menu_left,
                                    VirtualAction::p2_menu_right,
                                ),
                            };
                            let now = Instant::now();
                            select_lr_event(&mut state, select, 0, true, now, source);
                            let effects = select_lr_event(&mut state, left, 1, true, now, source);
                            let expected = if dedicated && !menu { 2 } else { 1 };
                            assert_eq!(
                                super::steps_index_for_side(
                                    style,
                                    side,
                                    state.selected_steps_index,
                                    state.p2_selected_steps_index
                                ),
                                expected
                            );
                            if expected == 1 {
                                assert_sfx(&effects, "assets/sounds/easier.ogg");
                            }
                            let p2_slot = style.is_versus() && side == PlayerSide::P2;
                            assert_eq!(
                                if p2_slot {
                                    state.p2_preferred_difficulty_index
                                } else {
                                    state.preferred_difficulty_index
                                },
                                expected
                            );
                            if style.is_versus() {
                                assert_eq!(
                                    if p2_slot {
                                        state.selected_steps_index
                                    } else {
                                        state.p2_selected_steps_index
                                    },
                                    2
                                );
                            }
                            select_lr_event(&mut state, left, 1, false, now, source);
                            let effects = select_lr_event(&mut state, right, 2, true, now, source);
                            if expected == 1 {
                                assert_sfx(&effects, "assets/sounds/harder.ogg");
                            }
                            select_lr_event(&mut state, right, 2, false, now, source);
                            select_lr_event(&mut state, select, 0, false, now, source);
                            assert_eq!(state.selected_steps_index, 2);
                            assert_eq!(state.p2_selected_steps_index, 2);
                            assert_eq!(state.selected_index, 1);
                            assert_eq!(state.nav_key_held_direction, None);
                            assert!(!state.select_music_menu.is_visible());
                            if menu || !dedicated {
                                select_lr_event(&mut state, left, 1, true, now, source);
                                assert_eq!(state.selected_index, 0);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn select_difficulty_counts_gameplay_and_menu_aliases_once() {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P1,
        );
        let now = Instant::now();
        let source = InputSource::Gamepad;
        select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
        for action in [VirtualAction::p1_left, VirtualAction::p1_menu_left] {
            select_lr_event(&mut state, action, 1, true, now, source);
        }
        assert_eq!(state.selected_steps_index, 1);
        for action in [VirtualAction::p1_left, VirtualAction::p1_menu_left] {
            select_lr_event(&mut state, action, 1, false, now, source);
        }
        select_lr_event(&mut state, VirtualAction::p1_left, 1, true, now, source);
        assert_eq!(state.selected_steps_index, 0);
        assert_eq!(state.selected_index, 1);
        assert_eq!(state.nav_key_held_direction, None);
    }

    #[test]
    fn select_difficulty_stops_existing_scroll_without_release_drift() {
        for (left, right) in [
            (VirtualAction::p1_menu_left, VirtualAction::p1_menu_right),
            (VirtualAction::p1_left, VirtualAction::p1_right),
        ] {
            let mut state = select_lr_state(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P1,
            );
            state.selected_index = 0;
            let now = Instant::now();
            let source = InputSource::Gamepad;
            select_lr_event(&mut state, right, 2, true, now, source);
            assert_eq!(state.selected_index, 1);
            assert!(super::advance_nav_hold(&mut state, 1.0));
            select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
            assert_eq!(state.nav_key_held_direction, None);
            select_lr_event(
                &mut state,
                left,
                1,
                true,
                now + Duration::from_secs(1),
                source,
            );
            assert_eq!(state.selected_steps_index, 1);
            assert!(!super::advance_nav_hold(&mut state, 1.0));
            select_lr_event(&mut state, left, 1, false, now, source);
            select_lr_event(&mut state, right, 2, false, now, source);
            select_lr_event(&mut state, VirtualAction::p1_select, 0, false, now, source);
            assert_eq!(state.selected_index, 1);
            assert_eq!(state.nav_key_held_direction, None);
            assert!(!state.select_music_menu.is_visible());
        }
    }

    #[test]
    fn releasing_select_resumes_direction_still_held() {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P2,
        );
        let now = Instant::now();
        let source = InputSource::Keyboard;
        select_lr_event(&mut state, VirtualAction::p2_select, 0, true, now, source);
        select_lr_event(&mut state, VirtualAction::p2_right, 2, true, now, source);
        assert_eq!(state.selected_steps_index, 3);
        assert_eq!(state.nav_key_held_direction, None);
        select_lr_event(&mut state, VirtualAction::p2_select, 0, false, now, source);
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Right)
        );
        assert!(super::advance_nav_hold(&mut state, 1.0));
        select_lr_event(&mut state, VirtualAction::p2_right, 2, false, now, source);
        assert_eq!(state.nav_key_held_direction, None);
    }

    #[test]
    fn versus_select_masks_only_its_players_direction_holds() {
        let mut state = select_lr_state(
            profile_data::PlayStyle::Versus,
            profile_data::PlayerSide::P1,
        );
        let now = Instant::now();
        let source = InputSource::Gamepad;
        select_lr_event(&mut state, VirtualAction::p1_right, 1, true, now, source);
        select_lr_event(&mut state, VirtualAction::p2_right, 2, true, now, source);
        assert!(super::advance_nav_hold(&mut state, 1.0));
        select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Right)
        );
        assert_eq!(state.nav_key_held_elapsed, Duration::from_secs(1));
        select_lr_event(&mut state, VirtualAction::p2_select, 3, true, now, source);
        assert_eq!(state.nav_key_held_direction, None);
        select_lr_event(&mut state, VirtualAction::p1_right, 1, false, now, source);
        select_lr_event(&mut state, VirtualAction::p1_select, 0, false, now, source);
        assert_eq!(state.nav_key_held_direction, None);
        select_lr_event(&mut state, VirtualAction::p2_select, 3, false, now, source);
        assert_eq!(
            state.nav_key_held_direction,
            Some(super::NavDirection::Right)
        );
    }

    #[test]
    fn select_difficulty_consumes_headers_and_difficulty_boundaries() {
        for (song_index, steps_index, action) in [
            (0, 2, VirtualAction::p1_menu_left),
            (0, 2, VirtualAction::p1_menu_right),
            (1, 0, VirtualAction::p1_left),
            (1, 4, VirtualAction::p1_right),
        ] {
            let mut state = select_lr_state(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P1,
            );
            state.selected_index = song_index;
            state.selected_steps_index = steps_index;
            let now = Instant::now();
            let source = InputSource::Gamepad;
            select_lr_event(&mut state, VirtualAction::p1_select, 0, true, now, source);
            let effects = select_lr_event(&mut state, action, 1, true, now, source);
            select_lr_event(&mut state, action, 1, false, now, source);
            assert_eq!(state.selected_index, song_index);
            assert_eq!(state.selected_steps_index, steps_index);
            assert_eq!(state.nav_key_held_direction, None);
            assert!(effects.is_empty());
        }
    }

    #[test]
    fn select_start_still_opens_sort_menu_for_either_player() {
        for (side, select, start) in [
            (
                profile_data::PlayerSide::P1,
                VirtualAction::p1_select,
                VirtualAction::p1_start,
            ),
            (
                profile_data::PlayerSide::P2,
                VirtualAction::p2_select,
                VirtualAction::p2_start,
            ),
        ] {
            let mut state = select_lr_state(profile_data::PlayStyle::Single, side);
            let now = Instant::now();
            select_lr_event(&mut state, select, 0, true, now, InputSource::Keyboard);
            select_lr_event(&mut state, start, 1, true, now, InputSource::Keyboard);
            assert!(state.select_music_menu.is_visible());
            assert_eq!(state.selected_index, 1);
            assert_eq!(state.nav_key_held_direction, None);
        }
    }

    #[test]
    fn menu_lr_exit_code_opens_exit_prompt() {
        let mut state = init_placeholder();
        state.entries = test_entries();
        state.selected_index = 2;
        state.prev_selected_index = 2;

        let now = Instant::now();
        let sequence = [
            PadDir::Left,
            PadDir::Left,
            PadDir::Right,
            PadDir::Right,
            PadDir::Left,
            PadDir::Left,
            PadDir::Right,
            PadDir::Right,
        ];
        let sequence_len = sequence.len();
        for (idx, dir) in sequence.into_iter().enumerate() {
            let t = now + Duration::from_millis(idx as u64 * 100);
            handle_pad_dir(&mut state, profile_data::PlayerSide::P1, dir, true, t);
            if idx + 1 < sequence_len {
                assert_eq!(state.exit_prompt, super::ExitPromptState::None);
                handle_pad_dir(
                    &mut state,
                    profile_data::PlayerSide::P1,
                    dir,
                    false,
                    t + Duration::from_millis(20),
                );
            }
        }

        assert!(matches!(
            state.exit_prompt,
            super::ExitPromptState::Active {
                active_choice: 0,
                ..
            }
        ));
        assert_eq!(state.nav_key_held_direction, None);
        assert_eq!(state.menu_chord_mask, 0);
    }

    #[test]
    fn up_down_chord_closes_expanded_pack_from_header() {
        let mut state = init_placeholder();
        state.all_entries = test_entries().into();
        state.entries = build_displayed_entries(
            &state.all_entries,
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Itg,
            false,
        );
        state.expanded_pack_name = Some(Arc::from("Pack A"));
        state.selected_index = 0;
        state.prev_selected_index = 0;

        let now = Instant::now();
        handle_pad_dir(
            &mut state,
            profile_data::PlayerSide::P1,
            PadDir::Up,
            true,
            now,
        );
        handle_pad_dir(
            &mut state,
            profile_data::PlayerSide::P1,
            PadDir::Down,
            true,
            now + Duration::from_millis(10),
        );

        assert_eq!(state.expanded_pack_name, None);
        assert!(matches!(
            state.entries.get(state.selected_index),
            Some(super::MusicWheelEntry::PackHeader { name, .. }) if name.as_ref() == "Pack A"
        ));
        assert!(state.displayed_chart_p1.is_none());
        assert!(state.displayed_chart_p2.is_none());
    }

    #[test]
    fn only_dedicated_blocks_direct_lr_but_not_menu_lr_or_ud_codes() {
        assert!(super::direct_lr_blocked_by_dedicated_menu(
            VirtualAction::p1_left,
            true
        ));
        assert!(super::direct_lr_blocked_by_dedicated_menu(
            VirtualAction::p2_right,
            true
        ));
        assert!(!super::direct_lr_blocked_by_dedicated_menu(
            VirtualAction::p1_menu_left,
            true
        ));
        assert!(!super::direct_lr_blocked_by_dedicated_menu(
            VirtualAction::p1_up,
            true
        ));
        assert!(!super::direct_lr_blocked_by_dedicated_menu(
            VirtualAction::p1_left,
            false
        ));
    }

    #[test]
    fn dedicated_wheel_hold_ignores_gameplay_arrow_alias_releases() {
        let mut state = init_placeholder();
        state.entries = test_entries();
        state.selected_index = 2;
        state.prev_selected_index = 2;
        state.policy.dedicated_menu_only = true;

        let now = Instant::now();
        let menu_slot = 100;
        handle_input(
            &mut state,
            &input_event_at(
                VirtualAction::p1_menu_left,
                InputSource::Gamepad,
                menu_slot,
                true,
                now,
            ),
            false,
        );
        state.nav_key_held_elapsed = Duration::from_secs(1);

        for (idx, (gameplay, menu_alias)) in [
            (VirtualAction::p1_left, VirtualAction::p1_menu_left),
            (VirtualAction::p1_down, VirtualAction::p1_menu_down),
            (VirtualAction::p1_up, VirtualAction::p1_menu_up),
            (VirtualAction::p1_right, VirtualAction::p1_menu_right),
        ]
        .into_iter()
        .enumerate()
        {
            let slot = idx as u32 + 1;
            let timestamp = now + Duration::from_millis(idx as u64 + 1);
            for event in [
                input_event_at(gameplay, InputSource::Gamepad, slot, true, timestamp),
                input_event_at(gameplay, InputSource::Gamepad, slot, false, timestamp),
                input_event_at(menu_alias, InputSource::Gamepad, slot, false, timestamp),
            ] {
                handle_input(&mut state, &event, false);
            }
            assert_eq!(
                state.nav_key_held_direction,
                Some(super::NavDirection::Left)
            );
            assert_eq!(state.nav_key_held_elapsed, Duration::from_secs(1));
        }

        handle_input(
            &mut state,
            &input_event_at(
                VirtualAction::p1_menu_left,
                InputSource::Gamepad,
                menu_slot,
                false,
                now + Duration::from_millis(10),
            ),
            false,
        );
        assert_eq!(state.nav_key_held_direction, None);
    }

    #[test]
    fn only_dedicated_blocks_gameplay_arrows_in_select_music_menu() {
        assert!(crate::screens::input::dedicated_blocks_arrow(
            VirtualAction::p1_left,
            true
        ));
        assert!(crate::screens::input::dedicated_blocks_arrow(
            VirtualAction::p2_down,
            true
        ));
        assert!(!crate::screens::input::dedicated_blocks_arrow(
            VirtualAction::p1_menu_left,
            true
        ));
        assert!(!crate::screens::input::dedicated_blocks_arrow(
            VirtualAction::p1_left,
            false
        ));
    }

    #[test]
    fn preview_mute_hotkey_toggles_plain_wheel() {
        let mut state = init_placeholder();
        state.currently_playing_preview_song = Some(test_song_with_music("preview", "preview.ogg"));
        state.currently_playing_preview_start_sec = Some(1.0);
        state.currently_playing_preview_length_sec = Some(10.0);

        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

        assert_stop_then_consume(action);
        assert!(state.preview_music_muted);
        assert!(state.currently_playing_preview_song.is_none());
        assert_eq!(state.currently_playing_preview_start_sec, None);
        assert_eq!(state.currently_playing_preview_length_sec, None);

        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

        assert!(action.consumed);
        assert!(matches!(action.effect, ThemeEffect::None));
        assert!(!state.preview_music_muted);
        assert_eq!(state.time_since_selection_change, PREVIEW_DELAY_SECONDS);
    }

    #[test]
    fn player_options_mute_hotkey_resumes_preview_immediately() {
        let mut state = init_placeholder();
        state.policy.media.show_previews = true;
        let mut song = (*test_song("preview")).clone();
        song.music_path = Some(PathBuf::from("preview.ogg"));
        song.sample_start = Some(1.0);
        song.sample_length = Some(10.0);
        let song = Arc::new(song);
        state.entries = vec![super::MusicWheelEntry::Song(song.clone())];
        state.selected_index = 0;
        state.currently_playing_preview_song = Some(song);
        state.currently_playing_preview_start_sec = Some(1.0);
        state.currently_playing_preview_length_sec = Some(10.0);

        let action =
            handle_player_options_mute_hotkey(&mut state, &raw_key(KeyCode::KeyM, true, false));
        assert_stop_then_consume(action);

        let action =
            handle_player_options_mute_hotkey(&mut state, &raw_key(KeyCode::KeyM, true, false));
        assert!(action.consumed);
        assert!(matches!(
            action.effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlayMusic { path, .. }
            )) if path == Path::new("preview.ogg")
        ));
        assert!(!state.preview_music_muted);
        assert_eq!(current_preview_path(&state), Some(Path::new("preview.ogg")));
    }

    #[test]
    fn preview_mute_hotkey_toggles_lobby_locked_wheel() {
        let mut state = init_placeholder();
        state.currently_playing_preview_song = Some(test_song_with_music("preview", "preview.ogg"));
        state.currently_playing_preview_start_sec = Some(1.0);
        state.currently_playing_preview_length_sec = Some(10.0);

        let joined = test_joined_lobby(
            vec![
                test_lobby_player("ScreenSelectMusic"),
                test_lobby_player("ScreenEvaluationStage"),
            ],
            Some(test_lobby_song_info("Songs/Pack/Song")),
        );
        let snapshot = lobby_data::Snapshot {
            connection: lobby_data::ConnectionState::Connected,
            available_lobbies: Vec::new(),
            joined_lobby: Some(joined),
            last_status: None,
        };

        state
            .lobby_session
            .sync_runtime_view(crate::views::SimplyLoveLobbyRuntimeView {
                snapshot: std::sync::Arc::new(snapshot),
                ..Default::default()
            });
        assert_eq!(
            select_music_lobby_lock_text(&state).as_deref(),
            Some("Waiting for players to finish evaluation...")
        );

        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);

        assert_stop_then_consume(action);
        assert!(state.preview_music_muted);
        assert!(state.currently_playing_preview_song.is_none());
        assert_eq!(state.currently_playing_preview_start_sec, None);
        assert_eq!(state.currently_playing_preview_length_sec, None);
    }

    #[test]
    fn preview_mute_hotkey_ignores_repeats_and_overlays() {
        let mut state = init_placeholder();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, true)), None);
        assert_ignored(action);
        assert!(!state.preview_music_muted);

        state.song_search = super::select_music_menu::begin_song_search();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
        assert_consumed_quiet(action);
        assert!(!state.preview_music_muted);

        let mut state = init_placeholder();
        state.lobby_overlay = super::lobby_overlay::show_overlay();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
        assert_ignored(action);
        assert!(!state.preview_music_muted);

        let mut state = init_placeholder();
        state.select_music_menu =
            super::select_music_menu::State::Visible(super::select_music_menu::open());
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyM, true, false)), None);
        assert_ignored(action);
        assert!(!state.preview_music_muted);
    }

    #[test]
    fn music_select_shortcut_song_search_opens_prompt() {
        let mut state = init_placeholder();
        state.policy.interaction.song_search_shortcut = KeyCode::KeyQ;
        let default_action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
        assert_ignored(default_action);

        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyQ, true, false)), None);
        assert_stop_search_consume(action);
        assert!(!matches!(
            state.song_search,
            super::select_music_menu::SongSearchState::Hidden
        ));
    }

    #[test]
    fn ctrl_f_opens_song_search_and_bare_f_does_not() {
        // Bare F is an ordinary key; it must not open the overlay.
        let mut state = init_placeholder();
        state.policy.keyboard_features = true;
        let bare =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyF, true, false)), None);
        assert_ignored(bare);
        assert!(state.song_search.is_hidden());

        // Ctrl+F opens it, matching the Player Options setting search.
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::KeyF, true, false)),
            None,
            true,
            false,
            false,
            false,
        );
        assert_stop_search_consume(action);
        assert!(state.song_search.is_open());

        // Platforms deliver Ctrl+F as a plain "f" text event beside the keycode,
        // so text arriving while Ctrl is held must be rejected.
        for opener_text in ["f", "\u{6}"] {
            let typed = handle_raw_key_event_with_modifiers(
                &mut state,
                None,
                Some(opener_text),
                true,
                false,
                false,
                false,
            );
            assert_ignored(typed);
            assert_eq!(song_search_query(&state), Some(""));
        }

        // Released Ctrl types normally.
        let typed = handle_raw_key_event(&mut state, None, Some("f"));
        assert_search_request_or_none(typed);
        assert_eq!(song_search_query(&state), Some("f"));
    }

    #[test]
    fn ctrl_f_is_ignored_without_keyboard_features() {
        let mut state = init_placeholder();
        state.policy.keyboard_features = false;
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::KeyF, true, false)),
            None,
            true,
            false,
            false,
            false,
        );
        assert_ignored(action);
        assert!(state.song_search.is_hidden());
    }

    #[test]
    fn song_search_shortcut_ignores_opening_text_event() {
        let mut state = init_placeholder();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
        assert_stop_search_consume(action);

        let action = handle_raw_key_event(&mut state, None, Some("s"));
        assert_ignored(action);
        assert_eq!(song_search_query(&state), Some(""));

        let action = handle_raw_key_event(&mut state, None, Some("abc"));
        assert_search_request_or_none(action);
        assert_eq!(song_search_query(&state), Some("abc"));
    }

    #[test]
    fn song_search_live_ignores_keyboard_start_action() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();

        let action = handle_raw_key_event(&mut state, None, Some("n"));
        assert_search_request_or_none(action);
        assert_eq!(song_search_query(&state), Some("n"));

        // Keyboard-sourced virtual actions are handled through the raw key path,
        // so a keyboard Start here is ignored and the overlay stays open.
        let action = handle_input(
            &mut state,
            &input_event(VirtualAction::p2_start, InputSource::Keyboard, true),
            false,
        );
        assert!(matches!(action, ThemeEffect::None));
        assert_eq!(song_search_query(&state), Some("n"));
    }

    #[test]
    fn song_search_live_ignores_keyboard_back_select_actions() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();

        let action = handle_raw_key_event(&mut state, None, Some("abc"));
        assert_search_request_or_none(action);

        for action in [VirtualAction::p1_back, VirtualAction::p2_select] {
            let screen_action = handle_input(
                &mut state,
                &input_event(action, InputSource::Keyboard, true),
                false,
            );
            assert!(matches!(screen_action, ThemeEffect::None));
            assert_eq!(song_search_query(&state), Some("abc"));
        }
    }

    #[test]
    fn song_search_gamepad_start_commits_and_back_cancels() {
        // With an empty catalog there is nothing to jump to, so Start simply
        // closes the overlay.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action = handle_raw_key_event(&mut state, None, Some("song"));
        assert_search_request_or_none(action);
        let _ = handle_input(
            &mut state,
            &input_event(VirtualAction::p1_start, InputSource::Gamepad, true),
            false,
        );
        assert!(state.song_search.is_hidden());

        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let _ = handle_input(
            &mut state,
            &input_event(VirtualAction::p2_back, InputSource::Gamepad, true),
            false,
        );
        assert!(state.song_search.is_hidden());
    }

    #[test]
    fn song_search_gamepad_horizontal_toggles_scope() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Song)
        );
        let _ = handle_input(
            &mut state,
            &input_event(VirtualAction::p1_menu_right, InputSource::Gamepad, true),
            false,
        );
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Pack)
        );
    }

    #[test]
    fn song_search_raw_keys_consume_keyboard_input() {
        // Enter commits (closes the overlay).
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action = handle_raw_key_event(&mut state, None, Some("song"));
        assert_search_request_or_none(action);
        let action = handle_raw_key_event(
            &mut state,
            Some(&raw_key(KeyCode::Enter, true, false)),
            None,
        );
        assert_consumed_quiet(action);
        assert!(state.song_search.is_hidden());

        // Escape cancels.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action = handle_raw_key_event(&mut state, None, Some("song"));
        assert_search_request_or_none(action);
        let action = handle_raw_key_event(
            &mut state,
            Some(&raw_key(KeyCode::Escape, true, false)),
            None,
        );
        assert_consumed_quiet(action);
        assert!(state.song_search.is_hidden());

        // Tab accepts the ghost completion; it does NOT change scope.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::Tab, true, false)), None);
        assert_search_then_consume(action);
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Song)
        );

        // Shift+Tab switches the search scope.
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::Tab, true, false)),
            None,
            false,
            true,
            false,
            false,
        );
        assert_search_then_consume(action);
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Pack)
        );

        // Alt+Tab passes through (not consumed) and leaves the overlay untouched
        // so the OS can switch windows.
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::Tab, true, false)),
            None,
            false,
            false,
            true,
            false,
        );
        assert_ignored(action);
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Pack)
        );

        // Cmd/Super+Tab (macOS app switcher) also passes through untouched.
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::Tab, true, false)),
            None,
            false,
            false,
            false,
            true,
        );
        assert_ignored(action);
        assert_eq!(
            song_search_scope(&state),
            Some(super::select_music_menu::SongSearchScope::Pack)
        );

        // Backspace edits the query.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action = handle_raw_key_event(&mut state, None, Some("ab"));
        assert_search_request_or_none(action);
        let action = handle_raw_key_event(
            &mut state,
            Some(&raw_key(KeyCode::Backspace, true, false)),
            None,
        );
        assert_search_then_consume(action);
        assert_eq!(song_search_query(&state), Some("a"));
    }

    #[test]
    fn song_search_ctrl_backspace_deletes_word() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let action = handle_raw_key_event(&mut state, None, Some("hello world"));
        assert_search_request_or_none(action);

        // Ctrl+Backspace removes the last word (and its trailing space).
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::Backspace, true, false)),
            None,
            true,
            false,
            false,
            false,
        );
        assert_search_then_consume(action);
        assert_eq!(song_search_query(&state), Some("hello "));

        // Alt+Backspace (mac word-delete) removes the remaining word too.
        let action = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::Backspace, true, false)),
            None,
            false,
            false,
            true,
            false,
        );
        assert_search_then_consume(action);
        assert_eq!(song_search_query(&state), Some(""));
    }

    #[test]
    fn song_search_named_key_text_does_not_reset_the_highlight() {
        // Named keys are delivered as text too (Enter is "\r"). Re-ranking on
        // those would snap the highlight back to the top match.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let _ = handle_raw_key_event(&mut state, None, Some("ab"));
        if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            open.selected_index = 2;
        }
        let before = state.song_search_generation;

        for named in ["\r", "\t", "\u{8}", "\u{1b}"] {
            let _ = handle_raw_key_event(&mut state, None, Some(named));
        }

        assert_eq!(song_search_query(&state), Some("ab"));
        assert_eq!(
            state.song_search_generation, before,
            "control-only text must not queue a re-rank"
        );
        assert!(matches!(
            &state.song_search,
            super::select_music_menu::SongSearchState::Open(open) if open.selected_index == 2
        ));
    }

    #[test]
    fn song_search_keeps_the_difficulty_filter_when_completing() {
        // Tab replaces the free text only; dropping "[12]" would silently widen
        // the search to every difficulty.
        let completed =
            super::select_music_menu::song_search_query_completed_with("[12] butt", "Butterfly");
        assert_eq!(completed, "[12] Butterfly");

        // A BPM token is kept verbatim, since the parsed tier cannot rebuild it.
        let completed =
            super::select_music_menu::song_search_query_completed_with("[180] sun", "Sunlight");
        assert_eq!(completed, "[180] Sunlight");
    }

    #[test]
    fn song_search_tab_is_a_noop_without_a_ghost() {
        // No matches means nothing was offered, so Tab must not rewrite the query.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let _ = handle_raw_key_event(&mut state, None, Some("abc"));
        let before = state.song_search_generation;

        super::accept_song_search_ghost(&mut state);

        assert_eq!(song_search_query(&state), Some("abc"));
        assert_eq!(state.song_search_generation, before);
    }

    #[test]
    fn song_search_shortcut_latch_is_cleared_by_a_key_event() {
        // A shortcut key with no text representation would otherwise leave the
        // latch set and swallow the first character the user types.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        state.song_search_ignore_next_text = true;

        let _ = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&raw_key(KeyCode::F3, true, false)),
            None,
            false,
            false,
            false,
            false,
        );
        let _ = handle_raw_key_event(&mut state, None, Some("a"));

        assert_eq!(song_search_query(&state), Some("a"));
    }

    #[test]
    fn sync_refresh_preserves_options_for_song_analysis_and_style_changes() {
        let mut pack = test_pack("Test", "");
        pack.songs.push(super::test_folder_stats_song(0));
        let mut state = super::init(super::SelectMusicInitView {
            song_packs: vec![pack],
            ..Default::default()
        });
        let policy = state.policy;
        super::sync_runtime_view(
            &mut state,
            crate::views::SelectMusicRuntimeView {
                settings: Some(crate::views::SelectMusicSettingsView {
                    arrow_bounce_offset: 0.0,
                    policy,
                    sync_graph_mode: SyncGraphMode::BeatIndex,
                    sync_graph_orientation: GraphOrientation::Horizontal,
                    sync_graph_origin: GraphOrigin::Top,
                    sync_confidence_percent: 70,
                }),
                ..Default::default()
            },
        );

        for style_change in [false, false, true] {
            if style_change {
                super::refresh_after_style_switch(&mut state);
            } else {
                let packs = state.song_packs.clone();
                super::refresh_from_song_packs(&mut state, packs);
            }
            super::show_sync_song_overlay(&mut state);
            let super::SyncOverlayState::NullOrDie(overlay) = &state.sync_overlay else {
                panic!("song analysis should open after the rebuild");
            };
            assert_eq!(overlay.confidence_threshold, 0.70);
            assert_eq!(overlay.graph_mode, SyncGraphMode::BeatIndex);
            assert_eq!(overlay.graph_orientation, GraphOrientation::Horizontal);
            assert_eq!(overlay.graph_origin, GraphOrigin::Top);
        }
    }

    #[test]
    fn sync_refresh_keeps_custom_threshold_for_subsequent_pack_reviews() {
        let song = super::test_folder_stats_song(0);
        let mut pack = test_pack("Test", "");
        pack.songs.push(song.clone());
        let mut state = super::init(super::SelectMusicInitView {
            song_packs: vec![pack],
            ..Default::default()
        });
        state.sync_confidence_percent = 70;

        for _ in 0..3 {
            state.selected_index = state
                .entries
                .iter()
                .position(|entry| entry.pack_key() == Some("Test"))
                .unwrap();
            super::pack_sync::show_from_selected(&mut state);
            super::apply_sync_analysis_events(
                &mut state,
                crate::SimplyLoveSyncOwner::SelectMusicPack,
                &mut vec![
                    crate::SimplyLoveSyncEvent::RowCached {
                        index: 0,
                        result: crate::SimplyLoveSyncResult {
                            bias_ms: -4.0,
                            confidence: 0.75,
                        },
                        applied: false,
                    },
                    crate::SimplyLoveSyncEvent::Finished,
                ],
            );
            let mut effects = Vec::new();
            super::pack_sync::handle_input(
                &mut state,
                &input_event(VirtualAction::p1_start, InputSource::Keyboard, true),
                &mut effects,
            );
            assert!(
                effects.iter().any(|effect| matches!(
                    effect,
                    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                        crate::SimplyLoveSyncRequest::ApplySongOffsetBatch { changes, .. }
                    )) if changes.len() == 1 && changes[0].simfile_path == song.simfile_path
                )),
                "75% confidence must remain eligible at the saved 70% threshold"
            );

            // Saving offsets replaces song Arcs and rebuilds the wheel.
            let mut packs = state.song_packs.clone();
            let mut updated = (*packs[0].songs[0]).clone();
            updated.offset += 0.004;
            packs[0].songs[0] = Arc::new(updated);
            super::refresh_from_song_packs(&mut state, packs);
        }
    }

    #[test]
    fn sync_refresh_keeps_collapsed_pack_selection_instead_of_last_played_song() {
        for (wheel_style, initial_sort) in [
            (SelectMusicWheelStyle::Itg, SelectMusicSort::Group),
            (SelectMusicWheelStyle::Iidx, SelectMusicSort::Group),
            (SelectMusicWheelStyle::Itg, SelectMusicSort::Series),
            (SelectMusicWheelStyle::Iidx, SelectMusicSort::Series),
        ] {
            let mut played = (*super::test_folder_stats_song(0)).clone();
            played.music_path = Some(PathBuf::from("Songs/Played/song.ogg"));
            let mut played_pack = test_pack("Played", "Series");
            played_pack.songs.push(Arc::new(played));
            let mut selected_pack = test_pack("Selected", "Series");
            selected_pack.songs.push(super::test_folder_stats_song(1));
            let mut init_view = super::SelectMusicInitView {
                song_packs: vec![played_pack, selected_pack],
                last_played: crate::views::SelectMusicLastPlayedView {
                    song_music_path: Some("Songs/Played/song.ogg".to_owned()),
                    ..Default::default()
                },
                ..Default::default()
            };
            init_view.policy.interaction.wheel_style = wheel_style;
            init_view.policy.interaction.initial_sort = initial_sort;
            let mut state = super::init(init_view);
            super::close_open_section_one_level(&mut state);
            let expanded_series = state.expanded_series_name.clone();
            state.selected_index = state
                .entries
                .iter()
                .position(|entry| entry.pack_key() == Some("Selected"))
                .unwrap();
            super::pack_sync::show_from_selected(&mut state);

            let packs = state.song_packs.clone();
            super::refresh_from_song_packs(&mut state, packs);

            assert_eq!(state.expanded_pack_name, None);
            assert_eq!(state.expanded_series_name, expanded_series);
            assert_eq!(
                state.entries[state.selected_index].pack_key(),
                Some("Selected")
            );
            assert!(
                state
                    .entries
                    .iter()
                    .all(|entry| !matches!(entry, super::MusicWheelEntry::Song(_)))
            );
        }
    }

    #[test]
    fn song_search_generation_survives_a_catalog_reload() {
        // The worker and its channels outlive the reload, so a restarted
        // counter would make in-flight results look current again.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let _ = handle_raw_key_event(&mut state, None, Some("abc"));
        let before = state.song_search_generation;
        assert!(before > 0);

        let song_packs = std::mem::take(&mut state.song_packs);
        super::refresh_after_reload(&mut state, song_packs);

        assert!(
            state.song_search_generation >= before,
            "generation must not restart at 0 across a reload"
        );
    }

    #[test]
    fn song_search_generation_survives_screen_reentry() {
        // Leaving and re-entering Select Music builds a fresh State, but the
        // worker and its result queue are shell-owned and persist, so a result
        // queued on the previous visit could still be sitting in the channel.
        // The counter has to carry over or that stale result matches the new
        // screen's generation and gets applied as current.
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        let _ = handle_raw_key_event(&mut state, None, Some("abc"));
        let before = state.song_search_generation;
        assert!(before > 0);

        let mut reentered = init_placeholder();
        assert_eq!(
            reentered.song_search_generation, 0,
            "a fresh screen starts at 0"
        );
        super::adopt_song_search_generation(&mut reentered, &state);

        assert_eq!(
            reentered.song_search_generation, before,
            "generation must not restart at 0 across screen re-entry"
        );
    }

    #[test]
    fn song_search_stale_matches_are_not_committed() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            open.matches = vec![super::select_music_menu::SongSearchMatch::Pack {
                name: "Pack".into(),
                song_count: 1,
                score: 0,
            }];
            open.matches_generation = 1;
            open.request_generation = 2;
        }

        super::commit_song_search(&mut state);
        assert!(
            state.song_search.is_open(),
            "a commit against an outdated list must wait for the new ranking"
        );

        if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            open.matches_generation = 2;
        }
        super::commit_song_search(&mut state);
        assert!(state.song_search.is_hidden());
    }

    #[test]
    fn song_search_applies_only_matching_generation() {
        let mut state = init_placeholder();
        state.song_search = super::select_music_menu::begin_song_search();
        if let super::select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            open.request_generation = 7;
        }

        // A stale result (older generation) is discarded.
        super::apply_song_search_result(
            &mut state,
            crate::SimplyLoveSongSearchResult {
                generation: 6,
                matches: Vec::new(),
            },
        );
        assert!(matches!(
            &state.song_search,
            super::select_music_menu::SongSearchState::Open(open) if !open.has_result
        ));

        // The matching generation is applied and marks that a result arrived.
        super::apply_song_search_result(
            &mut state,
            crate::SimplyLoveSongSearchResult {
                generation: 7,
                matches: Vec::new(),
            },
        );
        assert!(matches!(
            &state.song_search,
            super::select_music_menu::SongSearchState::Open(open) if open.has_result
        ));
    }

    #[test]
    fn music_select_shortcuts_defer_to_bound_player_keys() {
        let search_key = raw_key(KeyCode::KeyS, true, false);
        let mut keymap = Keymap::default();
        assert!(!keymap_has_player_input(&keymap, &search_key));

        keymap.bind(
            VirtualAction::system_fast_forward,
            &[InputBinding::Key(KeyCode::KeyS)],
        );
        assert!(!keymap_has_player_input(&keymap, &search_key));

        keymap.bind(VirtualAction::p1_left, &[InputBinding::Key(KeyCode::KeyS)]);
        assert!(keymap_has_player_input(&keymap, &search_key));
    }

    #[test]
    fn music_select_shortcut_test_input_shows_overlay() {
        let mut state = init_placeholder();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyT, true, false)), None);
        assert_stop_then_consume(action);
        assert!(state.test_input_overlay_visible);
    }

    #[test]
    fn pump_center_confirms_select_music_prompts() {
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::PumpSingle;
        state.song_launch_prompt = super::SongLaunchPrompt::OfferOptions;

        let effect = handle_input(
            &mut state,
            &input_event(VirtualAction::p1_center, InputSource::Gamepad, true),
            false,
        );

        assert!(matches!(
            effect,
            ThemeEffect::Batch(effects) if effects.iter().any(|effect| matches!(
                effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                    super::SongLaunchRequest::PlayerOptions
                ))
            ))
        ));
        assert_eq!(
            state.song_launch_prompt,
            super::SongLaunchPrompt::OfferOptions
        );
    }

    #[test]
    fn pump_center_remains_center_in_test_input_overlay() {
        let mut state = init_placeholder();
        state.session.play_style = profile_data::PlayStyle::PumpSingle;
        state.test_input_overlay_visible = true;

        handle_input(
            &mut state,
            &input_event(VirtualAction::p1_center, InputSource::Gamepad, true),
            false,
        );

        assert!(state.test_input_overlay_visible);
    }

    #[test]
    fn music_select_shortcut_practice_requires_selected_song() {
        // No song selected: the Practice shortcut does nothing.
        let mut state = init_placeholder();
        state.entries = Vec::new();
        state.selected_index = 0;
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyP, true, false)), None);
        assert!(!matches!(
            action.effect,
            ThemeEffect::Navigate(super::Screen::Practice)
        ));

        // With a song selected: the Practice shortcut navigates to Practice.
        let mut state = init_placeholder();
        state.entries = vec![super::MusicWheelEntry::Song(test_song("Shortcut Song"))];
        state.selected_index = 0;
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyP, true, false)), None);
        assert!(action.consumed);
        assert!(matches!(
            action.effect,
            ThemeEffect::Navigate(super::Screen::Practice)
        ));
    }

    #[test]
    fn music_select_shortcut_ignored_with_menu_open_or_repeat() {
        // Key repeats are ignored.
        let mut state = init_placeholder();
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, true)), None);
        assert_ignored(action);
        assert!(matches!(
            state.song_search,
            super::select_music_menu::SongSearchState::Hidden
        ));

        // The shortcut is suppressed while the options menu is open.
        let mut state = init_placeholder();
        state.select_music_menu =
            super::select_music_menu::State::Visible(super::select_music_menu::open());
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
        assert!(matches!(
            state.song_search,
            super::select_music_menu::SongSearchState::Hidden
        ));
        assert_ignored(action);

        // The shortcut is suppressed while the exit prompt is showing.
        let mut state = init_placeholder();
        state.exit_prompt = super::ExitPromptState::Active {
            elapsed: 0.0,
            active_choice: 0,
            switch_from: None,
            switch_elapsed: 0.0,
        };
        let action =
            handle_raw_key_event(&mut state, Some(&raw_key(KeyCode::KeyS, true, false)), None);
        assert!(matches!(
            state.song_search,
            super::select_music_menu::SongSearchState::Hidden
        ));
        assert_ignored(action);
    }

    #[test]
    fn song_delete_shortcut_requires_enabled_settled_song() {
        let key = raw_key(KeyCode::Backspace, true, false);
        let mut state = init_placeholder();
        state.entries = vec![super::MusicWheelEntry::Song(test_song("Delete Me"))];

        let disabled = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&key),
            None,
            true,
            false,
            false,
            false,
        );
        assert_ignored(disabled);
        assert!(state.song_delete_prompt.is_none());

        state.policy.allow_song_deletion = true;
        state.wheel_offset_from_selection = 0.25;
        let moving = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&key),
            None,
            true,
            false,
            false,
            false,
        );
        assert_ignored(moving);
        assert!(state.song_delete_prompt.is_none());

        state.wheel_offset_from_selection = 0.0;
        let opened = handle_raw_key_event_with_modifiers(
            &mut state,
            Some(&key),
            None,
            true,
            false,
            false,
            false,
        );
        assert_stop_then_consume(opened);
        assert!(
            state
                .song_delete_prompt
                .as_ref()
                .is_some_and(|prompt| !prompt.yes_selected)
        );
    }

    #[test]
    fn song_delete_prompt_defaults_no_and_requests_selected_song() {
        let mut state = init_placeholder();
        let song = test_song("Delete Me");
        let simfile_path = song.simfile_path.clone();
        state.entries = vec![super::MusicWheelEntry::Song(song)];
        state.policy.allow_song_deletion = true;
        assert!(super::begin_song_delete_prompt(&mut state));

        let start = input_event(VirtualAction::p1_start, InputSource::Keyboard, true);
        assert!(matches!(
            super::handle_song_delete_prompt_input(&mut state, &start),
            ThemeEffect::None
        ));
        assert!(state.song_delete_prompt.is_none());

        assert!(super::begin_song_delete_prompt(&mut state));
        let right = input_event(VirtualAction::p1_right, InputSource::Keyboard, true);
        super::handle_song_delete_prompt_input(&mut state, &right);
        let effect = super::handle_song_delete_prompt_input(&mut state, &start);
        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::DeleteSong { simfile_path: requested }
            )) if requested == simfile_path
        ));
        assert!(
            state
                .song_delete_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.pending)
        );
    }

    #[test]
    fn sync_low_confidence_warning_mentions_confidence_and_threshold() {
        let warning = sync_low_confidence_warning(Some(0.73), 0.80).unwrap();
        assert!(warning.contains("73%"));
        assert!(warning.contains("80%"));
    }

    #[test]
    fn sync_overlay_shows_streamed_heat_while_running() {
        let overlay = test_running_sync_overlay();
        let actors = render_null_or_die_overlay(&overlay);
        let heat_alpha = actors.iter().find_map(|actor| match actor {
            deadlib_present::actors::Actor::Sprite { source, tint, .. }
                if source.texture_key() == Some(super::SYNC_HEAT_TEXTURE_KEY) =>
            {
                Some(tint[3])
            }
            _ => None,
        });

        assert_eq!(heat_alpha, Some(super::SYNC_HEAT_ALPHA));
    }

    #[test]
    fn sync_overlay_accepts_cached_single_chart_result() {
        let mut overlay = test_running_sync_overlay();
        let mut events = vec![crate::SimplyLoveSyncEvent::SongFinished(Ok(
            crate::SimplyLoveSyncSongResult {
                estimate: crate::SimplyLoveSyncResult {
                    bias_ms: -4.0,
                    confidence: 0.93,
                },
                plot: crate::SimplyLoveSyncPlotView {
                    freq_rows: 1,
                    digest_rows: 1,
                    cols: 3,
                    post_rows: 1,
                    freq_domain: vec![0.2, 0.4, 0.6],
                    beat_digest: vec![0.3, 0.5, 0.7],
                    post_kernel: vec![0.4, 0.6, 0.8],
                    convolution: vec![0.1, 0.9, 0.2],
                    times_ms: vec![-1.0, 0.0, 1.0],
                    edge_discard: 0,
                },
                cached: true,
            },
        ))];
        super::apply_song_sync_events(&mut overlay, &mut events);

        assert_eq!(overlay.phase, super::NullOrDieOverlayPhase::Ready);
        assert!(events.is_empty());
        assert!(overlay.result_cached);
        assert_eq!(overlay.final_bias_ms, Some(-4.0));
        assert_eq!(overlay.freq_domain, [0.2, 0.4, 0.6]);
        assert_eq!(overlay.beat_digest, [0.3, 0.5, 0.7]);
        assert_eq!(overlay.post_kernel, [0.4, 0.6, 0.8]);
        assert!(overlay.curve_mesh.is_some());
    }

    #[test]
    fn sync_beat_markers_follow_vertical_origin() {
        assert_eq!(sync_beat_marker_rows(10), [Some(0), Some(4), Some(9)]);

        let bottom_start = sync_beat_row_y(0, 10, 20.0, 100.0, GraphOrigin::Bottom);
        let bottom_middle = sync_beat_row_y(4, 10, 20.0, 100.0, GraphOrigin::Bottom);
        let bottom_end = sync_beat_row_y(9, 10, 20.0, 100.0, GraphOrigin::Bottom);
        assert!(bottom_start > bottom_middle);
        assert!(bottom_middle > bottom_end);

        let top_start = sync_beat_row_y(0, 10, 20.0, 100.0, GraphOrigin::Top);
        let top_middle = sync_beat_row_y(4, 10, 20.0, 100.0, GraphOrigin::Top);
        let top_end = sync_beat_row_y(9, 10, 20.0, 100.0, GraphOrigin::Top);
        assert!(top_start < top_middle);
        assert!(top_middle < top_end);
    }

    #[test]
    fn sync_beat_markers_only_appear_on_vertical_beat_axes() {
        let mut overlay = test_running_sync_overlay();
        assert_eq!(sync_beat_axis_rows(&overlay), Some(2));

        overlay.graph_orientation = GraphOrientation::Horizontal;
        assert_eq!(sync_beat_axis_rows(&overlay), None);

        overlay.graph_orientation = GraphOrientation::Vertical;
        overlay.graph_mode = deadsync_config::theme::SyncGraphMode::Frequency;
        assert_eq!(sync_beat_axis_rows(&overlay), None);

        overlay.graph_mode = deadsync_config::theme::SyncGraphMode::PostKernelFingerprint;
        overlay.kernel_target = crate::SimplyLoveSyncKernelTarget::Accumulator;
        assert_eq!(sync_beat_axis_rows(&overlay), None);
    }

    #[test]
    fn sync_overlay_renders_beat_markers_in_origin_order() {
        let mut overlay = test_running_sync_overlay();
        overlay.total_beats = 10;
        let marker_ys = |overlay: &super::NullOrDieOverlayData| {
            render_null_or_die_overlay(overlay)
                .into_iter()
                .filter_map(|actor| match actor {
                    deadlib_present::actors::Actor::Text { offset, z, .. }
                        if z == super::SYNC_OVERLAY_Z + 8 =>
                    {
                        Some(offset[1])
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        let bottom = marker_ys(&overlay);
        assert_eq!(bottom.len(), 3);
        assert!(bottom[0] > bottom[1] && bottom[1] > bottom[2]);

        overlay.graph_origin = GraphOrigin::Top;
        let top = marker_ys(&overlay);
        assert_eq!(top.len(), 3);
        assert!(top[0] < top[1] && top[1] < top[2]);
    }

    #[test]
    fn horizontal_sync_heat_transposes_graph_axes() {
        let matrix = [0.0, 1.0, 2.0, 3.0];
        let vertical = build_sync_heat_image(
            &matrix,
            2,
            2,
            SyncGraphCols {
                total: 2,
                first: 0,
                end: 2,
            },
            [2.0, 2.0],
            GraphOrientation::Vertical,
            GraphOrigin::Top,
            None,
        )
        .unwrap();
        let horizontal = build_sync_heat_image(
            &matrix,
            2,
            2,
            SyncGraphCols {
                total: 2,
                first: 0,
                end: 2,
            },
            [2.0, 2.0],
            GraphOrientation::Horizontal,
            GraphOrigin::Bottom,
            None,
        )
        .unwrap();
        let horizontal_top = build_sync_heat_image(
            &matrix,
            2,
            2,
            SyncGraphCols {
                total: 2,
                first: 0,
                end: 2,
            },
            [2.0, 2.0],
            GraphOrientation::Horizontal,
            GraphOrigin::Top,
            None,
        )
        .unwrap();

        assert_eq!(horizontal.as_raw(), horizontal_top.as_raw());
        assert_eq!(horizontal.get_pixel(0, 0), vertical.get_pixel(1, 0));
        assert_eq!(horizontal.get_pixel(1, 0), vertical.get_pixel(1, 1));
        assert_eq!(horizontal.get_pixel(0, 1), vertical.get_pixel(0, 0));
        assert_eq!(horizontal.get_pixel(1, 1), vertical.get_pixel(0, 1));
    }

    #[test]
    fn vertical_sync_heat_supports_bottom_and_top_origins() {
        let matrix = [0.0, 1.0];
        let cols = SyncGraphCols {
            total: 1,
            first: 0,
            end: 1,
        };
        let bottom = build_sync_heat_image(
            &matrix,
            2,
            2,
            cols,
            [1.0, 2.0],
            GraphOrientation::Vertical,
            GraphOrigin::Bottom,
            None,
        )
        .unwrap();
        let top = build_sync_heat_image(
            &matrix,
            2,
            2,
            cols,
            [1.0, 2.0],
            GraphOrientation::Vertical,
            GraphOrigin::Top,
            None,
        )
        .unwrap();

        assert_eq!(bottom.get_pixel(0, 1), top.get_pixel(0, 0));
        assert_eq!(bottom.get_pixel(0, 0), top.get_pixel(0, 1));
        assert_ne!(bottom.get_pixel(0, 0), bottom.get_pixel(0, 1));
    }

    #[test]
    fn horizontal_sync_heat_uses_zoomed_columns() {
        let matrix = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
        let full = build_sync_heat_image(
            &matrix,
            1,
            1,
            SyncGraphCols {
                total: 10,
                first: 0,
                end: 10,
            },
            [10.0, 1.0],
            GraphOrientation::Vertical,
            GraphOrigin::Bottom,
            None,
        )
        .unwrap();
        let zoomed = build_sync_heat_image(
            &matrix,
            1,
            1,
            SyncGraphCols {
                total: 10,
                first: 4,
                end: 6,
            },
            [1.0, 2.0],
            GraphOrientation::Horizontal,
            GraphOrigin::Bottom,
            None,
        )
        .unwrap();

        assert_eq!(zoomed.get_pixel(0, 0), full.get_pixel(5, 0));
        assert_eq!(zoomed.get_pixel(0, 1), full.get_pixel(4, 0));
    }

    #[test]
    fn horizontal_sync_bias_axis_runs_bottom_to_top() {
        let times = [-10.0, 10.0];
        assert_eq!(sync_bias_axis_pos(-10.0, &times, 101.0, true), 100.0);
        assert_eq!(sync_bias_axis_pos(0.0, &times, 101.0, true), 50.0);
        assert_eq!(sync_bias_axis_pos(10.0, &times, 101.0, true), 0.0);
    }

    #[test]
    fn horizontal_sync_graph_keeps_wide_layout() {
        let (graph_w, graph_h) = sync_overlay_graph_size();
        assert_eq!(graph_h, 132.0);
        assert!(graph_w > graph_h * 3.0);
    }

    #[test]
    fn horizontal_sync_graph_zooms_to_relevant_time() {
        let times = (-50..50).map(f64::from).collect::<Vec<_>>();
        let cols = sync_graph_cols(
            times.len(),
            &times,
            GraphOrientation::Horizontal,
            Some(-10.0),
        );

        assert_eq!(cols.end - cols.first, 20);
        assert!(cols.first <= 40 && cols.end > 40);
        assert_eq!(
            sync_graph_cols(times.len(), &times, GraphOrientation::Vertical, Some(-10.0),),
            SyncGraphCols {
                total: 100,
                first: 0,
                end: 100,
            }
        );
    }

    #[test]
    fn itg_wheel_style_keeps_other_pack_headers_visible() {
        let entries = build_displayed_entries(
            &test_entries(),
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Itg,
            false,
        );

        assert_eq!(entries.len(), 4);
        assert!(matches!(
            entries[0],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
        ));
        assert!(matches!(
            entries[3],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack B"
        ));
    }

    #[test]
    fn fast_internal_lookups_preserve_select_music_keys() {
        let entries = test_entries();
        let cache = super::FolderStatsCache::new(&entries);
        assert_eq!(cache.pack_by_key.get("Pack A"), Some(&0));
        assert_eq!(cache.pack_by_key.get("Pack B"), Some(&1));
        assert_eq!(cache.pack_by_key.get("Missing"), None);

        let mut state = init_placeholder();
        state.new_pack_names.insert("Pack B".to_string());
        let super::MusicWheelEntry::Song(song) = &entries[1] else {
            panic!("fixture should contain a song after its pack header");
        };
        let song_ptr = Arc::as_ptr(song) as usize;
        state.wheel_song_meta.insert(
            song_ptr,
            music_wheel::wheel_song_meta(song, "dance-single", true, false, SyncPref::Itg),
        );

        assert!(state.new_pack_names.contains("Pack B"));
        let meta = state.wheel_song_meta.get(&song_ptr).unwrap();
        assert!(meta.has_edit);
        assert_eq!(meta.sync_pref, SyncPref::Itg);
    }

    #[test]
    fn sort_switch_shares_cached_entries_and_header_storage() {
        let mut state = init_placeholder();
        state.sort_mode = WheelSortMode::Title;
        state.group_entries = test_entries().into();

        super::apply_wheel_sort(&mut state, WheelSortMode::Group);

        assert!(Arc::ptr_eq(&state.all_entries, &state.group_entries));
        assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
        assert_eq!(song_titles(&state.entries), ["Song A1", "Song A2"]);
        let super::MusicWheelEntry::PackHeader {
            name: cached_name,
            pack_key: Some(cached_key),
            ..
        } = &state.group_entries[0]
        else {
            panic!("group cache should begin with a keyed pack header");
        };
        let super::MusicWheelEntry::PackHeader {
            name: visible_name,
            pack_key: Some(visible_key),
            ..
        } = &state.entries[0]
        else {
            panic!("visible entries should preserve the pack header");
        };
        let expanded = state
            .expanded_pack_name
            .as_ref()
            .expect("sort should open its first pack");
        assert!(Arc::ptr_eq(cached_key, expanded));
        assert!(Arc::ptr_eq(cached_name, visible_name));
        assert!(Arc::ptr_eq(cached_key, visible_key));
    }

    #[test]
    fn visible_wheel_refill_reuses_capacity() {
        let mut all_entries = test_entries();
        let shared_banner: Arc<Path> = Arc::from(PathBuf::from("Pack A/banner.png"));
        let super::MusicWheelEntry::PackHeader { banner_path, .. } = &mut all_entries[0] else {
            panic!("fixture should start with a pack header");
        };
        *banner_path = Some(Arc::clone(&shared_banner));
        let mut visible = Vec::with_capacity(all_entries.len());
        let mut sections = super::WheelSectionIndex::default();
        sections.sync(&all_entries.into());
        let storage = visible.as_ptr();
        let capacity = visible.capacity();
        super::fill_displayed_entries(
            &mut visible,
            &sections,
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Itg,
            false,
        );
        assert_eq!(visible.as_ptr(), storage);
        assert_eq!(visible.capacity(), capacity);

        super::fill_displayed_entries(
            &mut visible,
            &sections,
            None,
            Some("Pack B"),
            SelectMusicWheelStyle::Itg,
            false,
        );
        assert_eq!(visible.as_ptr(), storage);
        assert_eq!(visible.capacity(), capacity);
        let super::MusicWheelEntry::PackHeader {
            banner_path: Some(visible_banner),
            ..
        } = &visible[0]
        else {
            panic!("visible header should preserve its banner");
        };
        assert!(Arc::ptr_eq(&shared_banner, visible_banner));
    }

    #[test]
    fn visible_wheel_index_preserves_random_rows_and_refreshes_for_replacement() {
        use super::{MusicWheelEntry, WheelRandomAction};

        let mut source = test_entries();
        source.insert(2, MusicWheelEntry::Random(WheelRandomAction::Portal));
        let source: Arc<[_]> = source.into();
        let mut sections = super::WheelSectionIndex::default();
        let mut visible = Vec::new();
        sections.sync(&source);
        super::fill_displayed_entries(
            &mut visible,
            &sections,
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Itg,
            false,
        );
        assert_eq!(song_titles(&visible), ["Song A1", "Song A2"]);
        assert!(matches!(
            visible[2],
            MusicWheelEntry::Random(WheelRandomAction::Portal)
        ));

        let replacement: Arc<[_]> = (0..source.len())
            .map(|_| MusicWheelEntry::Song(test_song("Ungrouped")))
            .collect();
        sections.sync(&replacement);
        super::fill_displayed_entries(
            &mut visible,
            &sections,
            None,
            None,
            SelectMusicWheelStyle::Itg,
            false,
        );
        assert_eq!(visible.len(), replacement.len());
        assert!(visible.iter().all(|entry| matches!(entry, MusicWheelEntry::Song(_))));
    }

    #[test]
    fn series_sort_nests_packs_from_pack_metadata() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);

        assert!(matches!(
            entries[0],
            super::MusicWheelEntry::PackHeader {
                ref name,
                song_count: 3,
                pack_key: None,
                parent_series: Some(ref parent),
                ..
            } if name.as_ref() == "ITG Series" && parent.as_ref() == "ITG Series"
        ));
        assert!(matches!(
            entries[1],
            super::MusicWheelEntry::PackHeader {
                ref name,
                pack_key: Some(_),
                parent_series: Some(ref parent),
                ..
            } if name.as_ref() == "Pack A" && parent.as_ref() == "ITG Series"
        ));
        assert!(matches!(
            entries[4],
            super::MusicWheelEntry::PackHeader {
                ref name,
                pack_key: Some(_),
                parent_series: Some(ref parent),
                ..
            } if name.as_ref() == "Pack B" && parent.as_ref() == "ITG Series"
        ));
    }

    #[test]
    fn series_sort_can_use_filesystem_folder_source() {
        let mut packs = [test_pack("Pack A", "Metadata A"), test_pack("Pack B", "")];
        packs[0].folder_series = "Folder Series".to_string();
        packs[1].folder_series = "Folder Series".to_string();

        let entries = super::build_series_grouped_entries_from(
            &test_entries(),
            &packs,
            SelectMusicSeriesSource::Folder,
        );

        assert!(matches!(
            entries.first(),
            Some(super::MusicWheelEntry::PackHeader {
                name,
                song_count: 3,
                pack_key: None,
                ..
            }) if name.as_ref() == "Folder Series"
        ));
        assert!(!entries.iter().any(|entry| {
            matches!(
                entry,
                super::MusicWheelEntry::PackHeader { name, .. }
                    if name.as_ref() == "Metadata A"
            )
        }));
    }

    #[test]
    fn filesystem_series_source_does_not_fall_back_to_pack_ini() {
        let packs = [test_pack("Pack A", "Metadata Series")];

        let entries = super::build_series_grouped_entries_from(
            &test_entries(),
            &packs,
            SelectMusicSeriesSource::Folder,
        );

        assert!(matches!(
            entries.first(),
            Some(super::MusicWheelEntry::PackHeader {
                name,
                pack_key: Some(_),
                parent_series: None,
                ..
            }) if name.as_ref() == "Pack A"
        ));
        assert!(!entries.iter().any(|entry| {
            matches!(
                entry,
                super::MusicWheelEntry::PackHeader { name, .. }
                    if name.as_ref() == "Metadata Series"
            )
        }));
    }

    #[test]
    fn series_parent_preserves_child_pack_palette_indices() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);
        assert!(matches!(
            entries.iter().find(|entry| entry.is_series_header()),
            Some(super::MusicWheelEntry::PackHeader { song_count: 3, .. })
        ));
        assert!(matches!(
            entries.iter().find(|entry| {
                matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack A")
            }),
            Some(super::MusicWheelEntry::PackHeader {
                original_index: 0,
                ..
            })
        ));
        assert!(matches!(
            entries.iter().find(|entry| {
                matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
            }),
            Some(super::MusicWheelEntry::PackHeader {
                original_index: 1,
                ..
            })
        ));
    }

    #[test]
    fn song_group_colors_follow_itgmania_case_sensitive_group_map_order() {
        let packs = [
            test_pack_with_group(
                "East Coast Stamina 10.5 - Lower Raw Output",
                "A Raw Output",
                "East Coast Stamina",
            ),
            test_pack_with_group(
                "East Coast Stamina 10 - Lower",
                "B Lower",
                "East Coast Stamina",
            ),
            test_pack_with_group("East Coast Stamina 10 - Mid", "C Mid", "East Coast Stamina"),
            test_pack_with_group(
                "East Coast Stamina 6.5 - Upper",
                "D Upper",
                "East Coast Stamina",
            ),
            test_pack_with_group("East Coast Stamina 7", "E Seven", "East Coast Stamina"),
            test_pack_with_group("ECS13 - Lower Marathon", "F ECS13", "East Coast Stamina"),
        ];

        assert_eq!(super::song_group_color_indices(&packs), [3, 1, 2, 4, 5, 0]);
    }

    #[test]
    fn series_sort_nests_single_entry_series() {
        let packs = [test_pack("Pack A", ""), test_pack("Pack B", "ITG Series")];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);

        assert_eq!(entries.len(), test_entries().len() + 1);
        assert!(matches!(
            entries.iter().find(|entry| entry.is_series_header()),
            Some(super::MusicWheelEntry::PackHeader {
                name,
                song_count: 1,
                pack_key: None,
                parent_series: Some(parent),
                ..
            }) if name.as_ref() == "ITG Series" && parent.as_ref() == "ITG Series"
        ));
        assert!(matches!(
            entries.iter().find(|entry| {
                matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
            }),
            Some(super::MusicWheelEntry::PackHeader {
                pack_key: Some(_),
                parent_series: Some(parent),
                ..
            }) if parent.as_ref() == "ITG Series"
        ));
    }

    #[test]
    fn series_sort_keeps_untagged_pack_at_top_level() {
        let packs = [test_pack("Pack A", "ITG Series"), test_pack("Pack B", "")];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);
        let pack_b = entries.iter().find(|entry| {
            matches!(entry, super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B")
        });

        assert!(matches!(
            pack_b,
            Some(super::MusicWheelEntry::PackHeader {
                pack_key: Some(_),
                parent_series: None,
                ..
            })
        ));
    }

    #[test]
    fn series_display_opens_parent_then_pack() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);

        let collapsed =
            build_displayed_entries(&entries, None, None, SelectMusicWheelStyle::Itg, false);
        assert_eq!(collapsed.len(), 1);
        assert!(collapsed[0].is_series_header());

        let series_open = build_displayed_entries(
            &entries,
            Some("ITG Series"),
            None,
            SelectMusicWheelStyle::Itg,
            false,
        );
        assert_eq!(series_open.len(), 3);

        let pack_open = build_displayed_entries(
            &entries,
            Some("ITG Series"),
            Some("Pack A"),
            SelectMusicWheelStyle::Iidx,
            false,
        );
        assert_eq!(pack_open.len(), 4);
        assert!(pack_open[0].is_series_header());
        assert!(matches!(
            pack_open[1],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
        ));
        assert!(matches!(pack_open[2], super::MusicWheelEntry::Song(_)));
        assert!(matches!(pack_open[3], super::MusicWheelEntry::Song(_)));
    }

    #[test]
    fn iidx_confirm_child_keeps_parent_series_above_open_pack() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut state = init_placeholder();
        state.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
        state.policy.interaction.hide_inactive_series = true;
        state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
        super::rebuild_displayed_entries(&mut state);

        assert_eq!(state.entries.len(), 1);
        assert!(state.entries[0].is_series_header());
        handle_confirm(&mut state);

        state.selected_index = state
            .entries
            .iter()
            .position(|entry| entry.pack_key() == Some("Pack A"))
            .expect("open series should list its child pack");
        handle_confirm(&mut state);

        assert_eq!(state.expanded_series_name.as_deref(), Some("ITG Series"));
        assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
        assert_eq!(state.entries.len(), 4);
        assert!(state.entries[0].is_series_header());
        assert_eq!(state.entries[1].pack_key(), Some("Pack A"));
        assert!(matches!(state.entries[2], super::MusicWheelEntry::Song(_)));
        assert!(matches!(state.entries[3], super::MusicWheelEntry::Song(_)));
    }

    #[test]
    fn confirm_child_matching_series_name_keeps_child_selected() {
        let packs = [test_pack("Pack A", "Pack A"), test_pack("Pack B", "Pack A")];
        let mut state = init_placeholder();
        state.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
        state.policy.interaction.hide_inactive_series = true;
        state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
        super::rebuild_displayed_entries(&mut state);

        handle_confirm(&mut state);
        state.selected_index = state
            .entries
            .iter()
            .position(|entry| entry.pack_key() == Some("Pack A"))
            .expect("open series should list its same-name child pack");
        handle_confirm(&mut state);

        assert_eq!(state.expanded_series_name.as_deref(), Some("Pack A"));
        assert_eq!(state.expanded_pack_name.as_deref(), Some("Pack A"));
        assert_eq!(
            state.entries[state.selected_index].pack_key(),
            Some("Pack A")
        );
    }

    #[test]
    fn hide_inactive_series_focuses_open_series() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
        entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
        entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));

        for wheel_style in [SelectMusicWheelStyle::Itg, SelectMusicWheelStyle::Iidx] {
            let shown =
                build_displayed_entries(&entries, Some("ITG Series"), None, wheel_style, true);

            assert_eq!(shown.len(), 3);
            assert!(shown[0].is_series_header());
            assert!(shown.iter().all(|entry| {
                !matches!(
                    entry,
                    super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Loose Pack"
                )
            }));
        }
    }

    #[test]
    fn series_back_navigation_closes_one_level() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut state = init_placeholder();
        state.all_entries = super::build_series_grouped_entries(&test_entries(), &packs).into();
        state.expanded_series_name = Some(Arc::from("ITG Series"));
        state.expanded_pack_name = Some(Arc::from("Pack A"));
        super::rebuild_displayed_entries(&mut state);

        super::close_open_section_one_level(&mut state);
        assert_eq!(state.expanded_series_name.as_deref(), Some("ITG Series"));
        assert_eq!(state.expanded_pack_name, None);
        assert!(matches!(
            state.entries.get(state.selected_index),
            Some(super::MusicWheelEntry::PackHeader { name, .. }) if name.as_ref() == "Pack A"
        ));

        super::close_open_section_one_level(&mut state);
        assert_eq!(state.expanded_series_name, None);
        assert!(state.entries[state.selected_index].is_series_header());
    }

    #[test]
    fn iidx_wheel_style_only_shows_active_pack_and_header() {
        let entries = build_displayed_entries(
            &test_entries(),
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Iidx,
            false,
        );

        assert_eq!(entries.len(), 3);
        assert!(matches!(
            entries[0],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
        ));
        assert!(entries.iter().all(|entry| {
            !matches!(
                entry,
                super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Pack B"
            )
        }));
    }

    #[test]
    fn duplicate_pack_display_titles_open_by_group_key() {
        let upper_song = super::test_folder_stats_song(0);
        let lower_song = super::test_folder_stats_song(1);
        let mut upper =
            test_pack_with_group("Stamina RPG 9 - PerfectTaste", "Stamina RPG 9", "SRPG");
        upper.songs.push(upper_song.clone());
        let mut lower = test_pack_with_group("Stamina RPG 9 - Unlocks", "Stamina RPG 9", "SRPG");
        lower.songs.push(lower_song.clone());
        let mut init_view = super::SelectMusicInitView {
            song_packs: vec![upper, lower],
            ..Default::default()
        };
        init_view.policy.interaction.initial_sort = SelectMusicSort::Series;
        init_view.policy.interaction.wheel_style = SelectMusicWheelStyle::Iidx;
        init_view.policy.interaction.hide_inactive_series = true;
        let mut state = super::init(init_view);
        state.expanded_pack_name = None;
        super::rebuild_displayed_entries(&mut state);

        let lower_header = state
            .entries
            .iter()
            .position(|entry| entry.pack_key() == Some("Stamina RPG 9 - Unlocks"))
            .expect("lower duplicate-title pack should be visible");
        state.selected_index = lower_header;
        handle_confirm(&mut state);

        assert_eq!(
            state.expanded_pack_name.as_deref(),
            Some("Stamina RPG 9 - Unlocks")
        );
        assert_eq!(
            state.entries[state.selected_index].pack_key(),
            Some("Stamina RPG 9 - Unlocks")
        );
        assert!(state.entries.iter().any(
            |entry| matches!(entry, super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, &lower_song))
        ));
        assert!(!state.entries.iter().any(
            |entry| matches!(entry, super::MusicWheelEntry::Song(song) if Arc::ptr_eq(song, &upper_song))
        ));
    }

    #[test]
    fn iidx_pack_focus_hides_series_above_loose_pack() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
        entries.push(header(
            "ITGAlex's Compilation",
            2,
            1,
            Some("ITGAlex's Compilation"),
        ));
        entries.push(super::MusicWheelEntry::Song(test_song("ITGAlex Song")));

        for hide_inactive_series in [false, true] {
            let iidx_shown = build_displayed_entries(
                &entries,
                None,
                Some("ITGAlex's Compilation"),
                SelectMusicWheelStyle::Iidx,
                hide_inactive_series,
            );
            assert_eq!(iidx_shown.len(), 2);
            assert!(
                !iidx_shown
                    .iter()
                    .any(super::MusicWheelEntry::is_series_header)
            );
            assert!(matches!(
                iidx_shown[0],
                super::MusicWheelEntry::PackHeader { ref name, .. }
                    if name.as_ref() == "ITGAlex's Compilation"
            ));

            let itg_shown = build_displayed_entries(
                &entries,
                None,
                Some("ITGAlex's Compilation"),
                SelectMusicWheelStyle::Itg,
                hide_inactive_series,
            );
            assert_eq!(itg_shown.len(), 3);
            assert!(
                itg_shown
                    .iter()
                    .any(super::MusicWheelEntry::is_series_header)
            );
        }
    }

    #[test]
    fn itg_series_open_keeps_loose_pack_when_option_off() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut entries = super::build_series_grouped_entries(&test_entries(), &packs);
        entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
        entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));

        let shown = build_displayed_entries(
            &entries,
            Some("ITG Series"),
            None,
            SelectMusicWheelStyle::Itg,
            false,
        );

        assert_eq!(shown.len(), 4);
        assert!(shown.iter().any(|entry| {
            matches!(
                entry,
                super::MusicWheelEntry::PackHeader { name, .. } if name.as_ref() == "Loose Pack"
            )
        }));
        assert!(song_titles(&shown).is_empty());
    }

    #[test]
    fn itg_loose_pack_open_clears_parent_series() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let mut state = init_placeholder();
        state.policy.interaction.wheel_style = SelectMusicWheelStyle::Itg;
        state.policy.interaction.hide_inactive_series = false;
        let mut all_entries = super::build_series_grouped_entries(&test_entries(), &packs);
        all_entries.push(header("Loose Pack", 2, 1, Some("Loose Pack")));
        all_entries.push(super::MusicWheelEntry::Song(test_song("Loose Song")));
        state.all_entries = all_entries.into();
        state.expanded_series_name = Some(Arc::from("ITG Series"));
        super::rebuild_displayed_entries(&mut state);
        state.selected_index = state
            .entries
            .iter()
            .position(|entry| entry.section_key() == Some("Loose Pack"))
            .expect("loose pack should remain visible beside an open Series");

        handle_confirm(&mut state);

        assert_eq!(state.expanded_series_name, None);
        assert_eq!(state.expanded_pack_name.as_deref(), Some("Loose Pack"));
        assert!(
            state
                .entries
                .iter()
                .any(super::MusicWheelEntry::is_series_header)
        );
        assert!(state.entries.iter().all(|entry| {
            !matches!(
                entry,
                super::MusicWheelEntry::PackHeader {
                    pack_key: Some(_),
                    parent_series: Some(_),
                    ..
                }
            )
        }));
        assert_eq!(song_titles(&state.entries), ["Loose Song"]);
    }

    #[test]
    fn itg_pack_focus_stops_hiding_inactive_top_level_entries() {
        let grouped_entries = vec![
            header("Pack A", 0, 1, Some("Pack A")),
            super::MusicWheelEntry::Song(test_song("Song A")),
            header("Pack B", 1, 1, Some("Pack B")),
            super::MusicWheelEntry::Song(test_song("Song B")),
            header("Pack C", 2, 1, Some("Pack C")),
            super::MusicWheelEntry::Song(test_song("Song C")),
            header("Pack D", 3, 1, Some("Pack D")),
            super::MusicWheelEntry::Song(test_song("Song D")),
            header("Loose Pack", 4, 1, Some("Loose Pack")),
            super::MusicWheelEntry::Song(test_song("Loose Song")),
        ];
        let packs = [
            test_pack("Pack A", "Series A"),
            test_pack("Pack B", "Series A"),
            test_pack("Pack C", "Series B"),
            test_pack("Pack D", "Series B"),
            test_pack("Loose Pack", ""),
        ];
        let entries = super::build_series_grouped_entries(&grouped_entries, &packs);

        let shown = build_displayed_entries(
            &entries,
            Some("Series A"),
            Some("Pack A"),
            SelectMusicWheelStyle::Itg,
            true,
        );
        let headers: Vec<_> = shown
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
                super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
            })
            .collect();

        assert!(headers.contains(&"Series A"));
        assert!(headers.contains(&"Series B"));
        assert!(headers.contains(&"Loose Pack"));
        assert!(headers.contains(&"Pack A"));
        assert!(headers.contains(&"Pack B"));
        assert!(!headers.contains(&"Pack C"));
        assert!(!headers.contains(&"Pack D"));
        assert_eq!(song_titles(&shown), ["Song A"]);
    }

    #[test]
    fn iidx_pack_focus_keeps_only_active_parent_when_option_off() {
        let grouped_entries = vec![
            header("Pack A", 0, 1, Some("Pack A")),
            super::MusicWheelEntry::Song(test_song("Song A")),
            header("Pack B", 1, 1, Some("Pack B")),
            super::MusicWheelEntry::Song(test_song("Song B")),
            header("Pack C", 2, 1, Some("Pack C")),
            super::MusicWheelEntry::Song(test_song("Song C")),
            header("Pack D", 3, 1, Some("Pack D")),
            super::MusicWheelEntry::Song(test_song("Song D")),
        ];
        let packs = [
            test_pack("Pack A", "Series A"),
            test_pack("Pack B", "Series A"),
            test_pack("Pack C", "Series B"),
            test_pack("Pack D", "Series B"),
        ];
        let entries = super::build_series_grouped_entries(&grouped_entries, &packs);

        let shown = build_displayed_entries(
            &entries,
            Some("Series A"),
            Some("Pack A"),
            SelectMusicWheelStyle::Iidx,
            false,
        );
        let headers: Vec<_> = shown
            .iter()
            .filter_map(|entry| match entry {
                super::MusicWheelEntry::PackHeader { name, .. } => Some(name.as_ref()),
                super::MusicWheelEntry::Song(_) | super::MusicWheelEntry::Random(_) => None,
            })
            .collect();

        assert_eq!(headers, ["Series A", "Pack A"]);
        assert_eq!(song_titles(&shown), ["Song A"]);
    }

    #[test]
    fn hide_inactive_series_keeps_active_parent_series() {
        let packs = [
            test_pack("Pack A", "ITG Series"),
            test_pack("Pack B", "ITG Series"),
        ];
        let entries = super::build_series_grouped_entries(&test_entries(), &packs);

        let shown = build_displayed_entries(
            &entries,
            Some("ITG Series"),
            Some("Pack A"),
            SelectMusicWheelStyle::Iidx,
            true,
        );

        assert_eq!(shown.len(), 4);
        assert!(shown[0].is_series_header());
        assert!(matches!(
            shown[1],
            super::MusicWheelEntry::PackHeader { ref name, .. } if name.as_ref() == "Pack A"
        ));
        assert!(matches!(shown[2], super::MusicWheelEntry::Song(_)));
        assert!(matches!(shown[3], super::MusicWheelEntry::Song(_)));
    }

    #[test]
    fn fallback_selection_uses_first_song_not_pack_header() {
        let entries = build_displayed_entries(
            &test_entries(),
            None,
            Some("Pack A"),
            SelectMusicWheelStyle::Iidx,
            false,
        );

        assert_eq!(first_song_entry_index(&entries), Some(1));
        assert!(matches!(entries[1], super::MusicWheelEntry::Song(_)));
    }

    #[test]
    fn steps_index_for_side_uses_primary_slot_for_single_p2() {
        assert_eq!(
            steps_index_for_side(
                profile_data::PlayStyle::Single,
                profile_data::PlayerSide::P2,
                3,
                5
            ),
            3
        );
    }

    #[test]
    fn steps_index_for_side_uses_p2_slot_for_versus_p2() {
        assert_eq!(
            steps_index_for_side(
                profile_data::PlayStyle::Versus,
                profile_data::PlayerSide::P2,
                3,
                5
            ),
            5
        );
    }

    #[test]
    fn set_steps_index_for_side_updates_primary_slot_for_single_p2() {
        let mut state = init_placeholder();
        state.selected_steps_index = 1;
        state.preferred_difficulty_index = 1;
        state.p2_selected_steps_index = 3;
        state.p2_preferred_difficulty_index = 3;

        super::set_steps_index_for_side(
            &mut state,
            profile_data::PlayStyle::Single,
            profile_data::PlayerSide::P2,
            4,
        );

        assert_eq!(state.selected_steps_index, 4);
        assert_eq!(state.preferred_difficulty_index, 4);
        assert_eq!(state.p2_selected_steps_index, 3);
        assert_eq!(state.p2_preferred_difficulty_index, 3);
    }

    #[test]
    fn set_steps_index_for_side_updates_p2_slot_for_versus_p2() {
        let mut state = init_placeholder();
        state.selected_steps_index = 1;
        state.preferred_difficulty_index = 1;
        state.p2_selected_steps_index = 3;
        state.p2_preferred_difficulty_index = 3;

        super::set_steps_index_for_side(
            &mut state,
            profile_data::PlayStyle::Versus,
            profile_data::PlayerSide::P2,
            4,
        );

        assert_eq!(state.selected_steps_index, 1);
        assert_eq!(state.preferred_difficulty_index, 1);
        assert_eq!(state.p2_selected_steps_index, 4);
        assert_eq!(state.p2_preferred_difficulty_index, 4);
    }

    fn requests_view(
        status: deadsync_online::requestline::Status,
        ids: &[(&str, &str, &str)],
        generation: u64,
    ) -> crate::views::SelectMusicRequestlineView {
        let entries = ids
            .iter()
            .map(|(id, song_id, title)| deadsync_online::requestline::QueueEntry {
                id: (*id).to_owned(),
                song_id: (*song_id).to_owned(),
                title: (*title).to_owned(),
                name: "Viewer".to_owned(),
                chart: None,
            })
            .collect();
        crate::views::SelectMusicRequestlineView {
            enabled: true,
            side: profile_data::PlayerSide::P1,
            visual: deadsync_config::requestline::RequestlineVisual::Notes,
            status,
            queue: Some(Arc::new(deadsync_online::requestline::QueueSnapshot {
                generation,
                entries,
            })),
            new_requests: false,
        }
    }

    fn linked(open: bool) -> deadsync_online::requestline::Status {
        deadsync_online::requestline::Status::Linked {
            page: "Page".to_owned(),
            requests_open: open,
        }
    }

    fn requests_state() -> super::State {
        let mut state = init_placeholder();
        state.group_entries = vec![
            header("Pack A", 0, 2, Some("Pack A")),
            super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A1", "Alpha")),
            super::MusicWheelEntry::Song(test_song_in_pack("Pack A", "Song A2", "Beta")),
            header("Pack B", 1, 1, Some("Pack B")),
            super::MusicWheelEntry::Song(test_song_in_pack("Pack B", "Song B1", "Gamma")),
        ]
        .into();
        state.all_entries = Arc::clone(&state.group_entries);
        state.sort_mode = WheelSortMode::Group;
        state
    }

    fn wheel_titles(entries: &[super::MusicWheelEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                super::MusicWheelEntry::Song(song) => song.title.clone(),
                super::MusicWheelEntry::PackHeader { name, song_count, .. } => {
                    format!("[{name} {song_count}]")
                }
                super::MusicWheelEntry::Random(_) => "[random]".to_owned(),
            })
            .collect()
    }

    fn requestline_labels(state: &super::State) -> Vec<(String, String)> {
        super::requests::menu_items(state)
            .unwrap_or_default()
            .into_iter()
            .map(|item| (item.top_label.as_str().to_owned(), item.bottom_label.as_str().to_owned()))
            .collect()
    }

    #[test]
    fn requests_view_keeps_queue_order_and_skips_songs_not_in_the_library() {
        let mut state = requests_state();
        super::requests::apply_view(
            &mut state,
            requests_view(
                linked(true),
                &[
                    ("r1", "Pack B/Song B1", "Gamma"),
                    ("r2", "Pack C/Gone", "Gone"),
                    ("r3", "pack a/song a2", "Beta"),
                ],
                1,
            ),
        );
        assert_eq!(
            wheel_titles(&state.requests.entries),
            ["[Requests 2]", "Gamma", "Beta"]
        );
        let labels = requestline_labels(&state);
        assert_eq!(labels.len(), 2);
        assert!(labels[0].0.contains('3'), "the whole queue counts: {labels:?}");
        assert!(labels[0].1.contains("Gamma") && labels[0].1.contains("Viewer"), "{labels:?}");
    }

    #[test]
    fn play_next_shows_the_requests_on_the_first_playable_one() {
        let mut state = requests_state();
        super::requests::apply_view(
            &mut state,
            requests_view(
                linked(true),
                &[("r1", "Pack Z/Missing", "Missing"), ("r2", "Pack A/Song A2", "Beta")],
                1,
            ),
        );
        assert!(super::requests::play_next(&mut state));
        assert!(super::requests::showing(&state));
        assert_eq!(
            super::selected_song_arc(&state).map(|song| song.title.clone()).as_deref(),
            Some("Beta")
        );
    }

    #[test]
    fn play_next_selects_the_requested_chart() {
        let mut state = requests_state();
        let mut song = (*super::test_folder_stats_song(7)).clone();
        song.simfile_path = PathBuf::from("/songs/Pack C/Charted/song.ssc");
        let song = Arc::new(song);
        let mut group = state.group_entries.to_vec();
        group.push(header("Pack C", 2, 1, Some("Pack C")));
        group.push(super::MusicWheelEntry::Song(Arc::clone(&song)));
        state.group_entries = group.into();
        state.all_entries = Arc::clone(&state.group_entries);
        state.preferred_difficulty_index = 4;
        state.selected_steps_index = 4;

        let mut view = requests_view(linked(true), &[("r1", "Pack C/Charted", "Charted")], 1);
        let queue = view.queue.as_mut().map(Arc::make_mut).unwrap();
        queue.entries[0].chart = Some(deadsync_online::requestline::RequestedChart {
            hash: "test-0007-3".to_owned(),
        });
        super::requests::apply_view(&mut state, view);
        assert!(super::requests::play_next(&mut state));
        assert_eq!(state.selected_steps_index, 3, "the requested hard chart");
    }

    #[test]
    fn requests_view_follows_the_queue_and_falls_back_when_it_empties() {
        let mut state = requests_state();
        let two = [("r1", "Pack A/Song A1", "Alpha"), ("r2", "Pack B/Song B1", "Gamma")];
        super::requests::apply_view(&mut state, requests_view(linked(true), &two, 1));
        assert!(super::requests::play_next(&mut state));
        assert_eq!(wheel_titles(&state.all_entries), ["[Requests 2]", "Alpha", "Gamma"]);

        // r1 was played: the wheel drops it in place.
        super::requests::apply_view(&mut state, requests_view(linked(true), &two[1..], 2));
        assert!(super::requests::showing(&state));
        assert_eq!(wheel_titles(&state.all_entries), ["[Requests 1]", "Gamma"]);

        // Nothing left: back to the library on the wheel's usual sort,
        // rather than an empty wheel.
        state.policy.interaction.initial_sort = deadsync_config::theme::SelectMusicSort::Title;
        super::requests::apply_view(&mut state, requests_view(linked(true), &[], 3));
        assert!(!super::requests::showing(&state));
        assert_eq!(state.sort_mode, WheelSortMode::Title);
        assert!(!super::requests::play_next(&mut state), "nothing to play");
    }

    fn selected_title(state: &super::State) -> Option<String> {
        super::selected_song_arc(state).map(|song| song.title.clone())
    }

    fn select_title(state: &mut super::State, title: &str) {
        let song = state
            .entries
            .iter()
            .find_map(|entry| match entry {
                super::MusicWheelEntry::Song(song) if song.title == title => Some(Arc::clone(song)),
                _ => None,
            })
            .unwrap();
        super::focus_song_from_search(state, &song);
    }

    fn menu_actions(state: &super::State) -> Vec<super::select_music_menu::Action> {
        super::requests::menu_items(state)
            .unwrap_or_default()
            .into_iter()
            .map(|item| item.action)
            .filter(|action| *action == super::select_music_menu::Action::CancelRequest)
            .collect()
    }

    #[test]
    fn the_highlighted_request_can_be_cancelled() {
        use super::select_music_menu::Action;
        let mut state = requests_state();
        let (r1, r2, r3) = (
            ("r1", "Pack A/Song A1", "Alpha"),
            ("r2", "Pack B/Song B1", "Gamma"),
            ("r3", "Pack A/Song A2", "Beta"),
        );
        assert!(menu_actions(&state).is_empty(), "nothing highlighted");
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 1));
        assert!(menu_actions(&state).is_empty(), "not on the Requests view");
        assert!(super::requests::play_next(&mut state));
        assert_eq!(
            super::requests::menu_items(&state)
                .unwrap()
                .into_iter()
                .map(|item| item.action)
                .collect::<Vec<_>>(),
            [Action::PlayNextRequest, Action::CancelRequest, Action::ToggleRequests],
            "Cancel sits in the Requestline... category"
        );

        // Cancel takes it off; the wheel lands on the one after it.
        assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r1"));
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r2, r3], 2));
        assert_eq!(wheel_titles(&state.all_entries), ["[Requests 2]", "Gamma", "Beta"]);
        assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

        // Cancelling the last in line lands on the one before it.
        select_title(&mut state, "Beta");
        assert_eq!(menu_actions(&state), [Action::CancelRequest]);
        assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 3));
        assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

        // Cancelling the last one leaves the Requests view.
        assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r2"));
        super::requests::apply_view(&mut state, requests_view(linked(true), &[], 4));
        assert!(!super::requests::showing(&state));

        // Not connected: nothing to offer.
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1], 6));
        assert!(super::requests::play_next(&mut state));
        super::requests::apply_view(
            &mut state,
            requests_view(deadsync_online::requestline::Status::Unreachable, &[r1], 6),
        );
        assert!(menu_actions(&state).is_empty());
    }

    #[test]
    fn requestline_menu_follows_the_connection() {
        let mut state = requests_state();
        assert!(super::requests::menu_items(&state).is_none(), "no view yet");

        let mut off = requests_view(linked(true), &[], 1);
        off.enabled = false;
        super::requests::apply_view(&mut state, off);
        assert!(super::requests::menu_items(&state).is_none(), "turned off");

        super::requests::apply_view(
            &mut state,
            requests_view(deadsync_online::requestline::Status::Unreachable, &[], 2),
        );
        let items = super::requests::menu_items(&state).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action, super::select_music_menu::Action::RequestlineStatus);
        assert_eq!(super::requests::toggled_open(&state), None);

        super::requests::apply_view(&mut state, requests_view(linked(false), &[], 3));
        assert_eq!(super::requests::toggled_open(&state), Some(true));
        let items = super::requests::menu_items(&state).unwrap();
        assert_eq!(
            items.iter().map(|item| item.action.clone()).collect::<Vec<_>>(),
            [
                super::select_music_menu::Action::PlayNextRequest,
                super::select_music_menu::Action::ToggleRequests,
            ]
        );
    }

    #[test]
    fn the_request_chip_shows_while_requests_are_open_and_marks_new_requests() {
        let mut state = requests_state();
        let (r1, r2) = (("r1", "Pack A/Song A1", "Alpha"), ("r2", "Pack B/Song B1", "Gamma"));
        state.session_elapsed = 10.0;

        let unreachable = deadsync_online::requestline::Status::Unreachable;
        super::requests::apply_view(&mut state, requests_view(unreachable, &[r1], 1));
        assert!(super::requests::chip(&state).is_none(), "not linked");

        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1], 1));
        let chip = super::requests::chip(&state).unwrap();
        assert_eq!(chip.count, 1);
        assert_eq!(chip.since_new, None, "a queue already waiting is not new");

        // A request played or cancelled: no morph.
        super::requests::apply_view(&mut state, requests_view(linked(true), &[], 2));
        let chip = super::requests::chip(&state).unwrap();
        assert_eq!(chip.count, 0);
        assert_eq!(chip.since_new, None);

        // Requests closed: no chip at all.
        super::requests::apply_view(&mut state, requests_view(linked(false), &[], 2));
        assert!(super::requests::chip(&state).is_none());

        // A new one: the morph starts.
        let mut fresh = requests_view(linked(true), &[r2], 3);
        fresh.new_requests = true;
        super::requests::apply_view(&mut state, fresh);
        assert_eq!(super::requests::chip(&state).unwrap().since_new, Some(0.0));
        state.session_elapsed = 12.0;

        // The same view again, as on a config change, keeps the morph's clock.
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 3));
        assert_eq!(super::requests::chip(&state).unwrap().since_new, Some(2.0));

        let mut on_p2 = requests_view(linked(true), &[r2], 3);
        on_p2.side = profile_data::PlayerSide::P2;
        super::requests::apply_view(&mut state, on_p2);
        assert_eq!(super::requests::chip(&state).unwrap().side, profile_data::PlayerSide::P2);
    }

    #[test]
    fn a_rebuilt_screen_keeps_the_requests_without_replaying_the_morph() {
        let mut state = requests_state();
        let r1 = ("r1", "Pack A/Song A1", "Alpha");
        state.session_elapsed = 30.0;
        let mut fresh = requests_view(linked(true), &[r1], 1);
        fresh.new_requests = true;
        super::requests::apply_view(&mut state, fresh);
        assert!(super::requests::play_next(&mut state));

        // A library reload builds a new screen from the old one.
        let mut rebuilt = requests_state();
        rebuilt.session_elapsed = 40.0;
        super::requests::carry_over(&mut state, &mut rebuilt);
        assert_eq!(wheel_titles(&rebuilt.requests.entries), ["[Requests 1]", "Alpha"]);
        assert_eq!(super::requests::chip(&rebuilt).unwrap().since_new, Some(10.0));

        // Entering Select Music again: the shell sends the queue it already
        // sent, with nothing new in it.
        let mut entered = requests_state();
        entered.session_elapsed = 50.0;
        super::requests::apply_view(&mut entered, requests_view(linked(true), &[r1], 1));
        assert_eq!(super::requests::chip(&entered).unwrap().since_new, None);
    }

    #[test]
    fn two_requests_for_one_song_stay_apart() {
        use super::select_music_menu::Action;
        let mut state = requests_state();
        let (r1, r2, r3) = (
            ("r1", "Pack A/Song A1", "Alpha"),
            ("r2", "Pack B/Song B1", "Gamma"),
            ("r3", "Pack A/Song A1", "Alpha"),
        );
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 1));
        assert!(super::requests::play_next(&mut state));
        assert_eq!(
            wheel_titles(&state.entries),
            ["[Requests 3]", "Alpha", "Gamma", "Alpha"]
        );

        // The second copy, not the first.
        state.selected_index = 3;
        assert_eq!(menu_actions(&state), [Action::CancelRequest]);
        assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2], 2));
        assert_eq!(selected_title(&state).as_deref(), Some("Gamma"));

        // A request ahead of a copy is played: the wheel stays on that copy.
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2, r3], 3));
        state.selected_index = 3;
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r2, r3], 4));
        assert_eq!(wheel_titles(&state.entries), ["[Requests 2]", "Gamma", "Alpha"]);
        assert_eq!(state.selected_index, 2);
        assert_eq!(super::requests::cancel_highlighted(&mut state).as_deref(), Some("r3"));
    }

    #[test]
    fn requests_view_keeps_the_wheel_when_the_playable_songs_are_unchanged() {
        let mut state = requests_state();
        let (r1, r2) = (("r1", "Pack Z/Missing", "Missing"), ("r2", "Pack A/Song A2", "Beta"));
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r1, r2], 1));
        assert!(super::requests::play_next(&mut state));
        let entries = Arc::clone(&state.all_entries);

        // Only a request this library can't play left.
        super::requests::apply_view(&mut state, requests_view(linked(true), &[r2], 2));
        assert!(Arc::ptr_eq(&entries, &state.all_entries), "the wheel was not rebuilt");
        assert_eq!(
            super::requests::cancel_highlighted(&mut state).as_deref(),
            Some("r2"),
            "the queue position followed"
        );
    }

    #[test]
    fn play_next_picks_the_chart_for_the_requests_profile_side() {
        let mut state = requests_state();
        let mut song = (*super::test_folder_stats_song(7)).clone();
        song.simfile_path = PathBuf::from("/songs/Pack C/Charted/song.ssc");
        let song = Arc::new(song);
        let mut group = state.group_entries.to_vec();
        group.push(header("Pack C", 2, 1, Some("Pack C")));
        group.push(super::MusicWheelEntry::Song(Arc::clone(&song)));
        state.group_entries = group.into();
        state.all_entries = Arc::clone(&state.group_entries);
        state.session.play_style = profile_data::PlayStyle::Versus;
        state.session.player_side = profile_data::PlayerSide::P1;
        state.selected_steps_index = 1;
        state.p2_selected_steps_index = 1;

        let mut view = requests_view(linked(true), &[("r1", "Pack C/Charted", "Charted")], 1);
        view.side = profile_data::PlayerSide::P2;
        let queue = view.queue.as_mut().map(Arc::make_mut).unwrap();
        queue.entries[0].chart = Some(deadsync_online::requestline::RequestedChart {
            hash: "test-0007-3".to_owned(),
        });
        super::requests::apply_view(&mut state, view);
        assert!(super::requests::play_next(&mut state));
        assert_eq!(state.p2_selected_steps_index, 3, "the requests profile's side");
        assert_eq!(state.p2_preferred_difficulty_index, 3);
        assert_eq!(state.selected_steps_index, 1, "the other player keeps theirs");
    }

    #[test]
    fn playlist_parser_supports_sections_and_pack_wildcards() {
        let entries = test_playlist_entries();
        let lookup = build_playlist_song_lookup(&entries, &[PathBuf::from("Songs")]);
        let playlist_entries = build_playlist_entries_from_text(
            "---Warmup\nPack A/*\n---Finale\nPack B/Song B1\n",
            "Night Shift",
            &lookup,
        );

        assert!(matches!(
            playlist_entries[0],
            super::MusicWheelEntry::PackHeader { ref name, song_count: 2, .. } if name.as_ref() == "Warmup"
        ));
        assert!(matches!(
            playlist_entries[1],
            super::MusicWheelEntry::Song(ref song) if song.title == "Alpha"
        ));
        assert!(matches!(
            playlist_entries[2],
            super::MusicWheelEntry::Song(ref song) if song.title == "Beta"
        ));
        assert!(matches!(
            playlist_entries[3],
            super::MusicWheelEntry::PackHeader { ref name, song_count: 1, .. } if name.as_ref() == "Finale"
        ));
        assert!(matches!(
            playlist_entries[4],
            super::MusicWheelEntry::Song(ref song) if song.title == "Gamma"
        ));
    }

    #[test]
    fn playlist_parser_uses_playlist_name_when_no_header_exists() {
        let entries = test_playlist_entries();
        let lookup = build_playlist_song_lookup(&entries, &[PathBuf::from("Songs")]);
        let playlist_entries = build_playlist_entries_from_text(
            "Pack A/Song A2\nPack B/Song B1\n",
            "Night Shift",
            &lookup,
        );

        assert!(matches!(
            playlist_entries[0],
            super::MusicWheelEntry::PackHeader { ref name, song_count: 2, .. } if name.as_ref() == "Night Shift"
        ));
        assert!(matches!(
            playlist_entries[1],
            super::MusicWheelEntry::Song(ref song) if song.title == "Beta"
        ));
        assert!(matches!(
            playlist_entries[2],
            super::MusicWheelEntry::Song(ref song) if song.title == "Gamma"
        ));
    }

}
