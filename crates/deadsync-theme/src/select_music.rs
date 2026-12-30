//! Read-only data and theme contracts for music and course selection screens.

use crate::color::DifficultyColorScheme;
use crate::profile_picker::ProfilePickerScreenView;
use crate::selection::SelectFlowPlayerView;
use crate::service_screens::PadCommand;
use crate::views::{
    AudioPlaybackView, DensityGraphView, HeartRateView, PadProfileEntry, ScoreboxLocalRecords,
    ScoreboxSideView, SmxAssignmentPadView, SmxAssignmentView,
};
use crate::{ThemeEffect, ThemeTransitions};
use deadsync_chart::{ChartData, SongData, SongPack, SyncPref};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_score::{
    CachedLamp, CachedPlayerLeaderboardData, CachedScore, LeaderboardEntry, MachineReplayEntry,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Format the standard course difficulty + optional meter label for Player Options / stage entry.
#[must_use]
pub fn course_stepchart_label(difficulty_name: &str, meter: Option<u32>) -> String {
    let idx = deadsync_chart::song::standard_difficulty_index(difficulty_name).unwrap_or(2);
    let display = deadsync_chart::STANDARD_DIFFICULTY_NAMES[idx];
    if let Some(meter) = meter {
        format!("{display} {meter}")
    } else {
        display.to_string()
    }
}

/// Session facts for the style badge, independent of the focused wheel item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStyleView {
    pub double: bool,
    pub versus: bool,
    /// Physical primary player: P1 is zero and P2 is one.
    pub primary_side: usize,
}

/// The centered window includes one retained row beyond each visible edge.
pub const SELECT_MUSIC_WHEEL_ROWS: usize = 17;
pub const SELECT_MUSIC_DIFFICULTY_ROWS: usize = 5;
pub const SELECT_COURSE_TRACK_ROWS: usize = 6;
pub const WHEEL_OUTGOING_BANNERS: usize = 4;
pub const MUSIC_WHEEL_SLOT_COUNT: usize = 19;

#[derive(Clone, Copy)]
pub struct WheelBannerFade<'a> {
    pub texture: &'a Arc<str>,
    pub elapsed_seconds: f32,
}

#[derive(Clone, Copy)]
pub struct SelectMusicWheelRow<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub artist: &'a str,
    /// Sections carry a song count. A song has no count.
    pub song_count: Option<usize>,
    pub expanded: bool,
    pub action: Option<SelectMusicWheelAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMusicWheelAction {
    RevealSong,
    PreviewedSong,
}

#[derive(Clone, Copy)]
pub struct SelectMusicSongView<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub artist: &'a str,
    pub display_bpm: &'a str,
    /// Resolved song/chart display BPM before the current music-rate multiplier.
    pub display_bpm_range: Option<(f64, f64)>,
    pub music_length_seconds: f32,
}

#[derive(Clone, Copy)]
pub struct SelectMusicPlayerView<'a> {
    pub joined: bool,
    pub name: &'a str,
    pub chart: Option<&'a ChartData>,
    pub step_index: usize,
    pub local_records: ScoreboxLocalRecords<'a>,
}

#[derive(Clone, Copy)]
pub struct SelectMusicDifficultyRow<'a> {
    pub step_index: usize,
    pub chart: Option<&'a ChartData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMusicPrompt {
    Hidden,
    OfferOptions,
    EnteringOptions,
}

/// Active catalog ordering, including temporary player and collection filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMusicSortView {
    Series,
    Group,
    Title,
    Artist,
    Genre,
    Bpm,
    Length,
    Meter,
    Popularity { side: Option<usize> },
    Recent { side: Option<usize> },
    TopGrades { side: Option<usize> },
    Favorites { side: usize },
    Playlist,
}

pub struct SelectMusicView<'a> {
    pub session_style: SessionStyleView,
    /// The focused row is the center slot. The window wraps with the game wheel.
    pub rows: [Option<SelectMusicWheelRow<'a>>; SELECT_MUSIC_WHEEL_ROWS],
    pub wheel_offset: f32,
    pub wheel_locked: bool,
    pub sort: SelectMusicSortView,
    /// Preview beat or the browsing clock when no preview is active.
    pub selection_beat: f32,
    pub song: Option<SelectMusicSongView<'a>>,
    /// Prepared media for the current item. Each theme draws its own fallback.
    pub banner_texture: Option<&'a Arc<str>>,
    pub players: [SelectMusicPlayerView<'a>; MAX_PLAYERS],
    pub difficulty_rows: [SelectMusicDifficultyRow<'a>; SELECT_MUSIC_DIFFICULTY_ROWS],
    pub stage_number: Option<usize>,
    pub music_rate: f32,
    pub prompt: SelectMusicPrompt,
}

/// Track and meter data prepared for the current course rating.
#[derive(Clone, Copy)]
pub struct SelectCourseTrack<'a> {
    pub number: usize,
    /// Combined title retained for compact single-line layouts.
    pub title: &'a Arc<str>,
    pub banner_title: &'a Arc<str>,
    pub subtitle: &'a Arc<str>,
    pub artist: &'a Arc<str>,
    pub meter: &'a Arc<str>,
    pub difficulty: &'a str,
}

/// Information about the currently highlighted course and rating.
pub struct SelectCourseItem<'a> {
    pub title: &'a str,
    pub author: &'a str,
    pub description: &'a Arc<str>,
    pub songs: &'a str,
    pub bpm: &'a str,
    pub length: &'a str,
    pub rating: Option<&'a str>,
    pub can_change_rating: bool,
    pub rating_focused: bool,
    pub tracks: [Option<SelectCourseTrack<'a>>; SELECT_COURSE_TRACK_ROWS],
    pub machine_record: Option<[&'a str; 2]>,
    pub player_record: Option<[&'a str; 2]>,
}

/// The course browser uses the same circular wheel window as song selection.
pub struct SelectCourseView<'a> {
    pub session_style: SessionStyleView,
    pub rows: [Option<SelectMusicWheelRow<'a>>; SELECT_MUSIC_WHEEL_ROWS],
    pub wheel_offset: f32,
    pub selection_beat: f32,
    pub item: Option<SelectCourseItem<'a>>,
    pub banner_texture: Option<&'a Arc<str>>,
    pub player_names: [Option<&'a str>; MAX_PLAYERS],
    pub music_rate: f32,
    pub prompt: SelectMusicPrompt,
}

/// The player graph to refresh on the music selection screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DensityGraphSlot {
    SelectMusicP1,
    SelectMusicP2,
}

// ---------------------------------------------------------------------------
// Shared Wheel Runtime Views
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicWheelRankSource {
    #[default]
    None,
    Chart,
    Overall,
}

/// One borrowed wheel entry whose runtime data shell should prepare.
#[derive(Clone, Copy, Debug, Default)]
pub enum MusicWheelSlotRuntimeRequest<'a> {
    #[default]
    Empty,
    Pack {
        key: Option<&'a str>,
    },
    Series {
        key: &'a str,
    },
    Song {
        song: &'a Arc<SongData>,
        chart_hashes: [Option<&'a str>; 2],
        golf_pars: [Option<f64>; 2],
        has_edit: bool,
        is_srpg_event: bool,
        is_itl_event: bool,
        unlock_song_dir: Option<&'a str>,
        sync_pref: SyncPref,
    },
}

/// Selected-chart fetch work required before preparing a music wheel view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MusicWheelSideRuntimeRequest<'a> {
    pub chart_hash: Option<&'a str>,
    pub fetch_itl_rank: bool,
    pub fetch_itl_score: bool,
    pub fetch_srpg_score: bool,
}

/// Borrowed pre-compose request emitted by a concrete music or course wheel.
#[derive(Clone, Copy, Debug, Default)]
pub struct MusicWheelRuntimeRequest<'a, Mode, ScoreType> {
    pub read_scores: bool,
    pub rank_source: MusicWheelRankSource,
    pub score_mode: Mode,
    pub score_type: ScoreType,
    pub show_failed_scores: bool,
    pub sides: [MusicWheelSideRuntimeRequest<'a>; 2],
    pub slots: [MusicWheelSlotRuntimeRequest<'a>; MUSIC_WHEEL_SLOT_COUNT],
}

/// Resolved wheel percentage; fail status belongs to this exact score/metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicWheelScoreView<ScoreType> {
    pub hundredths: u32,
    pub score_type: ScoreType,
    pub failed: bool,
    pub itl_points: Option<u32>,
}

/// Shell-prepared runtime presentation data for one player side in one slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicWheelSideRuntimeView<ScoreType> {
    pub score: Option<CachedScore>,
    pub lamp: Option<CachedLamp>,
    pub itl_rank: Option<u32>,
    pub srpg_pass_rate_hundredths: Option<u32>,
    pub percentage: Option<MusicWheelScoreView<ScoreType>>,
    pub favorite: bool,
    pub locked: bool,
}

impl<ScoreType> Default for MusicWheelSideRuntimeView<ScoreType> {
    fn default() -> Self {
        Self {
            score: None,
            lamp: None,
            itl_rank: None,
            srpg_pass_rate_hundredths: None,
            percentage: None,
            favorite: false,
            locked: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicWheelSlotRuntimeView<ScoreType> {
    pub golf_pars: [Option<f64>; 2],
    pub sides: [MusicWheelSideRuntimeView<ScoreType>; 2],
    pub has_edit: bool,
    pub is_srpg_event: bool,
    pub sync_pref: SyncPref,
}

impl<ScoreType> Default for MusicWheelSlotRuntimeView<ScoreType> {
    fn default() -> Self {
        Self {
            sides: Default::default(),
            golf_pars: [None; 2],
            has_edit: false,
            is_srpg_event: false,
            sync_pref: SyncPref::Default,
        }
    }
}

/// Fixed-size shell-prepared snapshot consumed by shared wheel composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicWheelRuntimeView<Style, ScoreType> {
    pub joined: [bool; 2],
    pub play_style: Style,
    pub translated_titles: bool,
    pub song_bg_dimmed: bool,
    pub section_bg_dimmed: bool,
    pub slots: [MusicWheelSlotRuntimeView<ScoreType>; MUSIC_WHEEL_SLOT_COUNT],
}

impl<Style: Default, ScoreType: Copy> Default for MusicWheelRuntimeView<Style, ScoreType> {
    fn default() -> Self {
        Self {
            joined: [false; 2],
            play_style: Style::default(),
            translated_titles: false,
            song_bg_dimmed: false,
            section_bg_dimmed: false,
            slots: [MusicWheelSlotRuntimeView::default(); MUSIC_WHEEL_SLOT_COUNT],
        }
    }
}

// ---------------------------------------------------------------------------
// Select Course Views & Contract
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectCourseRuntimeToken {
    pub content_generation: u64,
    pub selected_index: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectCourseScoreRequest<'a> {
    pub course_hash: Option<&'a str>,
}

/// Shell-prepared local record data used by the Select Course score pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectCourseScoreView {
    pub mode_show_ex_score: bool,
    pub pane_show_ex_score: bool,
    pub player_initials: String,
    pub player_score_percent: Option<f64>,
    pub machine_initials: Option<String>,
    pub machine_score_percent: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectCourseRuntimeView<Style, ScoreType> {
    pub players: Option<[SelectFlowPlayerView; 2]>,
    pub music_wheel: Option<MusicWheelRuntimeView<Style, ScoreType>>,
    pub score: Option<SelectCourseScoreView>,
}

impl<Style, ScoreType> Default for SelectCourseRuntimeView<Style, ScoreType> {
    fn default() -> Self {
        Self {
            players: None,
            music_wheel: None,
            score: None,
        }
    }
}

/// Shell-owned policy used by Select Course input and presentation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectCoursePolicyView {
    pub show_random_courses: bool,
    pub show_most_played_courses: bool,
    pub music_wheel_switch_speed: u8,
    pub global_offset_seconds: f32,
    pub dedicated_three_key_nav: bool,
    pub difficulty_color_scheme: DifficultyColorScheme,
}

impl Default for SelectCoursePolicyView {
    fn default() -> Self {
        Self {
            show_random_courses: true,
            show_most_played_courses: true,
            music_wheel_switch_speed: 15,
            global_offset_seconds: 0.0,
            dedicated_three_key_nav: false,
            difficulty_color_scheme: DifficultyColorScheme::SimplyLove,
        }
    }
}

/// Session and machine context consumed by Select Course's pure screen logic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectCourseContextView<Style, Side> {
    pub policy: SelectCoursePolicyView,
    pub play_style: Style,
    pub player_side: Side,
    pub joined: [bool; 2],
    pub music_rate: f32,
}

impl<Style: Default, Side: Default> Default for SelectCourseContextView<Style, Side> {
    fn default() -> Self {
        Self {
            policy: SelectCoursePolicyView::default(),
            play_style: Style::default(),
            player_side: Side::default(),
            joined: [true, false],
            music_rate: 1.0,
        }
    }
}

/// Presentation inputs applied to the resolved course catalog.
#[derive(Clone, Debug, Default)]
pub struct SelectCoursePresentationInitView<Style, Side> {
    pub translated_titles: bool,
    pub last_course_path: Option<PathBuf>,
    pub last_course_difficulty: Option<String>,
    pub context: SelectCourseContextView<Style, Side>,
}

/// Concrete-theme contract for the Select Course screen.
pub trait ThemeSelectCourse: ThemeTransitions {
    type SelectCourseState;
    type SelectCourseVisualPolicy: Copy;
    type SelectCourseInput;
    type SelectCourseAssets: ?Sized;
    type SelectCourseStyle: Copy;
    type SelectCourseSide: Copy;
    type SelectCourseWheelMode: Copy;
    type SelectCourseScoreType: Copy;
    type SelectCourseCatalog;
    type SelectCourseStart;
    type SelectCourseLaunchPrompt;

    fn init_select_course_prepared(
        catalog: Self::SelectCourseCatalog,
        init_view: SelectCoursePresentationInitView<Self::SelectCourseStyle, Self::SelectCourseSide>,
    ) -> Self::SelectCourseState;
    fn select_course_color_index(state: &Self::SelectCourseState) -> i32;
    fn set_select_course_color_index(state: &mut Self::SelectCourseState, color_index: i32);
    fn set_select_course_banner_key(
        state: &mut Self::SelectCourseState,
        loaded: Option<Arc<str>>,
        had_path: bool,
    );
    fn select_course_has_selected(state: &Self::SelectCourseState) -> bool;
    fn select_course_start(state: &Self::SelectCourseState) -> Option<Self::SelectCourseStart>;
    fn select_course_allows_late_join(state: &Self::SelectCourseState) -> bool;
    fn select_course_banner_path(state: &Self::SelectCourseState) -> Option<PathBuf>;
    fn select_course_video_banner_path(state: &Self::SelectCourseState) -> Option<&Path>;
    fn select_course_runtime_token(state: &Self::SelectCourseState) -> SelectCourseRuntimeToken;
    fn select_course_wheel_request(
        state: &Self::SelectCourseState,
    ) -> MusicWheelRuntimeRequest<'_, Self::SelectCourseWheelMode, Self::SelectCourseScoreType>;
    fn select_course_score_request(state: &Self::SelectCourseState) -> SelectCourseScoreRequest<'_>;
    fn sync_select_course_context(
        state: &mut Self::SelectCourseState,
        context: SelectCourseContextView<Self::SelectCourseStyle, Self::SelectCourseSide>,
    );
    fn sync_select_course_runtime(
        state: &mut Self::SelectCourseState,
        view: SelectCourseRuntimeView<Self::SelectCourseStyle, Self::SelectCourseScoreType>,
    );
    fn sync_select_course_session_elapsed(state: &mut Self::SelectCourseState, elapsed: f32);
    fn sync_select_course_launch_prompt(
        state: &mut Self::SelectCourseState,
        prompt: Self::SelectCourseLaunchPrompt,
    );
    fn trigger_select_course_immediate_refresh(state: &mut Self::SelectCourseState);
    fn restore_select_course_selection(
        state: &mut Self::SelectCourseState,
        course_path: &Path,
        difficulty_name: Option<&str>,
    );
    fn update_select_course(
        state: &mut Self::SelectCourseState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_select_course_input(
        state: &mut Self::SelectCourseState,
        event: &Self::SelectCourseInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn select_course_view<'a>(
        state: &'a Self::SelectCourseState,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectCourseView<'a>;
    fn push_select_course_exit_prompt(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectCourseState,
        visual_policy: Self::SelectCourseVisualPolicy,
    );
    fn push_select_course_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectCourseState,
        assets: &Self::SelectCourseAssets,
        visual_policy: Self::SelectCourseVisualPolicy,
    );
}

// ---------------------------------------------------------------------------
// Select Music Views & Contract
// ---------------------------------------------------------------------------

/// Selected player-slot charts whose scorebox data shell should prepare.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicScoreboxRequest<'a> {
    pub chart_hashes: [Option<&'a str>; 2],
    pub leaderboards_allowed: bool,
    pub max_entries: usize,
}

/// On-demand chart selection whose full leaderboard overlay shell should prepare.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicLeaderboardRequest<'a> {
    pub chart_hashes: [Option<&'a str>; 2],
    pub max_entries: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SelectMusicLeaderboardSideView {
    pub chart_hash: Option<String>,
    pub machine_entries: Vec<LeaderboardEntry>,
    pub leaderboards: Option<CachedPlayerLeaderboardData>,
}

#[derive(Clone, Debug, Default)]
pub struct SelectMusicLeaderboardView {
    pub sides: [SelectMusicLeaderboardSideView; 2],
}

/// Live session routing used throughout Select Music.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectMusicSessionView<Style, Side> {
    pub play_style: Style,
    pub player_side: Side,
    pub joined: [bool; 2],
    pub guest: [bool; 2],
    pub music_rate: f32,
}

impl<Style: Default, Side: Default> Default for SelectMusicSessionView<Style, Side> {
    fn default() -> Self {
        Self {
            play_style: Style::default(),
            player_side: Side::default(),
            joined: [true, false],
            guest: [true, true],
            music_rate: 1.0,
        }
    }
}

/// Shell-prepared profile identity and pad routing used by Select Music.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicProfileView {
    pub display_names: [Arc<str>; 2],
    pub avatar_texture_keys: [Option<Arc<str>>; 2],
    pub local_profile_ids: [Option<Arc<str>>; 2],
}

/// One shell-prepared saved pad config shown in Select Music's quick menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicPadProfileView {
    pub name: String,
    pub is_default: bool,
}

/// Last selection persisted by the active machine profile and prepared at entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectMusicLastPlayedView {
    pub song_music_path: Option<String>,
    pub chart_hash: Option<String>,
    pub difficulty_index: usize,
}

impl Default for SelectMusicLastPlayedView {
    fn default() -> Self {
        Self {
            song_music_path: None,
            chart_hash: None,
            difficulty_index: 2,
        }
    }
}

/// One shell-prepared unlock download row rendered by Select Music.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectMusicDownloadView {
    pub name: String,
    pub current_bytes: u64,
    pub total_bytes: u64,
    pub complete: bool,
    pub error_message: Option<String>,
}

/// One playlist file loaded by the shell for the playlist wheel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectMusicPlaylistView {
    pub id: String,
    pub owner: Option<String>,
    pub name: String,
    pub text: String,
}

/// Shell-prepared play history for one Select Music player side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectMusicHistorySideView {
    pub available: bool,
    pub played_chart_counts: Vec<(String, u32)>,
    pub recent_chart_hashes: Vec<String>,
    pub cached_scores: Vec<(String, CachedScore)>,
}

/// Cache-derived play history used by popularity and recent sorts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectMusicHistoryView {
    pub machine_played_chart_counts: Vec<(String, u32)>,
    pub machine_recent_chart_hashes: Vec<String>,
    pub sides: [SelectMusicHistorySideView; 2],
}

/// Requestline view pushed into Select Music when enabled or updated.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectMusicRequestlineView<Side, Visual, Status, Queue> {
    pub enabled: bool,
    pub side: Side,
    pub visual: Visual,
    pub status: Status,
    pub queue: Option<Arc<Queue>>,
    pub new_requests: bool,
}

/// SMX pad profile event emitted back into Select Music after hardware execution.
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

/// Lossless key for detecting wheel-source changes between frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicWheelRuntimeToken<Style> {
    pub content_generation: u64,
    pub selected_index: usize,
    pub preferred_difficulty: [usize; 2],
    pub cached_chart_ix: [Option<usize>; 2],
    pub chart_cache_matches: bool,
    pub play_style: Style,
    pub fetch_allowed: bool,
    pub wheel_policy_bits: u64,
    pub show_golf_pars: bool,
}

/// Runtime-independent Select Music initialization bundle supplied by the shell.
#[derive(Clone, Debug)]
pub struct SelectMusicInitHostView<Style, Side, Picker, Favorites, KnownPacks> {
    pub songs_root: PathBuf,
    pub song_scan_roots: Vec<PathBuf>,
    pub courses_root: PathBuf,
    pub song_packs: Vec<SongPack>,
    pub playlists: Vec<SelectMusicPlaylistView>,
    pub history: SelectMusicHistoryView,
    pub show_random_entries: bool,
    pub session: SelectMusicSessionView<Style, Side>,
    pub profiles: SelectMusicProfileView,
    pub profile_picker: Picker,
    pub last_played: SelectMusicLastPlayedView,
    pub favorites: Favorites,
    pub known_packs: KnownPacks,
}

/// Runtime-independent per-frame Select Music update bundle supplied by the shell.
#[derive(Clone, Debug)]
pub struct SelectMusicRuntimeHostView<
    Style,
    Side,
    ScoreType,
    Favorites,
    Lobby,
    Shop,
    ReqVisual,
    ReqStatus,
    ReqQueue,
    Settings,
> {
    pub session: Option<SelectMusicSessionView<Style, Side>>,
    pub profiles: Option<SelectMusicProfileView>,
    pub favorites: Option<Favorites>,
    pub pad_profiles: Option<[Vec<SelectMusicPadProfileView>; 2]>,
    pub audio_playback: AudioPlaybackView,
    pub lobby: Option<Lobby>,
    pub downloads: Option<Vec<SelectMusicDownloadView>>,
    pub srpg_shop: Option<Arc<Shop>>,
    pub requestline: Option<SelectMusicRequestlineView<Side, ReqVisual, ReqStatus, ReqQueue>>,
    pub settings: Option<Settings>,
    pub music_wheel: Option<MusicWheelRuntimeView<Style, ScoreType>>,
    pub scoreboxes: Option<[ScoreboxSideView; 2]>,
    pub leaderboard: Option<SelectMusicLeaderboardView>,
    pub unlock_downloads_available: Option<bool>,
    pub ready_song_reload_dirs: Option<Vec<PathBuf>>,
}

impl<Style, Side, ScoreType, Favorites, Lobby, Shop, ReqVisual, ReqStatus, ReqQueue, Settings>
    Default
    for SelectMusicRuntimeHostView<
        Style,
        Side,
        ScoreType,
        Favorites,
        Lobby,
        Shop,
        ReqVisual,
        ReqStatus,
        ReqQueue,
        Settings,
    >
{
    fn default() -> Self {
        Self {
            session: None,
            profiles: None,
            favorites: None,
            pad_profiles: None,
            audio_playback: AudioPlaybackView::default(),
            lobby: None,
            downloads: None,
            srpg_shop: None,
            requestline: None,
            settings: None,
            music_wheel: None,
            scoreboxes: None,
            leaderboard: None,
            unlock_downloads_available: None,
            ready_song_reload_dirs: None,
        }
    }
}

/// Concrete-theme contract for the Select Music screen.
pub trait ThemeSelectMusic: ThemeTransitions {
    type SelectMusicState;
    type SelectMusicVisualPolicy: Copy;
    type SelectMusicInput;
    type SelectMusicRawKey;
    type SelectMusicRawPad;
    type SelectMusicAssets: ?Sized;
    type SelectMusicStyle: Copy;
    type SelectMusicSide: Copy;
    type SelectMusicWheelMode: Copy;
    type SelectMusicScoreType: Copy;
    type SelectMusicInit;
    type SelectMusicRuntime;
    type SelectMusicProfilePicker;
    type SelectMusicSongSelection;
    type SelectMusicLaunchPrompt;
    type SelectMusicReloadEvent;
    type SelectMusicSearchResult;
    type SelectMusicSyncOwner;
    type SelectMusicSyncEvent;
    type SelectMusicPadView;
    type SelectMusicPadDeviceId: Copy;
    type SelectMusicPadHostAction: Copy;
    type SelectMusicPadIntent;
    type SelectMusicAppliedPadConfig: PartialEq;

    fn init_select_music_placeholder() -> Self::SelectMusicState;
    fn init_select_music(init_view: Self::SelectMusicInit) -> Self::SelectMusicState;

    fn select_music_color_index(state: &Self::SelectMusicState) -> i32;
    fn set_select_music_color_index(state: &mut Self::SelectMusicState, color_index: i32);
    fn select_music_step_slots(state: &Self::SelectMusicState) -> [(usize, usize); 2];
    fn set_select_music_step_slot(
        state: &mut Self::SelectMusicState,
        slot: usize,
        steps_index: usize,
        preferred_difficulty: usize,
    );
    fn set_select_music_banner_key(
        state: &mut Self::SelectMusicState,
        loaded: Option<Arc<str>>,
        had_path: bool,
    );
    fn set_select_music_cdtitle_key(state: &mut Self::SelectMusicState, key: Option<Arc<str>>);
    fn select_music_banner_path(state: &Self::SelectMusicState) -> Option<PathBuf>;
    fn select_music_video_banner_path(state: &Self::SelectMusicState) -> Option<&Path>;
    fn select_music_song_search_generation(state: &Self::SelectMusicState) -> u64;
    fn set_select_music_song_search_generation(
        state: &mut Self::SelectMusicState,
        generation: u64,
    );

    fn select_music_selection_anim_beat(state: &Self::SelectMusicState) -> f32;
    fn select_music_elapsed_times(state: &Self::SelectMusicState) -> (f32, f32);
    fn sync_select_music_elapsed(
        state: &mut Self::SelectMusicState,
        session_elapsed: f32,
        gameplay_elapsed: f32,
    );
    fn sync_select_music_premium_free_countdown(
        state: &mut Self::SelectMusicState,
        seconds_left: Option<u32>,
    );
    fn select_music_has_selectable_songs(state: &Self::SelectMusicState) -> bool;
    fn select_music_allows_late_join(state: &Self::SelectMusicState) -> bool;
    fn select_music_focused_song(state: &Self::SelectMusicState) -> Option<&Arc<SongData>>;
    fn select_music_highlighted_song(state: &Self::SelectMusicState) -> Option<Arc<SongData>>;
    fn select_music_selected_song_choice(
        state: &Self::SelectMusicState,
    ) -> Option<Self::SelectMusicSongSelection>;

    fn select_music_downloads_overlay_visible(state: &Self::SelectMusicState) -> bool;
    fn select_music_srpg_shop_overlay_visible(state: &Self::SelectMusicState) -> bool;
    fn select_music_local_profile_ids(state: &Self::SelectMusicState) -> &[Option<Arc<str>>; 2];
    fn select_music_pad_profile_menu_visible(state: &Self::SelectMusicState) -> bool;
    fn select_music_pad_profile_rows(
        state: &Self::SelectMusicState,
        pad: usize,
    ) -> &[SelectMusicPadProfileView];
    fn select_music_smx_pads(state: &Self::SelectMusicState) -> &[SmxAssignmentPadView; 2];
    fn select_music_test_input_overlay_visible(state: &Self::SelectMusicState) -> bool;

    fn select_music_wheel_token(
        state: &Self::SelectMusicState,
    ) -> MusicWheelRuntimeToken<Self::SelectMusicStyle>;
    fn select_music_scorebox_request(
        state: &Self::SelectMusicState,
    ) -> SelectMusicScoreboxRequest<'_>;
    fn select_music_leaderboard_request(
        state: &Self::SelectMusicState,
    ) -> Option<SelectMusicLeaderboardRequest<'_>>;
    fn select_music_wheel_request(
        state: &Self::SelectMusicState,
    ) -> MusicWheelRuntimeRequest<'_, Self::SelectMusicWheelMode, Self::SelectMusicScoreType>;

    fn sync_select_music_runtime(
        state: &mut Self::SelectMusicState,
        view: Self::SelectMusicRuntime,
    );
    fn sync_select_music_profile_picker(
        state: &mut Self::SelectMusicState,
        view: Self::SelectMusicProfilePicker,
    );
    fn set_select_music_density_graph(
        state: &mut Self::SelectMusicState,
        slot: DensityGraphSlot,
        chart_opt: Option<DensityGraphView>,
    );
    fn set_select_music_heart_rate(state: &mut Self::SelectMusicState, view: HeartRateView);
    fn set_select_music_snek_sensors(
        state: &mut Self::SelectMusicState,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    );

    fn apply_select_music_profile_preferences(
        state: &mut Self::SelectMusicState,
        preferred_difficulties: [Option<usize>; 2],
    );
    fn apply_select_music_player_join(
        state: &mut Self::SelectMusicState,
        session: SelectMusicSessionView<Self::SelectMusicStyle, Self::SelectMusicSide>,
        join_side: Self::SelectMusicSide,
        preferred_difficulties: [usize; 2],
    );
    fn open_select_music_late_join_profile_overlay(
        state: &mut Self::SelectMusicState,
        joining_side: Self::SelectMusicSide,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );

    fn sync_select_music_reload_events(
        state: &mut Self::SelectMusicState,
        events: Vec<Self::SelectMusicReloadEvent>,
    );
    fn refresh_select_music_from_song_packs(
        state: &mut Self::SelectMusicState,
        song_packs: Vec<SongPack>,
    );
    fn finish_select_music_song_deletion(
        state: &mut Self::SelectMusicState,
        result: Result<Vec<SongPack>, String>,
    );
    fn apply_select_music_song_search_result(
        state: &mut Self::SelectMusicState,
        result: Self::SelectMusicSearchResult,
    );
    fn apply_select_music_sync_analysis_events(
        state: &mut Self::SelectMusicState,
        owner: Self::SelectMusicSyncOwner,
        events: &mut Vec<Self::SelectMusicSyncEvent>,
    );
    fn sync_select_music_machine_replays(
        state: &mut Self::SelectMusicState,
        entries: Vec<MachineReplayEntry>,
    );
    fn trigger_select_music_immediate_refresh(state: &mut Self::SelectMusicState);
    fn release_select_music_chance_lock(state: &mut Self::SelectMusicState);
    fn reset_select_music_preview_after_gameplay(
        state: &mut Self::SelectMusicState,
        history: SelectMusicHistoryView,
    );
    fn prime_select_music_displayed_chart_data(state: &mut Self::SelectMusicState);
    fn sync_select_music_launch_prompt(
        state: &mut Self::SelectMusicState,
        prompt: Self::SelectMusicLaunchPrompt,
    );
    fn stop_select_music_launch_preview(
        state: &mut Self::SelectMusicState,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );

    // --- Hard Tech Arena bridge ---
    fn select_music_arena_joined_sides(state: &Self::SelectMusicState) -> [bool; 2];
    fn select_music_hard_tech_arena_selection(
        state: &Self::SelectMusicState,
        cmod: [bool; 2],
    ) -> Option<(bool, [Option<u32>; 2])>;
    fn set_select_music_hard_tech_arena_enabled(state: &mut Self::SelectMusicState, enabled: bool);
    fn take_select_music_hard_tech_arena_requested(state: &mut Self::SelectMusicState) -> bool;

    // --- Embedded Pad Config / SMX overlay bridge ---
    fn select_music_pad_config_visible(state: &Self::SelectMusicState) -> bool;
    fn set_select_music_pad_config_fsr_enabled(state: &mut Self::SelectMusicState, enabled: bool);
    fn take_select_music_pad_config_pads(
        state: &mut Self::SelectMusicState,
    ) -> Vec<Self::SelectMusicPadView>;
    fn set_select_music_pad_config_pads(
        state: &mut Self::SelectMusicState,
        pads: Vec<Self::SelectMusicPadView>,
    );
    fn take_select_music_pad_config_commands(
        state: &mut Self::SelectMusicState,
    ) -> Vec<PadCommand<Self::SelectMusicPadDeviceId, Self::SelectMusicPadHostAction>>;
    fn select_music_pad_config_selected_device(
        state: &Self::SelectMusicState,
    ) -> Option<Self::SelectMusicPadDeviceId>;
    fn set_select_music_pad_config_managed_active(
        state: &mut Self::SelectMusicState,
        active: bool,
    );
    fn set_select_music_pad_config_save_available(
        state: &mut Self::SelectMusicState,
        available: bool,
    );
    fn set_select_music_pad_config_profiles(
        state: &mut Self::SelectMusicState,
        profiles: Vec<PadProfileEntry>,
    );
    fn take_select_music_pad_config_intents(
        state: &mut Self::SelectMusicState,
    ) -> Vec<Self::SelectMusicPadIntent>;
    fn select_music_smx_applied(
        state: &Self::SelectMusicState,
    ) -> &[Option<Self::SelectMusicAppliedPadConfig>; 2];
    fn set_select_music_smx_applied(
        state: &mut Self::SelectMusicState,
        applied: [Option<Self::SelectMusicAppliedPadConfig>; 2],
    );
    fn push_select_music_smx_pad_profile_event(
        state: &mut Self::SelectMusicState,
        event: SmxPadProfileEvent,
    );

    // --- Input, update, rendering ---
    fn update_select_music(
        state: &mut Self::SelectMusicState,
        delta_time: f32,
        smx: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_select_music_input(
        state: &mut Self::SelectMusicState,
        event: &Self::SelectMusicInput,
        fine: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_select_music_raw_key(
        state: &mut Self::SelectMusicState,
        key: Option<&Self::SelectMusicRawKey>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool;
    fn handle_select_music_player_options_mute_hotkey(
        state: &mut Self::SelectMusicState,
        key: &Self::SelectMusicRawKey,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool;
    fn handle_select_music_raw_pad(
        state: &mut Self::SelectMusicState,
        event: &Self::SelectMusicRawPad,
    );
    fn select_music_view<'a>(
        state: &'a Self::SelectMusicState,
        stage_number: usize,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectMusicView<'a>;
    fn push_select_music_overlays(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectMusicState,
        assets: &Self::SelectMusicAssets,
        visual_policy: Self::SelectMusicVisualPolicy,
        show_launch_prompt: bool,
        profile_picker_renderer: Option<
            fn(&mut Vec<Self::Actor>, ProfilePickerScreenView<'_>, bool),
        >,
    );
    fn push_select_music_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectMusicState,
        assets: &Self::SelectMusicAssets,
        stage_number: usize,
        visual_policy: Self::SelectMusicVisualPolicy,
    );
}
