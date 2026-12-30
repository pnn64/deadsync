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
    SelectMusicProfileExt, SelectMusicProfileView, SelectMusicRuntimeView,
    SelectMusicScoreboxRequest, SelectMusicSessionExt, SelectMusicSessionView,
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

#[path = "select_music/init.rs"]
mod init;
#[path = "select_music/input.rs"]
mod input;
#[path = "select_music/overlays.rs"]
mod overlays;
#[path = "select_music/pack_sync.rs"]
mod pack_sync;
#[path = "select_music/playlists.rs"]
mod playlists;
#[path = "select_music/render.rs"]
mod render;
#[path = "select_music/requests.rs"]
mod requests;
#[path = "select_music/sync_graph.rs"]
mod sync_graph;
#[path = "select_music/sync_overlay.rs"]
mod sync_overlay;
#[path = "select_music/wheel.rs"]
mod wheel;
#[cfg(test)]
#[path = "select_music/tests.rs"]
mod tests;

#[allow(unused_imports)]
use init::*;
#[allow(unused_imports)]
use input::*;
#[allow(unused_imports)]
use overlays::*;
use playlists::{
    PlaylistCacheEntry, build_playlist_library, build_playlist_song_lookup, lobby_song_path,
};
#[cfg(test)]
use playlists::build_playlist_entries_from_text;
#[allow(unused_imports)]
use render::*;
use sync_graph::{
    SYNC_HEAT_ALPHA, SyncGraphCols, build_sync_heat_image, sync_graph_cols, update_sync_curve_mesh,
};
#[allow(unused_imports)]
use sync_overlay::*;
#[allow(unused_imports)]
use wheel::*;
#[cfg(test)]
#[allow(unused_imports)]
use tests::{test_folder_stats_song, test_media_song};

pub use init::{finish_song_deletion, init, init_placeholder};
pub use input::{
    handle_confirm, handle_input, handle_pad_dir, handle_player_options_mute_hotkey,
    handle_raw_key_event, handle_raw_key_event_with_modifiers, handle_raw_pad_event, update,
};
pub(crate) use overlays::selected_chart_ix_for_sync;
pub use overlays::{
    apply_song_search_result, arena_joined_sides, hard_tech_arena_selection,
    open_late_join_profile_overlay, set_snek_sensor_state, sync_machine_replays,
    sync_reload_events,
};
pub use render::{get_actors, push_actors, push_select_music_overlays};
pub use sync_overlay::apply_sync_analysis_events;
pub(super) use wheel::select_wheel_rows;
#[cfg(feature = "reference-tests")]
pub use wheel::select_preferred_steps;
pub use wheel::{
    MusicWheelRuntimeToken, apply_player_join, apply_profile_preferences, focused_song,
    highlighted_song, is_difficulty_playable, leaderboard_runtime_request,
    music_wheel_runtime_request, music_wheel_runtime_token, scorebox_runtime_request,
    select_music_view, selected_song_choice,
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

pub use deadsync_theme::select_music::SmxPadProfileEvent;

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



pub const fn set_heart_rate_view(state: &mut State, view: heart_rate::HeartRateView) {
    state.heart_rate_view = view;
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

pub(crate) const fn song_search_generation(state: &State) -> u64 {
    state.song_search_generation
}

pub(crate) const fn set_song_search_generation(state: &mut State, generation: u64) {
    state.song_search_generation = generation;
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

