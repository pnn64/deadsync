mod catalog;
mod input;
mod render;
#[cfg(test)]
mod course_plan_tests;
#[cfg(test)]
mod tests;

pub use catalog::{
    course_catalog, course_stepchart_label, course_title, has_selected_course, init,
    init_prepared, reroll_selected_endless_cycle, reroll_selected_endless_plan,
    restore_selection_for_course, selected_course_choice, selected_course_cycle,
    selected_course_plan, selected_course_start, selected_course_start_with_cycles,
    sync_session_elapsed,
};
pub use input::{
    allows_late_join, handle_confirm, handle_input, in_transition, out_transition,
    sync_stage_launch_prompt, trigger_immediate_refresh, update,
};
pub use render::{
    get_actors, music_wheel_runtime_request, push_actors, push_exit_prompt, runtime_token,
    score_runtime_request, select_course_view, sync_context, sync_runtime_view,
};

use catalog::*;
use input::*;
use render::*;

use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::color;
use crate::effects::{sfx, sfx_then};
use crate::fonts::machine_font_key;
use crate::i18n;
use crate::i18n::tr;
use crate::rgba_const;
use crate::screens::Screen;
use crate::screens::components::{
    select_music::{music_wheel, screen_bars, select_pane, step_artist_bar},
    shared::{
        banner as shared_banner, mode_pads,
        panel::{Moving, Panel, PanelScreen, address},
        timers, transitions, visual_style_bg,
    },
};
use crate::screens::input as screen_input;
use crate::views::SelectedCoursePlan;
use crate::views::{
    MusicWheelRankSource, MusicWheelRuntimeRequest, MusicWheelRuntimeView, SelectCourseContextView,
    SelectCourseInitView, SelectCoursePresentationInitView, SelectCourseRuntimeView,
    SelectCourseScoreRequest, SelectCourseScoreView,
    SelectFlowPlayerView,
};
#[cfg(test)]
use deadlib_assets::AssetManager;
use deadlib_assets::AssetView;
use deadlib_platform::input::PadDir;
use deadlib_present::actors::{Actor, SizeSpec};
use deadlib_present::cache::{TextCache, cached_text, text_cache_with_capacity};
use deadlib_present::space::{
    is_wide, screen_center_x, screen_center_y, screen_height, screen_width,
};
use deadsync_chart::course::{CourseCyclePlan, CourseSessionPlan};
use deadsync_chart::song::standard_difficulty_index;
use deadsync_chart::{ChartData, SongData};
use deadsync_gameplay::stage_launch::{StageLaunchPrompt, StageLaunchRequest};
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_profile as profile_data;
use deadsync_score::default_scorebox_mode_text;
use deadsync_simfile::course::{
    self, COURSE_RATING_ORDER, CourseTotals, Difficulty, nearest_filled_slot,
};
pub use deadsync_simfile::course_selection::course_score_hash;
use deadsync_simfile::course_selection::{
    CourseChoice, EndlessCourseSource, PreparedCourseCatalog, course_song_stub,
};
use deadsync_theme::FontRole;
use deadsync_theme::select_music::{
    SELECT_COURSE_TRACK_ROWS, SelectCourseItem, SelectCourseTrack, SelectCourseView,
    SelectMusicPrompt,
};
use deadsync_theme::views::CoursePresentationView;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use super::select_music::{self, MusicWheelEntry};

const TRANSITION_IN_DURATION: f32 = 0.5;
const TRANSITION_OUT_DURATION: f32 = 0.3;
const ENTERING_OPTIONS_FADE_OUT_SECONDS: f32 = 0.125;
const ENTERING_OPTIONS_HIBERNATE_SECONDS: f32 = 0.1;
const ENTERING_OPTIONS_FADE_IN_SECONDS: f32 = 0.125;
const ENTERING_OPTIONS_HOLD_SECONDS: f32 = 1.0;
const NAV_INITIAL_HOLD_DELAY: Duration = Duration::from_millis(250);
const DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(300);
const MUSIC_WHEEL_SWITCH_SECONDS: f32 = 0.10;
const MUSIC_WHEEL_SETTLE_MIN_SPEED: f32 = 0.2;
const MUSIC_WHEEL_HOLD_SPIN_SPEED_DEFAULT: f32 = 15.0;
const MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD: f32 = 0.25;
const BANNER_NATIVE_WIDTH: f32 = 418.0;
const BANNER_NATIVE_HEIGHT: f32 = 164.0;
const BANNER_UPDATE_DELAY_SECONDS: f32 = 0.01;
const COURSE_TRACKLIST_ROW_SPACING: f32 = 23.0;
const COURSE_TRACKLIST_SCROLL_STEP_SECONDS: f32 = 0.5;
const COURSE_TRACKLIST_SCROLL_END_PAUSE_SECONDS: f32 = 0.5;
const COURSE_TRACKLIST_TARGET_VISIBLE_ROWS: usize = 6;
static WHEEL_CONTENT_GENERATION: AtomicU64 = AtomicU64::new(1);
const COURSE_TRACKLIST_SCROLL_MIN_ENTRIES: usize = 6;
const COURSE_RATING_VISIBLE_SLOTS: usize = 5;
const COURSE_TRACKLIST_RATING_BOX_W: f32 = 32.0;
const COURSE_TRACKLIST_RATING_BOX_H: f32 = 152.0;
// Manual tune knob for the whole course tracklist text block.
// Negative moves up, positive moves down.
const COURSE_TRACKLIST_TEXT_Y_OFFSET: f32 = 0.0;
const COURSE_TRACKLIST_TEXT_HEIGHT: f32 = 15.0;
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
const SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS: f32 = 0.1;
const SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS: f32 = 0.0;
const SL_EXIT_PROMPT_CHOICES_FADE_SECONDS: f32 = 0.15;

rgba_const!(UI_BOX_BG_COLOR, "#1E282F");
rgba_const!(COURSE_WHEEL_SONG_TEXT_COLOR, "#D77272");
rgba_const!(COURSE_WHEEL_RANDOM_TEXT_COLOR, "#FFFF00");
const TEXT_CACHE_LIMIT: usize = 4096;

thread_local! {
    static SCORE_PERCENT_CACHE: RefCell<TextCache<u64>> = RefCell::new(text_cache_with_capacity(1024));
}

#[inline(always)]
fn zero_count_text() -> Arc<str> {
    static ZERO: OnceLock<Arc<str>> = OnceLock::new();
    ZERO.get_or_init(|| Arc::<str>::from("0")).clone()
}

#[inline(always)]
fn unknown_text() -> Arc<str> {
    static UNKNOWN: OnceLock<Arc<str>> = OnceLock::new();
    UNKNOWN.get_or_init(|| Arc::<str>::from("?")).clone()
}

#[inline(always)]
fn empty_text() -> Arc<str> {
    static EMPTY: OnceLock<Arc<str>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::<str>::from("")).clone()
}

#[inline(always)]
fn missing_step_index_text() -> Arc<str> {
    static MISSING: OnceLock<Arc<str>> = OnceLock::new();
    MISSING.get_or_init(|| Arc::<str>::from("#-")).clone()
}

#[inline(always)]
fn zero_time_text() -> Arc<str> {
    static ZERO: OnceLock<Arc<str>> = OnceLock::new();
    ZERO.get_or_init(|| Arc::<str>::from("0:00")).clone()
}

#[inline(always)]
fn placeholder_score_percent() -> Arc<str> {
    static UNKNOWN: OnceLock<Arc<str>> = OnceLock::new();
    UNKNOWN.get_or_init(|| Arc::<str>::from("??.??%")).clone()
}

#[inline(always)]
fn placeholder_name_text() -> Arc<str> {
    static PLACEHOLDER: OnceLock<Arc<str>> = OnceLock::new();
    PLACEHOLDER.get_or_init(|| Arc::<str>::from("----")).clone()
}

#[inline(always)]
fn cached_score_percent_text(score_percent: f64) -> Arc<str> {
    let score = if score_percent.is_finite() {
        score_percent.clamp(0.0, 1.0) * 100.0
    } else {
        0.0
    };
    cached_text(
        &SCORE_PERCENT_CACHE,
        score.to_bits(),
        TEXT_CACHE_LIMIT,
        || format!("{score:.2}%"),
    )
}

/// Immutable actor-ready text compiled with resolved course metadata.
///
/// The game thread builds each entry once during Select Course initialization.
/// Values live for the screen, have no miss/eviction path or background work,
/// and are dropped with the metadata map. Actor frames clone fixed `Arc`s; the
/// worst-case text work is therefore bounded by the visible row count.
#[derive(Clone, Debug)]
struct CourseSongEntry {
    title: Arc<str>,
    banner_title: Arc<str>,
    subtitle: Arc<str>,
    artist: Arc<str>,
    difficulty: String,
    meter_text: Arc<str>,
    index_text: Arc<str>,
    step_artist: Arc<str>,
}

impl CourseSongEntry {
    fn new(
        title: String,
        difficulty: String,
        meter: u32,
        index: usize,
        step_artist: String,
    ) -> Self {
        let title: Arc<str> = title.into();
        Self {
            banner_title: Arc::clone(&title),
            title,
            subtitle: Arc::from(""),
            artist: Arc::from(""),
            difficulty,
            meter_text: meter.to_string().into(),
            index_text: format!("#{}", index + 1).into(),
            step_artist: step_artist.into(),
        }
    }

    fn with_banner(mut self, song: &SongData, translated_titles: bool) -> Self {
        self.banner_title = song.display_title(translated_titles).into();
        self.subtitle = song.display_subtitle(translated_titles).into();
        self.artist = song.artist.as_str().into();
        self
    }
}

#[derive(Clone, Debug)]
struct CourseMeta {
    path: PathBuf,
    score_hash: String,
    name: String,
    scripter: String,
    description: Arc<str>,
    banner_path: Option<PathBuf>,
    ratings: Vec<Option<CourseRatingMeta>>,
    default_rating_index: usize,
    min_bpm: Option<f64>,
    max_bpm: Option<f64>,
    total_length_seconds: i32,
    has_random_entries: bool,
    has_most_played_entries: bool,
}

#[derive(Clone, Debug)]
struct CourseRatingMeta {
    course_difficulty: Difficulty,
    entries: Vec<CourseSongEntry>,
    stats_text: CourseStatsText,
    course_difficulty_name: String,
    course_stepchart_label: String,
    course_meter_text: Arc<str>,
    entry_count_text: Arc<str>,
    min_bpm: Option<f64>,
    max_bpm: Option<f64>,
    total_length_seconds: i32,
}

/// Immutable actor-ready stat text compiled with each course rating.
///
/// The game thread creates this fixed six-string value during Select Course
/// initialization. It lives with course metadata for the screen and has no
/// misses, growth, eviction, locking, or background work. Actor frames only
/// clone its `Arc`s, teardown runs on the game thread, focused tests provide
/// instrumentation, and worst-case frame work is six reference-count bumps.
#[derive(Clone, Debug)]
struct CourseStatsText {
    steps: Arc<str>,
    jumps: Arc<str>,
    holds: Arc<str>,
    mines: Arc<str>,
    hands: Arc<str>,
    rolls: Arc<str>,
}

impl CourseStatsText {
    fn new(totals: &CourseTotals, has_rated_entries: bool) -> Self {
        if !has_rated_entries {
            return Self::unknown();
        }
        Self {
            steps: totals.steps.to_string().into(),
            jumps: totals.jumps.to_string().into(),
            holds: totals.holds.to_string().into(),
            mines: totals.mines.to_string().into(),
            hands: totals.hands.to_string().into(),
            rolls: totals.rolls.to_string().into(),
        }
    }

    fn unknown() -> Self {
        Self {
            steps: unknown_text(),
            jumps: unknown_text(),
            holds: unknown_text(),
            mines: unknown_text(),
            hands: unknown_text(),
            rolls: unknown_text(),
        }
    }
}

/// Fixed Select Course score-pane presentation owned by the game thread.
///
/// Four shared strings live for the screen and are rebuilt only when the shell
/// supplies changed score data. There is no per-frame miss path, growth,
/// eviction, locking, or background work; replacement and teardown drop values
/// on the game thread. Focused synchronization tests provide instrumentation,
/// and worst-case rebuild work is four short string conversions.
struct CourseScoreText {
    machine_name: Arc<str>,
    machine_score: Arc<str>,
    player_name: Arc<str>,
    player_score: Arc<str>,
}

impl CourseScoreText {
    fn new(view: &SelectCourseScoreView) -> Self {
        let (player_name, player_score) = view.player_score_percent.map_or_else(
            || (placeholder_name_text(), placeholder_score_percent()),
            |score| {
                (
                    Arc::from(view.player_initials.as_str()),
                    cached_score_percent_text(score),
                )
            },
        );
        let (machine_name, machine_score) =
            match (view.machine_initials.as_deref(), view.machine_score_percent) {
                (Some(initials), Some(score)) => {
                    (Arc::from(initials), cached_score_percent_text(score))
                }
                _ => (placeholder_name_text(), placeholder_score_percent()),
            };
        Self {
            machine_name,
            machine_score,
            player_name,
            player_score,
        }
    }
}

/// Actor-ready course summary presentation owned by the game thread.
///
/// A fixed four-string value is populated during screen initialization, lives
/// for the screen, and is rebuilt only when course selection, rating, or music
/// rate changes. There is no per-frame miss path, growth, eviction, locking, or
/// background work; replacement and teardown happen on the game thread. Focused
/// formatting tests provide instrumentation, and worst-case rebuild work is
/// bounded BPM and duration formatting.
struct CourseSummaryText {
    songs: Arc<str>,
    bpm: Arc<str>,
    length: Arc<str>,
    description: Arc<str>,
}

impl CourseSummaryText {
    fn empty() -> Self {
        Self {
            songs: zero_count_text(),
            bpm: unknown_text(),
            length: zero_time_text(),
            description: empty_text(),
        }
    }

    fn selected(
        songs: Arc<str>,
        min_bpm: Option<f64>,
        max_bpm: Option<f64>,
        length_seconds: i32,
        music_rate: f32,
        description: Arc<str>,
    ) -> Self {
        Self {
            songs,
            bpm: format_bpm_range(min_bpm, max_bpm).into(),
            length: format_len(((length_seconds.max(0) as f32) / music_rate).round() as i32).into(),
            description,
        }
    }
}

/// Resolved course selection owned by the game thread.
///
/// This fixed view is populated during screen initialization and refreshed at
/// wheel or rating transitions. It lives for the screen, performs one bounded
/// metadata lookup on a course change, and has no frame-time misses, growth,
/// eviction, locking, or background work. Replacement and teardown happen on
/// the game thread; selection tests provide instrumentation, and actor-frame
/// lookup cost is a borrowed field access.
#[derive(Default)]
struct CourseSelection {
    meta: Option<Arc<CourseMeta>>,
    rating_index: usize,
}

/// Game-thread-owned, fixed-size translated text for Select Course's stable
/// actor labels.
///
/// The 14 entries are loaded during screen initialization and refreshed only
/// after the observable locale revision changes. There is no miss or eviction
/// path, replaced `Arc`s are released on the game thread, and steady-frame work
/// is one atomic revision load. Sync's result is test-visible; the bounded
/// refresh cost is 14 language-map lookups.
struct SelectCourseLabels {
    revision: u64,
    title: Arc<str>,
    songs: Arc<str>,
    bpm: Arc<str>,
    length: Arc<str>,
    step_artist: Arc<str>,
    select_hint: Arc<str>,
    pick_prompt: Arc<str>,
    options_prompt: Arc<str>,
    entering_options: Arc<str>,
    exit_prompt: Arc<str>,
    no: Arc<str>,
    yes: Arc<str>,
    keep_playing: Arc<str>,
    finished: Arc<str>,
}

impl SelectCourseLabels {
    fn load() -> Self {
        let mut labels = Self {
            revision: 0,
            title: tr("ScreenTitles", "SelectCourse"),
            songs: tr("SelectCourse", "SongsLabel"),
            bpm: tr("SelectMusic", "BPMLabel"),
            length: tr("SelectMusic", "LengthLabel"),
            step_artist: tr("SelectCourse", "StepArtistPlaceholder"),
            select_hint: tr("SelectCourse", "SelectCourseHint"),
            pick_prompt: tr("SelectCourse", "PickCoursePrompt"),
            options_prompt: tr("SelectMusic", "PressStartForOptions"),
            entering_options: tr("SelectMusic", "EnteringOptions"),
            exit_prompt: tr("SelectMusic", "ExitGamePrompt"),
            no: tr("Common", "No"),
            yes: tr("Common", "Yes"),
            keep_playing: tr("SelectMusic", "KeepPlayingInfo"),
            finished: tr("SelectMusic", "FinishedInfo"),
        };
        labels.revision = i18n::revision();
        labels
    }

    fn sync(&mut self) -> bool {
        if self.revision == i18n::revision() {
            return false;
        }
        *self = Self::load();
        true
    }
}

struct InitData {
    all_entries: Vec<MusicWheelEntry>,
    course_meta_by_path: HashMap<PathBuf, Arc<CourseMeta>>,
    course_text_color_overrides: HashMap<usize, [f32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum NavDirection {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ThreeKeyFocus {
    #[default]
    Wheel,
    Rating,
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

enum BannerSource {
    Song(Arc<SongData>),
    Shared(Arc<Path>),
}

impl BannerSource {
    #[inline(always)]
    fn path(&self) -> Option<&Path> {
        match self {
            Self::Song(song) => song.banner_path.as_deref(),
            Self::Shared(path) => Some(path),
        }
    }
}

pub struct State {
    pub entries: Vec<MusicWheelEntry>,
    pub selected_index: usize,
    pub active_color_index: i32,
    pub selection_animation_timer: f32,
    pub wheel_offset_from_selection: f32,
    pub current_banner_key: Arc<str>,
    session_elapsed: f32,
    session_timer: timers::TimerText,
    context: SelectCourseContextView,
    players: [SelectFlowPlayerView; 2],
    music_wheel: MusicWheelRuntimeView,
    score_view: SelectCourseScoreView,
    score_text: CourseScoreText,
    summary_text: CourseSummaryText,
    course_selection: CourseSelection,
    labels: SelectCourseLabels,
    wheel_content_generation: u64,
    /// Changes when the shell sends new player, wheel or score data.
    view_revision: u64,
    panels: RefCell<SelectCoursePanels>,

    all_entries: Vec<MusicWheelEntry>,
    course_meta_by_path: HashMap<PathBuf, Arc<CourseMeta>>,
    course_text_color_overrides: HashMap<usize, [f32; 4]>,
    catalog: Arc<PreparedCourseCatalog>,
    bg: visual_style_bg::State,
    nav_key_held_direction: Option<NavDirection>,
    nav_key_held_since: Option<Instant>,
    last_requested_banner_source: Option<BannerSource>,
    pub banner_high_quality_requested: bool,
    prev_selected_index: usize,
    time_since_selection_change: f32,
    launch_prompt: StageLaunchPrompt,
    exit_prompt: ExitPromptState,
    selected_rating_index_by_path: HashMap<PathBuf, usize>,
    last_rating_nav_dir_p1: Option<PadDir>,
    last_rating_nav_time_p1: Option<Instant>,
    last_rating_nav_dir_p2: Option<PadDir>,
    last_rating_nav_time_p2: Option<Instant>,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo: i8,
    three_key_focus: ThreeKeyFocus,
}

