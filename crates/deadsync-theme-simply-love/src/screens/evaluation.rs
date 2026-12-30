mod graph_build;
mod init;
mod input;
mod meshes;
mod mount;
mod panes;
mod render;
mod submit_footer;
mod update;
#[cfg(test)]
mod tests;

pub use init::{init, init_from_score_info};
pub use input::{handle_input, handle_raw_key_event, handle_raw_pad_event, handle_session_input};
pub(crate) use panes::EvalPane;
pub use render::{get_actors, overview_pane_selected, push_actors};
pub use update::{
    SfxPaths, all_joined_players_failed, auto_screenshot_ready, entry_sfx,
    leaderboard_requests, set_snek_sensor_state, submission_retry_available,
    sync_arrowcloud_result_dialog, sync_runtime_view, test_input_pane_active, update,
};

#[cfg(test)]
use input::{favorite_toggle_effect, prepend_sfx};
use meshes::*;
use panes::*;
use render::{push_heart_rates, push_submission_overlay, push_visit_overlays};
use submit_footer::*;
use update::*;

#[cfg(test)]
use graph_build::life_record_lerp_at;
use graph_build::{
    GRAPH_LIFE_SAMPLE_COUNT, build_course_density_graph_mesh,
    course_graph_raw_seconds, course_graph_stage_seconds, graph_display_life_layout,
    graph_display_life_points, valid_music_rate,
};

use crate::act;
use crate::color;
use crate::screens::Screen;
use crate::screens::components::shared::screen_bar::{
    AvatarParams, ScreenBarParams, ScreenBarPosition, ScreenBarTitlePlacement,
};
use crate::screens::components::{
    evaluation::{self as eval_panes, FooterClock, eval_grades, eval_graphs},
    shared::{
        banner as shared_banner, heart_rate, lobby_hud, mode_pads, screen_bar, test_input, timers,
        transitions, visual_style_bg,
    },
};
use deadlib_present::actors::{Actor, SizeSpec};
use deadlib_present::cache::{
    SharedStrCache, TextCache, cached_shared_str, cached_text, shared_str_cache_with_capacity,
    text_cache_with_capacity,
};
use deadlib_present::space::{is_wide, widescale};
use deadlib_present::space::{screen_center_x, screen_center_y, screen_height, screen_width};
use deadsync_rules::life::LifeRecordSampler;
use deadlib_render_core::{BlendMode, MeshVertex};
use deadsync_config::theme::GameFlag;
use deadsync_score as score_data;

use crate::fonts::{machine_font_key, machine_font_key_for_text};
use crate::i18n::{tr, tr_fmt};
use crate::screens::input as screen_input;
use crate::visual_styles;
use deadlib_assets::AssetView;
use deadlib_present::font;
use deadsync_core::input::MAX_PLAYERS;
use deadsync_online::lobby_wait::{
    EVALUATION_SCREEN_NAME, EvaluationLobbyAction, EvaluationLobbySession,
    EvaluationPlayerStatsFacts, LocalLobbyPlayers, LobbyWaitReason,
};
use deadsync_theme::FontRole;
use deadsync_assets::noteskin::Noteskin;
use deadsync_theme::views::{EvaluationScores, EvaluationStageView};
use deadlib_log::warn;
use std::cell::RefCell;
use std::sync::Arc;

use crate::SimplyLoveEffect as ThemeEffect;
use crate::views::{CourseGraphStage, ScoreInfo};
use crate::views::{
    EvaluationContextView, EvaluationRuntimeView, EvaluationSubmissionView, SimplyLoveGrooveStatsService,
};
use deadlib_platform::input::PadEvent;
use deadlib_platform::input::RawKeyboardEvent;
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_profile as profile_data;
// Keyboard handling is centralized in app via virtual actions

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.4;

const TRANSITION_OUT_DURATION: f32 = 0.4;
// Simply Love ScreenEvaluationStage in/default.lua (non-SRPG9 branch)
const EVAL_STAGE_IN_BLACK_DELAY_SECONDS: f32 = 0.2;
const EVAL_STAGE_IN_BLACK_FADE_SECONDS: f32 = 0.5;
const EVAL_STAGE_IN_TEXT_FADE_IN_SECONDS: f32 = 0.4;
const EVAL_STAGE_IN_TEXT_HOLD_SECONDS: f32 = 0.6;

const EVAL_STAGE_IN_TEXT_FADE_OUT_SECONDS: f32 = 0.4;
const EVAL_STAGE_IN_TOTAL_SECONDS: f32 = EVAL_STAGE_IN_TEXT_FADE_IN_SECONDS
    + EVAL_STAGE_IN_TEXT_HOLD_SECONDS
    + EVAL_STAGE_IN_TEXT_FADE_OUT_SECONDS;
const SRPG10_EVAL_FAILED_SECONDS: f32 = 3.0;
const SRPG10_EVAL_PASSED_SECONDS: f32 = 1.0;
const SRPG10_EVAL_Z: i16 = 1250;
const SRPG10_EVAL_ZOOM: f32 = 480.0 / 1080.0;
const GRAPH_BARELY_LIFE_MAX: f32 = 0.1;
const GRAPH_BARELY_ANIM_DELAY_SECONDS: f32 = 2.0;
const GRAPH_BARELY_ANIM_SEG_SECONDS: f32 = 0.2;
const AUTO_SUBMIT_RECORD_TEXT_Y: f32 = 40.0;
const AUTO_SUBMIT_RECORD_TEXT_ZOOM: f32 = 0.225;
const AUTO_SUBMIT_GS_ICON_ZOOM: f32 = 0.2;
const AUTO_SUBMIT_RECORD_TEXT_PERIOD: f32 = 3.0;
const SUBMIT_FOOTER_F5_LABEL: &str = "F5";
const SUBMIT_FOOTER_SPINNER_TEXTURE: &str = "submit/LoadingSpinner_10x3.png";
const SUBMIT_FOOTER_HOURGLASS_TEXTURE: &str = "submit/Hourglass_10x3.png";
const SUBMIT_FOOTER_CHECK_TEXTURE: &str = "submit/Check_1x1.png";
const SUBMIT_FOOTER_REFRESH_TEXTURE: &str = "submit/Refresh_1x1.png";
const SUBMIT_FOOTER_REJECTED_TEXTURE: &str = "submit/Rejected_1x1.png";
const SUBMIT_FOOTER_SPRITE_FRAMES: u32 = 30;
const SUBMIT_FOOTER_SPRITE_FPS: f32 = 30.0;
const SUBMIT_FOOTER_TEXT_ZOOM: f32 = 0.8;
const SUBMIT_FOOTER_SPRITE_PX: f32 = 16.2;
const RESULT_DIALOG_OVERLAY_Z: i16 = 1400;
// ArrowCloud theme-20260901.2: fit within 360x440, then apply its manual scale.
const RESULT_DIALOG_SIDE_OFFSET: f32 = 200.0;
const RESULT_IMAGE_MANUAL_SCALE: f32 = 0.7;
// Semantic tints for submit footer status icons. Indexes into
// `color::JUDGMENT_RGBA` so the icons share the gameplay judgment palette.
const SUBMIT_FOOTER_TINT_OK: [f32; 4] = color::JUDGMENT_RGBA[2]; // Great (green)
const SUBMIT_FOOTER_TINT_AUTO_RETRY: [f32; 4] = color::JUDGMENT_RGBA[1]; // Excellent (amber)
const SUBMIT_FOOTER_TINT_MANUAL_RETRY: [f32; 4] = color::JUDGMENT_RGBA[4]; // Way Off (orange-tan)
const SUBMIT_FOOTER_TINT_ERROR: [f32; 4] = color::JUDGMENT_RGBA[5]; // Miss (red)
const SUBMIT_FOOTER_TINT_NEUTRAL: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const ENABLE_GS_QR_PANE: bool = true;
const TEXT_CACHE_LIMIT: usize = 8192;
const BANNER_FALLBACK_KEYS: [&str; 12] = [
    "banner1.png",
    "banner2.png",
    "banner3.png",
    "banner4.png",
    "banner5.png",
    "banner6.png",
    "banner7.png",
    "banner8.png",
    "banner9.png",
    "banner10.png",
    "banner11.png",
    "banner12.png",
];

thread_local! {
    static BPM_TEXT_CACHE: RefCell<TextCache<(i32, i32, u32)>> = RefCell::new(text_cache_with_capacity(1024));
    static SONG_LENGTH_CACHE: RefCell<TextCache<i32>> = RefCell::new(text_cache_with_capacity(2048));
    static RECORD_TEXT_CACHE: RefCell<TextCache<(u32, u8)>> = RefCell::new(text_cache_with_capacity(256));
    static DIFFICULTY_TEXT_CACHE: RefCell<TextCache<(&'static str, &'static str)>> = RefCell::new(text_cache_with_capacity(64));
    static FAIL_LABEL_CACHE: RefCell<TextCache<(u32, Option<(u32, u32)>)>> = RefCell::new(text_cache_with_capacity(2048));
    static TOTAL_LABEL_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(512));
    static STR_REF_CACHE: RefCell<SharedStrCache> =
        RefCell::new(shared_str_cache_with_capacity(4096));
}

#[inline(always)]
fn cached_bpm_text(min_bpm: f64, max_bpm: f64, music_rate: f32) -> Arc<str> {
    let rate = if music_rate.is_finite() {
        music_rate
    } else {
        1.0
    };
    let rate_f64 = f64::from(rate);
    let min = (min_bpm * rate_f64).round() as i32;
    let max = (max_bpm * rate_f64).round() as i32;
    cached_text(
        &BPM_TEXT_CACHE,
        (min, max, rate.to_bits()),
        TEXT_CACHE_LIMIT,
        || {
            let base = if min == max {
                tr_fmt("Evaluation", "BpmSingle", &[("bpm", &min.to_string())]).to_string()
            } else {
                tr_fmt(
                    "Evaluation",
                    "BpmRange",
                    &[("min", &min.to_string()), ("max", &max.to_string())],
                )
                .to_string()
            };
            if (rate - 1.0).abs() > 0.001 {
                tr_fmt(
                    "Evaluation",
                    "BpmWithRate",
                    &[("base", &base), ("rate", &format!("{rate:.2}"))],
                )
                .to_string()
            } else {
                base
            }
        },
    )
}

#[inline(always)]
fn cached_song_length_text(seconds: i32) -> Arc<str> {
    let key = seconds.max(0);
    cached_text(&SONG_LENGTH_CACHE, key, TEXT_CACHE_LIMIT, || {
        if key >= 3600 {
            format!("{}:{:02}:{:02}", key / 3600, (key % 3600) / 60, key % 60)
        } else {
            format!("{}:{:02}", key / 60, key % 60)
        }
    })
}

#[inline(always)]
fn cached_record_text(is_machine: bool, rank: u32) -> Arc<str> {
    cached_text(
        &RECORD_TEXT_CACHE,
        (rank, if is_machine { 0 } else { 1 }),
        TEXT_CACHE_LIMIT,
        || {
            if is_machine {
                tr_fmt(
                    "Records",
                    "MachineRecordFormat",
                    &[("rank", &rank.to_string())],
                )
                .to_string()
            } else {
                tr_fmt(
                    "Records",
                    "PersonalRecordFormat",
                    &[("rank", &rank.to_string())],
                )
                .to_string()
            }
        },
    )
}

#[inline(always)]
fn submit_record_text(banner: score_data::GrooveStatsSubmitRecordBanner) -> Arc<str> {
    match banner {
        score_data::GrooveStatsSubmitRecordBanner::PersonalBest => tr("Records", "PersonalBest"),
        score_data::GrooveStatsSubmitRecordBanner::WorldRecord => tr("Records", "WorldRecord"),
        score_data::GrooveStatsSubmitRecordBanner::WorldRecordEx => tr("Records", "WorldRecordEx"),
    }
}


#[inline(always)]
fn cached_difficulty_text(style_label: &'static str, difficulty: &'static str) -> Arc<str> {
    cached_text(
        &DIFFICULTY_TEXT_CACHE,
        (style_label, difficulty),
        TEXT_CACHE_LIMIT,
        || {
            tr_fmt(
                "Evaluation",
                "DifficultyFormat",
                &[("style", style_label), ("difficulty", difficulty)],
            )
            .to_string()
        },
    )
}

#[inline(always)]
fn cached_total_label_text(total: u32) -> Arc<str> {
    cached_text(&TOTAL_LABEL_CACHE, total, TEXT_CACHE_LIMIT, || {
        format!("{} {}", total, tr("Evaluation", "TotalLabel"))
    })
}

#[inline(always)]
fn cached_str_ref(text: &str) -> Arc<str> {
    cached_shared_str(&STR_REF_CACHE, text, TEXT_CACHE_LIMIT)
}


/// Cache key for a memoized per-player graph subtree (density + scatter + life).
/// Captures every input the graph children depend on; when unchanged across frames
/// the cached `Arc<[Actor]>` is cloned instead of rebuilt.
#[derive(Clone, Copy, PartialEq, Eq)]
struct GraphCacheKey {
    graph: EvalGraphPane,
    versus: bool,
    shade: bool,
    panel_alpha_bits: u32,
    tex_key_hash: u64,
}

/// Captures every input the clock-free center-column chrome (title/banner +
/// song-features) frames depend on; unchanged ⇒ the cached `Arc<[Actor]>` is cloned.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ChromeCacheKey {
    active_color_index: i32,
    translated_titles: bool,
    header_alpha_bits: u32,
}

/// Fixed per-result step-artist presentation compiled on the game thread.
///
/// At most three shared strings and one joined value live with Evaluation.
/// Initialization trims and deduplicates the source fields; actor frames only
/// select a retained entry or clone the joined value. There are no live misses,
/// growth, eviction, locking, or background work, and state teardown drops all
/// values. The fixed capacity and cadence are covered by focused tests.
#[derive(Clone, Debug)]
struct StepArtistText {
    lines: [Arc<str>; 3],
    len: u8,
    joined: Arc<str>,
}

impl StepArtistText {
    fn new(author: &str, description: &str, chart_name: &str) -> Self {
        let mut lines: [Arc<str>; 3] = std::array::from_fn(|_| Arc::from(""));
        let mut len = 0usize;
        for source in [author, description, chart_name] {
            let source = source.trim();
            if source.is_empty() || lines[..len].iter().any(|line| line.as_ref() == source) {
                continue;
            }
            lines[len] = Arc::from(source);
            len += 1;
        }

        let joined = match len {
            0 => Arc::from(""),
            1 => Arc::clone(&lines[0]),
            _ => {
                let capacity = lines[..len].iter().map(|line| line.len()).sum::<usize>()
                    + len.saturating_sub(1);
                let mut joined = String::with_capacity(capacity);
                for (index, line) in lines[..len].iter().enumerate() {
                    if index > 0 {
                        joined.push('\n');
                    }
                    joined.push_str(line);
                }
                Arc::from(joined)
            }
        };

        Self {
            lines,
            len: len as u8,
            joined,
        }
    }

    fn from_score(score: &ScoreInfo) -> Self {
        Self::new(
            &score.chart.step_artist,
            &score.chart.description,
            &score.chart.chart_name,
        )
    }

    #[inline(always)]
    const fn len(&self) -> usize {
        self.len as usize
    }

    fn cycled(&self, elapsed: f32) -> Option<&Arc<str>> {
        let len = self.len();
        if len == 0 {
            return None;
        }
        let elapsed = if elapsed.is_finite() && elapsed > 0.0 {
            elapsed
        } else {
            0.0
        };
        let index = ((elapsed / 2.0).floor() as usize) % len;
        self.lines.get(index)
    }
}

/// Fixed actor-ready song and chart text compiled with an Evaluation result.
///
/// Each player owns one bounded record for the screen lifetime. Initialization
/// formats the meter and titles and resolves the optional banner path; actor
/// frames only borrow or clone shared strings. There are no live misses,
/// growth, eviction, locking, or background work, and state teardown drops all
/// values.
#[derive(Clone, Debug)]
struct ResultText {
    meter: Arc<str>,
    artist: Arc<str>,
    banner_key: Option<Arc<str>>,
    full_titles: [Arc<str>; 2],
}

impl ResultText {
    fn empty() -> Self {
        Self {
            meter: Arc::from(""),
            artist: Arc::from(""),
            banner_key: None,
            full_titles: std::array::from_fn(|_| Arc::from("")),
        }
    }

    fn new(
        meter: u32,
        artist: &str,
        banner_path: Option<&std::path::Path>,
        full_title: String,
        translit_title: String,
    ) -> Self {
        let full_title: Arc<str> = Arc::from(full_title);
        let translit_title = if translit_title == full_title.as_ref() {
            Arc::clone(&full_title)
        } else {
            Arc::from(translit_title)
        };

        Self {
            meter: Arc::from(meter.to_string()),
            artist: Arc::from(artist),
            banner_key: banner_path.map(deadlib_assets::media_path_key),
            full_titles: [full_title, translit_title],
        }
    }

    fn from_score(score: &ScoreInfo) -> Self {
        let untitled_course = score.is_course_summary() && score.song.title.is_empty();
        let course_artist = (score.is_course_summary() && score.song.artist.trim().is_empty())
            .then(|| tr("SelectCourse", "CourseScripter"));
        let full_title = if untitled_course {
            super::select_course::course_title("").into_owned()
        } else {
            score.song.display_full_title(false)
        };
        let translit_title = if untitled_course {
            full_title.clone()
        } else {
            score.song.display_full_title(true)
        };
        Self::new(
            score.chart.meter,
            course_artist.as_deref().unwrap_or(&score.song.artist),
            score.song.banner_path.as_deref(),
            full_title,
            translit_title,
        )
    }

    #[inline(always)]
    fn full_title(&self, translit: bool) -> &Arc<str> {
        &self.full_titles[usize::from(translit)]
    }
}

#[inline]
fn fnv1a_str(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[derive(Clone, Debug)]
struct ResultDialog {
    texture_keys: Box<[Arc<str>]>,
    page: usize,
    page_text: Arc<str>,
    shown: bool,
    sfx_played: bool,
}

impl ResultDialog {
    fn new(texture_keys: Box<[Arc<str>]>) -> Option<Self> {
        if texture_keys.is_empty() {
            return None;
        }
        let page_text = result_dialog_page_text(0, texture_keys.len());
        Some(Self {
            texture_keys,
            page: 0,
            page_text,
            shown: false,
            sfx_played: false,
        })
    }

    fn shift_page(&mut self, direction: i32) -> bool {
        if self.texture_keys.len() <= 1 {
            return false;
        }
        let old_page = self.page;
        self.page =
            (self.page as i32 + direction).rem_euclid(self.texture_keys.len() as i32) as usize;
        self.page_text = result_dialog_page_text(self.page, self.texture_keys.len());
        self.page != old_page
    }
}

fn result_dialog_page_text(page: usize, page_count: usize) -> Arc<str> {
    Arc::from(format!("{} / {page_count}", page + 1))
}

pub struct State {
    pub active_color_index: i32,
    bg: visual_style_bg::State,
    pub screen_elapsed: f32,
    footer_clock: FooterClock,
    session_elapsed: f32,
    gameplay_elapsed: f32,
    session_timer: timers::TimerText,
    gameplay_timer: timers::TimerText,
    heart_rate_view: heart_rate::HeartRateView,
    // Screen-owned so each new result receives a reading even if the monitor
    // has not published another sample since the previous evaluation.
    heart_rate_generation: Option<(bool, u64, u64)>,
    pub stage_duration_seconds: f32,
    pub score_info: EvaluationScores<Arc<Noteskin>, profile_data::PlayerSide>,
    course_noteskins: [Option<Arc<Noteskin>>; MAX_PLAYERS],
    routine_shared_score_percent: Option<f64>,
    /// Routine's shared grade, shown for both participants.
    routine_shared_grade: Option<score_data::Grade>,
    /// Immutable per-result Nice eligibility compiled with `score_info`.
    nice_scores: [bool; MAX_PLAYERS],
    result_text: [ResultText; MAX_PLAYERS],
    percentage_text: [Option<eval_panes::PercentageText>; MAX_PLAYERS],
    modifiers_presentation: [Option<eval_panes::ModifiersPanePresentation>; MAX_PLAYERS],
    column_presentation: [Option<eval_panes::ColumnPanePresentation>; MAX_PLAYERS],
    stats_presentation: [Option<eval_panes::StatsPanePresentation>; MAX_PLAYERS],
    timing_pane_text: [Option<eval_panes::TimingPaneText>; MAX_PLAYERS],
    machine_records_text: [Option<eval_panes::MachineRecordsPaneText>; MAX_PLAYERS],
    qr_presentation: [Option<eval_panes::QrPanePresentation>; MAX_PLAYERS],
    step_artist_text: [StepArtistText; MAX_PLAYERS],
    timing_arrows_text: [Option<eval_panes::TimingArrowsText>; MAX_PLAYERS],
    context: EvaluationContextView,
    favorites: [bool; MAX_PLAYERS],
    fail_stream_progress: [Option<(u32, u32)>; MAX_PLAYERS],
    pub event_progress: [Vec<score_data::EventProgress>; MAX_PLAYERS],
    event_progress_revision: [u64; MAX_PLAYERS],
    event_actor_cache: RefCell<eval_panes::EventActorCache>,
    pub density_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    /// Screen-owned immutable mesh, warmed during evaluation initialization so
    /// graph-pane changes only share its vertex payload.
    pub life_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub timing_hist_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub timing_hist_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub timing_hist_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_bg_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_bg_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_bg_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_arrow: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_quant: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub scatter_mesh_foot_parity: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
    pub density_graph_texture_key: String,
    pub return_to_course: bool,
    pub auto_advance_seconds: Option<f32>,
    pub allow_online_panes: bool,
    pub event_overlay_visible: bool,
    event_overlay_shown: bool,
    event_overlay_pending: bool,
    result_dialog_visible: bool,
    result_dialogs: [Option<ResultDialog>; MAX_PLAYERS],
    pub sfx_paths: SfxPaths,
    submit_record_sfx_played: bool,
    nice_sfx_played: bool,
    submit_groovestats_fallback: [Option<score_data::GrooveStatsSubmitUiStatus>; MAX_PLAYERS],
    submit_arrowcloud_fallback: [Option<score_data::ArrowCloudSubmitUiStatus>; MAX_PLAYERS],
    submissions: [EvaluationSubmissionView; MAX_PLAYERS],
    submit_text: [SubmitPresentation; MAX_PLAYERS],
    leaderboards_requested: [bool; MAX_PLAYERS],
    online_records: [eval_panes::OnlineRecordsPresentation; MAX_PLAYERS],
    groovestats_service: SimplyLoveGrooveStatsService,
    lobby_session: EvaluationLobbySession,
    lobby_hud_cache: RefCell<lobby_hud::LobbyHudCache>,
    lobby_hud_status_scratch: RefCell<String>,
    event_overlay_page: [usize; MAX_PLAYERS],
    active_pane: [EvalPane; MAX_PLAYERS],
    entry_pane: [EvalPane; MAX_PLAYERS],
    active_graph: [EvalGraphPane; MAX_PLAYERS],
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo: [i8; MAX_PLAYERS],
    favorite_code: crate::screens::favorite_code::FavoriteCodeTracker,
    test_input_state: test_input::State,
    /// Memoized static graph actors and Barely x-position (cf. `GraphCacheKey`).
    /// Animated marker actors are rebuilt from screen time outside this cache.
    /// Game-thread-only RefCells retain at most one entry per player for this
    /// evaluation screen. First draw or a key change rebuilds the fixed actor
    /// tree and samples life 100 times; hits clone its Arc and copy one position.
    /// Mesh payloads are already prepared at initialization. Entries are replaced
    /// or dropped on the same thread, never during gameplay. No runtime counters;
    /// the cache-reuse regression test checks Arc identity across animated frames.
    graph_cache: [RefCell<Option<(GraphCacheKey, Arc<[Actor]>, Option<f32>)>>; MAX_PLAYERS],
    /// Memoized center-column title/banner frame (cf. `ChromeCacheKey`). Single
    /// instance (same in single + versus). Interior mutability so it can be populated
    /// during `get_actors(&State, …)`.
    chrome_cache: RefCell<Option<(ChromeCacheKey, Arc<[Actor]>)>>,
    /// Memoized center-column song-features frame (cf. `ChromeCacheKey`).
    song_features_cache: RefCell<Option<(ChromeCacheKey, Arc<[Actor]>)>>,
    /// Game-thread-only, screen-lifetime layouts for at most two backend cells
    /// per player. First draw and presentation/font changes perform at most six
    /// bounded font measurements and allocate at most seven fragments; hits are
    /// a key comparison and borrowed iteration. Replacement is immediate on
    /// Evaluation (never gameplay), teardown drops entries on the game thread,
    /// and the generation key is the miss/rebuild instrumentation.
    submit_layout_cache: [RefCell<Option<(u64, SubmitLayout)>>; MAX_PLAYERS],
}

impl Clone for State {
    fn clone(&self) -> Self {
        Self {
            active_color_index: self.active_color_index,
            bg: self.bg.clone(),
            screen_elapsed: self.screen_elapsed,
            footer_clock: self.footer_clock.clone(),
            session_elapsed: self.session_elapsed,
            gameplay_elapsed: self.gameplay_elapsed,
            session_timer: self.session_timer.clone(),
            gameplay_timer: self.gameplay_timer.clone(),
            heart_rate_view: self.heart_rate_view,
            heart_rate_generation: self.heart_rate_generation,
            stage_duration_seconds: self.stage_duration_seconds,
            score_info: Arc::clone(&self.score_info),
            course_noteskins: self.course_noteskins.clone(),
            routine_shared_score_percent: self.routine_shared_score_percent,
            routine_shared_grade: self.routine_shared_grade,
            nice_scores: self.nice_scores,
            result_text: self.result_text.clone(),
            percentage_text: self.percentage_text.clone(),
            modifiers_presentation: self.modifiers_presentation.clone(),
            column_presentation: self.column_presentation.clone(),
            stats_presentation: self.stats_presentation.clone(),
            timing_pane_text: self.timing_pane_text.clone(),
            machine_records_text: self.machine_records_text.clone(),
            qr_presentation: self.qr_presentation.clone(),
            step_artist_text: self.step_artist_text.clone(),
            timing_arrows_text: self.timing_arrows_text.clone(),
            context: self.context.clone(),
            favorites: self.favorites,
            fail_stream_progress: self.fail_stream_progress,
            event_progress: self.event_progress.clone(),
            event_progress_revision: self.event_progress_revision,
            event_actor_cache: RefCell::new(eval_panes::EventActorCache::default()),
            density_graph_mesh: self.density_graph_mesh.clone(),
            life_graph_mesh: self.life_graph_mesh.clone(),
            timing_hist_mesh: self.timing_hist_mesh.clone(),
            timing_hist_mesh_ex: self.timing_hist_mesh_ex.clone(),
            timing_hist_mesh_hard_ex: self.timing_hist_mesh_hard_ex.clone(),
            scatter_mesh_itg: self.scatter_mesh_itg.clone(),
            scatter_mesh_ex: self.scatter_mesh_ex.clone(),
            scatter_mesh_hard_ex: self.scatter_mesh_hard_ex.clone(),
            scatter_bg_mesh_itg: self.scatter_bg_mesh_itg.clone(),
            scatter_bg_mesh_ex: self.scatter_bg_mesh_ex.clone(),
            scatter_bg_mesh_hard_ex: self.scatter_bg_mesh_hard_ex.clone(),
            scatter_mesh_arrow: self.scatter_mesh_arrow.clone(),
            scatter_mesh_quant: self.scatter_mesh_quant.clone(),
            scatter_mesh_foot_parity: self.scatter_mesh_foot_parity.clone(),
            density_graph_texture_key: self.density_graph_texture_key.clone(),
            return_to_course: self.return_to_course,
            auto_advance_seconds: self.auto_advance_seconds,
            allow_online_panes: self.allow_online_panes,
            event_overlay_visible: self.event_overlay_visible,
            event_overlay_shown: self.event_overlay_shown,
            event_overlay_pending: self.event_overlay_pending,
            result_dialog_visible: self.result_dialog_visible,
            result_dialogs: self.result_dialogs.clone(),
            sfx_paths: self.sfx_paths.clone(),
            submit_record_sfx_played: self.submit_record_sfx_played,
            nice_sfx_played: self.nice_sfx_played,
            submit_groovestats_fallback: self.submit_groovestats_fallback,
            submit_arrowcloud_fallback: self.submit_arrowcloud_fallback,
            submissions: self.submissions.clone(),
            submit_text: self.submit_text.clone(),
            leaderboards_requested: self.leaderboards_requested,
            online_records: self.online_records.clone(),
            groovestats_service: self.groovestats_service,
            lobby_session: self.lobby_session.clone(),
            lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
            lobby_hud_status_scratch: RefCell::new(String::new()),
            event_overlay_page: self.event_overlay_page,
            active_pane: self.active_pane,
            entry_pane: self.entry_pane,
            active_graph: self.active_graph,
            menu_lr_chord: self.menu_lr_chord,
            menu_lr_undo: self.menu_lr_undo,
            favorite_code: self.favorite_code.clone(),
            test_input_state: self.test_input_state.clone(),
            // Cloned State (e.g. stage summary pages) starts with an empty cache; it
            // is repopulated lazily on first draw. Sharing Arcs across clones is safe
            // but pointless, and an empty cache avoids any stale-key risk.
            graph_cache: std::array::from_fn(|_| RefCell::new(None)),
            chrome_cache: RefCell::new(None),
            song_features_cache: RefCell::new(None),
            submit_layout_cache: std::array::from_fn(|_| RefCell::new(None)),
        }
    }
}

pub const fn heart_rate_generation(state: &State) -> Option<(bool, u64, u64)> {
    state.heart_rate_generation
}

pub const fn set_heart_rate_view(
    state: &mut State,
    generation: (bool, u64, u64),
    view: heart_rate::HeartRateView,
) {
    state.heart_rate_view = view;
    state.heart_rate_generation = Some(generation);
}

/// Synchronizes shell-owned elapsed values and their retained presentation.
pub fn sync_elapsed(state: &mut State, session_elapsed: f32, gameplay_elapsed: f32) {
    state.session_elapsed = session_elapsed;
    state.gameplay_elapsed = gameplay_elapsed;
    state.session_timer.sync(session_elapsed);
    state.gameplay_timer.sync(gameplay_elapsed);
}

#[inline(always)]
pub const fn elapsed_times(state: &State) -> (f32, f32) {
    (state.session_elapsed, state.gameplay_elapsed)
}


#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}

