use deadsync_profile as profile_data;
#[cfg(test)]
use deadsync_score as score_data;
use deadsync_score::stage_stats;
mod arrowcloud_result_dialog;
mod attract_demo;
mod audio_requests;
mod browser_skin;
mod commands;
mod config_requests;
#[cfg(all(test, feature = "reference-tests"))]
mod course_transition_tests;
#[cfg(all(test, target_os = "windows", feature = "reference-tests"))]
mod play_route_tests;
mod evaluation_views;
mod gameplay_actions;
mod graphics;
mod hard_tech_arena;
mod input_routing;
mod live_case;
mod lobby_views;
mod lua_loading;
mod option_previews;
mod profile_requests;
mod reflex_runtime;
mod requestline_alerts;
mod screen_nav;
mod screenshot;
mod select_music_views;
mod smx_runtime;
mod stage_start;
mod updater;


use self::evaluation_views::CourseEvaluationPage;
use self::lua_loading::{SongLuaLoading, StageCardVisit};
use self::screenshot::EvaluationCapture;
use self::stage_start::{StageSelection, StageStart};
use crate::content_reload::StartupLoad;
use crate::{ActiveTheme, ThemeScreen as CurrentScreen, TransitionState};
use crate::mounted_theme::{
    GameplayPresentationMount, MountedGameplay, PlayerOptionsLayoutFactory, ScreenTransitionMount, StartupScreen,
    SupplementalResources, ThemeMount,
};
use crate::command::Command;
use crate::course::{
    CourseRunState, build_course_graph_stages, build_course_run_from_selection,
    build_course_summary_score_info, build_course_summary_stage, course_summary_profiles, renew_endless_cycle,
    routine_shared_course_player,
};
#[cfg(test)]
use crate::course::score_info_from_stage;
use deadsync_gameplay::course_run::CourseEntry;
use deadsync_gameplay::music_wheel::MusicWheelEntry;
use deadsync_profile_gameplay::results::{EvaluationStage, course_summary_records};
#[cfg(test)]
use deadsync_gameplay::course_run::{CourseRun, CourseStageRuntime};
use crate::diagnostics::{TimingHealth, timing_health};
use crate::dynamic_media::{BgVideoTiming, DynamicMedia, banner_cache_options};
use crate::frame_pacing_trace::{GameplayPacingPhases, GameplayStorageSample};
use crate::frame_stats::{
    FrameStatsSummaryContext, frame_stats_summary, frame_stats_target_us, frame_stats_two_player,
};
use crate::frame_stutter::{ComposeBreakdown, trace_frame_stutter};
use crate::gameplay_entry::{SONG_LUA_MEDIA_PROBES, gameplay_last_played_commands};
use crate::gameplay_prewarm::{
    GameplayLiveTextures, GameplaySfx, prewarm_gameplay_assets, prewarm_gameplay_sfx,
};
pub use crate::input::UserEvent;
use crate::graphics::RenderAssets;
use crate::input::{
    AppRawKeyShortcut, EvaluationRawKeyShortcut, QueuedInputBatchState, RawKeyScreenRoute,
    RawKeyTextRoute, RawPadScreenRoute, app_raw_key_shortcut, evaluation_raw_key_shortcut,
    gamepad_system_event_plan, gamepad_system_view, gameplay_dispatch_continues,
    gameplay_raw_key_event, practice_reload_shortcut, queued_input_flush_plan, raw_key_alt_f4_quit,
    raw_key_screen_route, raw_key_text_route, raw_pad_screen_route, smx_panel_press_feedback_plan,
};
use crate::input_backend::{InputBackendConfig, launch_input_backends};
use crate::input_delivery::{InputBoundary, PendingInputs};
use crate::interaction::ProcessExitRequest;
use crate::lighting::{
    GameplayLightSyncTarget, LightInputRoute, OperatorMenuButtonRoute, SmxAnimationSyncKey,
    SmxPanelDriver, gameplay_pad_light_column, hide_flags_for_profiles, light_input_route,
    lighting_frame_active, lighting_frame_plan, lights_test_view, load_cabinet_light_chart,
    operator_menu_button_route,
    smx_pad_blackout, smx_pad_gif_frame_plan,
};
use crate::navigation::tick_gameplay_during_transition;
use crate::offset_prompt::{
    GameplayOffsetSavePrompt, GameplayOffsetSnapshot, OffsetPromptInput,
    gameplay_offset_prompt_needed, gameplay_offset_prompt_text, gameplay_offset_save_targets,
    gameplay_offset_saveable_changed, route_offset_prompt_input,
};
use crate::profile_session::{
    persist_gameplay_combo_carry, record_last_played_course, reset_operator_profile_session,
};
use crate::restart::{
    GameplayReloadSource, GameplayRestartRoute, RestartPrepareSource, fast_gameplay_restart_plan,
    gameplay_reload_source, gameplay_restart_prepare_source, gameplay_restart_route,
    practice_from_eval_allowed, practice_reload_allowed, practice_restart_prepare_source,
    restart_chart_steps,
};
use crate::runtime::ShellState;
use crate::screen_flow::evaluation_summary_return_to;
use crate::song_loading;
pub use crate::session::SessionState;
use crate::session_results::{
    fill_stage_indices, post_select_display_stage_count, post_select_display_stages,
};
use crate::stutter_diag::{
    STUTTER_DIAG_FRAME_CAPACITY, STUTTER_DIAG_WINDOW_NS, StutterDiagDumpContext,
    for_each_stutter_diag_line,
};
use crate::transition_effects::{
    PlayerOptionsTransition, TransitionEffectContext, transition_effect_plan,
};
#[cfg(target_os = "windows")]
use crate::window_state::{WindowMinimizePlan, exclusive_fullscreen_focus_plan};
use crate::window_state::{
    apply_shell_surface_active, apply_shell_window_focus, apply_shell_window_occlusion,
};
use deadlib_assets::upload::TextureUploadBudget;
use deadlib_platform::frame_pacing::{
    FrameIntervalState, FrameLoopMode, FrameWaitControl, elapsed_us_between, elapsed_us_since,
    foreground_input_active,
};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use deadlib_platform::host_time;
use deadlib_present::compose;
use deadlib_present::space::{self as space, Metrics};
use deadlib_render as renderer_backend;
use deadlib_render_core as renderer;
use deadlib_render_core::{BackendType, PresentModePolicy};
use deadsync_assets::media_cache;
use deadsync_assets::noteskin::Noteskin;
use deadsync_config as config;
use deadsync_config::dirs::AppDirs;
use deadsync_config::frame_pacing::stutter_severity;
use deadsync_online::score_compat as scores;
use deadsync_profile::compat as profile;
use deadsync_profile::pad_config_sync;
use deadsync_profile_gameplay::{
    gameplay_config_from_config, gameplay_play_style_from_profile,
    gameplay_player_side_from_profile, gameplay_tick_mode_from_profile,
};
use deadsync_simfile::sync_offset;
use deadsync_theme_simply_love::color;
use deadsync_theme_simply_love::views::{
    BookkeepingView, OptionsInitView,
    OptionsPackSyncView, OptionsSongPackView, SelectMusicInitView,
};
use deadsync_theme_simply_love::{
    screens::{
        self, content_browser, credits, evaluation_summary, gameover,
        initials, input as input_screen, manage_local_profiles, mappings, options,
        overscan_adjustment, practice, profile_load, sandbox, select_color,
        select_course, select_mode, select_music, select_style, test_lights,
    },
};
use deadlib_window::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::Window,
};

use deadlib_log::{debug, error, info, trace, warn};
use deadlib_collection::SmallVec;
use std::borrow::Cow;
use std::{
    error::Error,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(all(
    not(windows),
    not(target_os = "linux"),
    not(target_os = "freebsd"),
    not(target_os = "macos")
))]
compile_error!(
    "deadsync control input is only wired for Windows, Linux, FreeBSD, and macOS"
);

use deadlib_platform::input::PadEvent;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::Actor;
use deadsync_assets::gameplay_stage::{
    ActiveGameplayStage, GameplayHost, GameplayStageInput, PracticeLivePresentation,
    prepare_gameplay_stage,
};
use deadsync_chart::{GameplayChartData, STANDARD_DIFFICULTY_COUNT, SongData};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_core::session_flow::EvaluationOrigin;
use deadsync_gameplay::stage_charts::take_player_charts;
use deadsync_gameplay::practice::PracticeHost;
#[cfg(test)]
use deadsync_gameplay::{CourseDisplayTotals, course_progress::CourseProgress};
use deadsync_gameplay::{GameplaySession, GameplayViewport, LeadInTiming};
use deadsync_input as logical_input;
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_input_fsr as fsr_input;
use crate::lighting::cabinet_chart::{
    cabinet_light_chart_from_loaded, cabinet_light_key, cabinet_light_plan,
};
use deadsync_lights::{self as lights, HideFlags};
use deadsync_online::gameplay_lobby::GameplayLobbySession;
use deadsync_gameplay::stage_launch::{StageLaunch, StageLaunchPrompt, StageLaunchTarget};
use deadsync_assets::song_lua::apply_song_lua_reload;
use deadsync_profile_gameplay::stage_charts::gameplay_chart_entry_plan;
use deadsync_profile_gameplay::stage_options::StageOptions;
#[cfg(test)]
use deadsync_rules::judgment as judgment_rules;
use deadsync_rules::scroll::ScrollSpeedSetting;
#[cfg(test)]
use deadsync_rules::timing as timing_rules;
use deadsync_theme::views::{
    AppPathView, AppPathsView, AudioOptionsView, DensityGraphView as DensityGraphSource,
    EvaluationStageView, GameplayReplayView, GameplayStageIntro, GameplayStageView, NoteskinCatalogView,
    ScoreboxLocalView, ScoreboxMachineView, ScoreboxSideView, SmxAssignmentView,
};
use deadsync_theme::color::ThemeJudgmentPalette;
use deadsync_assets::gameplay_presentation::{
    GameplayPresentationInit, GameplayRenderView, GameplayTextPrewarm,
};
use deadsync_theme::evaluation::ThemeEvaluation;
use deadsync_theme::main_menu::{MainMenuFrame, MainMenuPhase, MenuBackgroundMovie};
use deadsync_theme::player_options::PlayerOptionsEntry;
use deadsync_theme::profile_picker::{ProfilePickerContext, ThemeProfilePicker};
use deadsync_theme::select_music::DensityGraphSlot;
use deadsync_theme::{
    AudioRequest, PlatformRequest, RevealPathKind, ThemeResources,
    TransitionCompletion, UiCue,
};
use deadsync_theme_simply_love::views::{
    EvaluationContextView, EvaluationPlayerView, EvaluationPolicyView,
    EvaluationRuntimeView, EvaluationSubmissionView, MUSIC_WHEEL_SLOT_COUNT, MusicWheelRankSource,
    MusicWheelRuntimeRequest, MusicWheelRuntimeView, MusicWheelSlotRuntimeRequest,
    MusicWheelSlotRuntimeView, PostSelectStageView, SelectCourseContextView,
    SelectCoursePolicyView,
    SelectCourseRuntimeView, SelectCourseScoreRequest, SelectCourseScoreView, SelectFlowPlayerView,
    SelectMusicSessionView,
    SimplyLoveGrooveStatsService, SimplyLoveVisualPolicyView,
};
use deadsync_theme::app_requests::{
    ConfigRequest,
    ContentRequest,
    DebugRequest,
    AppEffect as ThemeEffect,
    HardwareRequest,
    AppInputResult as ThemeInputResult,
    LobbyRequest,
    MediaRequest,
    OnlineRequest,
    ProfileImportEvent,
    QrLoginService,
    RequestlineRequest,
    RuntimeRequest,
    SyncEvent,
    SyncOwner,
    SyncRequest,
    gameplay_action_for_effect,
};

/// The main Options rows that launch standalone child screens should regain
/// focus when those children return. Other entries either start at the first
/// row or reopen a specific nested submenu below.
const fn options_entry_restores_main_selection(
    from: CurrentScreen,
    input_started_from_main: bool,
) -> bool {
    matches!(
        from,
        CurrentScreen::Credits | CurrentScreen::ManageLocalProfiles
    ) || (input_started_from_main
        && matches!(from, CurrentScreen::Mappings | CurrentScreen::Input))
}

/// Returning from a played song refreshes wheel data in place so Guest
/// sessions retain the highlighted song without needing persisted profile data.
const fn resumes_music_wheel(from: CurrentScreen) -> bool {
    matches!(
        from,
        CurrentScreen::Gameplay | CurrentScreen::Practice | CurrentScreen::Evaluation
    )
}

/// Imperative effects to be executed by the shell.
/* -------------------- transition timing constants -------------------- */
const GAMEPLAY_PRELOAD_POLL_INTERVAL: Duration = Duration::from_millis(16);
const GAMEPLAY_OFFSET_PROMPT_Z_BACKDROP: i16 = 31990;
const GAMEPLAY_OFFSET_PROMPT_Z_CURSOR: i16 = 31991;
const GAMEPLAY_OFFSET_PROMPT_Z_TEXT: i16 = 31993;
const UI_TEXT_LAYOUT_CACHE_LIMIT: usize = 4_096;
const GAMEPLAY_TEXT_LAYOUT_CACHE_LIMIT: usize = 32_768;
/// Game-thread, song-lifetime reserve for values not known at transition prewarm.
/// Owned and shared text each receive this allowance, bounded by the 32K hard cap.
/// Misses build once and remain until the next song; overflow saturates without
/// eviction, scanning, or live-frame destruction.
const GAMEPLAY_TEXT_LAYOUT_LIVE_RESERVE: usize = 4_096;
const LIVE_TEXTURE_UPLOAD_MAX_OPS: usize = 2;
const LIVE_TEXTURE_UPLOAD_MAX_BYTES: usize = 8 * 1024 * 1024;
const EVALUATION_LEADERBOARD_ROWS: usize = 10;
const SERVICE_SWITCH_PRESSED: &str = "Service switch pressed";

type FrameWorkMask = u16;

/// Compact, generation-built configuration used by the live frame loop.
///
/// The full `Config` remains the canonical persisted snapshot for broad screen
/// view construction. This policy is rebuilt only when that snapshot changes,
/// so gameplay does not copy or repeatedly resolve the full machine config.
#[derive(Clone, Copy)]
struct FramePolicy {
    visual: SimplyLoveVisualPolicyView,
    smx: SmxFramePolicy,
    lights: LightingFramePolicy,
    theme_background_video: Option<&'static str>,
    game_flag: config::theme::GameFlag,
    gameplay_banner_mode: config::theme::GameplayBannerMode,
    version_overlay_side: config::theme::VersionOverlaySide,
    log_level: config::theme::LogLevel,
    auto_screenshot_eval: u8,
    machine_enable_heart_rate_monitors: bool,
    show_video_backgrounds: bool,
    show_select_music_banners: bool,
    show_select_music_video_banners: bool,
    show_course_individual_scores: bool,
    show_version_overlay: bool,
    /// Requestline's alert settings while Requestline and ArrowCloud are both on.
    requestline: Option<config::requestline::RequestlineOptions>,
}

impl FramePolicy {
    fn from_config(config: &config::app_config::Config) -> Self {
        let visual = SimplyLoveVisualPolicyView::from_config(config);
        Self {
            visual,
            smx: SmxFramePolicy::from_config(config),
            lights: LightingFramePolicy::from_config(config),
            theme_background_video: visual.background_video(config.show_video_backgrounds),
            game_flag: config.game_flag,
            gameplay_banner_mode: config.gameplay_banner_mode,
            version_overlay_side: config.version_overlay_side,
            log_level: config.log_level,
            auto_screenshot_eval: config.auto_screenshot_eval,
            machine_enable_heart_rate_monitors: config.machine_enable_heart_rate_monitors,
            show_video_backgrounds: config.show_video_backgrounds,
            show_select_music_banners: config.show_select_music_banners,
            show_select_music_video_banners: config.show_select_music_video_banners,
            show_course_individual_scores: config.show_course_individual_scores,
            show_version_overlay: config.show_version_overlay,
            requestline: (config.requestline.enabled && config.enable_arrowcloud)
                .then_some(config.requestline),
        }
    }
}

#[derive(Clone, Copy)]
struct SmxFramePolicy {
    default_pad_config: logical_input::devices::SmxPadPreset,
    default_light_brightness: u8,
    input: bool,
    manages_pad_config: bool,
    underglow_theme: bool,
    underglow_grb: bool,
    use_fsrs: bool,
}

impl SmxFramePolicy {
    const fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            default_pad_config: config.smx_default_pad_config,
            default_light_brightness: config.smx_default_light_brightness,
            input: config.smx_input,
            manages_pad_config: config.smx_manages_pad_config,
            underglow_theme: config.smx_underglow_theme,
            underglow_grb: config.smx_underglow_grb,
            use_fsrs: config.use_fsrs,
        }
    }
}

#[derive(Clone, Copy)]
struct LightingFramePolicy {
    driver: lights::DriverKind,
    gameplay_pad_lights: lights::GameplayPadLightMode,
    theme_index: i32,
    simplify_bass: bool,
    smx_input: bool,
    smx_panel_lights: bool,
    smx_idle_lights_black: bool,
}

impl LightingFramePolicy {
    const fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            driver: config.lights_driver,
            gameplay_pad_lights: config.lights_gameplay_pad_lights,
            theme_index: config.theme_color,
            simplify_bass: config.lights_simplify_bass,
            smx_input: config.smx_input,
            smx_panel_lights: config.smx_panel_lights,
            smx_idle_lights_black: config.smx_idle_lights_black,
        }
    }
}

/// The session and both profile stores publish the same revision. Keep their
/// lighting inputs together so a stable frame needs no profile locks or parsing.
struct LightingProfiles {
    generation: u64,
    panels_enabled: bool,
    session: profile_data::SessionSnapshot,
    background: [config::options::SmxPackName; 2],
    judgment: [config::options::SmxPackName; 2],
}

impl LightingProfiles {
    fn resolve(
        generation: u64,
        panels_enabled: bool,
        session: profile_data::SessionSnapshot,
        config: &config::app_config::Config,
    ) -> Self {
        let (background, judgment) = if panels_enabled {
            profile::smx_gif_packs(
                config.smx_pad_gifs_pack,
                config.smx_judge_gifs_pack,
                config::options::SmxPackName::parse,
            )
        } else {
            let none = [config::options::SmxPackName::default(); 2];
            (none, none)
        };
        Self {
            generation,
            panels_enabled,
            session,
            background,
            judgment,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MusicWheelDisplayPolicy {
    translated_titles: bool,
    song_bg_dimmed: bool,
    section_bg_dimmed: bool,
}

/// Config-generation policy for Select Course view preparation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SelectCourseFramePolicy {
    context: SelectCoursePolicyView,
    wheel: MusicWheelDisplayPolicy,
    enable_groovestats: bool,
    enable_arrowcloud: bool,
    auto_populate_gs_scores: bool,
}

impl SelectCourseFramePolicy {
    fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            context: crate::profile_load::select_course_policy_view(config),
            wheel: MusicWheelDisplayPolicy::from_config(config),
            enable_groovestats: config.enable_groovestats,
            enable_arrowcloud: config.enable_arrowcloud,
            auto_populate_gs_scores: config.auto_populate_gs_scores,
        }
    }

    const fn profile_policy(self) -> (bool, bool, bool) {
        (
            self.enable_groovestats,
            self.enable_arrowcloud,
            self.auto_populate_gs_scores,
        )
    }
}

#[derive(Debug)]
struct SelectCourseRuntimeKey {
    source: select_course::SelectCourseRuntimeToken,
    profile_snapshot: Arc<profile_data::MusicProfileSnapshot>,
    display: MusicWheelDisplayPolicy,
    favorites_generation: u64,
    score_generation: u64,
}

#[inline(always)]
fn post_step_sync_needed<T: Copy + PartialEq>(synced: Option<T>, current: T) -> bool {
    synced != Some(current)
}

impl SelectCourseRuntimeKey {
    fn new(
        source: select_course::SelectCourseRuntimeToken,
        profile_snapshot: &Arc<profile_data::MusicProfileSnapshot>,
        display: MusicWheelDisplayPolicy,
    ) -> Self {
        Self {
            source,
            profile_snapshot: Arc::clone(profile_snapshot),
            display,
            favorites_generation: profile_data::runtime_favorites_generation(),
            score_generation: deadsync_score::runtime_music_wheel_score_generation(),
        }
    }

    fn matches(
        &self,
        source: select_course::SelectCourseRuntimeToken,
        profile_snapshot: &Arc<profile_data::MusicProfileSnapshot>,
        display: MusicWheelDisplayPolicy,
    ) -> bool {
        self.source == source
            && Arc::ptr_eq(&self.profile_snapshot, profile_snapshot)
            && self.display == display
            && self.favorites_generation == profile_data::runtime_favorites_generation()
            && self.score_generation == deadsync_score::runtime_music_wheel_score_generation()
    }
}

impl MusicWheelDisplayPolicy {
    fn from_config(config: &config::app_config::Config) -> Self {
        let bar_color = config
            .machine_bar_color
            .resolve(config.visual_style.presentation_style(config.srpg_variant));
        Self {
            translated_titles: config.translated_titles,
            song_bg_dimmed: config.visual_style.is_srpg()
                || bar_color == config::theme::MachineBarColor::Transparent,
            section_bg_dimmed: bar_color == config::theme::MachineBarColor::Transparent,
        }
    }
}

// Static screen eligibility for dirty/runtime integration. Worker results stay
// queued while their bit is absent; cadence work remains explicit in `run_frame`.
mod frame_work {
    use super::FrameWorkMask;

    pub const SMX_CONFIG: FrameWorkMask = 1 << 0;
    pub const MENU_AUTOPROMPT: FrameWorkMask = 1 << 1;
    pub const OPTIONS_VIEW: FrameWorkMask = 1 << 2;
    pub const CONTENT_RELOAD: FrameWorkMask = 1 << 3;
    pub const PROFILE_LOAD: FrameWorkMask = 1 << 4;
    pub const ASYNC_RESULTS: FrameWorkMask = 1 << 5;
    pub const ONLINE_VIEW: FrameWorkMask = 1 << 6;
    pub const HEART_RATE_CONFIG: FrameWorkMask = 1 << 7;
    pub const SELECT_MUSIC_VIEW: FrameWorkMask = 1 << 8;
    pub const SELECT_COURSE_VIEW: FrameWorkMask = 1 << 9;
    pub const CONTENT_BROWSER_VIEW: FrameWorkMask = 1 << 10;

    const NON_GAMEPLAY: FrameWorkMask = SMX_CONFIG | ASYNC_RESULTS | HEART_RATE_CONFIG;

    pub const fn screen_caps(screen: super::CurrentScreen) -> FrameWorkMask {
        match screen {
            super::CurrentScreen::Gameplay => ONLINE_VIEW,
            super::CurrentScreen::Practice => 0,
            super::CurrentScreen::Menu => NON_GAMEPLAY | MENU_AUTOPROMPT,
            super::CurrentScreen::Options => NON_GAMEPLAY | OPTIONS_VIEW | CONTENT_RELOAD,
            super::CurrentScreen::ContentBrowser => {
                NON_GAMEPLAY | CONTENT_BROWSER_VIEW | CONTENT_RELOAD
            }
            super::CurrentScreen::Init => NON_GAMEPLAY | CONTENT_RELOAD,
            super::CurrentScreen::ProfileLoad => NON_GAMEPLAY | PROFILE_LOAD,
            super::CurrentScreen::SelectMusic => NON_GAMEPLAY | CONTENT_RELOAD | SELECT_MUSIC_VIEW,
            super::CurrentScreen::SelectCourse => NON_GAMEPLAY | SELECT_COURSE_VIEW,
            super::CurrentScreen::Evaluation => NON_GAMEPLAY | ONLINE_VIEW,
            _ => NON_GAMEPLAY,
        }
    }
}

const EVALUATION_RUNTIME_VIEWS: u8 = 1 << 0;
const SELECT_MUSIC_RUNTIME_VIEWS: u8 = 1 << 1;
const SELECT_COURSE_RUNTIME_VIEWS: u8 = 1 << 2;

const fn screen_entry_runtime_views(screen: CurrentScreen) -> u8 {
    match screen {
        CurrentScreen::Evaluation => EVALUATION_RUNTIME_VIEWS,
        CurrentScreen::SelectMusic => SELECT_MUSIC_RUNTIME_VIEWS,
        CurrentScreen::SelectCourse => SELECT_COURSE_RUNTIME_VIEWS,
        _ => 0,
    }
}

fn song_lua_seed() -> u32 {
    // Match native ITGmania's wall-time seed, resolved once per load so all
    // compilation probes and retries use the same random stream.
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as u32
}

fn gameplay_viewport(metrics: Metrics) -> GameplayViewport {
    GameplayViewport::new(metrics.right - metrics.left, metrics.top - metrics.bottom)
}

fn gameplay_session() -> GameplaySession {
    let (session, active_profile_ids) = profile::get_session_snapshot_with_active_ids();
    GameplaySession {
        play_style: gameplay_play_style_from_profile(session.play_style),
        player_side: gameplay_player_side_from_profile(session.player_side),
        joined_sides: std::array::from_fn(|idx| {
            session.side_joined(profile_data::player_side_for_index(idx))
        }),
        active_profile_ids,
        tick_mode: gameplay_tick_mode_from_profile(session.timing_tick_mode),
    }
}

type GameplayState = GameplayHost<GameplayLobbySession, MountedGameplay>;
type PracticeState = PracticeHost<GameplayState, practice::PracticePresentation>;
pub(crate) type EvaluationState = <ActiveTheme as ThemeEvaluation>::EvaluationState;
type PracticeEditSnapshot = crate::gameplay_runtime::PracticeEditSnapshot<
    <practice::PracticePresentation as PracticeLivePresentation<MountedGameplay>>::EditSnapshot,
>;

fn gameplay_presentation_init(
    profiles: &[profile_data::Profile; MAX_PLAYERS],
) -> GameplayPresentationInit {
    let hud = profile::gameplay_hud_snapshot();
    let catalog = config::judgment_palettes::runtime_catalog(ActiveTheme::JUDGMENT_PRESET);
    let judgment_palettes =
        std::array::from_fn(|player| catalog.resolve(profiles[player].judgment_palette_id.as_deref()));
    GameplayPresentationInit {
        hud,
        judgment_palettes,
    }
}

fn gameplay_offset_snapshot(gs: &GameplayState) -> GameplayOffsetSnapshot {
    GameplayOffsetSnapshot {
        initial_global_seconds: gs.initial_global_offset_seconds(),
        global_seconds: gs.global_offset_seconds(),
        initial_song_seconds: gs.initial_song_offset_seconds(),
        song_seconds: gs.song_offset_seconds(),
        song_writable: config::runtime::song_path_is_writable(gs.song().simfile_path.as_path()),
    }
}

#[inline(always)]
fn stutter_diag_enabled() -> bool {
    deadlib_log::log_enabled!(deadlib_log::Level::Trace)
}

#[inline(always)]
const fn saturating_u32(value: usize) -> u32 {
    if value > u32::MAX as usize {
        u32::MAX
    } else {
        value as u32
    }
}

/// Active screen data bundle.
pub struct ScreensState {
    current_screen: CurrentScreen,
    session_screen_support: deadsync_core::session_flow::SessionNavigationPolicy,
    menu_state: crate::title_menu::InstalledMenu,
    gameplay_state: Option<GameplayState>,
    gameplay_outro: Option<Box<dyn deadsync_theme::stage::StageOutroPresentation<Actor>>>,
    evaluation_departure: Option<deadsync_theme::stage::EvaluationDeparture<Actor>>,
    stage_presentation: Box<dyn deadsync_theme::stage::StagePresentation<Actor>>,
    stage_card: Option<Box<dyn deadsync_theme::stage::StageCardPresentation<Actor>>>,
    session_end: Option<crate::post_game::SessionEndRuntime>,
    practice_state: Option<PracticeState>,
    gameplay_score_cursor: crate::gameplay_runtime::ScoreRuntimeCursor,
    gameplay_telemetry: crate::gameplay_runtime::GameplayTelemetryCursor,
    options_state: options::State,
    system_options_presentation: Option<Box<dyn deadsync_theme::system_options::SystemOptionsPresentation<Actor>>>,
    content_browser_state: content_browser::State,
    credits_state: credits::State,
    manage_local_profiles_state: manage_local_profiles::State,
    mappings_state: mappings::State,
    input_state: input_screen::State,
    pad_config_state: screens::pad_config::State,
    test_lights_state: test_lights::State,
    overscan_adjustment_state: overscan_adjustment::State,
    smx_assign_state: screens::smx_assign::State,
    /// Latched while a same-jumper SMX conflict is being auto-prompted, so the
    /// assignment screen is only opened once per conflict episode (cleared when
    /// the conflict resolves). See `App::maybe_autoprompt_smx_assign`.
    smx_autoprompt_latched: bool,
    smx_options_light_preview: deadsync_smx::OptionsLightPreview,
    smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview,
    player_options_state: Option<crate::player_options::PlayerOptionsState>,
    player_options_layout: Option<PlayerOptionsLayoutFactory>,
    startup_load: StartupLoad,
    startup_screen: Box<StartupScreen>,
    transitions: ScreenTransitionMount,
    attract: Option<attract_demo::AttractRuntime>,
    select_profile_state: <ActiveTheme as ThemeProfilePicker>::ProfilePickerState,
    select_color_state: Option<select_color::State>,
    arrowcloud_login_state: screens::arrowcloud_login::State,
    groovestats_login_state: screens::groovestats_login::State,
    select_style_state: select_style::State,
    select_play_mode_state: select_mode::State,
    selection_presentation: Option<Box<dyn deadsync_theme::selection::SelectionPresentation<Actor>>>,
    music_wheel: Option<Box<dyn deadsync_theme::selection::MusicWheelPresentation<Actor>>>,
    profile_load_state: profile_load::State,
    select_music_state: select_music::State,
    stage_launch: StageLaunch<StageSelection>,
    select_course_state: select_course::State,
    sandbox_state: sandbox::State,
    evaluation_state: EvaluationState,
    evaluation_overview: Option<evaluation_views::ResultOverview>,
    evaluation_origin: EvaluationOrigin,
    evaluation_stage: Option<EvaluationStage>,
    evaluation_capture: EvaluationCapture,
    course_evaluation: evaluation_views::CourseEvaluationPages,
    evaluation_summary_state: evaluation_summary::State,
    initials_state: initials::State,
    gameover_state: gameover::State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InputRoutePolicy {
    only_dedicated_menu_buttons: bool,
    keyboard_features: bool,
    smx_input: bool,
    smx_panel_lights: bool,
}

impl InputRoutePolicy {
    const fn from_config(cfg: &config::app_config::Config) -> Self {
        Self {
            only_dedicated_menu_buttons: cfg.only_dedicated_menu_buttons,
            keyboard_features: cfg.keyboard_features,
            smx_input: cfg.smx_input,
            smx_panel_lights: cfg.smx_panel_lights,
        }
    }

    fn from_runtime() -> Self {
        let cfg = config::runtime::input_routing_config();
        Self {
            only_dedicated_menu_buttons: cfg.only_dedicated_menu_buttons,
            keyboard_features: cfg.keyboard_features,
            smx_input: cfg.smx_input,
            smx_panel_lights: cfg.smx_panel_lights,
        }
    }
}

/// Pure-ish container for the high-level game state.
/// This keeps screen flow, timing and UI state separate from the window/renderer shell.
pub struct AppState {
    shell: ShellState,
    screens: ScreensState,
    session: SessionState,
    pending_stage: Option<StageStart>,
    coin: crate::coin::State,
    gameplay_offset_save_prompt: Option<GameplayOffsetSavePrompt>,
    play_input_policy: InputRoutePolicy,
}

// Gameplay preparation loads Lua and builds the stage on the worker stack.
// Debug builds need room for the stage's large temporaries as well as Lua calls.
const GAMEPLAY_PREPARE_STACK_BYTES: usize = 32 * 1024 * 1024;

struct PendingGameplayInit {
    receiver: std::sync::mpsc::Receiver<Result<GameplayState, String>>,
    finish: PendingGameplayFinish,
    loading: Option<SongLuaLoading>,
    stage_card: Option<StageCardVisit>,
    ready: Option<Box<GameplayState>>,
}

impl PendingGameplayInit {
    fn poll(&mut self, now: Instant) -> Result<Option<GameplayState>, String> {
        if self.ready.is_some() {
            return if self.stage_card.as_ref().is_some_and(|card| !card.finished(now)) {
                Ok(None)
            } else {
                Ok(self.ready.take().map(|state| *state))
            };
        }
        let stage = match self.receiver.try_recv() {
            Ok(result) => result?,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err("Gameplay preparation worker stopped without returning a state".into());
            }
        };
        if let Some(card) = &mut self.stage_card {
            card.mark_ready(now);
            if !card.finished(now) {
                self.ready = Some(Box::new(stage));
                return Ok(None);
            }
        }
        Ok(Some(stage))
    }
}

enum PendingGameplayFinish {
    Gameplay(GameplayInitFinish),
    Practice(PracticeInitFinish),
}

struct PracticeInitFinish {
    started: Instant,
    payload_ms: f64,
    config: config::app_config::Config,
    init: crate::gameplay_runtime::PracticeInit,
    edit_snapshot: Option<PracticeEditSnapshot>,
}

struct GameplayPreload {
    song_path: PathBuf,
    requested_chart_ixs: Vec<usize>,
    gameplay_song: Vec<GameplayChartData>,
    song_lua: crate::gameplay_entry::PreparedGameplaySongLua,
    song_lua_mode: config::options::SongLuaMode,
    payload_ms: f64,
    elapsed_ms: f64,
}

struct PendingGameplayPreload {
    receiver: std::sync::mpsc::Receiver<Result<GameplayPreload, String>>,
    ready: Option<Result<GameplayPreload, String>>,
    enter_requested: bool,
    loading: Option<SongLuaLoading>,
}

#[inline(always)]
const fn holds_select_music_frame(
    screen: CurrentScreen,
    enter_requested: bool,
    preload_ready: bool,
) -> bool {
    matches!(screen, CurrentScreen::SelectMusic) && enter_requested && !preload_ready
}

struct GameplayInitFinish {
    started: Instant,
    entry_started: Instant,
    payload_ms: f64,
    restart: bool,
    lua_reload: bool,
    reused_payload: bool,
    config: config::app_config::Config,
}

fn evaluation_context_view(
    policy: EvaluationPolicyView,
    profile: &profile_data::MusicProfileSnapshot,
) -> EvaluationContextView {
    let profiles = &profile.scorebox;
    let judgment_palettes = deadsync_config::judgment_palettes::runtime_catalog(
        ActiveTheme::JUDGMENT_PRESET,
    );
    EvaluationContextView {
        policy,
        play_style: profiles.play_style,
        player_side: profiles.player_side,
        players: std::array::from_fn(|player_idx| {
            let player = &profiles.sides[player_idx];
            let side = if profiles.play_style.player_count() >= 2 {
                profile_data::player_side_for_index(player_idx)
            } else {
                profiles.player_side
            };
            let runtime_profile = profile_data::compat::get_for_side(side);
            EvaluationPlayerView {
                joined: player.joined,
                guest: player.guest,
                avatar_texture_key: profile.avatar_texture_keys[player_idx]
                    .as_ref()
                    .map(ToString::to_string),
                display_name: player.display_name.to_string(),
                groovestats_linked: !player.leaderboard.api_key().trim().is_empty(),
                arrowcloud_linked: !player.leaderboard.arrowcloud_api_key().trim().is_empty(),
                judgment_palette: judgment_palettes
                    .resolve(runtime_profile.judgment_palette_id.as_deref()),
            }
        }),
    }
}

fn build_course_summary_eval_state(
    stage: &stage_stats::StageSummary,
    routine_shared: Option<&stage_stats::PlayerStageSummary>,
    course_graph_stages: &[Vec<deadsync_theme::views::CourseGraphStageView>; MAX_PLAYERS],
    active_color_index: i32,
    config: &config::app_config::Config,
    mounted_overview: bool,
) -> CourseEvaluationPage {
    let profile = profile_data::runtime_music_profile_snapshot(
        config.enable_groovestats,
        config.enable_arrowcloud,
        config.auto_populate_gs_scores,
    );
    let profiles = course_summary_profiles(stage, profile.scorebox.play_style, profile.scorebox.player_side);
    let evaluation_stage = EvaluationStage::from_stage_result(
        stage,
        profiles.each_ref().map(|profile| {
            profile.as_ref().map(|(side, profile)| (*side, profile.scroll_speed))
        }),
    );
    let scores = build_course_summary_score_info(
        stage,
        routine_shared,
        course_graph_stages,
        profile.scorebox.play_style,
        &profiles,
    ).into();
    let routine_percent = routine_shared.map(|shared| shared.score_percent);
    let overview = evaluation_views::prepare_overview(
        mounted_overview, &scores, routine_percent, None, profile.scorebox.play_style,
        profile.scorebox.player_side,
    );
    let capture = EvaluationCapture::from_scores(&scores);
    let state = ActiveTheme::init_course_evaluation(
        scores,
        routine_percent,
        stage.duration_seconds,
        evaluation_context_view(
            evaluation_views::EvaluationFramePolicy::from_config(config).context(),
            &profile,
        ),
        active_color_index,
    );
    CourseEvaluationPage {
        view: state,
        overview,
        stage: evaluation_stage,
        capture,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GameplayBannerSyncKey {
    screen: CurrentScreen,
    window_px: (u32, u32),
    mode: config::theme::GameplayBannerMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PostSelectStageKey {
    stage_count: usize,
    hidden_count: usize,
    show_individual: bool,
    video_banners: bool,
}

fn sync_gameplay_banners(
    media: &mut DynamicMedia,
    assets: &mut RenderAssets,
    backend: &mut renderer_backend::Backend,
    state: &GameplayState,
    mode: config::theme::GameplayBannerMode,
) {
    let visible_paths: SmallVec<[&Path; 2]> = state.presentation.visible_banner_paths(&state.stage)
        .into_iter()
        .flatten()
        .collect();
    let desired_paths = if mode.looped().is_some() {
        independent_banner_video_paths(&visible_paths, gameplay_background_video_path(state))
    } else {
        SmallVec::new()
    };
    media.sync_active_banner_videos(
        assets,
        backend,
        &desired_paths,
        mode.looped().unwrap_or(false),
    );
}

fn prewarm_gameplay_banners(
    media: &mut DynamicMedia,
    assets: &mut RenderAssets,
    backend: &mut renderer_backend::Backend,
    state: &GameplayState,
    mode: config::theme::GameplayBannerMode,
) {
    let visible_paths: SmallVec<[&Path; 2]> = state.presentation.visible_banner_paths(&state.stage)
        .into_iter()
        .flatten()
        .collect();

    // A gameplay entry or restart owns a fresh playback interval. Retire menu or
    // previous-attempt decoders before restoring the first-frame posters.
    media.sync_active_banner_videos(assets, backend, &[], false);
    for path in &visible_paths {
        if deadlib_assets::dynamic::is_dynamic_video_path(path) {
            if let Err(e) =
                deadsync_assets::dynamic_media::set_banner_texture_for_path(
                    assets, backend, path, banner_cache_options(),
                )
            {
                warn!(
                    "Failed to reset gameplay banner poster '{}': {e:?}",
                    path.display()
                );
            }
        } else {
            media_cache::ensure_banner_texture(assets, backend, path, banner_cache_options);
        }
    }
    if let Some(looped) = mode.looped() {
        let desired_paths =
            independent_banner_video_paths(&visible_paths, gameplay_background_video_path(state));
        media.sync_active_banner_videos(assets, backend, &desired_paths, looped);
    }
}

fn gameplay_background_video_path(state: &GameplayState) -> Option<&Path> {
    let background = state.presentation.background();
    background.background_allow_video
        .then_some(background.current_background_path.as_deref())
        .flatten()
        .filter(|path| deadlib_assets::dynamic::is_dynamic_video_path(path))
}

fn independent_banner_video_paths<'a>(
    visible_paths: &[&'a Path],
    background_video_path: Option<&Path>,
) -> SmallVec<[&'a Path; 2]> {
    visible_paths
        .iter()
        .copied()
        .filter(|path| Some(*path) != background_video_path)
        .collect()
}

fn prewarm_gameplay_text_layout_cache(
    assets: &RenderAssets,
    metrics: &Metrics,
    cache: &mut compose::TextLayoutCache,
    compose_scratch: &mut compose::ComposeScratch,
    actor_scratch: &mut Vec<Actor>,
    state: &mut GameplayState,
    config: &config::app_config::Config,
    edit_measure_text: bool,
) {
    let started = Instant::now();
    // Gameplay prewarm owns the whole cache for the next song, so start from an
    // empty working set instead of scan-pruning stale entries from older screens.
    cache.clear();
    cache.configure(GAMEPLAY_TEXT_LAYOUT_CACHE_LIMIT);
    cache.begin_frame_stats(true);
    compose_scratch.clear_retained_frames();

    state.stage.prewarm_song_texture_bindings(assets);
    state.presentation.refresh_frame(&mut state.stage, config);
    state.presentation.prewarm_assets();
    let fonts = assets.fonts();
    // Build the representative opening frame in the App-owned actor buffer.
    // Any song-specific capacity growth is therefore paid at this transition
    // boundary and retained for the first live frame instead of being repeated
    // in a temporary Vec and then again during gameplay.
    actor_scratch.clear();
    let segments = crate::gameplay_runtime::push_actors(
        actor_scratch,
        state,
        assets,
        GameplayRenderView::default(),
        arrow_effect_time_seconds(started),
        (),
    );
    let actor_segments = segments.segments(state.song_frame(), actor_scratch);
    let mut render = compose::build_passes(
        actor_segments,
        state.render_targets(),
        [0.0, 0.0, 0.0, 1.0],
        metrics,
        fonts,
        0.0,
        cache,
        compose_scratch,
        assets.texture_context(),
        Some(state.actor_resources()),
    );
    compose_scratch.recycle_frame(&mut render);
    actor_scratch.clear();
    state.presentation.prewarm_text(
        &state.stage, &state.lobby_session,
        GameplayTextPrewarm { cache, scratch: compose_scratch, assets, edit_measure_text },
    );
    // Keep a bounded song-local allowance for genuinely dynamic values. Reserving
    // it here avoids layout-arena growth and all pruning during live gameplay.
    cache.lock_growth_with_reserve(GAMEPLAY_TEXT_LAYOUT_LIVE_RESERVE);

    let stats = cache.frame_stats();
    let actor_resources = state.actor_resources().stats();
    let retained_frames = compose_scratch.retained_frame_stats();
    debug!(
        "Gameplay cache prewarm: text_entries={} shared={} actor_textures={} actor_misses={} actor_saturated={} retained_entries={} retained_misses={} retained_saturated={} elapsed_ms={:.3}",
        stats.owned_entries,
        stats.shared_aliases,
        actor_resources.textures,
        actor_resources.texture_misses,
        actor_resources.texture_saturated,
        retained_frames.entries,
        retained_frames.misses,
        retained_frames.saturated,
        started.elapsed().as_secs_f64() * 1000.0,
    );
    compose_scratch.reset_retained_frame_stats();
}

#[inline(always)]
fn arrow_effect_time_seconds(at: Instant) -> f64 {
    deadlib_platform::uptime::since_start(at).as_secs_f64()
}

fn app_path_view(path: PathBuf) -> AppPathView {
    AppPathView {
        display: Arc::from(deadlib_platform::dirs::path_shorthand(&path)),
        path,
    }
}

fn wheel_banner_path(entry: Option<&MusicWheelEntry>) -> Option<PathBuf> {
    match entry {
        Some(MusicWheelEntry::Song(song)) => song.banner_path.clone(),
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => {
            banner_path.as_deref().map(Path::to_path_buf)
        }
        Some(MusicWheelEntry::Random(_)) | None => None,
    }
}

fn app_paths_view(dirs: &AppDirs) -> AppPathsView {
    AppPathsView {
        data: app_path_view(dirs.data_dir.clone()),
        cache: app_path_view(dirs.cache_dir.clone()),
        songs: app_path_view(dirs.songs_dir()),
        courses: app_path_view(dirs.courses_dir()),
        profiles: app_path_view(dirs.profiles_root()),
        screenshots: app_path_view(dirs.screenshots_dir()),
        log_file: app_path_view(dirs.log_path()),
        config_file: app_path_view(dirs.config_path()),
    }
}

/// Texture key for a pack's banner.
///
/// Derived from the pack id rather than the URL: ids are short, stable, and
/// bounded by the catalog, where URLs are long and would leak one entry of
/// unreclaimable texture metadata each (deadlib-assets has no
/// `remove_texture_dims`).
fn pack_banner_texture_key(pack_id: u64) -> String {
    format!("smo-banner/{pack_id}")
}

fn options_song_pack_view() -> Vec<OptionsSongPackView> {
    deadsync_simfile::runtime_cache::get_song_cache()
        .iter()
        .map(|pack| OptionsSongPackView {
            group_name: pack.group_name.clone(),
            display_name: pack.name.clone(),
            songs: pack.songs.clone(),
        })
        .collect()
}

fn options_pack_sync_view() -> OptionsPackSyncView {
    let play_style = profile::get_session_play_style();
    let max_difficulty = deadsync_chart::STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    OptionsPackSyncView {
        target_chart_type: play_style.chart_type().to_owned(),
        preferred_difficulty_index: profile::get()
            .last_played(play_style)
            .difficulty_index
            .min(max_difficulty),
    }
}

fn noteskin_catalog_view(dirs: &AppDirs) -> NoteskinCatalogView {
    let roots = dirs.noteskin_roots();
    let game = if profile::get_session_play_style().is_pump() {
        "pump"
    } else {
        "dance"
    };
    let mut names = deadsync_noteskin::itg::discover_skins(&roots, game);
    if game == "dance" {
        for pack in deadsync_assets::noteskin::pack_catalog().iter() {
            for skin in &pack.manifest.skins {
                if !names.contains(&skin.id) {
                    names.push(skin.id.clone());
                }
            }
        }
    }
    NoteskinCatalogView { names }
}

const fn bookkeeping_view(bookkeeping: crate::coin::Bookkeeping) -> BookkeepingView {
    BookkeepingView {
        coins_inserted: bookkeeping.coins_inserted,
        credits_spent: bookkeeping.credits_spent,
        plays_started: bookkeeping.plays_started,
        stages_played: bookkeeping.stages_played,
    }
}

fn options_init_view(
    dirs: &AppDirs,
    audio: AudioOptionsView,
    bookkeeping: crate::coin::Bookkeeping,
    layout: deadsync_theme::system_options::SystemOptionsLayout,
) -> OptionsInitView {
    OptionsInitView {
        config: config::runtime::get(),
        split_graphics: layout.split_graphics,
        service_order: layout.service_order,
        page_timing: layout.timing,
        judgment_palettes: (*deadsync_config::judgment_palettes::runtime_catalog(
            ActiveTheme::JUDGMENT_PRESET,
        ))
        .clone(),
        updater_capabilities: updater::capabilities(),
        app_paths: app_paths_view(dirs),
        audio,
        graphics: graphics::options_graphics_view(),
        song_packs: options_song_pack_view(),
        pack_sync: options_pack_sync_view(),
        noteskins: noteskin_catalog_view(dirs),
        machine_player_options: profile::machine_common_player_options(),
        smx_assignment: crate::smx_config::smx_assignment_view(),
        smx_gifs: crate::smx_config::smx_gif_catalog_view(),
        score_import_profiles: crate::options_runtime::score_import_profiles(),
        bookkeeping: bookkeeping_view(bookkeeping),
    }
}

impl ScreensState {
    fn select_color(&self) -> &select_color::State {
        self.select_color_state.as_ref().expect("Select Color is mounted")
    }

    fn select_color_mut(&mut self) -> &mut select_color::State {
        self.select_color_state.as_mut().expect("Select Color is mounted")
    }

    fn advance_session_end_entry(&mut self, delta: f32) {
        if matches!(
            self.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials | CurrentScreen::GameOver
        )
            && let Some(ending) = self.session_end.as_mut()
        {
            ending.advance_entry(self.current_screen, delta);
        }
    }

    fn wheel(
        &self,
        screen: CurrentScreen,
    ) -> Option<&dyn deadsync_theme::selection::MusicWheelPresentation<Actor>> {
        if screen == CurrentScreen::SelectMusic
            && let Some(wheel) = self.music_wheel.as_deref()
        {
            return Some(wheel);
        }
        self.selection_presentation.as_deref().map(|selection| {
            selection as &dyn deadsync_theme::selection::MusicWheelPresentation<Actor>
        })
    }

    fn wheel_mut(
        &mut self,
        screen: CurrentScreen,
    ) -> Option<&mut dyn deadsync_theme::selection::MusicWheelPresentation<Actor>> {
        if screen == CurrentScreen::SelectMusic
            && let Some(wheel) = self.music_wheel.as_deref_mut()
        {
            return Some(wheel);
        }
        self.selection_presentation.as_deref_mut().map(|selection| {
            selection as &mut dyn deadsync_theme::selection::MusicWheelPresentation<Actor>
        })
    }

    fn new(
        dirs: &AppDirs,
        color_index: i32,
        preferred_difficulty_index: usize,
        dedicated_three_key_nav: bool,
        audio_options: AudioOptionsView,
        bookkeeping: crate::coin::Bookkeeping,
        mount: ThemeMount,
    ) -> Self {
        let menu_state = (mount.title)(color_index);

        let select_profile_state = ActiveTheme::init_profile_picker(
            crate::local_profiles::picker_view(),
            ProfilePickerContext {
                color_index,
                joined: None,
                fast_switch: false,
            },
        );

        let select_flow_view = crate::select_flow::runtime_view();
        let select_color_state = mount.session_screen_support.show_select_color.then(|| {
            let mut view = select_flow_view.clone();
            view.color_index = color_index;
            select_color::init(view)
        });

        let arrowcloud_login_state =
            screens::arrowcloud_login::init(color_index, dedicated_three_key_nav);

        let groovestats_login_state =
            screens::groovestats_login::init(color_index, dedicated_three_key_nav);

        let mut select_music_state = select_music::init_placeholder();
        select_music_state.active_color_index = color_index;
        select_music_state.preferred_difficulty_index = preferred_difficulty_index;
        select_music_state.selected_steps_index = preferred_difficulty_index;

        let mut select_course_state =
            crate::profile_load::prepare_course_screen();
        select_course_state.active_color_index = color_index;

        let mut select_style_state = select_style::init(select_flow_view.clone());
        select_style_state.active_color_index = color_index;

        let mut select_play_mode_state = select_mode::init(select_flow_view);
        select_play_mode_state.active_color_index = color_index;

        let mut profile_load_state = profile_load::init();
        profile_load_state.active_color_index = color_index;

        let system_options_presentation = mount.system_options;
        let options_layout = system_options_presentation
            .as_ref()
            .map_or_else(Default::default, |presentation| presentation.layout());
        let mut options_state =
            options::init(options_init_view(dirs, audio_options, bookkeeping, options_layout));
        options_state.active_color_index = color_index;

        let mut content_browser_state = content_browser::init();
        content_browser_state.active_color_index = color_index;
        let mut credits_state = credits::init();
        credits_state.active_color_index = color_index;

        let mut manage_local_profiles_state =
            manage_local_profiles::init(crate::local_profiles::view());
        manage_local_profiles_state.active_color_index = color_index;

        let mut mappings_state = mappings::init(crate::mappings::runtime_view());
        mappings_state.active_color_index = color_index;

        let mut input_state = input_screen::init();
        input_state.active_color_index = color_index;

        let mut test_lights_state = test_lights::init();
        test_lights_state.active_color_index = color_index;

        let mut overscan_adjustment_state = overscan_adjustment::init();
        overscan_adjustment_state.active_color_index = color_index;

        let mut smx_assign_state = screens::smx_assign::init();
        smx_assign_state.active_color_index = color_index;

        let evaluation_state =
            ActiveTheme::init_evaluation(Default::default(), Default::default(), color_index);

        let mut evaluation_summary_state = evaluation_summary::init(
            deadsync_theme_simply_love::views::PostSongRuntimeView::default(),
        );
        evaluation_summary_state.active_color_index = color_index;

        let mut initials_state =
            initials::init(deadsync_theme_simply_love::views::PostSongRuntimeView::default());
        initials_state.active_color_index = color_index;

        let mut gameover_state =
            gameover::init(deadsync_theme_simply_love::views::PostSongRuntimeView::default());
        gameover_state.active_color_index = color_index;

        Self {
            current_screen: CurrentScreen::Init,
            menu_state,
            gameplay_state: None,
            practice_state: None,
            gameplay_score_cursor: crate::gameplay_runtime::ScoreRuntimeCursor::default(),
            gameplay_telemetry: crate::gameplay_runtime::GameplayTelemetryCursor::default(),
            options_state,
            system_options_presentation,
            content_browser_state,
            credits_state,
            manage_local_profiles_state,
            mappings_state,
            input_state,
            pad_config_state: {
                let mut s = screens::pad_config::init();
                s.active_color_index = color_index;
                s
            },
            test_lights_state,
            overscan_adjustment_state,
            smx_assign_state,
            smx_autoprompt_latched: false,
            smx_options_light_preview: deadsync_smx::OptionsLightPreview::default(),
            smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview::default(),
            player_options_state: None,
            player_options_layout: mount.player_options,
            startup_load: StartupLoad::default(),
            startup_screen: (mount.startup)(color_index),
            transitions: mount.transitions,
            attract: mount.attract.map(attract_demo::AttractRuntime::new),
            gameplay_outro: None,
            evaluation_departure: None,
            stage_presentation: mount.stage,
            stage_card: mount.stage_card,
            session_end: mount.session_end.map(crate::post_game::SessionEndRuntime::new),
            session_screen_support: mount.session_screen_support,
            select_profile_state,
            select_color_state,
            arrowcloud_login_state,
            groovestats_login_state,
            select_style_state,
            select_play_mode_state,
            selection_presentation: mount.selection,
            music_wheel: mount.music_wheel,
            profile_load_state,
            select_music_state,
            stage_launch: StageLaunch::default(),
            select_course_state,
            sandbox_state: sandbox::init(),
            evaluation_state,
            evaluation_overview: None,
            evaluation_origin: EvaluationOrigin::Song,
            evaluation_stage: None,
            evaluation_capture: EvaluationCapture::default(),
            course_evaluation: Default::default(),
            evaluation_summary_state,
            initials_state,
            gameover_state,
        }
    }

    fn step_idle(
        &mut self,
        delta_time: f32,
        now: Instant,
        session: &SessionState,
        premium_seconds_left: Option<u32>,
        asset_manager: &RenderAssets,
        audio: &mut deadsync_audio_stream::AudioControl,
        gameplay_sfx: &GameplaySfx,
        music_clock: &mut deadsync_audio_stream::MusicClock,
        smx_assignment: Option<&SmxAssignmentView>,
        effects: &mut Vec<ThemeEffect>,
    ) {
        if matches!(
            self.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials | CurrentScreen::GameOver
        )
            && let Some(ending) = self.session_end.as_mut()
        {
            if let Some(effect) = ending.advance(self.current_screen, delta_time) {
                effects.push(effect);
            }
            return;
        }
        let (effect, _) = match self.current_screen {
            CurrentScreen::Gameplay => unreachable!("gameplay has its own frame handoff"),
            CurrentScreen::Practice => {
                if let Some(ps) = self.practice_state.as_mut() {
                    crate::gameplay_runtime::update_practice(
                        ps,
                        delta_time,
                        audio,
                        gameplay_sfx,
                        music_clock,
                        &mut self.gameplay_score_cursor,
                        effects,
                    );
                }
                (None, false)
            }
            CurrentScreen::Init => {
                let effect = if self.startup_load.is_loading() {
                    self.startup_load.complete_if_finished();
                    ThemeEffect::None
                } else if let Some(intro) = self.attract.as_mut() {
                    if intro.timeline.demonstration().is_none() && intro.timeline.advance(delta_time) {
                        ThemeEffect::NavigateNoFade(CurrentScreen::Menu)
                    } else {
                        ThemeEffect::None
                    }
                } else {
                    self.startup_screen.advance_intro(delta_time)
                };
                (Some(effect), false)
            }
            CurrentScreen::Options => {
                options::update(
                    &mut self.options_state,
                    delta_time,
                    asset_manager,
                    smx_assignment.expect("Options requires the live SMX assignment view"),
                    effects,
                );
                (None, false)
            }
            CurrentScreen::ContentBrowser => {
                content_browser::update(&mut self.content_browser_state, delta_time);
                (None, false)
            }
            CurrentScreen::Credits => {
                credits::update(&mut self.credits_state, delta_time);
                (None, false)
            }
            CurrentScreen::ManageLocalProfiles => {
                manage_local_profiles::update(
                    &mut self.manage_local_profiles_state,
                    delta_time,
                    effects,
                );
                (None, false)
            }
            CurrentScreen::Mappings => (
                Some(mappings::update(&mut self.mappings_state, delta_time)),
                false,
            ),
            CurrentScreen::Input => (
                input_screen::update(&mut self.input_state, delta_time),
                false,
            ),
            CurrentScreen::ConfigurePads => (
                screens::pad_config::update(&mut self.pad_config_state, delta_time),
                false,
            ),
            CurrentScreen::TestLights => (
                test_lights::update(&mut self.test_lights_state, delta_time),
                false,
            ),
            CurrentScreen::OverscanAdjustment => {
                overscan_adjustment::update(&mut self.overscan_adjustment_state, delta_time);
                (None, false)
            }
            CurrentScreen::SmxAssignPads => {
                screens::smx_assign::update(
                    &mut self.smx_assign_state,
                    delta_time,
                    smx_assignment.expect("SMX assignment requires the live assignment view"),
                    effects,
                );
                (None, false)
            }
            CurrentScreen::PlayerOptions => {
                if let Some(state) = self.player_options_state.as_mut() {
                    state.update(delta_time, asset_manager, effects);
                }
                (None, false)
            }
            CurrentScreen::Sandbox => {
                sandbox::update(&mut self.sandbox_state, delta_time);
                (None, false)
            }
            CurrentScreen::SelectProfile => {
                ActiveTheme::update_profile_picker(&mut self.select_profile_state, delta_time);
                (None, false)
            }
            CurrentScreen::SelectColor => {
                select_color::update(self.select_color_mut(), delta_time);
                (None, false)
            }
            CurrentScreen::ArrowCloudLogin => {
                screens::arrowcloud_login::update(
                    &mut self.arrowcloud_login_state,
                    delta_time,
                    effects,
                );
                (None, false)
            }
            CurrentScreen::GrooveStatsLogin => {
                screens::groovestats_login::update(
                    &mut self.groovestats_login_state,
                    delta_time,
                    effects,
                );
                (None, false)
            }
            CurrentScreen::SelectStyle => (
                select_style::update(&mut self.select_style_state, delta_time),
                false,
            ),
            CurrentScreen::SelectPlayMode => (
                select_mode::update(&mut self.select_play_mode_state, delta_time),
                false,
            ),
            CurrentScreen::ProfileLoad => (
                profile_load::update(&mut self.profile_load_state, delta_time),
                false,
            ),
            CurrentScreen::Evaluation => {
                let (session_elapsed, _) =
                    ActiveTheme::evaluation_elapsed_times(&self.evaluation_state);
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                ActiveTheme::sync_evaluation_elapsed(
                    &mut self.evaluation_state,
                    session_elapsed,
                    gameplay_elapsed,
                );
                (
                    Some(ActiveTheme::update_evaluation(&mut self.evaluation_state, delta_time)),
                    false,
                )
            }
            CurrentScreen::EvaluationSummary => {
                evaluation_summary::update(&mut self.evaluation_summary_state, delta_time);
                (None, false)
            }
            CurrentScreen::Initials => {
                initials::update(&mut self.initials_state, delta_time, effects);
                (None, false)
            }
            CurrentScreen::GameOver => (
                gameover::update(&mut self.gameover_state, delta_time),
                false,
            ),
            CurrentScreen::SelectMusic => {
                let (session_elapsed, _) = select_music::elapsed_times(&self.select_music_state);
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                select_music::sync_elapsed(
                    &mut self.select_music_state,
                    session_elapsed,
                    gameplay_elapsed,
                );
                select_music::sync_premium_free_countdown(
                    &mut self.select_music_state,
                    premium_seconds_left,
                );
                if premium_seconds_left.is_some()
                    && !select_music::has_selectable_songs(&self.select_music_state)
                {
                    (Some(ThemeEffect::Navigate(CurrentScreen::Menu)), false)
                } else {
                    select_music::update(
                        &mut self.select_music_state,
                        delta_time,
                        smx_assignment.expect("Select Music requires the live SMX assignment view"),
                        effects,
                    );
                    (None, false)
                }
            }
            CurrentScreen::SelectCourse => {
                if let Some(start) = session.session_start_time {
                    select_course::sync_session_elapsed(
                        &mut self.select_course_state,
                        now.duration_since(start).as_secs_f32(),
                    );
                }
                select_course::update(&mut self.select_course_state, delta_time, effects);
                (None, false)
            }
            CurrentScreen::Menu => (
                Some(self.menu_state.update(delta_time, MainMenuPhase::Active)),
                false,
            ),
        };
        if let Some(effect) = effect {
            effect.append_to(effects);
        }
    }
}

impl AppState {
    fn clear_course_runtime(&mut self) {
        self.session.clear_course_runtime();
        self.screens.course_evaluation.reset();
    }

    fn new(
        dirs: &AppDirs,
        cfg: config::app_config::Config,
        profile_data: profile_data::Profile,
        overlay_mode: u8,
        color_index: i32,
        audio_options: AudioOptionsView,
        theme: ThemeMount,
    ) -> Self {
        let play_style = profile::get_session_play_style();
        let preferred = deadsync_profile::preferred_difficulty_index(&profile_data, play_style);

        let shell = ShellState::new(&cfg, overlay_mode);
        space::set_current_metrics(shell.metrics);
        let session = SessionState::new(preferred, profile::combo_carry());
        let coin = crate::coin::State::load(dirs.bookkeeping_path());
        let screens = ScreensState::new(
            dirs,
            color_index,
            preferred,
            cfg.three_key_navigation && cfg.only_dedicated_menu_buttons,
            audio_options,
            coin.bookkeeping(),
            theme,
        );

        Self {
            shell,
            screens,
            session,
            pending_stage: None,
            coin,
            gameplay_offset_save_prompt: None,
            play_input_policy: InputRoutePolicy::from_config(&cfg),
        }
    }
}

pub struct App {
    dirs: AppDirs,
    theme_resources: SupplementalResources,
    gameplay_presentation: GameplayPresentationMount,
    practice_gameplay_presentation: GameplayPresentationMount,
    screenshots_dir: PathBuf,
    input: logical_input::keymap::InputState,
    pending_inputs: PendingInputs,
    settled_input: InputBoundary,
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    keyboard_handover: crate::keyboard_handover::KeyboardHandover,
    window: Option<Arc<Window>>,
    backend: Option<renderer_backend::Backend>,
    backend_type: BackendType,
    _idle_inhibitor: deadlib_platform::idle_inhibit::IdleInhibitor,
    fsr_monitor: fsr_input::Monitor,
    /// Whether the Configure Pads screen currently has FSR live-reads enabled,
    /// so `set_active` only toggles on screen enter/leave (not every frame).
    fsr_pads_active: bool,
    /// App-owned source of truth for SMX managed-config resolution + the active
    /// marker (mirrored to the Song Select screen each frame). See
    /// [`pad_config_sync`].
    pad_config_sync: pad_config_sync::PadConfigSync,
    lights: lights::Manager,
    gameplay_lights: lights::gameplay::GameplayLightTracker,
    /// Whether the preceding frame had a physical lighting consumer or the
    /// local test-light visualization. Disabled output is torn down once, then
    /// the whole lighting transaction stays idle until a consumer returns.
    lighting_active: bool,
    smx_panels: SmxPanelDriver,
    /// Last per-slot pad-light brightness pushed to the SMX crate (`[P1, P2]`),
    /// cached so the resolve-and-push only fires when the value actually changes.
    smx_light_brightness: [u8; 2],
    /// Preloaded SMX pad GIF animations, decoded once on first use (the pad-gifs
    /// option toggling on). `None` until then; never loaded on the gameplay path.
    smx_gifs: Option<std::sync::Arc<deadsync_smx::gifs::GifRegistry>>,
    /// Background state last pushed to `smx_panels`, so the
    /// per-frame sync only does lookups when the toggle, screen role, pack, or
    /// current song change. Reset on a song rescan, so a recycled `Arc`
    /// pointer can't be mistaken for the same song.
    smx_bg_synced: Option<SmxAnimationSyncKey>,
    /// Per-slot blackout state last sent to the SMX lights worker; `[P1_slot, P2_slot]`.
    smx_blackout_synced: [bool; 2],
    /// Decoded per-song / per-pack pad background variants, keyed by their
    /// `smx-pad-lights/` folder and role. An empty vec is the negative entry
    /// (folder scanned, no matching gif) so a folder is touched only once; the
    /// per-song BPM variant is selected from the list per resolution. Cleared
    /// when the song cache is rescanned. Only grows with folders visited.
    smx_scoped_bg_cache: std::collections::HashMap<
        (PathBuf, &'static str),
        Vec<deadsync_smx::gifs::BackgroundVariant>,
    >,
    /// Song-cache generation the scoped cache was built against; a change means
    /// a rescan, so the scoped cache is dropped (files may have changed).
    smx_scoped_bg_generation: u64,
    /// Cache of `MatchColorToDifficulty`-tinted backgrounds, keyed by (pack,
    /// role, difficulty). Holds the theme color index and difficulty color
    /// scheme the tint was computed against alongside the `Arc`, so a stale
    /// entry is detected and recomputed on next use rather than pruned eagerly;
    /// at most one entry lives per (pack, role, difficulty) at a time.
    smx_difficulty_tint_cache: std::collections::HashMap<
        (String, &'static str, &'static str),
        (
            i32,
            deadsync_theme::color::DifficultyColorScheme,
            std::sync::Arc<deadsync_smx::gifs::FullPadAnim>,
        ),
    >,
    asset_manager: RenderAssets,
    option_previews: option_previews::Service,
    /// The reader's noteskin for the Content Browser's chart preview.
    browser_skin: browser_skin::Service,
    dynamic_media: DynamicMedia,
    arena: Option<Box<hard_tech_arena::Runtime>>,
    /// Lazily started after the opt-in feature first receives data. The single
    /// bounded worker decodes off the frame thread and fixed texture keys bound
    /// registry growth for the app lifetime.
    arrowcloud_result_dialog: Option<arrowcloud_result_dialog::Service>,
    arrowcloud_result_ready_scratch: Vec<arrowcloud_result_dialog::ReadyResultDialog>,
    /// Sole application-thread audio command and SFX producer owner.
    audio: deadsync_audio_stream::AudioControl,
    /// Resolved song-lifetime gameplay sounds; replaced at Gameplay/Practice
    /// prewarm and borrowed by hot command submission.
    gameplay_sfx: GameplaySfx,
    gameplay_live_textures: GameplayLiveTextures,
    ui_sfx: audio_requests::UiSfx,
    /// Requestline's new-request sound and the newest arrival for the popup.
    requestline_alerts: requestline_alerts::RequestAlerts,
    /// At most one CPU-only Gameplay or Practice construction job. Song Lua charts build
    /// their retained actor session here so the application thread can
    /// continue pumping the window and rendering the loading frame. The job is
    /// started at the Gameplay transition, has no gameplay-frame miss path or
    /// eviction, and hands ownership back through a one-entry channel. GPU and
    /// audio resources remain application-thread work after completion.
    pending_gameplay_init: Option<PendingGameplayInit>,
    /// Sole-owner handoff at a queued Lua screen boundary. The existing CPU
    /// load worker consumes it; replacement actors retain the same Lua VM.
    pending_song_lua_reload: Option<(deadsync_song_lua::SongLuaLiveScene, deadsync_input::HeldCallbackInputs)>,
    pending_gameplay_lua_inputs: Vec<(InputEvent, Option<deadsync_input::PhysicalInput>)>,
    /// One speculative, CPU-only load owned by the Select Music confirmation
    /// transition. It preloads the selected gameplay chart payload and compiled
    /// song-Lua session. Choosing Player Options drops the handoff; automatic
    /// Gameplay entry consumes it. The bounded worker channel is the only
    /// ownership transfer; an atomic counter publishes baking progress only.
    /// No GPU/audio resource crosses the handoff.
    gameplay_preload: Option<PendingGameplayPreload>,
    /// Sole application-thread reader for played music-position segments.
    /// The callback publishes through a bounded lock-free ring; this retained
    /// reader and its derived map live with `App` and require no global lock.
    music_clock: deadsync_audio_stream::MusicClock,
    /// Optional deterministic shipping-path performance run. The manifest is
    /// parsed before startup; App owns direct Gameplay entry, warmup, capture,
    /// artifact emission, and automatic exit.
    live_case: Option<live_case::LiveCaseRuntime>,
    /// Game-thread-only one-entry cursor for Gameplay banner media intent.
    /// Its session lifetime and fixed capacity require no allocation or
    /// eviction. The first Gameplay/Practice frame warms it; screen, window,
    /// or mode changes replace it, while unfinished media workers bypass it.
    /// Destruction follows `App`. Worst steady-frame work is one compact key
    /// comparison and one pending-work boolean, with no path derivation or
    /// collection.
    gameplay_banner_sync_key: Option<GameplayBannerSyncKey>,
    /// Game-thread-owned compact selection for post-stage presentation and
    /// banner media. It retains at most one index per played stage for the
    /// current Summary/Initials visit and reuses capacity across visits. The
    /// first target frame and policy changes rebuild it; session results cannot
    /// mutate while either target screen is active. There is no eviction or
    /// synchronization, and storage drops with `App`. Existing post-select
    /// tests cover selection semantics. A stable frame compares one fixed key;
    /// no `StageSummary` is cloned, filtered, or destroyed.
    post_select_stage_indices: Vec<usize>,
    post_select_stage_key: Option<PostSelectStageKey>,
    post_select_banners_dirty: bool,
    /// Last immutable runtime configuration snapshot observed by the game
    /// thread. Broad screen view builders consume this canonical value; the
    /// live loop consumes `frame_policy` instead.
    frame_config: config::app_config::Config,
    frame_config_generation: u64,
    /// Compact frame representation rebuilt with `frame_config`, never derived
    /// again on an unchanged frame.
    frame_policy: FramePolicy,
    lighting_profiles: Option<LightingProfiles>,
    select_music_policy: select_music_views::SelectMusicFramePolicy,
    select_course_policy: SelectCourseFramePolicy,
    evaluation_policy: evaluation_views::EvaluationFramePolicy,
    /// Config-derived Select Music state is handed off once per config
    /// generation and once on screen re-entry, then retained by the theme.
    select_music_settings_rebuild: bool,
    /// `GrooveStats` connection changes publish one atomic generation. Stable
    /// Select Music frames avoid locking and cloning the connection status.
    select_music_unlock_status_generation: u64,
    select_music_unlock_rebuild: bool,
    /// Completed unlock directories use an event generation so stable frames
    /// do not lock the download runtime just to observe an empty queue.
    select_music_ready_reload_generation: u64,
    options_song_pack_generation: u64,
    /// Song-cache generation the browser's installed-name list was built from.
    content_browser_song_generation: u64,
    /// Game-thread-owned, app-lifetime updater cursor with one action slot and
    /// `FFmpeg` and Workshop slots. It warms during App construction; atomic
    /// revision reads gate all phase locking, deep cloning, and shell-view
    /// conversion. A miss replaces only the changed slot on an Options frame
    /// or input event; there is no growth, eviction, pruning, cross-thread
    /// mutation, or gameplay-frame destruction. Source revisions provide the
    /// instrumentation, and worst-case refresh work is one clone of each
    /// service's latest published phase. All slots drop at App shutdown.
    updater_view: updater::RuntimeCursor,
    /// Last download row generation integrated into Select Music. Rows are
    /// rebuilt only while the overlay is visible and the worker changes them.
    select_music_download_generation: u64,
    select_music_downloads_visible: bool,
    select_music_shop_generation: u64,
    select_music_shop_visible: bool,
    /// Dirty key for Select Music's Requestline view; see its type.
    select_music_requestline_key: select_music_views::RequestlineRuntimeKey,
    /// Select Music's app-session lobby cursor. The shared cursor contract
    /// documents its ownership, capacity, miss behavior, and instrumentation.
    select_music_lobby: lobby_views::RuntimeCursor,
    /// Game-thread-only, session-lifetime cache of the immutable profile view
    /// shared by the music and course selection screens. The one entry warms
    /// on entry and is checked through one atomic generation read; stable
    /// frames take no profile locks. A miss locks the session and two profiles,
    /// then replaces the entry on a menu frame. There is no scan or eviction;
    /// frame update timing accounts for the bounded rebuild.
    selection_profile_generation: u64,
    selection_profile_policy: Option<(bool, bool, bool)>,
    selection_profile_snapshot: Option<Arc<profile_data::MusicProfileSnapshot>>,
    select_music_profile_rebuild: bool,
    /// Game-thread-only dirty key for the wheel snapshot retained by the
    /// Select Music screen. The session-lifetime cache has one fixed-size
    /// entry and warms on its first frame. A miss performs one bounded
    /// 19-slot rebuild; a hit compares one compact screen token plus profile,
    /// score, and favorite generations without rebuilding or scanning slots.
    /// Hits allocate nothing and take no locks. There is no eviction scan or
    /// gameplay destruction path; leaving marks the retained key stale, and
    /// re-entry replaces it on the menu frame. Existing frame update timing
    /// accounts for rebuild cost.
    select_music_wheel_key: Option<select_music_views::MusicWheelRuntimeKey>,
    select_music_wheel_rebuild: bool,
    /// Game-thread-only, session-lifetime dirty keys for the two retained score
    /// subviews. Each has one entry, warms on the first Select Music frame, and
    /// compares borrowed chart/profile data plus score-cache generations. A
    /// miss rebuilds at most two sides on a menu frame; key hits allocate
    /// nothing and acquire no additional locks. Error retries carry explicit
    /// deadlines. Re-entry marks both stale without gameplay destruction.
    /// Frame update timing accounts for misses; there is no scan or eviction.
    select_music_scorebox_key: Option<select_music_views::ScoreboxRuntimeKey>,
    select_music_leaderboard_key: Option<select_music_views::LeaderboardRuntimeKey>,
    select_music_scorebox_retry_at: Option<Instant>,
    select_music_leaderboard_retry_at: Option<Instant>,
    select_music_score_views_rebuild: bool,
    /// Game-thread-owned Select Course state retains config/profile context
    /// separately from its fixed wheel and score snapshot. Both one-entry
    /// caches warm on the first screen frame and live for the app session.
    /// Stable hits compare compact generations and a screen token without
    /// profile locks, cache locks, cloning, or request construction. A miss
    /// rebuilds at most 19 wheel slots and one score pane on a menu frame. The
    /// retained values are replaced there and destroyed at app shutdown; there
    /// is no growth, scan, eviction, or gameplay-frame destruction. Existing
    /// frame update timing instruments the bounded miss cost.
    select_course_settings_rebuild: bool,
    select_course_profile_rebuild: bool,
    select_course_runtime_key: Option<SelectCourseRuntimeKey>,
    select_course_runtime_rebuild: bool,
    /// Game-thread-owned Evaluation views are split by source. Context shares
    /// the one-entry immutable profile cache used by selection; lobby state is
    /// generation/deadline gated; favorites and scoreboxes each retain one
    /// fixed key. Stable frames allocate nothing and take none of those locks.
    /// Misses rebuild at most two sides on the non-gameplay Evaluation frame,
    /// with leaderboard error retries represented by an explicit deadline.
    /// Submission status has its own three-source generation plus exact display
    /// and automatic-retry deadlines. Entries are replaced on source changes
    /// and destroyed at app shutdown; there is no growth, scan, eviction, or
    /// gameplay-frame destruction. Existing frame-update timing accounts for
    /// each bounded two-player miss; stable hits expose no separate work.
    evaluation_context_rebuild: bool,
    evaluation_lobby: lobby_views::RuntimeCursor,
    evaluation_favorite_key: Option<evaluation_views::EvaluationFavoriteKey>,
    evaluation_favorites_rebuild: bool,
    evaluation_scorebox_key: Option<evaluation_views::EvaluationScoreboxKey>,
    evaluation_scorebox_retry_at: Option<Instant>,
    evaluation_scoreboxes_rebuild: bool,
    evaluation_submission_key: Option<evaluation_views::EvaluationSubmissionKey>,
    evaluation_submission_refresh_at: Option<Instant>,
    evaluation_submission_auto_retry_at: Option<Instant>,
    evaluation_submissions_rebuild: bool,
    /// Song-lifetime joined-Gameplay lobby cursor. Offline songs leave it idle;
    /// joined songs seed it during construction and refresh only on a published
    /// lobby revision or explicit reconnect/countdown deadline.
    gameplay_lobby: lobby_views::RuntimeCursor,
    profile_import: crate::profile_import::Service,
    profile_load: crate::profile_load::Service,
    content_reload: crate::content_reload::Service,
    apply_replaygain: crate::apply_replaygain::Service,
    heart_rate: crate::heart_rate::Runtime,
    twitch: crate::twitch::Runtime,
    requestline: crate::requestline::Runtime,
    twitch_chat: Box<crate::mounted_theme::ChatPresentation>,
    twitch_chat_sides: Option<(CurrentScreen, [bool; MAX_PLAYERS])>,
    request_toast: Box<crate::mounted_theme::RequestToastPresentation>,
    qr_login: crate::qr_login::Service,
    score_import: crate::score_import::Service,
    sync_analysis: crate::sync_analysis::Service,
    song_search: crate::song_search::Service,
    ui_text_layout_cache: compose::TextLayoutCache,
    gameplay_text_layout_cache: compose::TextLayoutCache,
    ui_compose_scratch: compose::ComposeScratch,
    gameplay_compose_scratch: compose::ComposeScratch,
    /// Game-thread-owned flat effect handoff, cleared after each frame step.
    /// Eight entries cover the audited direct producers; legacy owned batches
    /// may grow it at their existing allocation boundary. Capacity is retained
    /// for the app lifetime, with no pruning or cross-thread access.
    theme_effect_scratch: Vec<ThemeEffect>,
    actor_scratch: Vec<Actor>,
    state: AppState,
    software_renderer_threads: u8,
    gfx_debug_enabled: bool,
}

fn execute_platform_request(dirs: &AppDirs, request: PlatformRequest) {
    match request {
        PlatformRequest::RevealPath { path, kind } => {
            dirs.ensure_dirs_exist();
            if matches!(kind, RevealPathKind::Directory)
                && !path.exists()
                && let Err(e) = std::fs::create_dir_all(&path)
            {
                warn!(
                    "Failed to create folder before opening '{}': {e}",
                    path.display()
                );
            }
            if let Err(e) = deadlib_platform::open_path::reveal(&path) {
                warn!("Failed to open '{}' in file explorer: {e}", path.display());
            }
        }
    }
}

fn apply_music_preferences(state: &mut select_music::State, p1: usize, p2: usize) {
    select_music::apply_profile_preferences(state, [Some(p1), Some(p2)]);
}

fn music_session_view(
    session: profile_data::SessionSnapshot,
    guest: [bool; MAX_PLAYERS],
) -> SelectMusicSessionView {
    SelectMusicSessionView {
        play_style: session.play_style,
        player_side: session.player_side,
        joined: std::array::from_fn(|idx| {
            session.side_joined(profile_data::player_side_for_index(idx))
        }),
        guest,
        music_rate: session.music_rate,
    }
}

fn prepare_music_profile_selection(
    state: &mut select_music::State,
    previous: SelectMusicSessionView,
    selected: SelectMusicSessionView,
    changed_profiles: [bool; MAX_PLAYERS],
    preferred_difficulties: [usize; MAX_PLAYERS],
) -> [Option<usize>; MAX_PLAYERS] {
    let previous_versus = previous.play_style.is_versus();
    let selected_versus = selected.play_style.is_versus();
    let previous_side = profile_data::player_side_index(previous.player_side);
    let selected_side = profile_data::player_side_index(selected.player_side);
    let slots = [
        (state.selected_steps_index, state.preferred_difficulty_index),
        (
            state.p2_selected_steps_index,
            state.p2_preferred_difficulty_index,
        ),
    ];
    let retained: [Option<(usize, usize)>; MAX_PLAYERS] = std::array::from_fn(|side| {
        (previous.joined[side] && (previous_versus || side == previous_side))
            .then_some(slots[if previous_versus { side } else { 0 }])
    });
    let same_chart_type = previous.play_style.chart_type() == selected.play_style.chart_type();
    if same_chart_type && !previous_versus && selected_versus && retained[previous_side].is_some() {
        select_music::apply_player_join(
            state,
            SelectMusicSessionView {
                player_side: previous.player_side,
                ..selected
            },
            profile_data::player_side_for_index(1 - previous_side),
            preferred_difficulties,
        );
    } else if same_chart_type {
        for slot in 0..if selected_versus { MAX_PLAYERS } else { 1 } {
            let side = if selected_versus { slot } else { selected_side };
            let selection = retained[side].or_else(|| {
                selected.guest[side].then(|| {
                    let first = select_music::focused_song(state)
                        .and_then(|song| song.best_steps_index(selected.play_style.chart_type(), 0))
                        .unwrap_or(preferred_difficulties[side]);
                    (first, preferred_difficulties[side])
                })
            });
            if let Some((steps, preferred)) = selection {
                if slot == 0 {
                    state.selected_steps_index = steps;
                    state.preferred_difficulty_index = preferred;
                } else {
                    state.p2_selected_steps_index = steps;
                    state.p2_preferred_difficulty_index = preferred;
                }
            }
        }
    }

    std::array::from_fn(|slot| {
        if slot == 1 && !selected_versus {
            return None;
        }
        let side = if selected_versus { slot } else { selected_side };
        // Simply Love's LoadGuest preserves current steps. Local profiles import
        // their preference only when loaded or when this player has no selection.
        let preserve = selected.guest[side] || !changed_profiles[side];
        if same_chart_type && (selected.guest[side] || (preserve && retained[side].is_some())) {
            return None;
        }
        let preferred = retained[side]
            .filter(|_| preserve)
            .map_or(preferred_difficulties[side], |(_, preferred)| preferred);
        if !same_chart_type {
            // The normal runtime sync rebuilds the catalog for a new chart type.
            // Transfer preferences before that rebuild, never old-type chart indices.
            if slot == 0 {
                state.preferred_difficulty_index = preferred;
            } else {
                state.p2_preferred_difficulty_index = preferred;
            }
        }
        Some(preferred)
    })
}

fn written_song_offset_changes(
    summary: &sync_offset::SongOffsetSaveSummary,
) -> Vec<sync_offset::SongOffsetSyncChange> {
    summary
        .outcomes
        .iter()
        .filter(|outcome| outcome.was_written())
        .map(|outcome| sync_offset::SongOffsetSyncChange {
            simfile_path: outcome.simfile_path.clone(),
            delta_seconds: outcome.delta_seconds,
        })
        .collect()
}

const fn save_summary_needs_attention(summary: &sync_offset::SongOffsetSaveSummary) -> bool {
    summary.skipped_read_only > 0 || summary.failed_files > 0 || summary.cache_refresh_failures > 0
}

/// "1 song" or "N songs".
fn songs_counted(count: usize) -> String {
    if count == 1 {
        "1 song".to_owned()
    } else {
        format!("{count} songs")
    }
}

fn save_summary_text(summary: &sync_offset::SongOffsetSaveSummary) -> String {
    format!(
        "saved {} of {} change(s); {} read-only, {} write failure(s), {} cache refresh failure(s)",
        summary.saved_files,
        summary.outcomes.len(),
        summary.skipped_read_only,
        summary.failed_files,
        summary.cache_refresh_failures
    )
}

impl App {
    #[inline(always)]
    fn input_route_policy(&self, screen: CurrentScreen) -> InputRoutePolicy {
        if matches!(screen, CurrentScreen::Gameplay | CurrentScreen::Practice) {
            self.state.play_input_policy
        } else {
            InputRoutePolicy::from_runtime()
        }
    }

    fn sync_options_song_packs(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if generation == self.options_song_pack_generation {
            return;
        }
        options::sync_song_packs(
            &mut self.state.screens.options_state,
            options_song_pack_view(),
        );
        self.options_song_pack_generation = generation;
    }

    fn sync_content_reload_events(&mut self) {
        let screen = self.state.screens.current_screen;
        if !matches!(
            screen,
            CurrentScreen::Init
                | CurrentScreen::Options
                | CurrentScreen::SelectMusic
                | CurrentScreen::ContentBrowser
        ) {
            return;
        }
        let events = self.content_reload.poll();
        if events.is_empty() {
            return;
        }
        match screen {
            CurrentScreen::Init => {
                self.state.screens.startup_load.apply(events);
            }
            CurrentScreen::Options => {
                options::sync_reload_events(&mut self.state.screens.options_state, events);
            }
            CurrentScreen::SelectMusic => {
                select_music::sync_reload_events(
                    &mut self.state.screens.select_music_state,
                    events,
                );
            }
            // The browser's "Reload songs": once its rescan lands, the song
            // wheel is told and the reader goes out, as the original does.
            CurrentScreen::ContentBrowser => {
                if content_browser::sync_reload_events(
                    &mut self.state.screens.content_browser_state,
                    events,
                ) {
                    select_music::refresh_from_song_packs(
                        &mut self.state.screens.select_music_state,
                        deadsync_simfile::runtime_cache::get_song_cache().clone(),
                    );
                    self.theme_effect_scratch
                        .push(ThemeEffect::NavigateNoFade(CurrentScreen::Menu));
                }
            }
            _ => unreachable!("content reload events are only polled for reload-capable screens"),
        }
    }

    /// Turn fetched banner bytes into textures, and retire the ones the
    /// cache has let go.
    ///
    /// Decoding happens here rather than on the fetch thread because `image`
    /// belongs to the crates that own a GPU; the network crate deals in bytes.
    /// A banner is around 800x250, so a decode is well under a millisecond and
    /// two per frame is the ceiling the upload pump can absorb anyway
    /// (LIVE_TEXTURE_UPLOAD_MAX_OPS / _MAX_BYTES).
    fn poll_pack_banners(&mut self) {
        /// Source bytes decoded on the main thread in one frame.
        ///
        /// Budgeted by size rather than by count. A count budget looks fair
        /// and is not: the catalogue serves banners close to a megabyte of
        /// PNG, so "two per frame" can mean two megabytes of decode plus the
        /// RGBA expansion of it, which is tens of milliseconds. Changing tabs
        /// asks for twenty new banners at once and six workers return them
        /// together, so that lands as a stall right after the keypress.
        const DECODE_BYTES_PER_FRAME: usize = 512 * 1024;
        /// However big the next one is, one always gets through -- a banner
        /// larger than the whole budget must not stall forever.
        const MIN_DECODES_PER_FRAME: usize = 1;

        let mut spent = 0usize;
        let mut decoded = 0usize;
        // Asked for one at a time so the budget is not spent on images that
        // are then held over to the next frame anyway.
        while decoded < MIN_DECODES_PER_FRAME || spent < DECODE_BYTES_PER_FRAME {
            let Some(fetched) = deadsync_online::banners::take_ready(1).pop() else {
                break;
            };
            spent += fetched.bytes.len();
            decoded += 1;
            match deadlib_image_io::load(&fetched.bytes) {
                Ok(image) => {
                    let key = pack_banner_texture_key(fetched.pack_id);
                    // queue_texture_upload registers the dimensions
                    // synchronously, so the theme can lay this out on the very
                    // frame it is queued -- one or more frames before the GPU
                    // texture exists. A sprite whose texture is not there yet
                    // is skipped at draw rather than failing.
                    self.asset_manager
                        .queue_texture_upload(key, image);
                }
                Err(error) => {
                    // Not an image, or a format the decoder does not have.
                    // Remember it so the row stops asking.
                    // Bytes that are not a picture will not become one, so
                    // this answer is settled and must not be retried.
                    deadlib_log::debug!(
                        "Banner for pack {} did not decode: {error}",
                        fetched.pack_id
                    );
                    deadsync_online::banners::mark_failed(fetched.pack_id, true);
                }
            }
        }

        // Eviction has to happen where the Backend is, and the key space is
        // ours alone -- pack ids, disjoint from every path-derived key -- so
        // releasing directly is safe without consulting the media owners.
        let overflow = deadsync_online::banners::overflow();
        if overflow.is_empty() {
            return;
        }
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        for pack_id in overflow {
            let key = pack_banner_texture_key(pack_id);
            if let Some((_handle, texture)) = self.asset_manager.remove_texture(key.as_str()) {
                backend.retire_texture(texture);
            }
        }
    }

    fn sync_content_browser_stepmaniaonline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::ContentBrowser {
            return;
        }
        // Ask for a catalog when there is not one yet. start_catalog_request
        // already ignores a call while Loading or Ready, but it does NOT ignore
        // one after an error -- so gating on Idle here is what stops a failed
        // fetch from being retried every single frame.
        let snapshot = deadsync_online::stepmaniaonline::runtime_snapshot();
        if snapshot.phase == deadsync_online::stepmaniaonline::CatalogPhase::Idle {
            deadsync_online::stepmaniaonline::runtime_ensure_catalog();
        }
        // Banners, dates and chart types come from a second endpoint, on its
        // own thread. Same Idle gate for the same reason: a failed fetch must
        // not be retried every frame. The browser lists fine without it.
        let details = deadsync_online::smo_details::runtime_snapshot();
        match details.phase {
            deadsync_online::smo_details::DetailsPhase::Idle => {
                deadsync_online::smo_details::runtime_ensure_details();
            }
            // Tried again after a pause rather than left dead until the
            // reader refreshes by hand; the service keeps the pause itself.
            deadsync_online::smo_details::DetailsPhase::Error => {
                deadsync_online::smo_details::runtime_recover();
            }
            _ => {}
        }

        // itgdb.net supplies the curated doubles category. Optional in the
        // same way: without it the doubles view falls back to SMO alone.
        let itgdb = deadsync_online::itgdb::runtime_snapshot();
        if itgdb.phase == deadsync_online::itgdb::ItgdbPhase::Idle {
            deadsync_online::itgdb::runtime_ensure_dedicated();
        }

        // One pack's song list, and only for the detail page that is open.
        // Asking for the selected row instead would read a pack page for every
        // row a player scrolls past.
        match content_browser::wanted_pack_page(&self.state.screens.content_browser_state) {
            Some(pack_id) => deadsync_online::pack_page::runtime_want(pack_id),
            None => deadsync_online::pack_page::runtime_clear(),
        }
        let page = deadsync_online::pack_page::runtime_snapshot();

        // Searching is three passes -- pack names, chart credits, song titles
        // -- and only the first can be answered from the catalogue we hold.
        if let Some(query) =
            content_browser::wanted_search(&self.state.screens.content_browser_state)
        {
            deadsync_online::smo_search::runtime_search(query);
        }
        let search = deadsync_online::smo_search::runtime_snapshot();

        // The year view fills itself in rather than asking the reader to.
        if content_browser::wants_more_pages(&self.state.screens.content_browser_state) {
            deadsync_online::smo_details::runtime_load_more();
        }

        // The beginner list is decided by reading pack pages, so it only runs
        // while its own tab is open.
        if content_browser::wants_beginner_walk(&self.state.screens.content_browser_state) {
            let candidates =
                content_browser::beginner_candidates(&self.state.screens.content_browser_state);
            deadsync_online::beginner::runtime_walk(
                &candidates,
                &self.dirs.beginner_verdict_cache_file(),
            );
        }
        let beginner = deadsync_online::beginner::runtime_snapshot();

        // Rows the details pages never described -- keyboard packs, search
        // hits, the curated doubles column -- are looked up one at a time, and
        // only while they are on screen. Stamina and all-around are fetched
        // whole, because those lists hold only packs with banners and have to
        // know about every one before they can be drawn.
        {
            let state = &self.state.screens.content_browser_state;
            let wanted = content_browser::wanted_descriptions(state);
            deadsync_online::smo_describe::runtime_want(&wanted);
            if let Some(view) = content_browser::wanted_view(state) {
                deadsync_online::smo_describe::runtime_want_view(view);
            }
        }
        let describe = deadsync_online::smo_describe::runtime_snapshot();

        // The featured strip is what people are playing, which only
        // arrowcloud knows -- the catalogue has no play data at all.
        let popular = deadsync_online::popular_packs::runtime_snapshot();
        if popular.phase == deadsync_online::popular_packs::PopularPhase::Idle {
            deadsync_online::popular_packs::runtime_ensure_popular();
        }

        let ready_dirs = deadsync_online::stepmaniaonline::runtime_take_ready_song_dirs();

        // Only the group names are wanted, and only when the library moved.
        // Rebuilding unconditionally cloned every pack's song vector once per
        // frame. A finished install forces a rebuild too, because
        // reload_song_in_cache_with does not bump the generation counter.
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        let installed = (generation != self.content_browser_song_generation
            || !ready_dirs.is_empty())
        .then(|| {
            self.content_browser_song_generation = generation;
            let mut packs = deadsync_simfile::runtime_cache::get_song_cache()
                .iter()
                .map(|pack| content_browser::InstalledPack {
                    name: pack.group_name.clone(),
                    lower: pack.group_name.to_lowercase(),
                    songs: pack.songs.len(),
                    // What the pack's own Pack.ini declares, as the scan read
                    // it -- `Default` when it declares nothing.
                    sync: pack.sync_pref,
                    // The copy on this machine. A path is a texture key here,
                    // the same way every other screen draws pack artwork.
                    banner: pack
                        .banner_path
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned()),
                })
                .collect::<Vec<_>>();
            // The library grid reads in name order, always -- it is a place to
            // find a pack you already have, so alphabetical is the only order
            // that helps.
            packs.sort_by(|a, b| a.lower.cmp(&b.lower));
            packs
        });

        // Artwork for what is on screen. The service ignores a pack it has
        // already fetched, queued or failed, so this is cheap to call every
        // frame and needs no bookkeeping here.
        for (pack_id, url) in
            content_browser::wanted_banners(&self.state.screens.content_browser_state)
        {
            deadsync_online::banners::request(pack_id, url.as_str());
        }

        // The rips, keeps and resets asked for since the last frame, handed
        // over before the snapshot is read so the stage shows them this
        // frame. A refusal comes back as the tab's toast.
        for request in
            content_browser::take_rip_requests(&mut self.state.screens.content_browser_state)
        {
            let result = match request {
                content_browser::RipRequest::Rip { options, exclude } => {
                    deadsync_online::rip_packs::runtime_rip(options, &exclude, &self.dirs.cache_dir)
                }
                content_browser::RipRequest::Keep => deadsync_online::rip_packs::runtime_keep(
                    &self.dirs.songs_dir(),
                    &self.dirs.cache_dir,
                    &self.dirs.rip_history_file(),
                ),
                content_browser::RipRequest::Reset => deadsync_online::rip_packs::runtime_reset(),
                content_browser::RipRequest::RetryAuthors => {
                    deadsync_online::rip_packs::runtime_retry_authors(&self.dirs.cache_dir);
                    Ok(())
                }
            };
            if let Err(reason) = result {
                content_browser::rip_refused(&mut self.state.screens.content_browser_state, reason);
            }
        }
        let rip = deadsync_online::rip_packs::runtime_snapshot();
        let rip_authors = deadsync_online::rip_packs::runtime_authors();
        // The author list and the count of kept boosters, only while the tab
        // is open. Same Idle gate as the catalogue's: the list starts once,
        // and one that failed waits to be asked again rather than being
        // retried every frame.
        if content_browser::rip_showing(&self.state.screens.content_browser_state) {
            if rip_authors.phase == deadsync_online::rip_packs::AuthorsPhase::Idle {
                deadsync_online::rip_packs::runtime_ensure_authors(&self.dirs.cache_dir);
            }
            if rip.kept_count.is_none() {
                deadsync_online::rip_packs::runtime_load_history(&self.dirs.rip_history_file());
            }
        }

        content_browser::sync_stepmaniaonline(
            &mut self.state.screens.content_browser_state,
            content_browser::Services {
                catalog: snapshot,
                details,
                itgdb,
                page,
                search,
                popular,
                beginner,
                describe,
                song_preview: deadsync_online::smo_songs::runtime_preview_snapshot(),
                song_installs: deadsync_online::smo_songs::runtime_song_installs(),
                rip,
                rip_authors,
                banner_failed: deadsync_online::banners::failed_ids(),
                pack_ini_offsets_on: self.frame_config.machine_pack_ini_offsets,
                pack_sync_confidence: self.frame_config.null_or_die_confidence_percent,
                only_dedicated_menu_buttons: self.frame_config.only_dedicated_menu_buttons,
                three_key_navigation: self.frame_config.three_key_navigation,
            },
            ready_dirs,
            installed,
        );

        self.check_pack_for_sync();
        // A shift the sync dialog has asked for, once its panel is on screen:
        // the rewrite holds this frame.
        if let Some(shift) =
            content_browser::take_pack_shift(&mut self.state.screens.content_browser_state)
        {
            self.run_pack_shift(shift);
        }

        // The chart preview: the previews and songs the page asked for, the
        // music they start and stop, the clock it is timed by, and the
        // reader's skin.
        let state = &mut self.state.screens.content_browser_state;
        for request in content_browser::take_song_requests(state) {
            match request {
                content_browser::SongRequest::Preview {
                    pack_id,
                    title,
                    artist,
                } => {
                    deadsync_online::smo_songs::runtime_preview_start(
                        pack_id,
                        &title,
                        &artist,
                        &self.dirs.cache_dir,
                    );
                }
                content_browser::SongRequest::StopPreview => {
                    deadsync_online::smo_songs::runtime_preview_stop();
                }
                content_browser::SongRequest::GetSong {
                    pack_id,
                    title,
                    artist,
                    itg_sync,
                } => {
                    if let Err(reason) = deadsync_online::smo_songs::runtime_queue_song(
                        pack_id,
                        &title,
                        &artist,
                        itg_sync,
                        &self.dirs.songs_dir(),
                        &self.dirs.cache_dir,
                    ) {
                        content_browser::song_request_refused(state, reason);
                    }
                }
            }
        }
        for request in content_browser::take_audio_requests(state) {
            self.theme_effect_scratch
                .push(ThemeEffect::Runtime(RuntimeRequest::Audio(
                    request,
                )));
        }
        // Seconds into the playing file, as Select Music reads it. Only while
        // a preview is up: nothing else on this screen is timed by music.
        let music_time = (content_browser::preview_active(state) && self.audio.is_available())
            .then(|| (self.music_clock.snapshot().music_nanos as f64 * 1e-9) as f32);
        content_browser::set_music_time(state, music_time);
        if let Some(backend) = self.backend.as_mut() {
            let skin = self.browser_skin.update(&mut self.asset_manager, backend);
            // The geometry goes over once, with the first frame the skin does.
            let models = skin.as_ref().and_then(|_| self.browser_skin.take_models());
            content_browser::set_preview_skin(
                &mut self.state.screens.content_browser_state,
                skin,
                models,
            );
        }
        // The reader chose "Reload songs" on the way out. Handed over only
        // once the reload service is free: it refuses a second job, and a
        // refused job would leave the dialog waiting on a rescan never run.
        let dirs = if self.content_reload.is_busy() {
            Vec::new()
        } else {
            content_browser::take_pending_reload_dirs(&mut self.state.screens.content_browser_state)
        };
        if !dirs.is_empty() {
            self.theme_effect_scratch.push(ThemeEffect::Runtime(
                RuntimeRequest::Content(ContentRequest::ReloadSongDirs {
                    songs_root: self.dirs.songs_dir(),
                    pack_dirs: dirs,
                }),
            ));
        }
    }

    fn sync_options_requestline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        options::sync_requestline_status(
            &mut self.state.screens.options_state,
            self.requestline.status().clone(),
        );
    }

    fn sync_options_stepmaniaonline(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::Options {
            return;
        }
        options::sync_stepmaniaonline(
            &mut self.state.screens.options_state,
            deadsync_online::stepmaniaonline::runtime_snapshot(),
            deadsync_online::stepmaniaonline::runtime_take_ready_song_dirs(),
        );
    }

    const fn mark_screen_entry_runtime_dirty(&mut self, target: CurrentScreen) {
        let views = screen_entry_runtime_views(target);
        if views & EVALUATION_RUNTIME_VIEWS != 0 {
            self.mark_evaluation_runtime_dirty();
        }
        if views & SELECT_MUSIC_RUNTIME_VIEWS != 0 {
            self.select_music_lobby.force_refresh();
            self.select_music_profile_rebuild = true;
            self.select_music_wheel_rebuild = true;
            self.select_music_score_views_rebuild = true;
            self.select_music_settings_rebuild = true;
            self.select_music_unlock_rebuild = true;
        }
        if views & SELECT_COURSE_RUNTIME_VIEWS != 0 {
            self.select_course_settings_rebuild = true;
            self.select_course_profile_rebuild = true;
            self.select_course_runtime_rebuild = true;
        }
    }

    fn poll_profile_load(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::ProfileLoad {
            return;
        }
        let Some(prepared) = self.profile_load.poll() else {
            return;
        };
        let target = match prepared {
            crate::profile_load::PreparedState::Music(mut state) => {
                state.active_color_index = self.state.screens.profile_load_state.active_color_index;
                let preferred = self.state.session.preferred_difficulty_index;
                let p2_preferred = profile::preferred_difficulty_for_side(
                    profile_data::PlayerSide::P2,
                    profile::get_session_play_style(),
                );
                apply_music_preferences(&mut state, preferred, p2_preferred);
                select_music::adopt_song_search_generation(
                    &mut state,
                    &self.state.screens.select_music_state,
                );
                self.state.screens.select_music_state = *state;
                CurrentScreen::SelectMusic
            }
            crate::profile_load::PreparedState::Course(mut state) => {
                state.active_color_index = self.state.screens.profile_load_state.active_color_index;
                select_course::trigger_immediate_refresh(&mut state);
                self.state.screens.select_course_state = *state;
                CurrentScreen::SelectCourse
            }
        };
        profile_load::sync_ready(&mut self.state.screens.profile_load_state, target);
    }

    fn poll_profile_import(&mut self) {
        let Some(events) = self.profile_import.poll() else {
            return;
        };
        if events.is_empty() {
            return;
        }
        if events
            .iter()
            .any(|event| matches!(event, ProfileImportEvent::Finished(_)))
        {
            manage_local_profiles::sync_runtime_view(
                &mut self.state.screens.manage_local_profiles_state,
                crate::local_profiles::view(),
            );
        }
        manage_local_profiles::apply_import_events(
            &mut self.state.screens.manage_local_profiles_state,
            events,
        );
    }

    fn poll_score_import(&mut self) {
        let Some(events) = self.score_import.poll() else {
            return;
        };
        if !events.is_empty() {
            options::apply_score_import_events(&mut self.state.screens.options_state, events);
        }
    }

    fn poll_apply_replaygain(&mut self) {
        let events = self.apply_replaygain.poll();
        if events.is_empty() {
            return;
        }
        if self.state.screens.current_screen == CurrentScreen::Options {
            options::apply_apply_replaygain_events(&mut self.state.screens.options_state, events);
        }
    }

    fn poll_qr_login(&mut self) {
        let Some((service, events)) = self.qr_login.poll() else {
            return;
        };
        if events.is_empty() {
            return;
        }
        match service {
            QrLoginService::ArrowCloud => screens::arrowcloud_login::apply_events(
                &mut self.state.screens.arrowcloud_login_state,
                events,
            ),
            QrLoginService::GrooveStats => screens::groovestats_login::apply_events(
                &mut self.state.screens.groovestats_login_state,
                events,
            ),
        }
    }

    fn poll_song_search(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::SelectMusic {
            return;
        }
        if let Some(result) = self.song_search.poll() {
            select_music::apply_song_search_result(
                &mut self.state.screens.select_music_state,
                result,
            );
        }
    }

    fn poll_sync_analysis(&mut self) {
        let Some(events) = self.sync_analysis.poll() else {
            return;
        };
        let song_events = events.song;
        let select_pack_events = events.select_pack;
        let options_pack_events = events.options_pack;
        let browser_pack_events = events.browser_pack;
        if !song_events.is_empty() {
            select_music::apply_sync_analysis_events(
                &mut self.state.screens.select_music_state,
                SyncOwner::SelectMusicSong,
                song_events,
            );
        }
        if !select_pack_events.is_empty() {
            select_music::apply_sync_analysis_events(
                &mut self.state.screens.select_music_state,
                SyncOwner::SelectMusicPack,
                select_pack_events,
            );
        }
        if !options_pack_events.is_empty() {
            options::apply_sync_analysis_events(
                &mut self.state.screens.options_state,
                options_pack_events,
            );
        }
        if !browser_pack_events.is_empty() {
            content_browser::apply_sync_analysis_events(
                &mut self.state.screens.content_browser_state,
                browser_pack_events,
            );
        }
    }

    /// Whether the browser's sync dialog may change a pack: asked once as it
    /// opens, with the same check every change makes again before writing.
    fn check_pack_for_sync(&mut self) {
        let state = &mut self.state.screens.content_browser_state;
        let Some(group_name) = content_browser::wanted_pack_check(state) else {
            return;
        };
        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let result = crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        )
        .map(|_| ());
        content_browser::set_pack_check(state, &group_name, result);
    }

    /// The Content Browser's shift: every simfile of a library pack moved by
    /// the engine's ITG correction, through the same save every pack sync
    /// uses. The pack's new sync is recorded first, so a shift whose record
    /// cannot be written is never made, and the same shift is never offered
    /// twice; if no simfile could be changed after all, the record is put
    /// back.
    fn run_pack_shift(&mut self, shift: content_browser::PackShift) {
        let content_browser::PackShift {
            group_name,
            to_null,
        } = shift;
        let fail = |app: &mut Self, error: String| {
            warn!("Could not shift the sync of '{group_name}': {error}");
            content_browser::finish_pack_sync(
                &mut app.state.screens.content_browser_state,
                &group_name,
                None,
                Err(error),
            );
        };
        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let pack = match crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        ) {
            Ok(pack) => pack,
            Err(error) => return fail(self, error),
        };
        let before = match crate::content_reload::write_pack_sync(&pack.dir, &group_name, !to_null)
        {
            Ok(before) => before,
            Err(error) => return fail(self, error),
        };

        let delta = if to_null {
            deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS
        } else {
            -deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS
        };
        let changes: Vec<sync_offset::SongOffsetSyncChange> = pack
            .simfiles
            .iter()
            .map(|simfile_path| sync_offset::SongOffsetSyncChange {
                simfile_path: simfile_path.clone(),
                delta_seconds: delta,
            })
            .collect();
        let summary = self.save_song_offset_changes(&changes);
        let written = written_song_offset_changes(&summary);
        if !written.is_empty() {
            self.sync_analysis.refresh_applied(&written);
        }
        if summary.saved_files == 0 {
            let mut error = format!(
                "no simfile could be changed ({})",
                save_summary_text(&summary)
            );
            if let Err(restore) = crate::content_reload::restore_pack_ini(before) {
                error.push_str("; ");
                error.push_str(&restore);
            }
            return fail(self, error);
        }

        let (from, to, recorded) = if to_null {
            ("ITG", "NULL", deadsync_chart::SyncPref::Null)
        } else {
            ("NULL", "ITG", deadsync_chart::SyncPref::Itg)
        };
        deadsync_simfile::runtime_cache::set_pack_sync_pref(&group_name, recorded);
        let mut note = format!(
            "{group_name}: {} moved from {from} to {to}",
            songs_counted(summary.saved_files)
        );
        if save_summary_needs_attention(&summary) {
            note.push_str(&format!(" ({})", save_summary_text(&summary)));
        }
        info!("Pack sync shift: {note}");
        content_browser::finish_pack_sync(
            &mut self.state.screens.content_browser_state,
            &group_name,
            Some(recorded),
            Ok(note),
        );
    }

    /// After the Content Browser's Null-or-Die review saves, the pack is
    /// recorded as NULL: its measured offsets are null now, and a `Pack.ini`
    /// still saying ITG would move them 9 ms more whenever the engine reads
    /// it.
    ///
    /// Songs the review did not settle -- below the confidence it asks for,
    /// failed, or with no chart of the play style it measured -- keep the
    /// offsets they had. In a pack taken to be ITG those are ITG offsets, so
    /// they are moved to NULL the way a shift moves them, and the whole pack
    /// then really is what it is recorded as.
    fn record_measured_pack(&mut self, saved: &sync_offset::SongOffsetSaveSummary) {
        let state = &self.state.screens.content_browser_state;
        let Some(group_name) = content_browser::pack_sync_group(state).map(str::to_owned) else {
            return;
        };
        let mut settled: std::collections::HashSet<std::path::PathBuf> =
            content_browser::measured_settled_simfiles(state)
                .into_iter()
                .collect();
        // Every simfile this save tried, written or not: one it could not write
        // still carries the review's fix, waiting on a retry, and moving it
        // now would have that retry apply its fix on top.
        settled.extend(
            saved
                .outcomes
                .iter()
                .map(|outcome| outcome.simfile_path.clone()),
        );
        let measured = format!(
            "{group_name}: {} synced by Null-or-Die",
            songs_counted(saved.saved_files)
        );
        let finish = |app: &mut Self, sync: Option<deadsync_chart::SyncPref>, note: String| {
            content_browser::finish_pack_sync(
                &mut app.state.screens.content_browser_state,
                &group_name,
                sync,
                Ok(note),
            );
        };

        let roots = song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
        let recorded = crate::content_reload::writable_pack(
            &group_name,
            &roots,
            &self.dirs.extra_song_roots(),
        )
        .and_then(|pack| {
            crate::content_reload::write_pack_sync(&pack.dir, &group_name, false).map(|_| pack)
        });
        let pack = match recorded {
            Ok(pack) => pack,
            Err(error) => {
                warn!("Could not record '{group_name}' as NULL after its pack sync: {error}");
                return finish(
                    self,
                    None,
                    format!("{measured}, but the pack could not be recorded as NULL: {error}"),
                );
            }
        };
        deadsync_simfile::runtime_cache::set_pack_sync_pref(
            &group_name,
            deadsync_chart::SyncPref::Null,
        );

        // ITG by its own Pack.ini, or by the machine's default -- but the
        // default only while the engine applies it at all.
        let was_itg = pack.sync_pref == deadsync_chart::SyncPref::Itg
            || (self.frame_config.machine_pack_ini_offsets
                && deadsync_chart::song::resolve_sync_pref(
                    pack.sync_pref,
                    self.frame_config.machine_default_sync_offset.sync_pref(),
                ) == deadsync_chart::SyncPref::Itg);
        let leftovers: Vec<sync_offset::SongOffsetSyncChange> = if was_itg {
            pack.simfiles
                .iter()
                .filter(|simfile_path| !settled.contains(*simfile_path))
                .map(|simfile_path| sync_offset::SongOffsetSyncChange {
                    simfile_path: simfile_path.clone(),
                    delta_seconds: deadsync_chart::song::ITG_SYNC_OFFSET_SECONDS,
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut note = measured;
        if !leftovers.is_empty() {
            let shifted = self.save_song_offset_changes(&leftovers);
            let written = written_song_offset_changes(&shifted);
            if !written.is_empty() {
                self.sync_analysis.refresh_applied(&written);
            }
            if shifted.saved_files > 0 {
                note.push_str(&format!(
                    ", {} more moved from ITG to NULL",
                    songs_counted(shifted.saved_files)
                ));
            }
            let stuck = leftovers.len() - shifted.saved_files;
            if stuck > 0 {
                note.push_str(&format!(", {} could not be moved", songs_counted(stuck)));
            }
        }
        note.push_str(", recorded as NULL");
        info!("Pack sync measure: {note}");
        finish(self, Some(deadsync_chart::SyncPref::Null), note);
    }

    #[inline(always)]
    fn redraw_interval_state(&self) -> FrameIntervalState {
        self.state
            .shell
            .frame_interval_state(self.state.screens.current_screen)
    }

    #[inline(always)]
    fn apply_present_back_pressure(&self) -> bool {
        if self.state.shell.vsync_enabled {
            return false;
        }
        #[cfg(target_os = "macos")]
        if self.backend_type == BackendType::OpenGL {
            return true;
        }
        self.state.shell.present_mode_policy == PresentModePolicy::Mailbox
    }

    #[inline(always)]
    fn accepts_live_input(&self) -> bool {
        self.pending_gameplay_init.is_none()
            && !self.gameplay_preload_holds_frame()
            && foreground_input_active(
                self.state.shell.frame_loop.window_focused(),
                self.state.shell.frame_loop.surface_active(),
            )
    }

    #[inline(always)]
    fn gameplay_preload_holds_frame(&self) -> bool {
        self.gameplay_preload.as_ref().is_some_and(|pending| {
            holds_select_music_frame(
                self.state.screens.current_screen,
                pending.enter_requested,
                pending.ready.is_some(),
            )
        })
    }

    fn preload_gameplay(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::SelectMusic
            || self.gameplay_preload.is_some()
        {
            return;
        }
        let Some(StageSelection::Song(selection)) = self.state.screens.stage_launch.preload_selection()
        else {
            return;
        };
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let (steps, preferred) =
            selection.resolved_chart_slots(gameplay_play_style_from_profile(play_style));
        let song = Arc::clone(&selection.song);
        let player_side = session.player_side;
        let plan = gameplay_chart_entry_plan(&song, steps, preferred, play_style, player_side);
        let cfg = config::runtime::get();
        let profiles = crate::player_options::active_profiles();
        let options = StageOptions::from_profiles(play_style, steps, session.music_rate, &profiles);
        let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
            profiles,
            &song,
            options,
            cfg.tournament,
            play_style,
            false,
            cfg.enable_golf,
        );
        let mut requested_chart_ixs = plan.chart_indices.to_vec();
        if let Some(light_plan) = cabinet_light_plan(song.as_ref(), plan.chart_indices[0]) {
            requested_chart_ixs.extend(light_plan.request_chart_ixs());
        }
        let song_path = song.simfile_path.clone();
        let charts = plan.charts;
        let gameplay_session = gameplay_session();
        let metrics = self.state.shell.metrics;
        let viewport = gameplay_viewport(self.state.shell.metrics);
        let display_size = space::current_window_px();
        let display_aspect_ratio = cfg.display_aspect_ratio;
        let gameplay_config = gameplay_config_from_config(&cfg);
        let music_rate = session.music_rate;
        let video_renderer = cfg.video_renderer;
        let global_offset_seconds = cfg.global_offset_seconds;
        let song_lua_mode = cfg.song_lua_mode;
        let color_index = self.state.screens.select_music_state.active_color_index;
        let loading = SongLuaLoading::for_song(&song, song_lua_mode, color_index);
        let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let spawn = std::thread::Builder::new()
            .name("select-music-gameplay-preload".to_string())
            .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
            .spawn(move || {
                space::set_current_metrics(metrics);
                let started = Instant::now();
                let payload_started = Instant::now();
                let result = song_loading::load_gameplay_charts(
                    song.as_ref(),
                    &requested_chart_ixs,
                    global_offset_seconds,
                )
                .map(|gameplay_song| {
                    let payload_ms = payload_started.elapsed().as_secs_f64() * 1000.0;
                    let song_lua = crate::gameplay_entry::prepare_song_lua(
                        SONG_LUA_MEDIA_PROBES,
                        song.as_ref(),
                        &charts,
                        std::array::from_fn(|player| &gameplay_song[player].timing),
                        &player_profiles,
                        &scroll_speeds,
                        music_rate,
                        viewport,
                        display_size,
                        display_aspect_ratio,
                        0.0,
                        &gameplay_session,
                        &gameplay_config,
                        &video_renderer.to_string(),
                        song_lua_seed(),
                        song_lua_mode,
                        bake_progress,
                    );
                    GameplayPreload {
                        song_path,
                        requested_chart_ixs,
                        gameplay_song,
                        song_lua,
                        song_lua_mode,
                        payload_ms,
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                    }
                });
                let _ = sender.send(result);
            });
        match spawn {
            Ok(_) => {
                self.gameplay_preload = Some(PendingGameplayPreload {
                    receiver,
                    ready: None,
                    enter_requested: false,
                    loading,
                });
            }
            Err(error) => warn!("Failed to start Select Music gameplay preload: {error}"),
        }
    }

    fn defer_gameplay_entry(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(pending) = self.gameplay_preload.as_mut() else {
            return false;
        };
        pending.enter_requested = true;
        if pending.ready.is_some() {
            self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
        }
        true
    }

    fn poll_gameplay_preload(&mut self, event_loop: &ActiveEventLoop) {
        let Some(pending) = self.gameplay_preload.as_mut() else {
            return;
        };
        if self.state.screens.current_screen == CurrentScreen::SelectMusic
            && self.state.screens.stage_launch.prompt() == StageLaunchPrompt::EnteringOptions
        {
            // A Start press selected Player Options before the normal prompt
            // deadline. Do not let a completed speculative preload redirect it.
            pending.enter_requested = false;
        }
        if pending.ready.is_none() {
            match pending.receiver.try_recv() {
                Ok(result) => pending.ready = Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let enter_requested = pending.enter_requested;
                    self.gameplay_preload = None;
                    warn!("Select Music gameplay preload stopped without returning a result");
                    if enter_requested {
                        self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
                    }
                    return;
                }
            }
        }
        if self
            .gameplay_preload
            .as_ref()
            .is_some_and(|pending| pending.enter_requested)
        {
            self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
        }
    }

    fn take_gameplay_preload(
        &mut self,
        song: &SongData,
        requested_chart_ixs: &[usize],
    ) -> Option<GameplayPreload> {
        let pending = self.gameplay_preload.take()?;
        let preload = match pending.ready? {
            Ok(preload) => preload,
            Err(error) => {
                warn!("Select Music gameplay preload failed: {error}");
                return None;
            }
        };
        if preload.song_path != song.simfile_path
            || preload.requested_chart_ixs != requested_chart_ixs
        {
            warn!("Discarding stale Select Music gameplay preload");
            return None;
        }
        info!(
            "Select Music gameplay preload: song='{}' payload_ms={:.3} elapsed_ms={:.3}",
            song.title, preload.payload_ms, preload.elapsed_ms,
        );
        Some(preload)
    }

    fn finish_gameplay_init(
        &mut self,
        mut gs: GameplayState,
        finish: &GameplayInitFinish,
    ) -> Vec<Command> {
        if let Some(hud) = self.state.screens.stage_presentation.gameplay_hud() {
            gs.presentation.install_hud(hud);
        }
        self.gameplay_live_textures.reset();
        // ITGmania destroys the previous Player sounds before a restart or
        // the next course stage. Gameplay-to-gameplay skips screen exit.
        self.audio.stop_mine_sfx();
        // Releases can arrive while the replacement Lua screen is prepared.
        gs.stage.song_lua.reconcile_held_inputs(|event| self.input.is_down(event));
        gs.stage.song_lua.queue_inputs(self.pending_gameplay_lua_inputs.drain(..));
        if let Some(case) = &self.live_case {
            gs.gameplay.set_live_autoplay_enabled(case.autoplay());
        }
        crate::gameplay_runtime::sync_initial_scores(&mut gs);
        let init_ms = finish.started.elapsed().as_secs_f64() * 1000.0;

        let sfx_prewarm_started = Instant::now();
        self.gameplay_sfx = prewarm_gameplay_sfx(
            &mut self.audio,
            gs.song_lua_visuals(),
            &gs.stage.song_media.sound_paths,
        );
        let sfx_prewarm_ms = sfx_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let background_path =
            Self::refresh_gameplay_background_path(&mut gs, finish.config.show_video_backgrounds);
        let asset_prewarm_started = Instant::now();
        if let Some(backend) = self.backend.as_mut() {
            prewarm_gameplay_assets(
                &mut self.asset_manager,
                backend,
                [
                    &gs.noteskin_assets.noteskin,
                    &gs.noteskin_assets.mine_noteskin,
                    &gs.noteskin_assets.receptor_noteskin,
                    &gs.noteskin_assets.tap_explosion_noteskin,
                ],
                gs.song(),
                gs.song_backgrounds().changes(),
                gs.song_lua_visuals(),
            );
            self.dynamic_media.set_gameplay_background_paths(
                &mut self.asset_manager,
                backend,
                gs.song(),
                gs.song_backgrounds().changes(),
            );
            self.dynamic_media.sync_active_song_lua_videos(
                &mut self.asset_manager,
                backend,
                gs.stage.song_media.video_paths(),
            );
            prewarm_gameplay_banners(
                &mut self.dynamic_media,
                &mut self.asset_manager,
                backend,
                &gs,
                finish.config.gameplay_banner_mode,
            );
        }
        let asset_prewarm_ms = asset_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let text_prewarm_started = Instant::now();
        prewarm_gameplay_text_layout_cache(
            &self.asset_manager,
            &self.state.shell.metrics,
            &mut self.gameplay_text_layout_cache,
            &mut self.gameplay_compose_scratch,
            &mut self.actor_scratch,
            &mut gs,
            &finish.config,
            false,
        );
        let text_prewarm_ms = text_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let total_ms = finish.entry_started.elapsed().as_secs_f64() * 1000.0;
        let song = gs.song();
        let payload_source = if finish.reused_payload {
            "reuse"
        } else {
            "load"
        };
        if total_ms >= 50.0 {
            info!(
                "Gameplay transition timing: song='{}' restart={} payload_source={} payload_ms={:.3} init_ms={init_ms:.3} sfx_prewarm_ms={sfx_prewarm_ms:.3} asset_prewarm_ms={asset_prewarm_ms:.3} text_prewarm_ms={text_prewarm_ms:.3} elapsed_ms={total_ms:.3}",
                song.title, finish.restart, payload_source, finish.payload_ms,
            );
        } else {
            debug!(
                "Gameplay transition timing: song='{}' restart={} payload_source={} payload_ms={:.3} init_ms={init_ms:.3} sfx_prewarm_ms={sfx_prewarm_ms:.3} asset_prewarm_ms={asset_prewarm_ms:.3} text_prewarm_ms={text_prewarm_ms:.3} elapsed_ms={total_ms:.3}",
                song.title, finish.restart, payload_source, finish.payload_ms,
            );
        }
        if !finish.lua_reload && let Some(arena) = self.arena.as_mut() {
            arena.start(&gs);
        }
        if !finish.restart && !finish.lua_reload {
            let side = crate::requestline::requests_side();
            // The requests profile's chart; another player's in versus.
            if let Some(player) =
                (0..gs.num_players()).find(|&player| gs.runtime_player_side(player) == side)
            {
                self.requestline.song_started(song, &gs.charts()[player].short_hash);
            }
        }
        let commands = vec![
            Command::SetPackBanner(gs.presentation.pack_banner_path().map(Path::to_path_buf)),
            Command::SetDynamicBackground(background_path),
        ];
        // Reconcile chart timing and any video fallback once after the deferred
        // command installs the initial media.
        gs.presentation.background_mut().background_path_dirty = true;
        let song_start_sfx = if finish.lua_reload || !config::runtime::get().custom_sounds_enabled {
            None
        } else {
            deadsync_assets::gameplay_presentation::start_sfx(self.state.session.gameplay_restart_count)
        }
            .and_then(|path| {
                self.audio.prepare_sfx(&deadsync_assets::resolve_asset_path(
                    path.to_string_lossy().as_ref(),
                ))
            });
        // Song Lua can change the player count during stage preparation.
        let player_count = gs.num_players();
        if self.state.screens.current_screen == CurrentScreen::Gameplay
            && player_count != profile::get_session_play_style().player_count()
        {
            crate::navigation::write_current_screen_file(
                crate::navigation::current_screen_file_name(CurrentScreen::Gameplay, player_count),
                &self.dirs.current_screen_path(),
            );
        }
        self.state.screens.gameplay_state = Some(gs);
        if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
            crate::gameplay_runtime::enter(
                gs,
                &mut self.state.screens.gameplay_telemetry,
                self.state.play_input_policy.smx_input,
                &mut self.audio,
                &self.gameplay_sfx,
                &mut self.music_clock,
            );
        }
        if let Some(sound) = song_start_sfx {
            self.audio.play_sfx(&sound);
        }
        if let Some(course) = self.state.session.course_run.as_mut() {
            course.run.progress.finish_entry(finish.lua_reload);
        }
        commands
    }

    fn poll_pending_gameplay_init(&mut self, event_loop: &ActiveEventLoop) {
        let Some(result) = self
            .pending_gameplay_init
            .as_mut()
            .map(|pending| pending.poll(Instant::now()))
        else {
            return;
        };
        match result {
            Ok(Some(gs)) => {
                let pending = self
                    .pending_gameplay_init
                    .take()
                    .expect("received Gameplay state requires a pending worker");
                let (commands, target) = match pending.finish {
                    PendingGameplayFinish::Gameplay(finish) => {
                        (self.finish_gameplay_init(gs, &finish), CurrentScreen::Gameplay)
                    }
                    PendingGameplayFinish::Practice(finish) => {
                        (self.finish_practice_init(gs, finish), CurrentScreen::Practice)
                    }
                };
                if self.state.screens.current_screen == target {
                    // Start the prepared intro with the song, after loading.
                    let (_, duration) = self.get_in_transition_for_screen(target);
                    self.state.shell.transition = TransitionState::FadingIn {
                        elapsed: 0.0,
                        duration,
                    };
                    self.sync_gameplay_input_capture();
                }
                self.run_commands(commands, event_loop);
                // Loading time is not gameplay time. Prevent the completion
                // frame from becoming the next frame's simulation delta.
                self.state.shell.last_frame_time = Instant::now();
            }
            Ok(None) => {}
            Err(error) => self.fail_gameplay_init(error),
        }
    }

    fn fail_gameplay_init(&mut self, error: String) {
        self.pending_gameplay_init = None;
        if self.interrupt_course_loading(&error) {
            self.handle_navigation_action(CurrentScreen::Evaluation);
            return;
        }
        error!("Unable to prepare gameplay: {error}");
        self.state.shell.interaction.show_message(
            "Unable to prepare gameplay".to_string(), Instant::now(),
        );
        self.handle_navigation_action(CurrentScreen::SelectMusic);
    }

    /// A failed next-stage load has no gameplay result of its own. Keep the
    /// completed songs and finish the course through the evaluation lifecycle.
    fn interrupt_course_loading(&mut self, error: &str) -> bool {
        let Some(course) = self.state.session.course_run.as_mut() else {
            return false;
        };
        if !course.run.progress.interrupt_loading(course.stage_summaries.len()) {
            return false;
        }
        error!("Unable to prepare next course stage: {error}");
        self.state.shell.interaction.show_message(
            "Unable to prepare next course stage".to_string(),
            Instant::now(),
        );
        self.state.screens.player_options_state = None;
        self.state.pending_stage = None;
        self.pending_gameplay_init = None;
        // A failed Lua screen replacement can still have an unfinished stage.
        // Only completed, already recorded songs belong in this result.
        if let Some(mut gameplay) = self.state.screens.gameplay_state.take() {
            crate::gameplay_runtime::exit(&mut gameplay, &mut self.state.screens.gameplay_telemetry);
        }
        true
    }

    /// Apply a window focus change to all subsystems that care about it.
    ///
    /// Used by both the `WindowEvent::Focused` handler and the initial focus
    /// seed performed in `init_graphics` (and on renderer-switch window
    /// recreation). Always pushes the new focus state to the raw input
    /// backends so their gating flag stays in sync with the shell, and only
    /// runs the change-only side effects (capture sync, modifier reset,
    /// debounce/queue clear, redraw) when the shell focus actually toggled.
    pub(super) fn apply_window_focus_change(
        &mut self,
        focused: bool,
        now: Instant,
        window: Option<&Arc<Window>>,
    ) {
        if window.is_some() {
            if let Err(error) = self.state.shell.fullscreen_state.set_focused(focused) {
                warn!("Failed to change fullscreen focus: {error}");
            }
        }
        deadlib_input_native::set_raw_keyboard_window_focused(focused);
        let plan = apply_shell_window_focus(&mut self.state.shell, focused, now);
        if !plan.changed {
            return;
        }
        if plan.sync_gameplay_capture {
            self.sync_gameplay_input_capture();
        }
        debug!(
            "Window focus changed: focused={} screen={:?}",
            focused, self.state.screens.current_screen
        );
        if plan.clear_live_input {
            self.state.shell.interaction.controls_mut().clear();
            self.input.clear();
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            self.keyboard_handover.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
        } else if let (Some(reason), Some(w)) = (plan.redraw_reason, window) {
            self.request_redraw(w, reason);
        }
    }

    fn sync_lights(&mut self, delta_time: f32, elapsed_seconds: f32, policy: LightingFramePolicy) {
        let active = lighting_frame_active(
            self.state.screens.current_screen,
            policy.driver,
            policy.smx_input,
            policy.smx_panel_lights,
        ) || deadsync_reflex::connected();
        if !active {
            if self.lighting_active {
                self.deactivate_lighting(policy.theme_index);
            }
            self.lighting_active = false;
            return;
        }
        self.lighting_active = true;
        self.sync_reflex_mappings();
        self.lights
            .set_gameplay_pad_lights(policy.gameplay_pad_lights);
        let plan = lighting_frame_plan(
            self.state.screens.current_screen,
            policy.smx_input,
            policy.smx_panel_lights,
        );
        if let Some(context) = plan.screen_mode {
            self.lights.set_mode(lights::screen_light_mode(context));
        }
        let generation = profile_data::runtime_profile_generation();
        let profiles = match &self.lighting_profiles {
            Some(profiles) if profiles.generation == generation
                && profiles.panels_enabled == plan.smx_panels_enabled => profiles,
            _ => self.lighting_profiles.insert(LightingProfiles::resolve(
                generation,
                plan.smx_panels_enabled,
                profile::get_session_snapshot(),
                &self.frame_config,
            )),
        };
        let session = profiles.session;
        let (bg_packs, judge_packs) = (profiles.background, profiles.judgment);
        self.lights.set_joined([
            session.side_joined(profile_data::PlayerSide::P1),
            session.side_joined(profile_data::PlayerSide::P2),
        ]);
        self.lights.set_hide_flags(self.current_light_hide_flags());
        self.sync_gameplay_light_blinks(
            plan.gameplay_target,
            policy.simplify_bass,
            plan.smx_panels_enabled,
            session.play_style,
            session.player_side,
        );
        self.sync_smx_pad_gifs(
            plan.smx_panels_enabled,
            policy.smx_input,
            policy.smx_idle_lights_black,
            policy.theme_index,
            bg_packs,
            judge_packs,
        );
        self.sync_smx_pad_blackout(
            plan.smx_panels_enabled,
            session.play_style,
            session.player_side,
        );
        if plan.smx_select_music_beat {
            // One f32 per frame; the driver drops it unless the background is
            // actually beat-locked.
            self.smx_panels
                .set_beat(screens::select_music::selection_anim_beat(
                    &self.state.screens.select_music_state,
                ));
        }
        self.lights.tick(delta_time, elapsed_seconds);
        self.sync_reflex_lights(session.player_side);
    }

    fn deactivate_lighting(&mut self, theme_index: i32) {
        self.gameplay_lights.clear();
        self.lights.clear_blinks();
        self.smx_panels.deactivate();
        let none = [config::options::SmxPackName::default(); 2];
        self.sync_smx_pad_gifs(false, false, false, theme_index, none, none);
        if self.smx_blackout_synced != [false; 2] {
            self.smx_blackout_synced = [false; 2];
            for pad in 0..deadsync_smx::panels::PADS {
                self.smx_panels.set_pad_blackout(pad, false);
            }
        }
    }

    fn refresh_selection_profile_snapshot(&mut self, policy: (bool, bool, bool)) -> bool {
        let generation = profile_data::runtime_profile_generation();
        let source_dirty = self.selection_profile_snapshot.is_none()
            || self.selection_profile_generation != generation
            || self.selection_profile_policy != Some(policy);
        let changed = if source_dirty {
            let snapshot =
                profile_data::runtime_music_profile_snapshot(policy.0, policy.1, policy.2);
            let changed = self
                .selection_profile_snapshot
                .as_ref()
                .is_none_or(|previous| !Arc::ptr_eq(previous, &snapshot));
            self.selection_profile_generation = generation;
            self.selection_profile_policy = Some(policy);
            self.selection_profile_snapshot = Some(snapshot);
            changed
        } else {
            false
        };
        changed
    }

    fn gameplay_stage_result(gameplay: &ActiveGameplayStage) -> stage_stats::StageSummary {
        let online = std::array::from_fn(|player| {
            if player >= gameplay.num_players().min(MAX_PLAYERS) {
                return Default::default();
            }
            (
                scores::groovestats_eval_state_from_gameplay(gameplay, player),
                deadsync_profile_gameplay::itl_eval_state_from_app_runtime(gameplay, player),
            )
        });
        deadsync_profile_gameplay::results::stage_result(&gameplay.gameplay, online)
    }

    fn evaluation_entry(
        gameplay: &ActiveGameplayStage,
        stage: &stage_stats::StageSummary,
        stage_number: usize,
        config: &config::app_config::Config,
    ) -> (
        EvaluationStageView<Arc<Noteskin>, profile_data::PlayerSide>,
        EvaluationContextView,
    ) {
        let result = crate::session_results::evaluation_view(
            gameplay,
            stage,
            stage_number,
            config,
            |player| deadsync_assets::gameplay_presentation::field::preferred_mods_text(gameplay, player),
        );
        let profile = profile_data::runtime_music_profile_snapshot(
            config.enable_groovestats,
            config.enable_arrowcloud,
            config.auto_populate_gs_scores,
        );
        let context = evaluation_context_view(
            evaluation_views::EvaluationFramePolicy::from_config(config).context(),
            &profile,
        );
        (result, context)
    }

    fn execute_evaluation_score_runtime(gameplay: &ActiveGameplayStage, pack_group: &str) {
        // Persist one score file per play, including fails and replay lane input,
        // unless the gameplay runtime marked the run as disqualified.
        deadsync_profile_gameplay::save_local_scores_from_app_runtime(gameplay);
        let _ = deadsync_profile_gameplay::save_itl_data_from_app_runtime(gameplay);
        scores::submit_groovestats_payloads_from_gameplay(gameplay, |player| {
            deadsync_profile_gameplay::itl_current_score_hundredths_from_runtime(gameplay, player)
        });
        scores::submit_arrowcloud_payloads_from_gameplay(gameplay, pack_group);
    }

    fn finalize_gameplay_scores(&mut self, gameplay: &GameplayState) {
        Self::execute_evaluation_score_runtime(&gameplay.stage, &gameplay.pack_group);
        if let Some(arena) = self.arena.as_mut() {
            arena.finish(&gameplay.stage);
        }
    }

    fn retry_evaluation_submissions(&self) -> bool {
        let mut retried = false;
        let queries = evaluation_views::chart_queries(self.state.screens.evaluation_stage.as_ref());
        for (side, chart_hash) in queries.into_iter().flatten() {
            retried |= scores::retry_groovestats_submit(chart_hash, side);
            retried |= scores::retry_arrowcloud_submit(chart_hash, side);
        }
        retried
    }

    fn sync_arrowcloud_result_dialogs(&mut self) {
        let evaluation_active = self.state.screens.current_screen == CurrentScreen::Evaluation;
        let enabled = self.frame_config.show_arrowcloud_result_dialogs;
        let requests = deadsync_online::arrowcloud::take_result_dialog_requests();
        self.arrowcloud_result_ready_scratch.clear();
        if let Some(service) = self.arrowcloud_result_dialog.as_ref() {
            service.drain_ready(&mut self.arrowcloud_result_ready_scratch);
        }
        if !evaluation_active || !enabled {
            self.arrowcloud_result_ready_scratch.clear();
            return;
        }
        if requests.is_empty() && self.arrowcloud_result_ready_scratch.is_empty() {
            return;
        }

        let queries = evaluation_views::chart_queries(self.state.screens.evaluation_stage.as_ref());
        let is_current = |side, chart_hash: &str, token| {
            queries.iter().flatten().any(|(current_side, current_hash)| {
                *current_side == side && current_hash.eq_ignore_ascii_case(chart_hash)
            }) && deadsync_score::arrowcloud_submit_ui_token_matches(
                profile_data::player_side_index(side),
                chart_hash,
                token,
            )
        };
        for request in requests {
            if is_current(request.side, &request.chart_hash, request.token) {
                self.arrowcloud_result_dialog
                    .get_or_insert_with(arrowcloud_result_dialog::Service::new)
                    .submit(request);
            }
        }
        let state = &mut self.state.screens.evaluation_state;
        for ready in self.arrowcloud_result_ready_scratch.drain(..) {
            if is_current(ready.side, &ready.chart_hash, ready.token) {
                let side = ready.side;
                ActiveTheme::sync_evaluation_result_dialog(state, side, ready.register_textures());
            }
        }
    }

    fn sync_active_online_runtime_view(&mut self, now: Instant) {
        self.sync_arrowcloud_result_dialogs();
        match self.state.screens.current_screen {
            CurrentScreen::Gameplay => {
                // Offline stages cannot become lobby stages mid-song. Avoid the
                // snapshot/reconnect locks entirely unless this stage entered
                // Gameplay from a joined lobby (including reconnecting lobbies).
                let uses_live_lobby = self
                    .state
                    .screens
                    .gameplay_state
                    .as_ref()
                    .is_some_and(|state| state.lobby_session.uses_live_runtime());
                if !uses_live_lobby {
                    return;
                }
                if let Some(lobby) = self.gameplay_lobby.refresh_if_dirty(now)
                    && let Some(state) = self.state.screens.gameplay_state.as_mut()
                {
                    state.lobby_session.sync_runtime_view(lobby);
                }
            }
            CurrentScreen::Evaluation => {
                self.sync_evaluation_runtime_view(self.evaluation_policy, now);
            }
            _ => {}
        }
    }

    fn scorebox_side_view(
        player: &profile_data::ScoreboxProfileView,
        chart_hash: Option<String>,
        leaderboards: Option<deadsync_score::CachedPlayerLeaderboardData>,
        pane_filter: deadsync_score::SelectMusicScoreboxFilter,
    ) -> ScoreboxSideView {
        let profile_id = player.leaderboard.persistent_profile_id();
        let local_itg = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| scores::get_cached_local_score_for_profile(profile_id, hash))
                .map(|score| ScoreboxLocalView {
                    score_10000: score.score_percent * 10000.0,
                    failed: score.grade == deadsync_score::Grade::Failed,
                })
        });
        let local_ex = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| {
                    scores::get_cached_local_ex_score_for_profile(profile_id, hash)
                })
                .map(|score| ScoreboxLocalView {
                    score_10000: score.percent * 100.0,
                    failed: score.is_fail,
                })
        });
        let local_hard_ex = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| {
                    scores::get_cached_local_hard_ex_score_for_profile(profile_id, hash)
                })
                .map(|score| ScoreboxLocalView {
                    score_10000: score.percent * 100.0,
                    failed: score.is_fail,
                })
        });
        let local_itl = chart_hash.as_deref().and_then(|hash| {
            scores::get_cached_itl_score_for_profile(hash, profile_id).map(|score| {
                ScoreboxLocalView {
                    score_10000: f64::from(score.ex_hundredths),
                    failed: false,
                }
            })
        });
        let machine_itg = chart_hash.as_deref().and_then(|hash| {
            scores::get_machine_record_local(hash).map(|(name, score)| ScoreboxMachineView {
                name,
                score_10000: score.score_percent * 10000.0,
                failed: score.grade == deadsync_score::Grade::Failed,
            })
        });
        ScoreboxSideView {
            joined: player.joined,
            chart_hash,
            online_active: player.leaderboard.online_active(),
            show_ex_score: player.leaderboard.show_ex_score,
            pane_filter,
            display_name: Arc::clone(&player.display_name),
            groovestats_username: Arc::clone(&player.groovestats_username),
            player_initials: Arc::clone(&player.player_initials),
            local_itg,
            local_ex,
            local_hard_ex,
            local_itl,
            machine_itg,
            leaderboards,
        }
    }

    /// Translate the complete fixed wheel request in one pass so profiles,
    /// caches, and online snapshots are captured once per frame. The large
    /// entry match is intentionally kept here because splitting it would pass
    /// the same runtime context through several single-use wrappers.
    fn prepare_music_wheel_runtime(
        request: MusicWheelRuntimeRequest<'_>,
        profiles: &profile_data::ScoreboxRuntimeView,
        display: MusicWheelDisplayPolicy,
    ) -> MusicWheelRuntimeView {
        let has_srpg = request.slots.iter().any(|slot| {
            matches!(
                slot,
                MusicWheelSlotRuntimeRequest::Song {
                    is_srpg_event: true,
                    ..
                }
            )
        });
        let has_event = has_srpg
            || request.slots.iter().any(|slot| {
                matches!(
                    slot,
                    MusicWheelSlotRuntimeRequest::Song {
                        is_itl_event: true,
                        ..
                    }
                )
            });
        let read_percentages = match request.score_mode {
            config::theme::SelectMusicWheelScoreMode::None => false,
            config::theme::SelectMusicWheelScoreMode::Events => has_event,
            config::theme::SelectMusicWheelScoreMode::All => true,
        };
        let read_event_scores = read_percentages && has_event;
        let joined = [profiles.sides[0].joined, profiles.sides[1].joined];
        let profile_ids: [Option<&str>; 2] = std::array::from_fn(|side_idx| {
            joined[side_idx]
                .then(|| profiles.sides[side_idx].leaderboard.persistent_profile_id())
                .flatten()
        });
        for side_idx in 0..2 {
            let Some(profile_id) = profile_ids[side_idx] else {
                continue;
            };
            if request.read_scores || read_percentages || has_srpg {
                scores::ensure_score_caches_loaded(profile_id);
            }
            if request.rank_source != MusicWheelRankSource::None || read_event_scores {
                scores::ensure_itl_wheel_caches_loaded(profile_id);
            }
        }
        let itl_contexts: [Option<scores::ItlWheelSideContext<'_>>; 2] =
            std::array::from_fn(|side_idx| {
                let fetch = request.sides[side_idx];
                (joined[side_idx]
                    && (request.rank_source != MusicWheelRankSource::None
                        || read_event_scores
                        || fetch.fetch_itl_rank
                        || fetch.fetch_itl_score
                        || fetch.fetch_srpg_score))
                    .then(|| {
                        scores::ItlWheelSideContext::for_profile(
                            &profiles.sides[side_idx].leaderboard,
                        )
                    })
            });
        for (side_idx, side_request) in request.sides.into_iter().enumerate() {
            if !joined[side_idx] {
                continue;
            }
            let Some(chart_hash) = side_request.chart_hash else {
                continue;
            };
            if let Some(context) = itl_contexts[side_idx].as_ref() {
                if side_request.fetch_itl_rank {
                    let _ = context.get_or_fetch_tournament_rank(chart_hash);
                }
                if side_request.fetch_itl_score {
                    let _ = context.get_or_fetch_self_ex_score(chart_hash);
                }
                if side_request.fetch_srpg_score {
                    let _ = context.get_or_fetch_srpg_self_score(chart_hash);
                }
            }
        }
        let overall_ranks: [Option<Arc<deadsync_score::OnlineItlOverallRanks>>; 2] =
            std::array::from_fn(|side_idx| {
                (joined[side_idx] && request.rank_source == MusicWheelRankSource::Overall).then(
                    || {
                        scores::get_cached_itl_tournament_overall_ranks_for_profile(
                            side_idx,
                            joined[side_idx],
                            &profiles.sides[side_idx].leaderboard,
                        )
                    },
                )
            });
        let favorite_queries = request.slots.map(|slot| match slot {
            MusicWheelSlotRuntimeRequest::Empty => profile_data::FavoriteMembershipQuery::None,
            MusicWheelSlotRuntimeRequest::Pack { key } => {
                profile_data::FavoriteMembershipQuery::Pack(key)
            }
            MusicWheelSlotRuntimeRequest::Series { key } => {
                profile_data::FavoriteMembershipQuery::Series(key)
            }
            MusicWheelSlotRuntimeRequest::Song { song, .. } => {
                profile_data::FavoriteMembershipQuery::Song(song)
            }
        });
        let favorite_membership = profile_data::runtime_favorite_membership(&favorite_queries);
        let unlock_song_dirs = request.slots.map(|slot| match slot {
            MusicWheelSlotRuntimeRequest::Song {
                unlock_song_dir, ..
            } => unlock_song_dir,
            _ => None,
        });
        let unlock_membership =
            scores::itl_song_folders_unlocked_with_profiles(&unlock_song_dirs, profile_ids);
        let score_queries: [Option<(&str, &str)>; MUSIC_WHEEL_SLOT_COUNT * 2] =
            std::array::from_fn(|query_idx| {
                let slot_idx = query_idx / 2;
                let side_idx = query_idx % 2;
                match request.slots[slot_idx] {
                    MusicWheelSlotRuntimeRequest::Song { chart_hashes, .. } => {
                        profile_ids[side_idx].zip(chart_hashes[side_idx])
                    }
                    _ => None,
                }
            });
        let cached_scores = request
            .read_scores
            .then(|| scores::cached_best_itg_scores(&score_queries));
        let wheel_scores = (request.read_scores || read_percentages || has_srpg)
            .then(|| deadsync_score::runtime_cached_wheel_scores(&score_queries));
        let slots = std::array::from_fn(|slot_idx| {
            let mut view = MusicWheelSlotRuntimeView::default();
            match request.slots[slot_idx] {
                MusicWheelSlotRuntimeRequest::Empty => {}
                MusicWheelSlotRuntimeRequest::Pack { .. }
                | MusicWheelSlotRuntimeRequest::Series { .. } => {
                    for side_idx in 0..2 {
                        view.sides[side_idx].favorite =
                            joined[side_idx] && favorite_membership[slot_idx][side_idx];
                    }
                }
                MusicWheelSlotRuntimeRequest::Song {
                    song,
                    chart_hashes,
                    golf_pars,
                    has_edit,
                    is_srpg_event,
                    is_itl_event,
                    unlock_song_dir,
                    sync_pref,
                } => {
                    view.has_edit = has_edit;
                    view.is_srpg_event = is_srpg_event;
                    view.sync_pref = sync_pref;
                    view.golf_pars = golf_pars;
                    for side_idx in 0..2 {
                        if !joined[side_idx] {
                            continue;
                        }
                        let chart_hash = chart_hashes[side_idx];
                        let profile_id = profile_ids[side_idx];
                        let context = itl_contexts[side_idx].as_ref();
                        let side_view = &mut view.sides[side_idx];
                        side_view.favorite = favorite_membership[slot_idx][side_idx];
                        side_view.locked =
                            unlock_song_dir.is_some() && !unlock_membership[slot_idx][side_idx];
                        if let Some(chart_hash) = chart_hash {
                            side_view.score = cached_scores
                                .as_ref()
                                .and_then(|scores| scores[slot_idx * 2 + side_idx]);
                            side_view.itl_rank = match request.rank_source {
                                MusicWheelRankSource::None => None,
                                MusicWheelRankSource::Chart => context
                                    .and_then(|context| context.cached_tournament_rank(chart_hash)),
                                MusicWheelRankSource::Overall => overall_ranks[side_idx]
                                    .as_ref()
                                    .and_then(|ranks| ranks.get(chart_hash))
                                    .copied(),
                            };
                            let personal = wheel_scores
                                .as_ref()
                                .map(|scores| scores[slot_idx * 2 + side_idx])
                                .unwrap_or_default();
                            side_view.lamp = personal.lamp;
                            if is_srpg_event {
                                side_view.srpg_pass_rate_hundredths = personal.pass_rate_hundredths;
                            }
                            if read_percentages {
                                let online_event_score = context.and_then(|context| {
                                    if is_srpg_event {
                                        context.cached_srpg_self_score(chart_hash)
                                    } else if is_itl_event {
                                        context.cached_self_ex_score(chart_hash)
                                    } else {
                                        None
                                    }
                                });
                                // Use this player's exact chart, not the song's ITL path-map entry.
                                let local_itl = (is_itl_event && !is_srpg_event)
                                    .then(|| {
                                        profile_id.and_then(|id| {
                                            deadsync_score::cached_itl_chart_score(id, chart_hash)
                                        })
                                    })
                                    .flatten();
                                let online_itl_points = (is_itl_event && !is_srpg_event)
                                    .then(|| {
                                        online_event_score.and_then(|ex| {
                                            song.charts
                                                .iter()
                                                .find(|chart| chart.short_hash == chart_hash)
                                                .and_then(|chart| {
                                                    scores::itl_points_for_chart(chart, ex)
                                                })
                                        })
                                    })
                                    .flatten();
                                side_view.percentage = crate::select_music::resolve_wheel_score(
                                    crate::select_music::WheelScoreInput {
                                        mode: request.score_mode,
                                        score_type: request.score_type,
                                        show_fails: request.show_failed_scores,
                                        is_srpg: is_srpg_event,
                                        is_itl: is_itl_event,
                                        personal,
                                        online_event_score,
                                        online_itl_points,
                                        local_itl,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            view
        });
        MusicWheelRuntimeView {
            joined,
            play_style: profiles.play_style,
            translated_titles: display.translated_titles,
            song_bg_dimmed: display.song_bg_dimmed,
            section_bg_dimmed: display.section_bg_dimmed,
            slots,
        }
    }

    fn prepare_select_course_score(
        request: SelectCourseScoreRequest<'_>,
        profiles: &profile_data::ScoreboxRuntimeView,
    ) -> SelectCourseScoreView {
        let pane_side =
            if profile_data::is_single_p2_side(profiles.play_style, profiles.player_side) {
                profile_data::PlayerSide::P2
            } else {
                profile_data::PlayerSide::P1
            };
        let pane_profile = &profiles.sides[profile_data::player_side_index(pane_side)];
        let player_score_percent = request
            .course_hash
            .and_then(|hash| {
                pane_profile
                    .leaderboard
                    .persistent_profile_id()
                    .and_then(|profile_id| {
                        scores::get_cached_local_score_for_profile(profile_id, hash)
                    })
            })
            .filter(|score| {
                score.grade != deadsync_score::Grade::Failed || score.score_percent > 0.0
            })
            .map(|score| score.score_percent);
        let (machine_initials, machine_score_percent) = request
            .course_hash
            .and_then(scores::get_machine_record_local)
            .filter(|(_, score)| {
                score.grade != deadsync_score::Grade::Failed || score.score_percent > 0.0
            })
            .map_or((None, None), |(initials, score)| {
                (Some(initials), Some(score.score_percent))
            });
        SelectCourseScoreView {
            mode_show_ex_score: profiles.sides[0].leaderboard.show_ex_score,
            pane_show_ex_score: pane_profile.leaderboard.show_ex_score,
            player_initials: pane_profile.player_initials.to_string(),
            player_score_percent,
            machine_initials,
            machine_score_percent,
        }
    }

    fn select_course_context(
        policy: SelectCoursePolicyView,
        profile: &profile_data::MusicProfileSnapshot,
    ) -> SelectCourseContextView {
        let scorebox = &profile.scorebox;
        SelectCourseContextView {
            policy,
            play_style: scorebox.play_style,
            player_side: scorebox.player_side,
            joined: scorebox.sides.each_ref().map(|side| side.joined),
            music_rate: profile.music_rate,
        }
    }

    fn select_course_players(
        profile: &profile_data::MusicProfileSnapshot,
    ) -> [SelectFlowPlayerView; 2] {
        std::array::from_fn(|side_idx| {
            let side = &profile.scorebox.sides[side_idx];
            SelectFlowPlayerView {
                joined: side.joined,
                guest: side.guest,
                display_name: side.display_name.to_string(),
                avatar_texture_key: profile.avatar_texture_keys[side_idx]
                    .as_ref()
                    .map(ToString::to_string),
            }
        })
    }

    fn sync_select_course_runtime_view(&mut self, policy: SelectCourseFramePolicy) {
        if self.state.screens.current_screen != CurrentScreen::SelectCourse {
            return;
        }
        let profile_snapshot_changed =
            self.refresh_selection_profile_snapshot(policy.profile_policy());
        let profile_snapshot = self
            .selection_profile_snapshot
            .as_ref()
            .expect("Select Course profile snapshot should be warmed");
        let profile_dirty = self.select_course_profile_rebuild || profile_snapshot_changed;
        self.select_course_profile_rebuild = false;
        if self.select_course_settings_rebuild || profile_dirty {
            let context = Self::select_course_context(policy.context, profile_snapshot);
            select_course::sync_context(&mut self.state.screens.select_course_state, context);
        }
        self.select_course_settings_rebuild = false;

        let source = select_course::runtime_token(&self.state.screens.select_course_state);
        let runtime_dirty = self.select_course_runtime_rebuild
            || self
                .select_course_runtime_key
                .as_ref()
                .is_none_or(|key| !key.matches(source, profile_snapshot, policy.wheel));
        let (music_wheel, score) = if runtime_dirty {
            let profile_view = &profile_snapshot.scorebox;
            let music_wheel = Self::prepare_music_wheel_runtime(
                select_course::music_wheel_runtime_request(&self.state.screens.select_course_state),
                profile_view,
                policy.wheel,
            );
            let score = Self::prepare_select_course_score(
                select_course::score_runtime_request(&self.state.screens.select_course_state),
                profile_view,
            );
            self.select_course_runtime_key = Some(SelectCourseRuntimeKey::new(
                source,
                profile_snapshot,
                policy.wheel,
            ));
            (Some(music_wheel), Some(score))
        } else {
            (None, None)
        };
        self.select_course_runtime_rebuild = false;
        let players = profile_dirty.then(|| Self::select_course_players(profile_snapshot));
        if players.is_none() && music_wheel.is_none() {
            return;
        }
        select_course::sync_runtime_view(
            &mut self.state.screens.select_course_state,
            SelectCourseRuntimeView {
                players,
                music_wheel,
                score,
            },
        );
    }

    /// Select Course advances its wheel from held input during `step_idle` too.
    /// Keep its retained wheel and score presentation on the same selection as
    /// actor construction without rebuilding anything on a steady frame.
    fn sync_select_course_runtime_after_step(&mut self, policy: SelectCourseFramePolicy) {
        if self.state.screens.current_screen != CurrentScreen::SelectCourse {
            return;
        }
        let source = select_course::runtime_token(&self.state.screens.select_course_state);
        let synced = self
            .select_course_runtime_key
            .as_ref()
            .map(|key| key.source);
        if post_step_sync_needed(synced, source) {
            self.sync_select_course_runtime_view(policy);
        }
    }

    fn sync_main_menu_runtime_view(&mut self) {
        let view = crate::main_menu::runtime_view(self.state.coin.coin_balance());
        self.state.screens.menu_state.sync_runtime(view);
    }

    fn coin_select_music_init_view(&self, mut view: SelectMusicInitView) -> SelectMusicInitView {
        view.policy.interaction.show_random_entries = self
            .state
            .screens
            .wheel(CurrentScreen::SelectMusic)
            .is_some_and(|selection| selection.show_random_entries());
        let options = config::runtime::get().coin;
        let session = profile::get_session_snapshot();
        let premium_free = matches!(session.play_mode, profile_data::PlayMode::PremiumFree);
        let now = Instant::now();
        for pack in &mut view.song_packs {
            pack.songs.retain(|song| {
                if premium_free {
                    self.state
                        .coin
                        .premium_song_allowed(options, song.music_length_seconds, now)
                } else {
                    self.state.coin.song_allowed(
                        options,
                        song.precise_last_second(),
                        session.music_rate,
                        now,
                    )
                }
            });
        }
        view.song_packs.retain(|pack| !pack.songs.is_empty());
        view
    }

    const fn sync_light_input(&mut self, ev: &InputEvent) {
        match light_input_route(ev.action, ev.pressed) {
            LightInputRoute::Pad {
                player,
                button,
                pressed,
            } => {
                self.lights.set_button_pressed(player, button, pressed);
            }
            LightInputRoute::Menu {
                player,
                button,
                pressed,
            } => {
                self.lights.set_menu_button_pressed(player, button, pressed);
            }
            LightInputRoute::Ignore => {}
        }
    }

    fn current_light_hide_flags(&self) -> [HideFlags; 2] {
        let screen = self.state.screens.current_screen;
        let gameplay_state = match screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            _ => None,
        };
        gameplay_state.map_or_else(
            || [HideFlags::default(); 2],
            |state| {
                hide_flags_for_profiles(std::array::from_fn(|player| {
                    state.profiles()[player].hide_light_type
                }))
            },
        )
    }

    fn sync_gameplay_light_blinks(
        &mut self,
        target: GameplayLightSyncTarget,
        simplify_bass: bool,
        smx_enabled: bool,
        play_style: profile_data::PlayStyle,
        player_side: profile_data::PlayerSide,
    ) {
        let gameplay = match target {
            GameplayLightSyncTarget::Gameplay => self.state.screens.gameplay_state.as_ref(),
            GameplayLightSyncTarget::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            GameplayLightSyncTarget::Clear => None,
        };
        if let Some(gameplay) = gameplay {
            let notes = gameplay.notes();
            self.gameplay_lights.queue_blinks(
                &mut self.lights,
                lights::gameplay::GameplayLightFrame {
                    music_time_ns: gameplay.current_music_time_ns(),
                    chart_id: notes.as_ptr() as usize,
                    note_count: notes.len(),
                    note_times_ns: gameplay.note_time_cache_ns(),
                    cols_per_player: gameplay.cols_per_player(),
                },
                simplify_bass,
                |index| gameplay_pad_light_column(&notes[index]),
            );
            if smx_enabled {
                self.smx_panels.update(gameplay, play_style, player_side);
            } else {
                self.smx_panels.deactivate();
            }
            return;
        }
        self.gameplay_lights.clear();
        self.smx_panels.deactivate();
    }

    /// Keep the SMX pad GIF state in step with the options and the current screen:
    /// the full-pad background follows the screen role (and the current song's
    /// per-song/per-pack override, if any), and the judgement animation set
    /// follows the (enabled, pack) pair. Cheap per frame: lookups only happen
    /// when the toggle, screen role, pack, or current song folder changes, and
    /// the driver deduplicates the rest.
    fn sync_smx_pad_gifs(
        &mut self,
        enabled: bool,
        smx_input: bool,
        idle_black: bool,
        theme_index: i32,
        bg_packs: [config::options::SmxPackName; 2],
        judge_packs: [config::options::SmxPackName; 2],
    ) {
        let frame_plan = smx_pad_gif_frame_plan(
            self.state.screens.current_screen,
            enabled,
            smx_input,
            options::is_smx_config_view(&self.state.screens.options_state),
            self.state.screens.evaluation_stage.as_ref(),
        );
        let role = frame_plan.role;

        // Idle-black mode: when the feature is on and the screen would normally
        // show a background (role is Some) but nothing resolves for it, keep the
        // worker active so the pads hold solid black instead of reverting to the
        // pad firmware's built-in lighting. Screens with no role (Init,
        // TestLights, pad assignment, the SMX options assignment preview) still
        // release the pads: they drive the LEDs themselves. Runs before the
        // dedup key check below because the option is not part of the key; the
        // driver dedups the value itself.
        self.smx_panels.set_idle_black(role.is_some() && idle_black);

        // A song rescan may have changed per-song/per-pack files; drop the
        // scoped cache and force a re-resolve (a recycled `Arc` pointer must not
        // read as the same song).
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if generation != self.smx_scoped_bg_generation {
            self.smx_scoped_bg_generation = generation;
            self.smx_scoped_bg_cache.clear();
            self.smx_bg_synced = None;
        }

        // The song whose per-song/per-pack background applies here: the playing
        // song in gameplay, the highlighted song on song select. Identified by
        // `Arc` pointer so the per-frame dedup never allocates.
        let song = frame_plan
            .current_song_needed
            .then(|| self.current_smx_song())
            .flatten();
        let song_id = song.as_ref().map(|s| std::sync::Arc::as_ptr(s) as usize);

        // On results screens, include the grade (and the difficulty of the chart
        // that earned it) in the key so a new result re-resolves to a
        // grade/difficulty-specific gif even when the role and song haven't changed.
        let result_context = frame_plan.result_context;
        let eval_grade = result_context.grade;
        let eval_difficulty = result_context.difficulty;

        let synced = SmxAnimationSyncKey::new(
            enabled,
            role,
            bg_packs,
            judge_packs,
            song_id,
            result_context.grade_sprite_state(),
            eval_difficulty,
        );
        if self.smx_bg_synced == Some(synced) {
            return;
        }
        let pack_changed = self
            .smx_bg_synced
            .is_none_or(|previous| previous.packs_changed(synced));
        self.smx_bg_synced = Some(synced);

        let song_dir = song
            .as_ref()
            .and_then(|s| s.simfile_path.parent())
            .map(Path::to_path_buf);
        // The song's tempo selects among BPM variants of a role (denser gif at
        // low tempo, sparser at high). `max_bpm` is the conservative pick: the
        // chosen variant stays under the pad's 30fps even at the song's fastest.
        let song_bpm = song
            .as_ref()
            .map(|s| s.max_bpm as f32)
            .filter(|b| b.is_finite() && *b > 0.0);

        // Resolve and push the background for each pad slot independently so P1 and P2
        // can show different packs in versus mode. Scoped (per-song/per-pack folder) gifs
        // are pack-independent and may resolve to the same Arc for both slots; the driver
        // deduplicates by pointer so no redundant work reaches the worker.
        for pad in 0..deadsync_smx::panels::PADS {
            let pack_str = (!bg_packs[pad].is_empty()).then_some(bg_packs[pad].as_str());
            let anim = role.and_then(|role| {
                // Resolution order: the song's own background, then its pack's, then
                // the global pack (selected -> basic), then the global `default`
                // role. `_25` is the baseline both pad layouts render; 16-LED pads
                // show its outer ring. Each tier picks the BPM-best variant.
                // Scoped (song/pack folder) gifs are authored by the song and sit
                // above pack policy, so the selected pack's `CanBeEmpty` does not
                // affect them.
                let scoped = song_dir
                    .as_deref()
                    .and_then(|dir| self.resolve_scoped_smx_background(dir, role, song_bpm));
                scoped.or_else(|| {
                    let registry = self.smx_gif_registry().clone();
                    let size = deadsync_smx::gifs::PadSize::Leds25;
                    // Global-registry role candidates, most specific first: on
                    // results screens the grade- and difficulty-specific roles
                    // (`results_role_candidates` documents and tests the exact
                    // order), then the screen role, then the global `default`
                    // role. A candidate the selected pack declares under
                    // `CanBeEmpty` (and doesn't supply) ends the chain with no
                    // animation at all: the pack opted that name out, so a later
                    // candidate must not resurrect one.
                    let mut candidates: Vec<String> = if role == "results" {
                        eval_grade
                            .map(|grade| {
                                deadsync_smx::panel_fx::results_role_candidates(
                                    grade.gif_suffix(),
                                    grade.gif_base().map(|base| base.gif_suffix()),
                                    eval_difficulty,
                                )
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    candidates.push(role.to_owned());
                    candidates.push("default".to_owned());
                    for name in &candidates {
                        if registry.background_declared_empty(pack_str, name, size) {
                            return None;
                        }
                        if let Some(anim) = registry.background(pack_str, name, size, song_bpm) {
                            // Only pack-resolved gifs get tinted; a per-song/pack
                            // scoped gif (the `scoped` branch above) is fully
                            // authored by the song and left as-is.
                            return Some(self.maybe_tint_smx_background(
                                pack_str,
                                role,
                                eval_difficulty,
                                anim,
                                theme_index,
                            ));
                        }
                    }
                    None
                })
            });
            let background = anim.map(|anim| {
                // A beat-suffixed gif beat-locks on song select, the one screen with
                // a live beat source (the music preview); elsewhere it plays realtime
                // rather than freezing on a stale beat.
                let clock = match anim.beats_per_loop {
                    Some(beats_per_loop) if frame_plan.beat_locked => {
                        deadsync_smx::panels::Clock::BeatLocked { beats_per_loop }
                    }
                    _ => deadsync_smx::panels::Clock::Realtime,
                };
                (anim, clock)
            });
            self.smx_panels.set_background_for_pad(pad, background);
        }

        if pack_changed {
            for pad in 0..deadsync_smx::panels::PADS {
                let gifs = if enabled {
                    let registry = self.smx_gif_registry().clone();
                    let judge_pack_str =
                        (!judge_packs[pad].is_empty()).then_some(judge_packs[pad].as_str());
                    deadsync_smx::panel_fx::JudgementGifs::resolve(&registry, judge_pack_str)
                } else {
                    deadsync_smx::panel_fx::JudgementGifs::default()
                };
                self.smx_panels.set_judgement_gifs_for_pad(pad, gifs);
            }
        }
    }

    /// Black out the unused pad slot when a single player is in game mode.
    /// In Versus / Doubles both pads are in use; in Single play the non-session slot
    /// gets solid black so only the pad the player stands on is lit.
    fn sync_smx_pad_blackout(
        &mut self,
        enabled: bool,
        play_style: profile_data::PlayStyle,
        player_side: profile_data::PlayerSide,
    ) {
        let blackout = smx_pad_blackout(
            self.state.screens.current_screen,
            enabled,
            play_style,
            player_side,
        );
        if blackout != self.smx_blackout_synced {
            self.smx_blackout_synced = blackout;
            for (pad, &on) in blackout.iter().enumerate() {
                self.smx_panels.set_pad_blackout(pad, on);
            }
        }
    }

    /// The song whose per-song/per-pack SMX background applies on the current
    /// screen: the playing song in gameplay/practice, the highlighted song on
    /// song select. `None` elsewhere or with no song. A cheap `Arc` clone.
    fn current_smx_song(&self) -> Option<std::sync::Arc<deadsync_chart::SongData>> {
        let screens = &self.state.screens;
        match screens.current_screen {
            CurrentScreen::Gameplay => screens.gameplay_state.as_ref().map(|gs| gs.song_arc()),
            CurrentScreen::Practice => screens
                .practice_state
                .as_ref()
                .map(|ps| ps.gameplay.song_arc()),
            CurrentScreen::SelectMusic => {
                select_music::highlighted_song(&screens.select_music_state)
            }
            _ => None,
        }
    }

    /// Resolve a per-song then per-pack background for `role` from the song
    /// folder's and pack folder's `smx-pad-lights/` subfolders, decoding once
    /// and caching the variant list (an empty list is the negative "no gif
    /// here" entry) so a folder is touched at most once per song-cache
    /// generation. Picks the BPM-best variant for `song_bpm`.
    fn resolve_scoped_smx_background(
        &mut self,
        song_dir: &Path,
        role: &'static str,
        song_bpm: Option<f32>,
    ) -> Option<std::sync::Arc<deadsync_smx::gifs::FullPadAnim>> {
        let song_scope = song_dir.join("smx-pad-lights");
        let pack_scope = song_dir.parent().map(|p| p.join("smx-pad-lights"));
        for dir in std::iter::once(song_scope).chain(pack_scope) {
            let variants = self
                .smx_scoped_bg_cache
                .entry((dir.clone(), role))
                .or_insert_with(|| {
                    deadsync_smx::gifs::load_scoped_background(
                        &dir,
                        role,
                        deadsync_smx::gifs::PadSize::Leds25,
                    )
                });
            if let Some(anim) = deadsync_smx::gifs::select_variant(variants, song_bpm) {
                return Some(anim);
            }
        }
        None
    }

    /// Decode the SMX GIF assets on first use. A cold path: runs when the pad-gifs
    /// option first resolves a background, never per frame.
    fn smx_gif_registry(&mut self) -> &std::sync::Arc<deadsync_smx::gifs::GifRegistry> {
        self.smx_gifs.get_or_insert_with(|| {
            let root = deadsync_assets::resolve_asset_path("assets");
            std::sync::Arc::new(deadsync_smx::gifs::GifRegistry::load(&root))
        })
    }

    /// Recolor a resolved background to the played chart's difficulty color if
    /// `pack` declares `role` under `MatchColorToDifficulty` in its
    /// `gifpack.ini`; otherwise returns `anim` unchanged. Reuses the same
    /// configured color scheme the rest of the UI uses for difficulty. Cheap:
    /// a cache keyed by (pack, role, difficulty) holds one tinted `Arc` per
    /// combination, recomputed only when the theme color or color scheme
    /// changes (never per frame).
    fn maybe_tint_smx_background(
        &mut self,
        pack_str: Option<&str>,
        role: &'static str,
        difficulty: Option<&'static str>,
        anim: std::sync::Arc<deadsync_smx::gifs::FullPadAnim>,
        theme_index: i32,
    ) -> std::sync::Arc<deadsync_smx::gifs::FullPadAnim> {
        let Some(difficulty) = difficulty else {
            return anim;
        };
        if !self
            .smx_gif_registry()
            .background_wants_difficulty_tint(pack_str, role)
        {
            return anim;
        }
        let cache_key = (
            pack_str
                .unwrap_or(deadsync_smx::gifs::DEFAULT_PACK)
                .to_owned(),
            role,
            difficulty,
        );
        let difficulty_color_scheme = config::runtime::get().difficulty_color_scheme;
        if let Some((cached_theme, cached_scheme, cached_anim)) =
            self.smx_difficulty_tint_cache.get(&cache_key)
            && *cached_theme == theme_index
            && *cached_scheme == difficulty_color_scheme
        {
            return cached_anim.clone();
        }
        let target_rgba = deadsync_theme_simply_love::color::difficulty_rgba_with_scheme(
            difficulty,
            theme_index,
            difficulty_color_scheme,
        )
        .map(|c| (c * 255.0).round() as u8);
        // The palette is sRGB for screen use; the pad LEDs are linear, so the
        // pastel difficulty colors read as off-white without this correction.
        let target_rgb =
            deadsync_smx::gifs::saturate_for_leds([target_rgba[0], target_rgba[1], target_rgba[2]]);
        let tinted = std::sync::Arc::new(deadsync_smx::gifs::tint_full_pad(&anim, target_rgb));
        self.smx_difficulty_tint_cache.insert(
            cache_key,
            (theme_index, difficulty_color_scheme, tinted.clone()),
        );
        tinted
    }

    #[inline(always)]
    fn stats_overlay_timing(&self) -> Option<TimingHealth> {
        if !self.state.shell.overlay_mode.shows_timing() {
            return None;
        }
        let display_clock = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_health())
            .unwrap_or_default();
        Some(timing_health(
            self.state.shell.last_present_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
            deadsync_audio_stream::get_output_timing_snapshot(),
        ))
    }

    #[inline(always)]
    fn request_redraw(&mut self, window: &Window, reason: &'static str) {
        self.state
            .shell
            .note_redraw_requested(Instant::now(), reason);
        window.request_redraw();
    }

    #[inline(always)]
    fn request_redraw_if_needed(&mut self, reason: &'static str) {
        if !self.state.shell.redraw_pending()
            && let Some(window) = self.window.as_deref()
        {
            self.state.shell.note_redraw_requested(Instant::now(), reason);
            window.request_redraw();
        }
    }

    #[inline(always)]
    fn chain_continuous_redraw(&mut self) {
        if self.redraw_interval_state().interval.is_none()
            && !self.state.shell.should_skip_compose_and_draw()
        {
            self.request_redraw_if_needed("chain");
        }
    }

    fn step_idle_screen(&mut self, dt: f32, now: Instant, event_loop: &ActiveEventLoop) {
        if self.state.screens.current_screen == CurrentScreen::Init {
            self.state.screens.startup_load.start_if_pending(
                &mut self.content_reload,
                &self.dirs,
                self.audio.is_available(),
            );
        }
        let smx_assignment = matches!(
            self.state.screens.current_screen,
            CurrentScreen::Options
                | CurrentScreen::SmxAssignPads
                | CurrentScreen::SelectMusic
        )
        .then(crate::smx_config::smx_assignment_view);
        let premium_seconds_left = (self.state.screens.current_screen
            == CurrentScreen::SelectMusic
            && matches!(
                profile::get_session_play_mode(),
                profile_data::PlayMode::PremiumFree
            ))
        .then(|| {
            let coin_options = config::runtime::get().coin;
            self.state
                .coin
                .premium_seconds_left(coin_options, now)
                .unwrap_or_else(|| coin_options.premium_free_seconds())
        });
        debug_assert!(self.theme_effect_scratch.is_empty());
        self.state.screens.step_idle(
            dt,
            now,
            &self.state.session,
            premium_seconds_left,
            &self.asset_manager,
            &mut self.audio,
            &self.gameplay_sfx,
            &mut self.music_clock,
            smx_assignment.as_ref(),
            &mut self.theme_effect_scratch,
        );
        let _ = self.drain_theme_effects(event_loop);
        self.sync_attract_media();
        self.step_attract_demonstration(dt);
        if let Some(target) = self.advance_stage_launch(dt) {
            let _ = self.drain_theme_effects(event_loop);
            self.handle_immediate_navigation(target, event_loop);
        }
    }

    fn sync_attract_media(&mut self) {
        let screens = &mut self.state.screens;
        if screens.current_screen != CurrentScreen::Init || screens.startup_load.is_loading() {
            return;
        }
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        let Some(intro) = screens.attract.as_mut() else {
            return;
        };
        let Some(media) = intro.update_media() else {
            return;
        };
        let movie = media.movie.filter(|_| config::runtime::get().show_video_backgrounds);
        let key = self.dynamic_media.set_background(
            &mut self.asset_manager,
            backend,
            movie.map(deadsync_assets::resolve_asset_path),
            0.0,
            true,
        );
        intro.video_key = (key != "__black").then(|| Arc::from(key));
        debug!(
            "Attract media movie={:?} music={:?} video_active={}",
            media.movie, media.music, self.dynamic_media.has_gameplay_video()
        );
        if let Some(path) = media.music {
            self.audio.play_music(
                deadsync_assets::resolve_asset_path(path),
                deadlib_audio::stream::Cut::default(),
                media.loop_music,
                1.0,
            );
        } else {
            self.audio.stop_music();
        }
    }

    fn log_frame_loop_mode(&mut self, mode: FrameLoopMode) {
        if !self.state.shell.note_frame_loop_mode(mode) {
            return;
        }
        let screen = self.state.screens.current_screen;
        let focused = self.state.shell.frame_loop.window_focused();
        let occluded = self.state.shell.frame_loop.window_occluded();
        let surface_active = self.state.shell.frame_loop.surface_active();
        let max_fps = self
            .state
            .shell
            .frame_loop
            .frame_interval()
            .map(|interval| (1.0 / interval.as_secs_f64()).round() as u32)
            .unwrap_or(0);
        match mode {
            FrameLoopMode::Poll => debug!(
                "Frame pacing: poll screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                self.state.shell.vsync_enabled, self.state.shell.present_mode_policy,
            ),
            FrameLoopMode::WaitPending => debug!(
                "Frame pacing: wait_pending screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                self.state.shell.vsync_enabled, self.state.shell.present_mode_policy,
            ),
            FrameLoopMode::Scheduled(reason, interval) => debug!(
                "Frame pacing: scheduled reason={} interval_ms={:.3} screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                reason.as_str(),
                interval.as_secs_f64() * 1000.0,
                self.state.shell.vsync_enabled,
                self.state.shell.present_mode_policy,
            ),
        }
    }

    #[inline(always)]
    fn collect_frame_phase_timings(&self) -> bool {
        self.state.shell.frame_stats.enabled()
            || stutter_diag_enabled()
            || self.state.shell.gameplay_pacing_trace.capture_active()
            || deadlib_log::log_enabled!(
                target: "deadsync_shell::frame_pacing_trace",
                deadlib_log::Level::Trace
            )
    }

    fn run_frame(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: Arc<Window>,
        redraw_started: Instant,
        request_to_redraw_us: u32,
        redraw_request_reason: &'static str,
    ) {
        let prev_frame_end = self.state.shell.last_frame_end_time;
        let pre_redraw_gap_us = elapsed_us_between(redraw_started, prev_frame_end);
        let delta_time = redraw_started
            .duration_since(self.state.shell.last_frame_time)
            .as_secs_f32();
        self.state.shell.last_frame_time = redraw_started;
        let total_elapsed = redraw_started
            .duration_since(self.state.shell.start_time)
            .as_secs_f32();

        // Tab acceleration scales non-gameplay screen dt. Gameplay, Practice,
        // and gameplay steps under evaluation transitions stay on wall-clock
        // `delta_time`. See issue #174.
        let tab_acceleration_allowed = !matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        );
        let logic_dt = self
            .state
            .shell
            .interaction
            .controls()
            .logic_delta(delta_time, tab_acceleration_allowed);

        let mut collect_phase_timings = self.collect_frame_phase_timings();
        let mut upload_us: u32 = 0;
        let mut draw_us: u32 = 0;
        let mut draw_stats = renderer::DrawStats::default();
        let input_started = collect_phase_timings.then(Instant::now);
        self.input.begin_input_snapshot();
        if let Err(e) = self.flush_due_input_events(event_loop, false) {
            error!("Failed to handle debounced input: {e}");
            event_loop.exit();
            return;
        }
        let input_us: u32 = input_started.map_or(0, elapsed_us_since);
        collect_phase_timings = self.collect_frame_phase_timings();

        self.preload_gameplay();
        self.poll_gameplay_preload(event_loop);
        self.poll_pending_gameplay_init(event_loop);

        let screens = &mut self.state.screens;
        let mut sampled_ages = None;
        for state in screens.gameplay_state.iter_mut().chain(
            screens
                .practice_state
                .iter_mut()
                .map(|state| &mut state.gameplay),
        ) {
            if state.progress.replay.mode {
                continue;
            }
            state.set_input_drained_host_nanos(Some(self.settled_input.host_nanos));
            let pressed_actions = self.input.pressed_action_mask();
            // A live chart can enable a positive PAD Stick in a frame callback.
            if state.pad_stick_seconds() > 0.0 || state.song_lua.is_some() {
                let ages = sampled_ages
                    .get_or_insert_with(|| self.input.input_age_by_action(Instant::now()));
                state.set_input_snapshot(*ages, pressed_actions);
            } else {
                state.set_pressed_input_snapshot(pressed_actions);
            }
        }

        // Keep the last selection frame for ordinary loads. Baked Lua draws
        // progress instead while the background worker holds the handoff.
        if self.gameplay_preload_holds_frame() && self.song_lua_loading().is_none() {
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }

        let work_caps = frame_work::screen_caps(self.state.screens.current_screen);
        let maintenance_started = collect_phase_timings.then(Instant::now);
        // Compile config changes only after the critical input path. Stable
        // frames read one generation atomic; a mutation pays the full snapshot
        // copy and policy rebuild once, attributed to maintenance.
        if let Some((generation, config)) =
            config::runtime::snapshot_if_changed(self.frame_config_generation)
        {
            self.lights.set_driver(
                config.lights_driver,
                config.lights_com_port.as_str(),
                config.pac_drive_light_ordering,
            );
            // Rip Packs reports rips to itgcontent.net only while Share Rips
            // is on; a change made on any screen reaches it this frame.
            deadsync_online::rip_packs::runtime_set_sharing(config.share_rips);
            self.frame_config = config;
            self.frame_config_generation = generation;
            self.frame_policy = FramePolicy::from_config(&config);
            self.lighting_profiles = None;
            self.select_music_policy =
                select_music_views::SelectMusicFramePolicy::from_config(&config);
            self.select_course_policy = SelectCourseFramePolicy::from_config(&config);
            self.evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
            self.select_music_settings_rebuild = true;
            self.select_music_unlock_rebuild = true;
            self.select_course_settings_rebuild = true;
            self.evaluation_context_rebuild = true;
            self.evaluation_scoreboxes_rebuild = true;
            self.evaluation_submissions_rebuild = true;
        }
        let frame_policy = self.frame_policy;
        self.twitch.sync(self.frame_config.twitch);
        self.requestline.poll();
        self.update_requestline_alerts(
            frame_policy.requestline,
            maintenance_started.unwrap_or(redraw_started),
        );
        if work_caps & frame_work::SMX_CONFIG != 0 {
            self.reconcile_smx_assignment(frame_policy.smx);
            self.apply_smx_managed_preset(frame_policy.smx);
            self.drive_smx_light_brightness(frame_policy.smx);
        }
        if work_caps & frame_work::MENU_AUTOPROMPT != 0 {
            self.maybe_autoprompt_smx_assign(frame_policy.smx);
        }
        if work_caps & frame_work::OPTIONS_VIEW != 0 {
            self.sync_options_song_packs();
            self.sync_options_stepmaniaonline();
            self.sync_options_requestline();
        }
        if work_caps & frame_work::CONTENT_BROWSER_VIEW != 0 {
            self.sync_content_browser_stepmaniaonline();
        }
        if work_caps & frame_work::CONTENT_RELOAD != 0 {
            self.sync_content_reload_events();
        }
        if work_caps & frame_work::PROFILE_LOAD != 0 {
            self.poll_profile_load();
        }
        if work_caps & frame_work::ASYNC_RESULTS != 0 {
            self.poll_profile_import();
            self.poll_qr_login();
            self.poll_score_import();
            self.poll_sync_analysis();
            self.poll_song_search();
            self.poll_apply_replaygain();
            self.poll_pack_banners();
        }
        if work_caps & frame_work::HEART_RATE_CONFIG != 0 {
            self.heart_rate.sync(
                frame_policy.machine_enable_heart_rate_monitors,
                self.state.screens.current_screen == CurrentScreen::PlayerOptions,
            );
            if self.state.screens.current_screen == CurrentScreen::PlayerOptions
                && let Some(state) = self.state.screens.player_options_state.as_mut()
            {
                self.heart_rate.refresh_player_options(state);
            }
            if self.state.screens.current_screen == CurrentScreen::Evaluation {
                crate::heart_rate::refresh_evaluation(
                    &mut self.state.screens.evaluation_state,
                    frame_policy.machine_enable_heart_rate_monitors,
                );
            }
        }
        let (maintenance_us, update_started) = if let Some(started) = maintenance_started {
            let now = Instant::now();
            (elapsed_us_between(now, started), Some(now))
        } else {
            (0, None)
        };
        deadlib_present::runtime::tick(logic_dt);
        screens::components::shared::visual_style_bg::tick_global(logic_dt);
        self.fsr_monitor.poll_pending_saves();
        let standalone_snek_test = self.state.screens.current_screen == CurrentScreen::Input;
        let select_music_snek_test = self.state.screens.current_screen == CurrentScreen::SelectMusic
            && self
                .state
                .screens
                .select_music_state
                .test_input_overlay_visible;
        let evaluation_snek_test = self.state.screens.current_screen == CurrentScreen::Evaluation
            && ActiveTheme::evaluation_test_input_pane_active(
                &self.state.screens.evaluation_state,
            );
        let snek_test_active =
            (standalone_snek_test || select_music_snek_test || evaluation_snek_test)
            && frame_policy.game_flag == config::theme::GameFlag::Dance
            && self.frame_config.snek_sensor_debugging;
        self.fsr_monitor.set_snek_test_active(snek_test_active);
        if snek_test_active {
            let snapshot = self.fsr_monitor.snek_sensor_snapshot();
            if standalone_snek_test {
                screens::input::set_snek_sensor_state(
                    &mut self.state.screens.input_state,
                    snapshot.connected,
                    snapshot.read_error,
                    snapshot.sensors,
                    snapshot.revision,
                );
            } else if select_music_snek_test {
                screens::select_music::set_snek_sensor_state(
                    &mut self.state.screens.select_music_state,
                    snapshot.connected,
                    snapshot.read_error,
                    snapshot.sensors,
                    snapshot.revision,
                );
            } else {
                ActiveTheme::sync_evaluation_snek_sensors(
                    &mut self.state.screens.evaluation_state,
                    snapshot.connected,
                    snapshot.read_error,
                    snapshot.sensors,
                    snapshot.revision,
                );
            }
        }
        let smx_screen_work = smx_runtime::screen_work(
            self.state.screens.current_screen,
            self.fsr_pads_active,
            self.state.screens.smx_options_light_preview.is_active(),
            self.state.screens.smx_po_light_preview.is_active(),
        );
        if smx_screen_work & smx_runtime::PAD_CONFIG_FSR != 0 {
            self.sync_pad_config_fsr(frame_policy.smx);
        }
        if smx_screen_work & smx_runtime::OPTIONS_LIGHTS != 0 {
            self.drive_smx_options_lights(delta_time, frame_policy.smx);
        }
        if smx_screen_work & smx_runtime::PLAYER_OPTIONS_LIGHTS != 0 {
            self.drive_smx_player_options_lights(delta_time, frame_policy.smx);
        }
        self.state.shell.interaction.update_message(redraw_started);
        if self.frame_config.enable_hard_tech_arena || self.arena.is_some() {
            self.sync_hard_tech_arena();
        }
        if work_caps & frame_work::ONLINE_VIEW != 0 {
            self.sync_active_online_runtime_view(redraw_started);
        }
        if work_caps & frame_work::SELECT_MUSIC_VIEW != 0 {
            self.heart_rate.refresh_select_music(
                &mut self.state.screens.select_music_state,
                frame_policy.machine_enable_heart_rate_monitors,
            );
            self.sync_select_music_runtime_view(self.select_music_policy);
        }
        if work_caps & frame_work::SELECT_COURSE_VIEW != 0 {
            self.sync_select_course_runtime_view(self.select_course_policy);
        }
        let tick_menu_attract = self.state.screens.current_screen == CurrentScreen::Menu
            && matches!(
                self.state.shell.transition,
                TransitionState::ActorsFadeIn { .. } | TransitionState::FadingIn { .. }
            );
        // Keep the loading cover alive even if preparation outlasts the intro.
        let transition_dt = if self.pending_gameplay_init.is_some()
            || self.gameplay_preload_holds_frame()
        {
            0.0
        } else {
            logic_dt
        };
        let tick_gameplay = tick_gameplay_during_transition(
            self.state.screens.current_screen,
            &self.state.shell.transition,
        );
        if matches!(
            self.state.shell.transition,
            TransitionState::FadingIn { .. } | TransitionState::ActorsFadeIn { .. }
        ) {
            self.state.screens.advance_session_end_entry(transition_dt);
        }
        let transition_plan = self.state.shell.transition.advance_frame(transition_dt);
        if transition_plan.sync_input_capture {
            self.sync_gameplay_input_capture();
        }
        if tick_gameplay {
            // Keep gameplay stepping under evaluation fades so late judgments
            // and HUD animations settle while transition input remains blocked.
            self.step_gameplay(delta_time, true, event_loop);
            if self.state.screens.gameplay_outro.as_ref().is_some_and(|outro| outro.stop_tail_audio_when_frozen())
                && !tick_gameplay_during_transition(
                    self.state.screens.current_screen,
                    &self.state.shell.transition,
                )
            {
                // Stop any tail audio at the same boundary that freezes results.
                self.audio.stop_music();
                self.audio.stop_mine_sfx();
            }
        }
        if tick_menu_attract {
            self.state.screens.menu_state.update(logic_dt, MainMenuPhase::Entering)
                .append_to(&mut self.theme_effect_scratch);
        }
        if !self.theme_effect_scratch.is_empty() {
            let _ = self.drain_theme_effects(event_loop);
        }
        let step_plan = frame_screen_step_plan(FrameScreenStepContext {
            current_screen: self.state.screens.current_screen,
            transition_step_screen: transition_plan.step_screen,
            gameplay_offset_prompt_active: self.state.gameplay_offset_save_prompt.is_some(),
        });
        if transition_plan.step_screen && !self.gameplay_preload_holds_frame() {
            if step_plan.step_screen
                && self.state.screens.current_screen == CurrentScreen::Gameplay
            {
                self.step_gameplay(logic_dt, false, event_loop);
            } else if step_plan.step_screen {
                self.step_idle_screen(logic_dt, redraw_started, event_loop);
            }
            self.update_evaluation_capture(frame_policy.auto_screenshot_eval);
        }
        if self.gameplay_preload_holds_frame() && self.song_lua_loading().is_none() {
            // Navigation was requested while stepping this frame. Do not draw
            // the now-cleared Select Music prompt state; retain the framebuffer
            // that was presented immediately before the original deadline.
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }
        self.sync_select_music_runtime_after_step(self.select_music_policy);
        self.sync_select_course_runtime_after_step(self.select_course_policy);
        match transition_plan.completion {
            Some(TransitionCompletion::ActorFadeOut(target)) => {
                self.finish_actor_fade_out(target, event_loop);
            }
            Some(TransitionCompletion::GlobalFadeOut(target)) => {
                self.on_fade_complete(target, event_loop);
            }
            None => {}
        }
        self.sync_lights(delta_time, total_elapsed, frame_policy.lights);
        let update_us: u32 = update_started.map_or(0, elapsed_us_since);
        collect_phase_timings = self.collect_frame_phase_timings();

        if self.window.as_ref().map(|w| w.id()) != Some(window.id()) {
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }
        if self.state.shell.should_skip_compose_and_draw() {
            self.state.shell.current_frame_vpf = 0;
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }

        self.sync_gameplay_background(frame_policy.show_video_backgrounds);
        self.sync_theme_background_video(
            total_elapsed,
            frame_policy.theme_background_video,
            frame_policy.show_video_backgrounds,
        );
        self.sync_post_select_stages(
            frame_policy.show_course_individual_scores,
            frame_policy.show_select_music_video_banners,
        );
        self.sync_live_gameplay_textures();
        let actor_build_started = Instant::now();
        let arrow_effect_time_s = arrow_effect_time_seconds(actor_build_started);
        let (mut actors, clear_color, gameplay_segments) =
            self.get_current_actors(arrow_effect_time_s, frame_policy);
        let actor_build_us = if collect_phase_timings {
            elapsed_us_since(actor_build_started)
        } else {
            0
        };
        self.state.shell.update_fps_stats(redraw_started);
        let screens = &self.state.screens;
        let current_screen = screens.current_screen;
        let show_select_music_video_banners = frame_policy.show_select_music_video_banners;
        let show_select_music_banners = frame_policy.show_select_music_banners;
        let gameplay_banner_mode = frame_policy.gameplay_banner_mode;
        if !matches!(
            current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) {
            self.gameplay_banner_sync_key = None;
        }
        if let Some(backend) = &mut self.backend {
            let upload_started = collect_phase_timings.then(Instant::now);
            {
                match current_screen {
                    CurrentScreen::SelectMusic => {
                        self.dynamic_media.expire_outgoing_banners(
                            &mut self.asset_manager,
                            backend,
                            Some(redraw_started),
                        );
                        let state = &screens.select_music_state;
                        let desired_path = if show_select_music_video_banners
                            && show_select_music_banners
                            && state.banner_high_quality_requested
                        {
                            match state.entries.get(state.selected_index) {
                                Some(MusicWheelEntry::Song(song)) => song.banner_path.as_deref(),
                                Some(MusicWheelEntry::PackHeader {
                                    banner_path,
                                    ..
                                }) => banner_path.as_deref(),
                                Some(MusicWheelEntry::Random(_)) => select_music::focused_song(state)
                                    .and_then(|song| song.banner_path.as_deref()),
                                None => None,
                            }
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::SelectCourse => {
                        self.dynamic_media.expire_outgoing_banners(
                            &mut self.asset_manager,
                            backend,
                            Some(redraw_started),
                        );
                        let state = &screens.select_course_state;
                        let desired_path = if show_select_music_video_banners
                            && show_select_music_banners
                            && state.banner_high_quality_requested
                        {
                            match state.entries.get(state.selected_index) {
                                Some(MusicWheelEntry::Song(song)) => {
                                    song.banner_path.as_deref()
                                }
                                Some(MusicWheelEntry::PackHeader {
                                    banner_path,
                                    ..
                                }) => banner_path.as_deref(),
                                _ => None,
                            }
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::Evaluation => {
                        let desired_path = if show_select_music_video_banners {
                            screens
                                .evaluation_stage
                                .as_ref()
                                .and_then(|stage| stage.song.banner_path.as_deref())
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::EvaluationSummary | CurrentScreen::Initials => {
                        if self.post_select_banners_dirty
                            || self.dynamic_media.banner_sync_pending()
                        {
                            let mut paths: SmallVec<[&Path; 8]> = SmallVec::new();
                            if show_select_music_video_banners {
                                paths.extend(self.post_select_stage_indices.iter().filter_map(
                                    |&index| {
                                        self.state
                                            .session
                                            .played_stages
                                            .get(index)?
                                            .song
                                            .banner_path
                                            .as_deref()
                                    },
                                ));
                            }
                            self.dynamic_media.sync_active_banner_videos(
                                &mut self.asset_manager,
                                backend,
                                &paths,
                                true,
                            );
                            self.post_select_banners_dirty = false;
                        }
                    }
                    CurrentScreen::Gameplay | CurrentScreen::Practice => {
                        let state = match current_screen {
                            CurrentScreen::Gameplay => screens.gameplay_state.as_ref(),
                            CurrentScreen::Practice => {
                                screens.practice_state.as_ref().map(|state| &state.gameplay)
                            }
                            _ => None,
                        };
                        if let Some(state) = state {
                            let sync_key = GameplayBannerSyncKey {
                                screen: current_screen,
                                window_px: space::current_window_px(),
                                mode: gameplay_banner_mode,
                            };
                            if self.gameplay_banner_sync_key != Some(sync_key)
                                || self.dynamic_media.banner_sync_pending()
                            {
                                sync_gameplay_banners(
                                    &mut self.dynamic_media,
                                    &mut self.asset_manager,
                                    backend,
                                    state,
                                    gameplay_banner_mode,
                                );
                                self.gameplay_banner_sync_key = Some(sync_key);
                            }
                        }
                    }
                    _ => {
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            None,
                            true,
                        );
                    }
                }
            }
            if self.dynamic_media.has_active_video() {
                let gameplay_time = if self.dynamic_media.has_gameplay_video() {
                    match current_screen {
                        CurrentScreen::Gameplay => screens.gameplay_state.as_ref().map(|state| {
                            deadsync_core::song_time::song_time_ns_to_seconds(
                                state.current_music_time_ns(),
                            )
                        }),
                        CurrentScreen::Practice => screens.practice_state.as_ref().map(|state| {
                            deadsync_core::song_time::song_time_ns_to_seconds(
                                state.gameplay.current_music_time_ns(),
                            )
                        }),
                        _ => None,
                    }
                } else {
                    None
                };
                let ui_video_time = self.state.screens.attract.as_ref()
                    .filter(|_| current_screen == CurrentScreen::Init)
                    .map_or(total_elapsed, |intro| intro.timeline.playback_time());
                self.dynamic_media.queue_video_frames(
                    &mut self.asset_manager,
                    gameplay_time,
                    ui_video_time,
                );
                let screens = &mut self.state.screens;
                let song = match current_screen {
                    CurrentScreen::Gameplay => screens.gameplay_state.as_mut(),
                    CurrentScreen::Practice => screens
                        .practice_state
                        .as_mut()
                        .map(|state| &mut state.gameplay),
                    _ => None,
                };
                if let Some(state) = song {
                    state.stage.for_each_song_video_position(
                        |path, seconds, looped| {
                            self.dynamic_media.queue_song_lua_video_frame(
                                &mut self.asset_manager,
                                path,
                                seconds,
                                looped,
                            );
                        },
                    );
                }
            }
            self.asset_manager.queue_pending_generated_textures();
            self.asset_manager.drain_texture_uploads(
                backend,
                TextureUploadBudget {
                    max_uploads: LIVE_TEXTURE_UPLOAD_MAX_OPS,
                    max_bytes: LIVE_TEXTURE_UPLOAD_MAX_BYTES,
                },
            );
            upload_us = upload_started.map_or(0, elapsed_us_since);
        }
        if self.state.screens.current_screen == CurrentScreen::PlayerOptions
            && let Some(state) = self.state.screens.player_options_state.as_mut()
            && let Some(backend) = self.backend.as_mut()
        {
            self.option_previews
                .update(state, &mut self.asset_manager, backend);
        } else {
            self.option_previews.idle();
        }
        #[cfg(target_os = "macos")]
        if let Some(backend) = &self.backend {
            backend.prepare_drawable();
        }
        let fonts = self.asset_manager.fonts();
        let build_screen_started = collect_phase_timings.then(Instant::now);
        let collect_text_layout_stats = stutter_diag_enabled();
        let uses_gameplay_present = gameplay_segments.is_some() || matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        );
        let collect_pacing_stats = uses_gameplay_present
            && (self.state.shell.gameplay_pacing_trace.capture_active()
                || deadlib_log::log_enabled!(
                    target: "deadsync_shell::frame_pacing_trace",
                    deadlib_log::Level::Trace
                ));
        let gameplay_state = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            CurrentScreen::Init => self
                .state
                .screens
                .attract
                .as_ref()
                .and_then(|intro| intro.demo.as_ref())
                .map(|demo| &demo.stage),
            _ => None,
        };
        let actor_resources = gameplay_state.map(|state| state.stage.actor_resources());
        let render_targets = gameplay_state.map_or(&[][..], |state| state.stage.render_targets());
        let segmented_actors = gameplay_segments.as_ref().map(|segments| {
            segments.segments(
                gameplay_state
                    .expect("gameplay segments require gameplay state")
                    .song_frame(),
                &actors,
            )
        });
        let (mut screen, text_layout, compose_frame) = if uses_gameplay_present {
            let text_layout_cache = &mut self.gameplay_text_layout_cache;
            let compose_scratch = &mut self.gameplay_compose_scratch;
            text_layout_cache.begin_frame_stats(collect_text_layout_stats);
            compose_scratch.begin_frame_stats(collect_pacing_stats);
            let screen = if let (Some(actor_segments), Some(actor_resources)) =
                (segmented_actors.as_ref(), actor_resources)
            {
                compose::build_passes(
                    (*actor_segments).clone(),
                    render_targets,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    Some(actor_resources),
                )
            } else if let Some(actor_resources) = actor_resources {
                compose::build_passes(
                    std::iter::once(compose::ActorSegment::new(&actors)),
                    render_targets,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    Some(actor_resources),
                )
            } else {
                compose::build_screen_cached_with_scratch_and_texture_context(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                )
            };
            (
                screen,
                text_layout_cache.frame_stats(),
                compose_scratch.frame_stats(),
            )
        } else {
            let text_layout_cache = &mut self.ui_text_layout_cache;
            let compose_scratch = &mut self.ui_compose_scratch;
            text_layout_cache.begin_frame_stats(collect_text_layout_stats);
            compose_scratch.begin_frame_stats(false);
            let screen = if let Some(actor_resources) = actor_resources {
                compose::build_screen_cached_with_scratch_and_texture_context_and_actor_resources(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    actor_resources,
                )
            } else {
                compose::build_screen_cached_with_scratch_and_texture_context(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                )
            };
            (
                screen,
                text_layout_cache.frame_stats(),
                compose_scratch.frame_stats(),
            )
        };
        drop(segmented_actors);
        let build_screen_us = build_screen_started.map_or(0, elapsed_us_since);
        let compose_us: u32 = actor_build_us.saturating_add(build_screen_us);
        let compose_breakdown: ComposeBreakdown = ComposeBreakdown {
            actor_build_us,
            build_screen_us,
            render_ops: saturating_u32(screen.ops.len()),
            render_cameras: saturating_u32(screen.cameras.len()),
            text_layout,
        };

        let apply_present_back_pressure = self.apply_present_back_pressure();
        let mut capture_screenshot = false;
        if let Some(backend) = &mut self.backend {
            if self.state.shell.screenshot.pending() {
                backend.request_screenshot();
            }
            let draw_started = collect_phase_timings.then(Instant::now);
            match backend.draw(
                &screen,
                self.asset_manager.textures(),
                apply_present_back_pressure,
            ) {
                Ok(stats) => {
                    draw_stats = stats;
                    self.state.shell.current_frame_vpf = stats.vertices;
                    self.state.shell.last_present_stats = stats.present_stats;
                    draw_us = draw_started.map_or(0, elapsed_us_since);
                    capture_screenshot = !stats.present_deferred;
                }
                Err(e) => {
                    error!("Failed to draw frame: {e}");
                    event_loop.exit();
                    return;
                }
            }
        }
        if uses_gameplay_present {
            self.gameplay_compose_scratch.recycle_frame(&mut screen);
        } else {
            self.ui_compose_scratch.recycle_frame(&mut screen);
        }
        let gameplay_storage = if uses_gameplay_present
            && (self.state.shell.gameplay_pacing_trace.capture_active()
                || self.live_case.is_some()
                || deadlib_log::log_enabled!(
                    target: "deadsync_shell::frame_pacing_trace",
                    deadlib_log::Level::Trace
                )) {
            GameplayStorageSample::new(
                actors.capacity(),
                self.gameplay_compose_scratch.storage_stats(),
                draw_stats.storage,
            )
        } else {
            GameplayStorageSample::default()
        };
        if capture_screenshot {
            self.capture_pending_screenshot(redraw_started);
        }
        let frame_finished = Instant::now();
        let frame_seconds = frame_finished.duration_since(prev_frame_end).as_secs_f32();
        self.state.shell.last_frame_end_time = frame_finished;
        self.chain_continuous_redraw();
        let total_elapsed_end = frame_finished
            .duration_since(self.state.shell.start_time)
            .as_secs_f32();
        let frame_host_nanos =
            if self.state.shell.frame_stats.enabled() || stutter_diag_enabled() {
                deadlib_platform::host_time::now_nanos()
            } else {
                0
            };
        let current_screen = self.state.screens.current_screen;
        self.state
            .shell
            .update_stutter_samples(current_screen, frame_seconds, total_elapsed_end);
        let display_clock = if collect_phase_timings {
            self.state
                .screens
                .gameplay_state
                .as_ref()
                .map(|state| state.display_clock_health())
                .unwrap_or_default()
        } else {
            Default::default()
        };
        self.state.shell.record_frame_stats_sample(
            frame_host_nanos,
            frame_seconds,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        self.record_stutter_diag_frame(
            frame_host_nanos,
            self.state.screens.current_screen,
            frame_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        trace_frame_stutter(
            frame_seconds,
            self.state
                .shell
                .expected_frame_seconds(self.state.screens.current_screen),
            total_elapsed_end,
            self.state.screens.current_screen,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            &actors,
            draw_stats,
            compose_breakdown,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        self.trace_stutter_diag_dump_if_needed(
            frame_host_nanos,
            total_elapsed_end,
            self.state.screens.current_screen,
            frame_seconds,
        );
        let pacing_report = self.state.shell.gameplay_pacing_trace.record_frame(
            frame_finished,
            uses_gameplay_present,
            frame_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            draw_us,
            draw_stats,
            GameplayPacingPhases {
                maintenance_us,
                actor_build_us,
                build_screen_us,
                compose_us,
                sort_us: compose_frame.sort_us,
                sort_fallback: compose_frame.sort_fallback,
                sprite_gathered: compose_frame.sprite_gathered,
                sprite_runs_before: compose_frame.sprite_runs_before,
                sprite_runs_after: compose_frame.sprite_runs_after,
                upload_us,
                storage: gameplay_storage,
            },
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        if let Some(report) = pacing_report {
            self.finish_live_case(report, event_loop);
        } else {
            // The warmup counter advances only after a complete shipping-path
            // Gameplay frame. Starting here makes the next frame sample one.
            self.advance_live_case_capture(frame_finished, gameplay_storage);
        }
        actors.clear();
        self.actor_scratch = actors;
    }

    fn reset_options_state_for_entry(&mut self, from: CurrentScreen) {
        let mut layout = deadsync_theme::system_options::SystemOptionsLayout::default();
        if let Some(presentation) = &mut self.state.screens.system_options_presentation {
            presentation.reset();
            layout = presentation.layout();
        }
        if from == CurrentScreen::OverscanAdjustment && layout.return_overscan_to_graphics {
            options::open_graphics_submenu(&mut self.state.screens.options_state);
            return;
        }
        let old_options = &self.state.screens.options_state;
        let main_selection = options_entry_restores_main_selection(from, old_options.is_main_view())
            .then_some(old_options.selected);
        let current_color_index = self.state.screens.options_state.active_color_index;
        self.state.screens.options_state = options::init(options_init_view(
            &self.dirs,
            audio_requests::options_view(&self.audio),
            self.state.coin.bookkeeping(),
            layout,
        ));
        self.state.screens.options_state.active_color_index = current_color_index;
        if let Some(selected) = main_selection {
            self.state
                .screens
                .options_state
                .restore_main_selection(selected);
        }
        self.options_song_pack_generation =
            deadsync_simfile::runtime_cache::song_cache_generation();
        if main_selection.is_none()
            && matches!(
                from,
                CurrentScreen::Mappings | CurrentScreen::Input | CurrentScreen::ConfigurePads
            )
        {
            options::open_input_submenu(&mut self.state.screens.options_state);
        } else if from == CurrentScreen::TestLights {
            options::open_lights_submenu(&mut self.state.screens.options_state);
        } else if from == CurrentScreen::OverscanAdjustment {
            options::open_graphics_submenu(&mut self.state.screens.options_state);
        } else if from == CurrentScreen::SmxAssignPads {
            options::open_smx_config_submenu(&mut self.state.screens.options_state);
        }
    }

    fn new(
        dirs: AppDirs,
        overlay_mode: u8,
        color_index: i32,
        config_generation: u64,
        config: config::app_config::Config,
        profile_data: profile_data::Profile,
        mut audio: deadsync_audio_stream::AudioControl,
        music_clock: deadsync_audio_stream::MusicClock,
        live_case: Option<crate::live_case::LiveCase>,
        mut theme: ThemeMount,
    ) -> Self {
        let backend_type = config.video_renderer;
        let software_renderer_threads = config.software_renderer_threads;
        let gfx_debug_enabled = config.gfx_debug;
        let frame_policy = FramePolicy::from_config(&config);
        let select_music_policy = select_music_views::SelectMusicFramePolicy::from_config(&config);
        let select_course_policy = SelectCourseFramePolicy::from_config(&config);
        let evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
        // Share Rips as the machine starts with it; every later change comes
        // with the config snapshot in the frame loop.
        deadsync_online::rip_packs::runtime_set_sharing(config.share_rips);
        let theme_resources = std::mem::take(&mut theme.resources);
        let gameplay_presentation = theme.gameplay;
        let practice_gameplay_presentation = theme.practice_gameplay;
        let twitch_chat = (theme.chat)();
        let request_toast = (theme.request_toast)();
        let ui_sfx = audio_requests::UiSfx::prepare(&mut audio, ActiveTheme::SOUNDS, theme_resources.sounds);
        let audio_options = audio_requests::options_view(&audio);
        let state = AppState::new(
            &dirs,
            config,
            profile_data,
            overlay_mode,
            color_index,
            audio_options,
            theme,
        );
        Self {
            theme_resources,
            gameplay_presentation,
            practice_gameplay_presentation,
            input: logical_input::with_keymap(|km| {
                logical_input::keymap::InputState::new(km, config.input_debounce_seconds)
            }),
            pending_inputs: PendingInputs::default(),
            // App construction precedes every input publisher. A first redraw
            // with queued events must retain this boundary, not sample past them.
            settled_input: InputBoundary::capture(),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            keyboard_handover: Default::default(),
            window: None,
            backend: None,
            backend_type,
            _idle_inhibitor: deadlib_platform::idle_inhibit::IdleInhibitor::acquire(),
            fsr_monitor: fsr_input::Monitor::with_data_dir(&dirs.data_dir),
            fsr_pads_active: false,
            pad_config_sync: pad_config_sync::PadConfigSync::default(),
            lights: lights::Manager::new(
                config.lights_driver,
                config.lights_com_port.as_str(),
                config.pac_drive_light_ordering,
            ),
            gameplay_lights: lights::gameplay::GameplayLightTracker::default(),
            lighting_active: lighting_frame_active(
                state.screens.current_screen,
                config.lights_driver,
                config.smx_input,
                config.smx_panel_lights,
            ),
            smx_panels: SmxPanelDriver::default(),
            smx_light_brightness: [100, 100],
            smx_gifs: None,
            smx_bg_synced: None,
            smx_blackout_synced: [false; 2],
            smx_scoped_bg_cache: std::collections::HashMap::new(),
            smx_scoped_bg_generation: 0,
            smx_difficulty_tint_cache: std::collections::HashMap::new(),
            asset_manager: RenderAssets::new(),
            option_previews: option_previews::Service::default(),
            browser_skin: browser_skin::Service::default(),
            dynamic_media: DynamicMedia::new(),
            arena: None,
            arrowcloud_result_dialog: None,
            arrowcloud_result_ready_scratch: Vec::with_capacity(MAX_PLAYERS),
            audio,
            gameplay_sfx: GameplaySfx::default(),
            gameplay_live_textures: GameplayLiveTextures::default(),
            ui_sfx,
            requestline_alerts: requestline_alerts::RequestAlerts::default(),
            pending_gameplay_init: None,
            pending_song_lua_reload: None,
            pending_gameplay_lua_inputs: Vec::new(),
            gameplay_preload: None,
            music_clock,
            live_case: live_case.map(live_case::LiveCaseRuntime::new),
            gameplay_banner_sync_key: None,
            post_select_stage_indices: Vec::new(),
            post_select_stage_key: None,
            post_select_banners_dirty: true,
            frame_config: config,
            frame_config_generation: config_generation,
            frame_policy,
            lighting_profiles: None,
            select_music_policy,
            select_course_policy,
            evaluation_policy,
            select_music_settings_rebuild: true,
            select_music_unlock_status_generation: 0,
            select_music_unlock_rebuild: true,
            select_music_ready_reload_generation: 0,
            options_song_pack_generation: deadsync_simfile::runtime_cache::song_cache_generation(),
            content_browser_song_generation: u64::MAX,
            updater_view: updater::RuntimeCursor::new(),
            select_music_download_generation: 0,
            select_music_downloads_visible: false,
            select_music_shop_generation: 0,
            select_music_shop_visible: false,
            select_music_requestline_key: select_music_views::RequestlineRuntimeKey::default(),
            select_music_lobby: lobby_views::RuntimeCursor::default(),
            selection_profile_generation: 0,
            selection_profile_policy: None,
            selection_profile_snapshot: None,
            select_music_profile_rebuild: true,
            select_music_wheel_key: None,
            select_music_wheel_rebuild: true,
            select_music_scorebox_key: None,
            select_music_leaderboard_key: None,
            select_music_scorebox_retry_at: None,
            select_music_leaderboard_retry_at: None,
            select_music_score_views_rebuild: true,
            select_course_settings_rebuild: true,
            select_course_profile_rebuild: true,
            select_course_runtime_key: None,
            select_course_runtime_rebuild: true,
            evaluation_context_rebuild: true,
            evaluation_lobby: lobby_views::RuntimeCursor::default(),
            evaluation_favorite_key: None,
            evaluation_favorites_rebuild: true,
            evaluation_scorebox_key: None,
            evaluation_scorebox_retry_at: None,
            evaluation_scoreboxes_rebuild: true,
            evaluation_submission_key: None,
            evaluation_submission_refresh_at: None,
            evaluation_submission_auto_retry_at: None,
            evaluation_submissions_rebuild: true,
            gameplay_lobby: lobby_views::RuntimeCursor::default(),
            profile_import: crate::profile_import::Service::default(),
            profile_load: crate::profile_load::Service::default(),
            content_reload: crate::content_reload::Service::default(),
            apply_replaygain: crate::apply_replaygain::Service::default(),
            heart_rate: crate::heart_rate::Runtime::default(),
            twitch: crate::twitch::Runtime::default(),
            requestline: crate::requestline::Runtime::default(),
            twitch_chat,
            twitch_chat_sides: None,
            request_toast,
            qr_login: crate::qr_login::Service::default(),
            score_import: crate::score_import::Service::default(),
            sync_analysis: crate::sync_analysis::Service::new(dirs.null_or_die_cache_file()),
            screenshots_dir: dirs.screenshots_dir(),
            dirs,
            song_search: crate::song_search::Service::default(),
            // Screen transitions clear the UI cache, so misses stop inserting
            // once the cache reaches its fixed footprint.
            ui_text_layout_cache: compose::TextLayoutCache::new(UI_TEXT_LAYOUT_CACHE_LIMIT),
            gameplay_text_layout_cache: compose::TextLayoutCache::new(
                GAMEPLAY_TEXT_LAYOUT_CACHE_LIMIT,
            ),
            ui_compose_scratch: compose::ComposeScratch::default(),
            gameplay_compose_scratch: compose::ComposeScratch::default(),
            theme_effect_scratch: Vec::with_capacity(8),
            actor_scratch: Vec::with_capacity(256),
            state,
            software_renderer_threads,
            gfx_debug_enabled,
        }
    }

    fn drain_theme_effects(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        let mut effects = std::mem::take(&mut self.theme_effect_scratch);
        let result = effects
            .drain(..)
            .try_for_each(|effect| self.handle_single_action(effect, event_loop));
        self.theme_effect_scratch = effects;
        result
    }

    fn handle_action(
        &mut self,
        action: ThemeEffect,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        match action {
            ThemeEffect::Batch(effects) => {
                debug_assert!(
                    effects
                        .iter()
                        .all(|effect| !matches!(effect, ThemeEffect::None | ThemeEffect::Batch(_)))
                );
                // Route each effect after applying the previous one so navigation
                // observes state mutations made earlier in the source sequence.
                for effect in effects {
                    self.handle_single_action(effect, event_loop)?;
                }
                Ok(())
            }
            action => self.handle_single_action(action, event_loop),
        }
    }

    fn handle_single_action(
        &mut self,
        action: ThemeEffect,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(gameplay_action) = gameplay_action_for_effect(&action) {
            self.handle_gameplay_action(gameplay_action, event_loop);
            return Ok(());
        }

        let commands = match action {
            ThemeEffect::None => Vec::new(),
            ThemeEffect::Batch(_) => unreachable!("batched effects must be flat"),
            ThemeEffect::Navigate(screen) => {
                self.handle_navigation_action(screen);
                Vec::new()
            }
            ThemeEffect::NavigateNoFade(screen) => {
                self.handle_immediate_navigation(screen, event_loop);
                return Ok(());
            }
            ThemeEffect::LeaveEvaluation => {
                self.leave_evaluation();
                Vec::new()
            }
            ThemeEffect::Exit => self.handle_process_exit(ProcessExitRequest::Exit),
            ThemeEffect::Shutdown => self.handle_process_exit(ProcessExitRequest::Shutdown),
            ThemeEffect::UiCue(cue) => {
                audio_requests::execute(&mut self.audio, &self.ui_sfx, AudioRequest::PlayUiCue(cue));
                Vec::new()
            }
            ThemeEffect::Runtime(request) => match request {
                RuntimeRequest::GameplayAction(_) => {
                    unreachable!("gameplay actions must be normalized before runtime execution")
                }
                RuntimeRequest::SongLaunch(request) => {
                    self.request_stage_launch(
                        CurrentScreen::SelectMusic,
                        request.map_selection(StageSelection::Song),
                    );
                    Vec::new()
                }
                RuntimeRequest::CourseLaunch(request) => {
                    self.request_stage_launch(
                        CurrentScreen::SelectCourse,
                        request.map_selection(StageSelection::Course),
                    );
                    Vec::new()
                }
                RuntimeRequest::StartReplay(replay) => {
                    if self.queue_replay_stage(replay) {
                        self.handle_navigation_action(CurrentScreen::Gameplay);
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LinkArrowCloud {
                    profile_id,
                    display_name,
                }) => {
                    self.link_online_profile(
                        CurrentScreen::ArrowCloudLogin,
                        profile_id,
                        display_name,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LinkGrooveStats {
                    profile_id,
                    display_name,
                }) => {
                    self.link_online_profile(
                        CurrentScreen::GrooveStatsLogin,
                        profile_id,
                        display_name,
                    );
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::Screenshot(side)) => {
                    self.state.shell.screenshot.request(side);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::Banner(path)) => {
                    self.execute_command(Command::SetBanner(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::CdTitle(path)) => {
                    self.execute_command(Command::SetCdTitle(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::PackBanner(path)) => {
                    self.execute_command(Command::SetPackBanner(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::WheelItemBackgrounds(
                    paths,
                )) => {
                    self.execute_command(Command::SetWheelItemBackgrounds(paths), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::DensityGraph {
                    slot,
                    chart_opt,
                }) => {
                    self.execute_command(Command::SetDensityGraph { slot, chart_opt }, event_loop);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::FetchGrade(hash)) => {
                    self.execute_command(Command::FetchOnlineGrade(hash), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Debug(DebugRequest::WriteFsrDump) => {
                    let path = self.dirs.fsr_dump_path();
                    match self.fsr_monitor.write_debug_dump(&path) {
                        Ok(()) => {
                            info!("Wrote FSR debug dump to '{}'", path.display());
                            self.state
                                .shell
                                .interaction
                                .show_message(format!("Wrote {}", path.display()), Instant::now());
                        }
                        Err(e) => {
                            warn!("Failed to write FSR debug dump: {e}");
                            self.state
                                .shell
                                .interaction
                                .show_message(format!("FSR dump failed: {e}"), Instant::now());
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::RestartGameplay => {
                    self.try_gameplay_restart(event_loop, "missed target");
                    Vec::new()
                }
                RuntimeRequest::ReloadSongLua => {
                    self.handle_song_lua_reload(event_loop);
                    Vec::new()
                }
                RuntimeRequest::Profile(request) => {
                    self.handle_profile_request(request);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::ApplySongOffset {
                    simfile_path,
                    delta_seconds,
                }) => {
                    let changes = [sync_offset::SongOffsetSyncChange {
                        simfile_path,
                        delta_seconds,
                    }];
                    let summary = self.save_song_offset_changes(&changes);
                    let written = written_song_offset_changes(&summary);
                    if !written.is_empty() {
                        self.sync_analysis.refresh_applied(&written);
                    }
                    if save_summary_needs_attention(&summary) {
                        self.state.shell.interaction.show_message(
                            format!("Song sync save incomplete: {}", save_summary_text(&summary)),
                            Instant::now(),
                        );
                    }
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::StartAnalysis {
                    owner,
                    targets,
                    emit_freq_delta,
                }) => {
                    self.sync_analysis.start(owner, targets, emit_freq_delta);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::CancelAnalysis(owner)) => {
                    self.sync_analysis.cancel(owner);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::ApplySongOffsetBatch {
                    owner,
                    changes,
                }) => {
                    let summary = self.save_song_offset_changes(&changes);
                    let written = written_song_offset_changes(&summary);
                    if !written.is_empty() {
                        self.sync_analysis.refresh_applied(&written);
                    }
                    if save_summary_needs_attention(&summary) {
                        self.state.shell.interaction.show_message(
                            format!("Pack sync save incomplete: {}", save_summary_text(&summary)),
                            Instant::now(),
                        );
                    }
                    if owner == SyncOwner::ContentBrowserPack && summary.saved_files > 0 {
                        self.record_measured_pack(&summary);
                    }

                    let mut events = vec![SyncEvent::BatchSaveFinished { summary }];
                    match owner {
                        SyncOwner::SelectMusicSong
                        | SyncOwner::SelectMusicPack => {
                            select_music::apply_sync_analysis_events(
                                &mut self.state.screens.select_music_state,
                                owner,
                                &mut events,
                            );
                        }
                        SyncOwner::OptionsPack => {
                            options::apply_sync_analysis_events(
                                &mut self.state.screens.options_state,
                                &mut events,
                            );
                        }
                        SyncOwner::ContentBrowserPack => {
                            content_browser::apply_sync_analysis_events(
                                &mut self.state.screens.content_browser_state,
                                &mut events,
                            );
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Audio(request) => {
                    audio_requests::execute(&mut self.audio, &self.ui_sfx, request);
                    Vec::new()
                }
                RuntimeRequest::SongSearch(request) => {
                    self.song_search.submit(request);
                    Vec::new()
                }
                RuntimeRequest::Content(request) => {
                    match request {
                        ContentRequest::ReloadLibrary {
                            songs_root,
                            courses_root,
                        } => self.content_reload.start_library(
                            songs_root,
                            courses_root,
                            self.audio.is_available(),
                        ),
                        ContentRequest::ReloadSongDirs {
                            songs_root,
                            pack_dirs,
                        } => self.content_reload.start_song_dirs(
                            songs_root,
                            pack_dirs,
                            self.audio.is_available(),
                        ),
                        ContentRequest::ReloadSong { simfile_path } => {
                            match crate::content_reload::reload_song(&simfile_path) {
                                Ok(song_packs) => {
                                    select_music::refresh_from_song_packs(
                                        &mut self.state.screens.select_music_state,
                                        song_packs,
                                    );
                                    audio_requests::execute(
                                        &mut self.audio,
                                        &self.ui_sfx,
                                        AudioRequest::PlayUiCue(UiCue::Change),
                                    );
                                    debug!(
                                        "Force-reloaded song from disk: {}",
                                        simfile_path.display()
                                    );
                                }
                                Err(error) => warn!(
                                    "Force reload failed for '{}': {error}",
                                    simfile_path.display()
                                ),
                            }
                        }
                        ContentRequest::DeleteSong { simfile_path } => {
                            let config = config::runtime::get();
                            let result = if config.allow_song_deletion {
                                let songs_root = self.dirs.songs_dir();
                                let roots = song_loading::collect_song_scan_roots(&songs_root);
                                crate::content_reload::delete_song(&simfile_path, &roots)
                            } else {
                                Err("AllowSongDeletion is disabled".to_owned())
                            };
                            match &result {
                                Ok(_) => debug!(
                                    "Permanently deleted song directory for: {}",
                                    simfile_path.display()
                                ),
                                Err(error) => warn!(
                                    "Song deletion failed for '{}': {error}",
                                    simfile_path.display()
                                ),
                            }
                            select_music::finish_song_deletion(
                                &mut self.state.screens.select_music_state,
                                result,
                            );
                        }
                        // Not gated on AllowSongDeletion. That option guards the
                        // music wheel's one-key song delete; this one comes from
                        // the Installed tab's own Start-then-confirm question, the
                        // way the ITGmania browser removes packs, and delete_pack
                        // keeps its own rules about what it may remove.
                        ContentRequest::DeletePack { group_name } => {
                            let songs_root = self.dirs.songs_dir();
                            let roots = song_loading::collect_song_scan_roots(&songs_root);
                            let result = crate::content_reload::delete_pack(
                                &group_name,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            );
                            match &result {
                                Ok(done) if done.kept.is_empty() => {
                                    debug!(
                                        "Deleted pack '{group_name}': {} songs removed",
                                        done.removed
                                    );
                                }
                                Ok(done) => warn!(
                                    "Partly deleted pack '{group_name}': {} removed, {} left: {}",
                                    done.removed,
                                    done.kept.len(),
                                    done.kept.join("; ")
                                ),
                                Err(error) => {
                                    warn!("Pack deletion failed for '{group_name}': {error}");
                                }
                            }
                            content_browser::finish_pack_deletion(
                                &mut self.state.screens.content_browser_state,
                                result
                                    .as_ref()
                                    .map(|done| done.removed)
                                    .map_err(Clone::clone),
                            );
                        }
                        ContentRequest::SetPackSync { group_name, itg } => {
                            let roots =
                                song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
                            let result = crate::content_reload::set_pack_sync(
                                &group_name,
                                itg,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            );
                            let recorded = if itg {
                                deadsync_chart::SyncPref::Itg
                            } else {
                                deadsync_chart::SyncPref::Null
                            };
                            // The live catalog takes the value at once, so it
                            // plays that way without rescanning the pack.
                            let told = result.map(|_| {
                                deadsync_simfile::runtime_cache::set_pack_sync_pref(
                                    &group_name,
                                    recorded,
                                );
                                if itg {
                                    "recorded as ITG (+9ms) in its Pack.ini".to_owned()
                                } else {
                                    "recorded as NULL (0ms) in its Pack.ini".to_owned()
                                }
                            });
                            match &told {
                                Ok(note) => debug!("Pack '{group_name}': {note}"),
                                Err(error) => {
                                    warn!("Could not set sync for '{group_name}': {error}");
                                }
                            }
                            content_browser::finish_pack_sync(
                                &mut self.state.screens.content_browser_state,
                                &group_name,
                                told.is_ok().then_some(recorded),
                                told,
                            );
                        }
                        ContentRequest::MeasurePackSync { group_name } => {
                            // Proved again before any simfile is measured for
                            // saving: a pack the review could save into but
                            // not record would end up shifted twice.
                            let roots =
                                song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
                            if let Err(error) = crate::content_reload::writable_pack(
                                &group_name,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            ) {
                                content_browser::finish_pack_sync(
                                    &mut self.state.screens.content_browser_state,
                                    &group_name,
                                    None,
                                    Err(error),
                                );
                            } else {
                                let songs: Vec<Arc<SongData>> = {
                                    let cache = deadsync_simfile::runtime_cache::get_song_cache();
                                    let wanted = group_name.to_lowercase();
                                    cache
                                        .iter()
                                        .filter(|pack| pack.group_name.to_lowercase() == wanted)
                                        .flat_map(|pack| pack.songs.iter().cloned())
                                        .collect()
                                };
                                let view = options_pack_sync_view();
                                let request = content_browser::begin_pack_measure(
                                    &mut self.state.screens.content_browser_state,
                                    &group_name,
                                    &songs,
                                    &view.target_chart_type,
                                    view.preferred_difficulty_index,
                                );
                                if let Some(SyncRequest::StartAnalysis {
                                    owner,
                                    targets,
                                    emit_freq_delta,
                                }) = request
                                {
                                    self.sync_analysis.start(owner, targets, emit_freq_delta);
                                }
                            }
                        }
                        ContentRequest::SkipReplayGain => {
                            self.apply_replaygain.request_cancel();
                        }
                        ContentRequest::ApplyReplayGain => {
                            self.apply_replaygain.start();
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Graphics(request) => {
                    self.handle_graphics_change(request, event_loop)?;
                    Vec::new()
                }
                RuntimeRequest::Updater(request) => {
                    updater::execute(request, &self.dirs);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::ShowOverlay(mode)) => {
                    self.state.shell.set_overlay_mode(mode);
                    config::runtime_update::update_show_stats_mode(mode);
                    options::sync_show_stats_mode(&mut self.state.screens.options_state, mode);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::MouseCursorHidden(
                    hidden,
                )) => {
                    if let Some(window) = &self.window {
                        window.set_cursor_visible(!hidden);
                    }
                    config::runtime_update::update_hide_mouse_cursor(hidden);
                    options::sync_hide_mouse_cursor(&mut self.state.screens.options_state, hidden);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::PersistColor(index)) => {
                    crate::smx_config::set_theme_color(index);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Overscan {
                    translate_x,
                    translate_y,
                    add_width,
                    add_height,
                }) => {
                    config::runtime_update::update_overscan(
                        translate_x,
                        translate_y,
                        add_width,
                        add_height,
                    );
                    space::set_overscan(translate_x, translate_y, add_width, add_height);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Advanced(request)) => {
                    config_requests::execute_advanced(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Coin(request)) => {
                    config_requests::execute_coin(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Course(request)) => {
                    config_requests::execute_course(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Gameplay(request)) => {
                    config_requests::execute_gameplay(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Lights(request)) => {
                    config_requests::execute_lights(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Machine(request)) => {
                    config_requests::execute_machine(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Mappings(request)) => {
                    crate::mappings::execute(request);
                    logical_input::with_keymap(|km| self.input.set_keymap(km));
                    // Rebinding a held time-control key can remove its system action,
                    // so its release would no longer clear the old held state.
                    let controls = self.state.shell.interaction.controls_mut();
                    controls.set_fast_forward(false);
                    controls.set_slow_down(false);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::NullOrDie(request)) => {
                    config_requests::execute_null_or_die(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Online(request)) => {
                    if config_requests::execute_online(request) {
                        self.requestline.settings_changed();
                    }
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Options(request)) => {
                    config_requests::execute_options(request, &mut self.input);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::SelectMusic(request)) => {
                    config_requests::execute_select_music(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Tournament(request)) => {
                    config_requests::execute_tournament(request);
                    Vec::new()
                }
                RuntimeRequest::JudgmentPalettes(catalog) => {
                    if let Err(error) = deadsync_config::judgment_palettes::update_runtime_catalog(
                        ActiveTheme::JUDGMENT_PRESET,
                        |current| {
                            *current = catalog;
                            Ok(())
                        },
                    ) {
                        warn!("Failed to save judgment palettes: {error}");
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::TestLightsAuto) => {
                    test_lights::on_enter(&mut self.state.screens.test_lights_state);
                    self.lights.set_test_auto_cycle();
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::StepTestCabinet(
                    delta,
                )) => {
                    self.lights.step_test_cabinet(delta);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::StepTestButton(
                    delta,
                )) => {
                    self.lights.step_test_button(delta);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::AssignSmxPads {
                    p1_serial,
                    p2_serial,
                }) => {
                    crate::smx_config::set_smx_assignment(p1_serial, p2_serial);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::SwapSmxPads) => {
                    let _ = crate::smx_config::swap_smx_assignment();
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxUnderglowTheme(enabled),
                ) => {
                    crate::smx_config::set_smx_underglow_theme(enabled);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxUnderglowGrb(grb),
                ) => {
                    crate::smx_config::set_smx_underglow_grb(grb);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ApplySmxPadPreset { pad, name },
                ) => {
                    if crate::smx_config::apply_smx_pad_preset(pad, &name) {
                        self.state
                            .screens
                            .select_music_state
                            .smx_pad_profile_events
                            .push(select_music::SmxPadProfileEvent::Applied {
                                pad,
                                preset: true,
                                name,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ApplySmxPadConfig { pad, name },
                ) => {
                    if crate::smx_config::apply_smx_saved_pad_config(pad, &name) {
                        self.state
                            .screens
                            .select_music_state
                            .smx_pad_profile_events
                            .push(select_music::SmxPadProfileEvent::Applied {
                                pad,
                                preset: false,
                                name,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::CaptureSmxPadConfig {
                        pad,
                        name,
                        set_default,
                        overwrite,
                    },
                ) => {
                    if crate::smx_config::capture_smx_pad_config(pad, &name, set_default) {
                        self.state
                            .screens
                            .select_music_state
                            .smx_pad_profile_events
                            .push(select_music::SmxPadProfileEvent::Captured {
                                pad,
                                name,
                                overwrite,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::RenameSmxPadConfig {
                        serial,
                        old_name,
                        new_name,
                        set_default,
                    },
                ) => {
                    profile::rename_pad_config(&old_name, &new_name);
                    if set_default {
                        profile::set_default_pad_config(&serial, &new_name);
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxPadConfigDefault { serial, name },
                ) => {
                    profile::set_default_pad_config(&serial, &name);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::DeleteSmxPadConfig { name },
                ) => {
                    profile::delete_pad_config(&name);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxPlayerLights(colors),
                ) => {
                    deadsync_smx::set_player_lights(colors);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ReenableSmxAutoLights,
                ) => {
                    deadsync_smx::reenable_auto_lights();
                    Vec::new()
                }
                RuntimeRequest::Platform(request) => {
                    execute_platform_request(&self.dirs, request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Reinitialize) => {
                    deadsync_online::runtime::init();
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Lobby(request)) => {
                    match request {
                        LobbyRequest::Search => {
                            deadsync_online::lobbies::runtime_search_lobbies_default();
                        }
                        LobbyRequest::Create { password } => {
                            deadsync_online::lobbies::runtime_create_lobby_with_password_default(
                                &password,
                            );
                        }
                        LobbyRequest::Join { code, password } => {
                            deadsync_online::lobbies::runtime_join_lobby_with_password_default(
                                &code, &password,
                            );
                        }
                        LobbyRequest::Leave => {
                            deadsync_online::lobbies::runtime_leave_lobby_default();
                        }
                        LobbyRequest::SelectSong(song) => {
                            deadsync_online::lobbies::runtime_select_song_default(song);
                        }
                        LobbyRequest::UpdateMachineState { screen_name, ready } => {
                            deadsync_online::lobbies::runtime_update_machine_state_default(
                                screen_name,
                                ready,
                            );
                        }
                        LobbyRequest::UpdateMachineStats {
                            screen_name,
                            p1_ready,
                            p2_ready,
                            p1_stats,
                            p2_stats,
                        } => {
                            deadsync_online::lobbies::runtime_update_machine_state_sides_with_stats_default(
                                screen_name,
                                p1_ready,
                                p2_ready,
                                p1_stats,
                                p2_stats,
                            );
                        }
                        LobbyRequest::Disconnect => {
                            deadsync_online::lobbies::runtime_disconnect();
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::StartQrLogin(
                    request,
                )) => {
                    self.qr_login.start(request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::CancelQrLogin(
                    service,
                )) => {
                    self.qr_login.cancel(service);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::StartScoreImport(
                    request,
                )) => {
                    self.score_import.start(request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::CancelScoreImport) => {
                    self.score_import.cancel();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::RefreshPlayerLeaderboard {
                        chart_hash,
                        side,
                        max_entries,
                    },
                ) => {
                    let _ = scores::refresh_player_leaderboards_for_side(
                        &chart_hash,
                        side,
                        max_entries,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LoadMachineReplays {
                    chart_hash,
                    max_entries,
                }) => {
                    let entries = scores::get_machine_replays_local(&chart_hash, max_entries);
                    if self.state.screens.current_screen == CurrentScreen::SelectMusic {
                        select_music::sync_machine_replays(
                            &mut self.state.screens.select_music_state,
                            entries,
                        );
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::RefreshSrpgShop {
                    side,
                }) => {
                    let profile = deadsync_profile::runtime_profile_for_side(side);
                    let password = profile.groovestats_password.expose().to_owned();
                    deadsync_online::srpg_shop::runtime_refresh(
                        profile.groovestats_username,
                        password,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::DownloadSrpgShopUnlock { shop_id, name, url },
                ) => {
                    let folder = deadsync_config::runtime::get().srpg_shop_folder;
                    let pack_name = deadsync_online::srpg_shop::download_folder(shop_id, folder);
                    deadsync_online::runtime::forget_cached_unlock(&url, pack_name);
                    deadsync_online::runtime::queue_event_unlock_download(&url, &name, pack_name);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::RetryUnlockDownloads) => {
                    let _ = deadsync_online::runtime::retry_failed_unlock_downloads();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::EnsureStepManiaOnlineCatalog,
                ) => {
                    deadsync_online::stepmaniaonline::runtime_ensure_catalog();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::RefreshStepManiaOnlineCatalog,
                ) => {
                    deadsync_online::stepmaniaonline::runtime_refresh_catalog();
                    deadsync_online::smo_details::runtime_refresh_details();
                    deadsync_online::smo_describe::runtime_refresh();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::LoadMoreStepManiaOnlinePacks,
                ) => {
                    // On the beginner tab the next helping is more pack pages
                    // to read, not more catalogue rows to fetch -- and never a
                    // details page, even when there is nothing to walk yet.
                    let state = &self.state.screens.content_browser_state;
                    if content_browser::beginner_showing(state) {
                        // An empty candidate list would end the walk at once
                        // as "exhausted", and it would never be tried again.
                        let candidates = content_browser::beginner_candidates(state);
                        if !candidates.is_empty() {
                            deadsync_online::beginner::runtime_find_more(
                                &candidates,
                                &self.dirs.beginner_verdict_cache_file(),
                            );
                        }
                    } else {
                        deadsync_online::smo_details::runtime_load_more();
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::DownloadStepManiaOnlinePack { pack_id },
                ) => {
                    if let Err(error) = deadsync_online::stepmaniaonline::runtime_queue_download(
                        pack_id,
                        self.dirs.songs_dir(),
                    ) {
                        warn!("Could not queue StepManiaOnline pack {pack_id}: {error}");
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::PurchaseSrpgShopItem {
                        shop_id,
                        item_id,
                        type_id,
                    },
                ) => {
                    deadsync_online::srpg_shop::runtime_purchase(shop_id, item_id, type_id);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Requestline(request)) => {
                    match request {
                        RequestlineRequest::SetOpen { open } => {
                            self.requestline.set_requests_open(open);
                        }
                        RequestlineRequest::Remove { id } => {
                            self.requestline.remove_request(id);
                        }
                    }
                    Vec::new()
                }
            },
        };
        self.run_commands(commands, event_loop);
        Ok(())
    }

    fn link_online_profile(
        &mut self,
        target: CurrentScreen,
        profile_id: String,
        display_name: String,
    ) {
        match target {
            CurrentScreen::ArrowCloudLogin => {
                self.state.screens.arrowcloud_login_state.active_color_index =
                    self.state.screens.menu_state.color_index();
                self.state.screens.arrowcloud_login_state.target_profile =
                    Some(screens::arrowcloud_login::ProfileTarget {
                        id: profile_id,
                        display_name,
                    });
            }
            CurrentScreen::GrooveStatsLogin => {
                self.state
                    .screens
                    .groovestats_login_state
                    .active_color_index = self.state.screens.menu_state.color_index();
                self.state.screens.groovestats_login_state.target_profile =
                    Some(screens::groovestats_login::ProfileTarget {
                        id: profile_id,
                        display_name,
                    });
            }
            _ => {}
        }
        self.handle_navigation_action(target);
    }

    fn save_song_offset_changes(
        &mut self,
        changes: &[sync_offset::SongOffsetSyncChange],
    ) -> sync_offset::SongOffsetSaveSummary {
        let summary = sync_offset::save_song_offset_changes(
            changes,
            config::runtime::song_path_is_writable,
            |simfile_path| {
                let updated_song = song_loading::reload_song_in_cache(simfile_path)?;
                let screen_song = self
                    .state
                    .screens
                    .player_options_state
                    .as_mut()
                    .map(crate::player_options::PlayerOptionsState::song_mut);
                let pending_song = self.state.pending_stage.as_mut().map(|stage| &mut stage.song);
                for song in [screen_song, pending_song].into_iter().flatten() {
                    let _ = deadsync_simfile::runtime_cache::replace_song_arc_if_same_simfile(
                        song,
                        &updated_song,
                    );
                }
                Ok(())
            },
        );

        if summary.saved_files > 0 {
            select_music::refresh_from_song_packs(
                &mut self.state.screens.select_music_state,
                deadsync_simfile::runtime_cache::get_song_cache().clone(),
            );
        }
        for outcome in &summary.outcomes {
            match &outcome.status {
                sync_offset::SongOffsetSaveStatus::Saved => {}
                sync_offset::SongOffsetSaveStatus::SkippedReadOnly => warn!(
                    "Skipped read-only song offset sync change for '{}'.",
                    outcome.simfile_path.display()
                ),
                sync_offset::SongOffsetSaveStatus::WriteFailed(error) => warn!(
                    "Failed song offset write for '{}': {error}",
                    outcome.simfile_path.display()
                ),
                sync_offset::SongOffsetSaveStatus::CacheRefreshFailed(error) => warn!(
                    "Saved song offset change to '{}', but failed to refresh its song cache: {error}",
                    outcome.simfile_path.display()
                ),
            }
        }
        if summary.saved_files == 1 && summary.cache_refresh_failures == 0 {
            if let Some(path) = summary.first_saved_path.as_deref() {
                info!(
                    "Saved song offset sync changes to '{}' (updated {} #OFFSET tags; refreshed song cache).",
                    path.display(),
                    summary.changed_tags_total
                );
            }
        } else {
            info!(
                "Saved pack sync changes to {} simfiles (updated {} #OFFSET tags; refreshed song cache).",
                summary.saved_files, summary.changed_tags_total
            );
        }
        summary
    }

    fn maybe_begin_gameplay_offset_prompt(
        &mut self,
        from: CurrentScreen,
        target: CurrentScreen,
        navigate_no_fade: bool,
    ) -> bool {
        if self.state.gameplay_offset_save_prompt.is_some() {
            return true;
        }
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return false;
        };
        if !gameplay_offset_prompt_needed(
            from,
            self.state.session.course_run.is_some(),
            gameplay_offset_snapshot(gs),
        ) {
            return false;
        }
        self.state.gameplay_offset_save_prompt =
            Some(GameplayOffsetSavePrompt::new(target, navigate_no_fade));
        true
    }

    fn finalize_gameplay_offset_prompt(
        &mut self,
        save_changes: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(prompt) = self.state.gameplay_offset_save_prompt.take() else {
            return;
        };
        if save_changes {
            let mut song_offset_change: Option<(PathBuf, f32)> = None;
            if let Some(gs) = self.state.screens.gameplay_state.as_ref() {
                let targets = gameplay_offset_save_targets(gameplay_offset_snapshot(gs));
                if let Some(global_offset) = targets.global_seconds {
                    config::runtime_update::update_global_offset(global_offset);
                }
                if let Some(delta) = targets.song_delta_seconds {
                    song_offset_change = Some((gs.song().simfile_path.clone(), delta));
                }
            }
            if let Some((simfile_path, delta_seconds)) = song_offset_change {
                let changes = [sync_offset::SongOffsetSyncChange {
                    simfile_path,
                    delta_seconds,
                }];
                let summary = self.save_song_offset_changes(&changes);
                let written = written_song_offset_changes(&summary);
                if !written.is_empty() {
                    self.sync_analysis.refresh_applied(&written);
                }
                if save_summary_needs_attention(&summary) {
                    warn!(
                        "Failed to save all song offset sync changes: {}",
                        save_summary_text(&summary)
                    );
                }
            }
        }
        if prompt.navigate_no_fade {
            if matches!(self.state.shell.transition, TransitionState::Idle) {
                self.on_fade_complete(prompt.target, event_loop);
            }
            return;
        }
        self.handle_navigation_action_after_prompt(prompt.target);
    }

    fn route_gameplay_offset_prompt_input(
        &mut self,
        event_loop: &ActiveEventLoop,
        ev: &InputEvent,
    ) -> bool {
        if self.state.screens.current_screen != CurrentScreen::Gameplay
            || self.state.gameplay_offset_save_prompt.is_none()
        {
            return false;
        }
        let input = route_offset_prompt_input(
            self.state
                .gameplay_offset_save_prompt
                .as_mut()
                .expect("prompt presence checked above"),
            ev.pressed,
            screens::input::menu_action(
                ev.action,
                config::runtime::get().game_flag,
                self.state.play_input_policy.only_dedicated_menu_buttons,
            ),
            self.state.play_input_policy.only_dedicated_menu_buttons,
        );
        match input {
            OffsetPromptInput::Consumed => {}
            OffsetPromptInput::ChoiceChanged => {
                self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
            }
            OffsetPromptInput::Decide(save_changes) => {
                self.ui_sfx.play_cue(&mut self.audio, UiCue::Confirm);
                self.finalize_gameplay_offset_prompt(save_changes, event_loop);
            }
        }
        true
    }

    fn update_combo_carry_from_gameplay(&mut self, gs: &GameplayState) {
        let num_players = gs.num_players().min(MAX_PLAYERS);
        let player_combos =
            std::array::from_fn(|idx| (idx < num_players).then(|| gs.players()[idx].combo));
        persist_gameplay_combo_carry(&mut self.state.session, gs.autoplay_used(), player_combos);
    }

    fn start_course_run_from_selected(&mut self, target: StageLaunchTarget) -> bool {
        let start = match self.state.screens.stage_launch.take_ready(target) {
            Some(StageSelection::Course(selection)) => selection.start(),
            _ => {
                let selection = &self.state.screens.select_course_state;
                select_course::selected_course_choice(selection)
                    .and_then(|choice| select_course::course_catalog(selection).start(choice))
            }
        };
        let Some(start) = start else {
            warn!("Unable to start course run: selected course has no playable stages.");
            return false;
        };
        let course_path = start.plan.path.clone();
        let course_difficulty_name = start.plan.course_difficulty_name.clone();
        let Some(course_run) = build_course_run_from_selection(
            start,
            profile::get_session_play_style().chart_type(),
        ) else {
            warn!("Unable to start course run: failed to resolve course stages.");
            return false;
        };
        self.state.session.last_course_wheel_path = Some(course_path.clone());
        self.state.session.last_course_wheel_difficulty_name = Some(course_difficulty_name.clone());
        record_last_played_course(course_path.as_path(), course_difficulty_name.as_str());
        self.state.session.course_run = Some(course_run);
        self.state.screens.course_evaluation.reset();
        true
    }

    fn prepare_course_stage(&mut self, color_index: i32, show_player_options: bool) -> bool {
        let Some(course_run) = self.state.session.course_run.as_ref() else {
            return false;
        };
        let Some(stage) = course_run.run.next_stage() else {
            return false;
        };
        let label = select_course::course_stepchart_label(
            &course_run.run.course_difficulty_name,
            course_run.run.course_meter,
        );
        if show_player_options {
            self.state.screens.player_options_state =
                Some(crate::player_options::PlayerOptionsState::new(
                    PlayerOptionsEntry {
                        song: Arc::clone(&stage.song),
                        steps: stage.steps_index,
                        preferred: stage.preferred_difficulty_index,
                        color_index,
                        return_screen: CurrentScreen::SelectCourse,
                        fixed_stepchart_label: Some(label),
                        noteskin_catalog: noteskin_catalog_view(&self.dirs),
                        smx_gif_catalog: crate::smx_config::smx_gif_catalog_view(),
                        heart_rate_devices: crate::heart_rate::devices_view(),
                        view: crate::player_options::init_view(),
                        scroll_speeds: None,
                    },
                    self.state.screens.player_options_layout.as_ref(),
                ));
        } else {
            let mut start = StageStart::from_current_profiles(
                stage.song.clone(),
                stage.steps_index,
                stage.preferred_difficulty_index,
                color_index,
                CurrentScreen::SelectCourse,
            );
            start.fixed_stepchart_label = Some(label);
            self.state.pending_stage = Some(start);
        }
        true
    }

    fn prepare_restart_stage(
        &mut self,
        song: Arc<deadsync_chart::SongData>,
        chart_hashes: [&str; MAX_PLAYERS],
        music_rate: f32,
        scroll_speed: [ScrollSpeedSetting; MAX_PLAYERS],
        active_color_index: i32,
        return_screen: CurrentScreen,
    ) -> bool {
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let player_side = session.player_side;
        let target_chart_type = play_style.chart_type();
        let fallback_steps = self.state.session.preferred_difficulty_index;
        let chart_steps_index = restart_chart_steps(
            song.as_ref(),
            chart_hashes,
            target_chart_type,
            fallback_steps,
            play_style,
            player_side,
        );

        let mut start = StageStart::from_profiles(
            song,
            chart_steps_index,
            chart_steps_index,
            active_color_index,
            return_screen,
            session,
            &crate::player_options::active_profiles(),
        );
        start.options.music_rate = music_rate;
        start.options.scroll_speeds = scroll_speed;
        self.state.pending_stage = Some(start);
        true
    }

    fn prepare_gameplay_restart(&mut self) -> bool {
        match gameplay_restart_prepare_source(
            self.state.screens.current_screen,
            self.state.screens.gameplay_state.is_some(),
            self.state.screens.evaluation_stage.is_some(),
        ) {
            RestartPrepareSource::Gameplay => {
                let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
                    return false;
                };
                let song = gs.song_arc();
                let chart_hashes = [
                    gs.charts()[0].short_hash.clone(),
                    gs.charts()[1].short_hash.clone(),
                ];
                let music_rate = gs.music_rate();
                let scroll_speed = [gs.scroll_speed_for_player(0), gs.scroll_speed_for_player(1)];
                let active_color_index = gs.active_color_index();
                self.prepare_restart_stage(
                    song,
                    [chart_hashes[0].as_str(), chart_hashes[1].as_str()],
                    music_rate,
                    scroll_speed,
                    active_color_index,
                    CurrentScreen::Gameplay,
                )
            }
            RestartPrepareSource::Evaluation => {
                let Some(payload) = self.state.screens.evaluation_stage.clone() else {
                    return false;
                };
                let active_color_index =
                    ActiveTheme::evaluation_color_index(&self.state.screens.evaluation_state);
                self.prepare_restart_stage(
                    Arc::clone(&payload.song),
                    payload.chart_hashes(),
                    payload.music_rate,
                    payload.scroll_speed,
                    active_color_index,
                    CurrentScreen::Gameplay,
                )
            }
            RestartPrepareSource::Unavailable => false,
        }
    }

    fn prepare_practice_from_eval(&mut self) -> bool {
        match practice_restart_prepare_source(
            self.state.screens.current_screen,
            self.state.screens.evaluation_stage.is_some(),
        ) {
            RestartPrepareSource::Evaluation => {
                let Some(payload) = self.state.screens.evaluation_stage.clone() else {
                    return false;
                };
                let active_color_index =
                    ActiveTheme::evaluation_color_index(&self.state.screens.evaluation_state);
                self.prepare_restart_stage(
                    Arc::clone(&payload.song),
                    payload.chart_hashes(),
                    payload.music_rate,
                    payload.scroll_speed,
                    active_color_index,
                    CurrentScreen::Practice,
                )
            }
            RestartPrepareSource::Gameplay | RestartPrepareSource::Unavailable => false,
        }
    }

    fn try_gameplay_restart(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let restartable = self.prepare_gameplay_restart();
        match gameplay_restart_route(
            self.state.screens.current_screen,
            restartable,
            self.state.screens.gameplay_state.is_some(),
        ) {
            GameplayRestartRoute::MissingState => {
                deadlib_log::warn!("Ignored {label} restart: no restartable stage state.");
                return false;
            }
            GameplayRestartRoute::FastGameplayExit => {
                // SL/zmod parity: if we're already in Gameplay, run the fast Cancel
                // exit (~0.5s) instead of the full ~1.5s gameplay out-transition.
                // The Cancel navigation is intercepted in `handle_action` and
                // redirected back to Gameplay, which uses a shortened in-transition.
                if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                    let already_exiting = gs.exit_transition_active();
                    gs.begin_restart_exit();
                    crate::gameplay_runtime::drain(
                        gs,
                        &mut self.audio,
                        &self.gameplay_sfx,
                        &mut self.music_clock,
                    );
                    if let Some(plan) = fast_gameplay_restart_plan(
                        self.state.session.gameplay_restart_count,
                        already_exiting,
                        gs.exit_transition_active(),
                    ) {
                        self.state.session.gameplay_restart_count = plan.restart_count;
                        self.state.session.restart_pending = plan.restart_pending;
                    }
                }
                return true;
            }
            GameplayRestartRoute::Navigate(target) => {
                if let Err(e) = self.handle_action(ThemeEffect::Navigate(target), event_loop) {
                    deadlib_log::error!("Failed to restart Gameplay with {label}: {e}");
                } else {
                    self.state.session.gameplay_restart_count =
                        self.state.session.gameplay_restart_count.saturating_add(1);
                }
            }
        }
        true
    }

    fn try_gameplay_reload(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let eval_payload = self.state.screens.evaluation_stage.as_ref();
        let simfile_path = match gameplay_reload_source(
            self.state.screens.current_screen,
            self.state.screens.gameplay_state.is_some(),
            eval_payload.is_some(),
        ) {
            GameplayReloadSource::Gameplay => self
                .state
                .screens
                .gameplay_state
                .as_ref()
                .map(|gs| gs.song().simfile_path.clone()),
            GameplayReloadSource::Evaluation => {
                eval_payload.map(|payload| payload.song.simfile_path.clone())
            }
            GameplayReloadSource::Unavailable => None,
        };
        let Some(simfile_path) = simfile_path else {
            deadlib_log::warn!("Ignored {label} reload: no restartable stage state.");
            return false;
        };

        let updated_song = match song_loading::reload_song_in_cache(simfile_path.as_path()) {
            Ok(song) => song,
            Err(e) => {
                deadlib_log::warn!(
                    "Ignored {label} reload for '{}': {e}",
                    simfile_path.display()
                );
                return false;
            }
        };
        select_music::refresh_from_song_packs(
            &mut self.state.screens.select_music_state,
            deadsync_simfile::runtime_cache::get_song_cache().clone(),
        );

        if !self.try_gameplay_restart(event_loop, label) {
            return false;
        }

        if let Some(stage) = self.state.pending_stage.as_mut() {
            let _ = deadsync_simfile::runtime_cache::replace_song_arc_if_same_simfile(
                &mut stage.song,
                &updated_song,
            );
        }
        true
    }

    /// SL-zmod parity (`BGAnimations/ScreenEvaluation common/Shared/RestartHandler.lua`):
    /// Ctrl+P on the Evaluation screen re-enters the just-played chart in
    /// Practice mode. Mirrors `try_gameplay_restart`, but routes to
    /// `CurrentScreen::Practice` and does not touch
    /// `gameplay_restart_count` / `restart_pending` (those are gameplay-only).
    fn try_practice_from_eval(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let eval_payload_available = self.state.screens.evaluation_stage.is_some();
        if !practice_from_eval_allowed(self.state.screens.current_screen, eval_payload_available) {
            return false;
        }
        if !self.prepare_practice_from_eval() {
            deadlib_log::warn!("Ignored {label} practice: no replayable evaluation payload.");
            return false;
        }
        if let Err(e) =
            self.handle_action(ThemeEffect::Navigate(CurrentScreen::Practice), event_loop)
        {
            deadlib_log::error!("Failed to enter Practice with {label}: {e}");
            return false;
        }
        true
    }

    fn try_practice_reload(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        if !practice_reload_allowed(
            self.state.screens.current_screen,
            self.state.screens.practice_state.is_some(),
        ) {
            return false;
        }
        let Some((
            simfile_path,
            old_song,
            music_rate,
            scroll_speed,
            active_color_index,
            old_hashes,
            old_difficulties,
        )) = self.state.screens.practice_state.as_ref().map(|ps| {
            let gs = &ps.gameplay;
            (
                gs.song().simfile_path.clone(),
                gs.song_arc(),
                gs.music_rate(),
                [gs.scroll_speed_for_player(0), gs.scroll_speed_for_player(1)],
                gs.active_color_index(),
                [
                    gs.charts()[0].short_hash.clone(),
                    gs.charts()[1].short_hash.clone(),
                ],
                [
                    gs.charts()[0].difficulty.clone(),
                    gs.charts()[1].difficulty.clone(),
                ],
            )
        })
        else {
            deadlib_log::warn!("Ignored {label} reload: no practice stage state.");
            return false;
        };

        let updated_song = match song_loading::reload_song_in_cache(simfile_path.as_path()) {
            Ok(song) => song,
            Err(e) => {
                deadlib_log::warn!(
                    "Ignored {label} reload for '{}': {e}",
                    simfile_path.display()
                );
                return false;
            }
        };
        select_music::refresh_from_song_packs(
            &mut self.state.screens.select_music_state,
            deadsync_simfile::runtime_cache::get_song_cache().clone(),
        );

        let target_chart_type = profile::get_session_play_style().chart_type();
        let new_hashes = deadsync_simfile::runtime_cache::reloaded_chart_hashes_for_restart(
            old_song.as_ref(),
            updated_song.as_ref(),
            target_chart_type,
            [old_hashes[0].as_str(), old_hashes[1].as_str()],
            [old_difficulties[0].as_str(), old_difficulties[1].as_str()],
        );

        if !self.prepare_restart_stage(
            updated_song,
            [new_hashes[0].as_str(), new_hashes[1].as_str()],
            music_rate,
            scroll_speed,
            active_color_index,
            CurrentScreen::Practice,
        ) {
            deadlib_log::warn!("Ignored {label} reload: could not rebuild practice options.");
            return false;
        }
        if let Err(e) =
            self.handle_action(ThemeEffect::Navigate(CurrentScreen::Practice), event_loop)
        {
            deadlib_log::error!("Failed to reload Practice with {label}: {e}");
            return false;
        }
        true
    }

    fn current_gameplay_stage_failed(&self) -> bool {
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return false;
        };
        gs.all_joined_players_failed()
    }

    fn record_stage_result(
        &mut self,
        stage: stage_stats::StageSummary,
        failed: bool,
        config: &config::app_config::Config,
        charge_stage: bool,
    ) -> Option<(CourseRunState, stage_stats::StageSummary)> {
        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            if let Some(player) = &stage.players[profile_data::player_side_index(side)] {
                profile::add_stage_calories_for_side(side, player.calories_burned);
            }
        }
        // Intermediate course songs historically do not consume another credit.
        if charge_stage {
            if self.state.session.course_run.is_some() {
                self.state.coin.record_course_stage();
            } else {
                let gave_up = !failed
                    && stage
                        .players
                        .iter()
                        .flatten()
                        .any(|player| !player.score_valid && !player.disqualified);
                self.state.coin.record_stage(
                    config.coin,
                    stage.song.precise_last_second(),
                    stage.music_rate,
                    gave_up,
                );
            }
        }
        self.state.session.record_stage_result(stage);
        self.finish_course_result(failed)
    }

    fn finish_course_result(
        &mut self,
        failed: bool,
    ) -> Option<(CourseRunState, stage_stats::StageSummary)> {
        let course = self.state.session.take_final_course(failed)?;
        self.state.screens.course_evaluation.clear_pages();
        let summary = build_course_summary_stage(&course)?;
        let routine_shared =
            routine_shared_course_player(&course, &summary, profile::get_session_play_style());
        let records = course_summary_records(&summary, routine_shared.as_ref());
        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            if let Some(player) = records[profile_data::player_side_index(side)] {
                scores::save_local_summary_score_for_side(
                    &course.run.score_hash,
                    side,
                    summary.music_rate,
                    player,
                );
            }
        }
        self.state.session.played_stages.push(summary.clone());
        Some((course, summary))
    }

    fn finalize_entered_evaluation(
        &mut self,
        config: &config::app_config::Config,
        failed: bool,
        completed_course: Option<(CourseRunState, stage_stats::StageSummary)>,
    ) {
        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media
                .clear_gameplay_backgrounds(&mut self.asset_manager, backend);
        }

        // The cue follows the completed stage, even when its screen is replaced
        // by the course summary below. Result bookkeeping has already finished.
        use deadsync_theme::stage::EvaluationFallbackSounds;
        let audio = self.state.screens.stage_presentation.evaluation_audio();
        if audio.fallback_sounds != EvaluationFallbackSounds::None {
            let (deferred_sfx, entry_sfx) = ActiveTheme::prepare_evaluation_audio(
                &mut self.state.screens.evaluation_state,
                failed,
                SimplyLoveVisualPolicyView::from_config(config),
                config.custom_sounds_enabled,
            );
            self.ui_sfx.prepare_screen(&mut self.audio, deferred_sfx);
            if audio.fallback_sounds == EvaluationFallbackSounds::All
                && let Some(path) = entry_sfx
                && let Some(sound) = self.audio.prepare_sfx(&deadsync_assets::resolve_asset_path(
                    path.to_string_lossy().as_ref(),
                ))
            {
                self.audio.play_screen_sfx(&sound);
            }
        }

        let gameplay_elapsed =
            stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
        if let Some((course_run, course_stage)) = completed_course {
            let mut per_song_pages = std::mem::take(&mut self.state.screens.course_evaluation.stages);
            let course_graph_stages = build_course_graph_stages(
                &course_run,
                profile::get_session_play_style().chart_type(),
            );
            let routine_shared = routine_shared_course_player(
                &course_run,
                &course_stage,
                profile::get_session_play_style(),
            );
            let mut course_page = build_course_summary_eval_state(
                &course_stage,
                routine_shared.as_ref(),
                &course_graph_stages,
                ActiveTheme::evaluation_color_index(&self.state.screens.evaluation_state),
                config,
                self.state.screens.stage_presentation.evaluation_overview().is_some(),
            );
            ActiveTheme::prepare_course_evaluation(
                &self.state.screens.evaluation_state,
                &mut course_page.view,
                per_song_pages.iter_mut().map(|page| &mut page.view),
                gameplay_elapsed,
            );
            self.state.screens.evaluation_state = course_page.view.clone();
            self.state.screens.evaluation_overview = course_page.overview.clone();
            self.state.screens.evaluation_stage = course_page.stage.clone();
            self.state.screens.evaluation_capture = course_page.capture;
            self.prepare_current_evaluation_banner();

            let mut pages = Vec::with_capacity(per_song_pages.len().saturating_add(1));
            pages.push(course_page);
            pages.extend(per_song_pages);
            self.state.screens.course_evaluation.replace_pages(pages);
        } else {
            self.state.screens.course_evaluation.clear_pages();
        }

        let (session_elapsed, _) =
            ActiveTheme::evaluation_elapsed_times(&self.state.screens.evaluation_state);
        ActiveTheme::sync_evaluation_elapsed(
            &mut self.state.screens.evaluation_state,
            session_elapsed,
            gameplay_elapsed,
        );
    }

    fn post_select_display_stages(
        &self,
        show_course_individual_scores: bool,
    ) -> Cow<'_, [stage_stats::StageSummary]> {
        post_select_display_stages(
            &self.state.session.played_stages,
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        )
    }

    fn sync_post_select_stages(
        &mut self,
        show_course_individual_scores: bool,
        show_video_banners: bool,
    ) {
        if !matches!(
            self.state.screens.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials
        ) {
            self.post_select_stage_key = None;
            return;
        }
        let key = PostSelectStageKey {
            stage_count: self.state.session.played_stages.len(),
            hidden_count: self.state.session.course_individual_stage_indices.len(),
            show_individual: show_course_individual_scores,
            video_banners: show_video_banners,
        };
        if self.post_select_stage_key == Some(key) {
            return;
        }
        fill_stage_indices(
            &mut self.post_select_stage_indices,
            key.stage_count,
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        );
        if self.state.screens.current_screen == CurrentScreen::EvaluationSummary {
            evaluation_summary::mark_stage_rows_dirty(
                &mut self.state.screens.evaluation_summary_state,
            );
        } else if self.state.screens.current_screen == CurrentScreen::Initials {
            initials::mark_stage_texts_dirty(&mut self.state.screens.initials_state);
        }
        self.post_select_stage_key = Some(key);
        self.post_select_banners_dirty = true;
    }

    fn post_select_display_stage_count(&self, show_course_individual_scores: bool) -> usize {
        post_select_display_stage_count(
            self.state.session.played_stages.len(),
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        )
    }

    fn step_course_eval_page(&mut self, delta: i32) {
        let Some(CourseEvaluationPage { view: mut page, overview, stage, capture }) =
            self.state.screens.course_evaluation.step(delta)
        else {
            return;
        };
        ActiveTheme::resume_evaluation_page(&self.state.screens.evaluation_state, &mut page);
        self.state.screens.evaluation_state = page;
        self.state.screens.evaluation_overview = overview;
        self.state.screens.evaluation_stage = stage;
        self.state.screens.evaluation_capture = capture;
        self.prepare_current_evaluation_banner();
        self.mark_evaluation_runtime_dirty();
        self.sync_evaluation_runtime_view(self.evaluation_policy, Instant::now());
        self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
    }

    fn prepare_current_evaluation_banner(&mut self) {
        if let Some(backend) = self.backend.as_mut()
            && let Some(path) = self.state.screens.evaluation_stage.as_ref()
                .and_then(|stage| stage.song.banner_path.as_deref())
        {
            media_cache::ensure_banner_texture(
                &mut self.asset_manager, backend, path, banner_cache_options,
            );
        }
    }

    fn apply_select_music_join(&mut self, join_side: profile_data::PlayerSide) {
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let p1_pref =
            profile::preferred_difficulty_for_side(profile_data::PlayerSide::P1, play_style);
        let p2_pref =
            profile::preferred_difficulty_for_side(profile_data::PlayerSide::P2, play_style);

        let active_profiles = profile_data::runtime_active_profiles();
        let session_view = music_session_view(
            session,
            active_profiles
                .each_ref()
                .map(profile_data::active_profile_is_guest),
        );
        let sm = &mut self.state.screens.select_music_state;
        select_music::apply_player_join(sm, session_view, join_side, [p1_pref, p2_pref]);
        self.state.session.preferred_difficulty_index = sm.preferred_difficulty_index;
    }

    fn try_handle_late_join(&mut self, ev: &InputEvent) -> bool {
        let screen = self.state.screens.current_screen;
        let screen_allows_join = match screen {
            CurrentScreen::SelectMusic => {
                screens::select_music::allows_late_join(&self.state.screens.select_music_state)
            }
            CurrentScreen::SelectCourse => {
                screens::select_course::allows_late_join(&self.state.screens.select_course_state)
            }
            CurrentScreen::SelectColor
            | CurrentScreen::SelectStyle
            | CurrentScreen::SelectPlayMode => true,
            _ => false,
        };
        if !screen_allows_join || !ev.pressed {
            return false;
        }
        let join_side = match ev.action {
            VirtualAction::p1_start => profile_data::PlayerSide::P1,
            VirtualAction::p2_start => profile_data::PlayerSide::P2,
            _ => return false,
        };
        let session = profile::get_session_snapshot();
        let Some(joined_style) =
            profile_data::late_join_play_style(session.play_style, session.joined_mask, join_side)
        else {
            return false;
        };

        let coin = config::runtime::get().coin;
        if !self.state.coin.join_player(coin) {
            self.state
                .shell
                .interaction
                .show_message("INSERT COIN".to_string(), Instant::now());
            return true;
        }

        debug_assert!(self.theme_effect_scratch.is_empty());

        profile::set_session_joined(true, true);
        profile::set_session_play_style(joined_style);
        let show_select_profile = config::runtime::get().machine_show_select_profile;
        let join_profile = if show_select_profile {
            profile_data::ActiveProfile::Guest
        } else {
            profile_data::app_runtime::default_profile_for_side(
                &crate::local_profiles::configured_default_profiles(),
                join_side,
            )
        };
        let joined_profile = profile::set_active_profile_for_side(join_side, join_profile);
        self.state.session.combo_carry[profile_data::player_side_index(join_side)] =
            joined_profile.current_combo;
        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                join_side,
                joined_profile.avatar_path,
            );
        }

        if screen == CurrentScreen::SelectStyle {
            select_style::sync_runtime_view(
                &mut self.state.screens.select_style_state,
                crate::select_flow::runtime_view(),
            );
            select_style::set_selected_index(
                &mut self.state.screens.select_style_state,
                if joined_style.is_pump() { 4 } else { 1 },
            );
        } else if screen == CurrentScreen::SelectColor {
            select_color::sync_runtime_view(
                self.state.screens.select_color_mut(),
                crate::select_flow::runtime_view(),
            );
        } else if screen == CurrentScreen::SelectPlayMode {
            select_mode::sync_runtime_view(
                &mut self.state.screens.select_play_mode_state,
                crate::select_flow::runtime_view(),
            );
        }
        if screen == CurrentScreen::SelectMusic {
            self.apply_select_music_join(join_side);
            // Per Simply-Love-SM5#741: when the Select Profile screen is on,
            // prompt the late-joining player with the profile-select widget
            // instead of silently leaving them as Guest.
            if show_select_profile {
                screens::select_music::open_late_join_profile_overlay(
                    &mut self.state.screens.select_music_state,
                    join_side,
                    &mut self.theme_effect_scratch,
                );
            }
        }

        self.theme_effect_scratch
            .push(ThemeEffect::Runtime(RuntimeRequest::Audio(
                AudioRequest::PlayUiCue(UiCue::Confirm),
            )));
        true
    }

    fn route_operator_menu_button(&mut self, ev: &InputEvent) -> bool {
        match operator_menu_button_route(self.state.screens.current_screen, ev.pressed, ev.action) {
            OperatorMenuButtonRoute::Ignore => return false,
            OperatorMenuButtonRoute::ConsumeLocked => return true,
            OperatorMenuButtonRoute::NavigateOptions => {}
        }

        info!("{SERVICE_SWITCH_PRESSED}");
        self.state
            .shell
            .interaction
            .show_message(SERVICE_SWITCH_PRESSED.to_string(), Instant::now());
        self.state.session = reset_operator_profile_session();
        self.state.screens.course_evaluation = Default::default();
        self.state.gameplay_offset_save_prompt = None;
        self.handle_navigation_action_after_prompt(CurrentScreen::Options);
        true
    }

    fn refresh_gameplay_background_path(
        state: &mut GameplayState,
        show_video_backgrounds: bool,
    ) -> Option<PathBuf> {
        let path = state
            .song_backgrounds()
            .active_path(state.song(), show_video_backgrounds)
            .cloned();
        let background = state.presentation.background_mut();
        background.current_background_key = path.as_deref().map(deadlib_assets::media_path_key);
        background.current_background_path.clone_from(&path);
        background.background_allow_video = show_video_backgrounds;
        background.background_path_dirty = false;
        path
    }

    fn sync_live_gameplay_textures(&mut self) {
        let state = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self.state.screens.practice_state.as_ref()
                .map(|state| &state.gameplay),
            _ => {
                self.gameplay_live_textures.reset();
                return;
            }
        };
        let Some(state) = state.filter(|state| state.song_lua.is_some()) else { return; };
        let Some(backend) = self.backend.as_mut() else { return; };
        let visuals = state.song_lua_visuals();
        self.gameplay_live_textures.sync(&mut self.asset_manager, backend,
            visuals.overlays.iter().chain(visuals.background_visual_layers.iter()
                .chain(&visuals.foreground_visual_layers).flat_map(|layer| &layer.overlays)));
    }

    fn sync_gameplay_background(&mut self, show_video_backgrounds: bool) {
        if !matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) {
            return;
        }
        let background_worker_pending = self.dynamic_media.gameplay_bg_pending();
        let background_backend_ready = self.backend.is_some();
        let (bg_video_timing, foreground_videos_changed, banner_ownership_changed) = {
            let gs = match self.state.screens.current_screen {
                CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_mut(),
                CurrentScreen::Practice => self
                    .state
                    .screens
                    .practice_state
                    .as_mut()
                    .map(|state| &mut state.gameplay),
                _ => None,
            };
            let Some(gs) = gs else {
                return;
            };
            let foreground_videos_changed = gs.stage.refresh_song_foreground();
            let background_changed = gs.stage.gameplay.advance_song_background();
            let background = gs.presentation.background_mut();
            let had_pending_background_change = background.background_path_dirty;
            let video_mode_changed = background.background_allow_video != show_video_backgrounds;
            if background_changed {
                background.background_path_dirty = true;
            }
            let should_track_transition = background_changed || had_pending_background_change;
            let old_path_key = should_track_transition.then(|| background.current_background_key.clone());
            let old_texture_key =
                should_track_transition.then(|| background.background_texture_key.clone());
            if background.background_path_dirty || video_mode_changed {
                Self::refresh_gameplay_background_path(gs, show_video_backgrounds);
            }
            if should_track_transition
                && old_path_key
                    .as_ref()
                    .is_some_and(|key| key != &gs.presentation.background().current_background_key)
            {
                let transition = gs
                    .song_backgrounds()
                    .active_change()
                    .map(|change| change.transition.clone())
                    .unwrap_or_default();
                let old_texture_key = old_texture_key.expect("tracked background transition key");
                let start_time =
                    deadsync_core::song_time::song_time_ns_to_seconds(gs.current_music_time_ns());
                gs.presentation.begin_background_transition(old_texture_key, &transition, start_time);
            }
            let background_sync_due = had_pending_background_change
                || background_changed
                || video_mode_changed
                || background_worker_pending;
            if background_sync_due && !background_backend_ready {
                gs.presentation.background_mut().background_path_dirty = true;
            }
            (
                (background_sync_due && background_backend_ready).then(|| {
                    let backgrounds = gs.song_backgrounds();
                    BgVideoTiming {
                        current_sec: deadsync_core::song_time::song_time_ns_to_seconds(
                            gs.current_music_time_ns(),
                        ),
                        start_sec: backgrounds
                            .video_start_second(gs.presentation.background().current_background_path.as_deref()),
                        rate: backgrounds.active_change().map_or(1.0, |change| change.rate),
                    }
                }),
                foreground_videos_changed,
                had_pending_background_change || background_changed || video_mode_changed,
            )
        };
        if banner_ownership_changed {
            self.gameplay_banner_sync_key = None;
        }

        let gs = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            _ => None,
        };
        let next_key = match (bg_video_timing, gs, self.backend.as_mut()) {
            (Some(timing), Some(gs), Some(backend)) => self.dynamic_media.sync_gameplay_background(
                &mut self.asset_manager,
                backend,
                gs.presentation.background().current_background_path.as_deref(),
                gs.presentation.background().current_background_key.as_deref(),
                show_video_backgrounds,
                timing,
            ),
            _ => None,
        };
        if let Some(key) = next_key {
            let key = Arc::<str>::from(key);
            match self.state.screens.current_screen {
                CurrentScreen::Gameplay => {
                    if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                        gs.presentation.background_mut().background_texture_key = key;
                    }
                }
                CurrentScreen::Practice => {
                    if let Some(ps) = self.state.screens.practice_state.as_mut() {
                        ps.gameplay.presentation.background_mut().background_texture_key = key;
                    }
                }
                _ => {}
            }
        }
        if foreground_videos_changed {
            let gs = match self.state.screens.current_screen {
                CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
                CurrentScreen::Practice => self
                    .state
                    .screens
                    .practice_state
                    .as_ref()
                    .map(|state| &state.gameplay),
                _ => None,
            };
            let Some(gs) = gs else {
                return;
            };
            let Some(backend) = self.backend.as_mut() else {
                return;
            };
            self.dynamic_media.sync_active_song_lua_videos(
                &mut self.asset_manager,
                backend,
                gs.stage.song_media.video_paths(),
            );
        }
    }

    fn sync_theme_background_video(
        &mut self,
        ui_time_sec: f32,
        path: Option<&'static str>,
        enabled: bool,
    ) {
        if matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) || (self.state.screens.current_screen == CurrentScreen::Init
            && self.state.screens.attract.is_some())
        {
            return;
        }

        let Some(backend) = self.backend.as_mut() else {
            screens::components::shared::visual_style_bg::set_srpg_background_key(None);
            return;
        };
        let menu_movie = (self.state.screens.current_screen == CurrentScreen::Menu)
            .then(|| self.state.screens.menu_state.background_movie())
            .flatten();
        let movie = if enabled {
            menu_movie.or_else(|| path.map(|path| MenuBackgroundMovie { path, rate: 1.0 }))
        } else {
            None
        };
        self.dynamic_media.sync_ui_background(
            &mut self.asset_manager,
            backend,
            movie,
            ui_time_sec,
        );
        let srpg_key = if menu_movie.is_none() {
            self.dynamic_media.ui_background_key().cloned()
        } else {
            None
        };
        screens::components::shared::visual_style_bg::set_srpg_background_key(srpg_key);
    }

    fn append_gameplay_offset_prompt_actors(&self, actors: &mut Vec<Actor>) {
        if self.state.screens.current_screen != CurrentScreen::Gameplay
            || self.state.gameplay_offset_save_prompt.is_none()
        {
            return;
        }
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return;
        };
        let snapshot = gameplay_offset_snapshot(gs);
        if !gameplay_offset_saveable_changed(snapshot) {
            return;
        }
        let active_choice = self
            .state
            .gameplay_offset_save_prompt
            .as_ref()
            .map_or(0, |prompt| prompt.active_choice)
            .min(1);
        let title = gs.song().display_full_title(false);
        let prompt_text = gameplay_offset_prompt_text(title.as_str(), snapshot);
        if prompt_text.is_empty() {
            return;
        }

        let w = space::screen_width();
        let h = space::screen_height();
        let cx = w * 0.5;
        let cy = h * 0.5;
        let answer_y = cy + 120.0;
        let choice_yes_x = cx - 100.0;
        let choice_no_x = cx + 100.0;
        let cursor_x = [choice_yes_x, choice_no_x][active_choice as usize];
        let cursor_color = color::simply_love_rgba(gs.active_color_index());

        actors.push(deadlib_present::__act_from_builder!(
            (align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(w, h):
            diffuse(0.0, 0.0, 0.0, 0.9):
            z(GAMEPLAY_OFFSET_PROMPT_Z_BACKDROP))
            deadsync_assets::present_dsl::SpriteBuilder::solid()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(cursor_x, answer_y):
            setsize(145.0, 40.0):
            diffuse(cursor_color[0], cursor_color[1], cursor_color[2], 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_CURSOR))
            deadsync_assets::present_dsl::SpriteBuilder::solid()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(cx, cy - 60.0):
            font("miso"):
            zoom(0.95):
            maxwidth(w - 100.0):
            settext(prompt_text):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(choice_yes_x, answer_y):
            font("wendy"):
            zoom(0.72):
            settext("YES"):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(choice_no_x, answer_y):
            font("wendy"):
            zoom(0.72):
            settext("NO"):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
    }

    fn get_current_actors(
        &mut self,
        arrow_effect_time_s: f64,
        policy: FramePolicy,
    ) -> (
        Vec<Actor>,
        [f32; 4],
        Option<deadsync_song_lua::playback::GameplayActorSegments>,
    ) {
        const CLEAR: [f32; 4] = [0.03, 0.03, 0.03, 1.0];
        let screen_alpha_multiplier = if self.state.screens.current_screen == CurrentScreen::Menu {
            1.0
        } else {
            (self.state.screens.transitions.screen_alpha)(
                self.state.screens.current_screen,
                &self.state.shell.transition,
            )
        };

        let mut actors = std::mem::take(&mut self.actor_scratch);
        actors.clear();
        let mut gameplay_segments = None;
        let visual_policy = policy.visual;

        if let Some((visit, presenter)) = self
            .pending_gameplay_init
            .as_ref()
            .and_then(|pending| pending.stage_card.as_ref())
            .zip(self.state.screens.stage_card.as_ref())
        {
            presenter.push_actors(&mut actors, visit.view(Instant::now()));
            return (actors, CLEAR, None);
        }

        if let Some(loading) = self.song_lua_loading() {
            let session = &self.state.session;
            self.state.screens.stage_presentation.push_loading(
                &mut actors,
                deadsync_theme::stage::StageLoadingView {
                    title: &loading.title,
                    stage_number: session.active_stage_number(),
                    course: session.course_run.is_some(),
                    color_index: loading.color_index,
                    elapsed: loading.presentation_elapsed(),
                    progress: loading.progress.fraction(),
                },
            );
            return (actors, CLEAR, None);
        }

        match self.state.screens.current_screen {
            CurrentScreen::Menu => {
                self.sync_main_menu_runtime_view();
                let update_tag = deadsync_updater::state::available_tag();
                self.state.screens.menu_state.push_actors(
                    &mut actors,
                    MainMenuFrame {
                        update_banner_tag: update_tag.as_deref(),
                        background_key: self.dynamic_media.ui_background_key(),
                        alpha_multiplier: screen_alpha_multiplier,
                        transition: &self.state.shell.transition,
                        visual_policy,
                    },
                );
            }
            CurrentScreen::Gameplay => {
                let stage_covered = self.state.screens.gameplay_outro.as_ref().is_some_and(|outro| {
                    matches!(self.state.shell.transition,
                        TransitionState::FadingOut { elapsed, .. } if outro.covers_stage(elapsed))
                });
                if !stage_covered && let Some(gs) = &mut self.state.screens.gameplay_state {
                    gs.presentation.refresh_frame(&mut gs.stage, &self.frame_config);
                    let smx_overlay_alpha = (self.gameplay_presentation.smx_overlay_alpha)(
                        gs.presentation.hide_song_intro(),
                        &self.state.shell.transition,
                    );
                    let hud_motion = if gs.presentation.has_hud() {
                        self.state.screens.stage_presentation.gameplay_motion(
                            screen_nav::stage_motion_view(
                                gs,
                                &self.state.shell.transition,
                                self.state.session.gameplay_restart_count > 0,
                            ),
                        )
                    } else {
                        Default::default()
                    };
                    gameplay_segments = Some(crate::gameplay_runtime::push_actors(
                        &mut actors,
                        gs,
                        &self.asset_manager,
                        GameplayRenderView {
                            hud_motion,
                            smx_overlay_alpha,
                            ..Default::default()
                        },
                        arrow_effect_time_s,
                        (),
                    ));
                }
            }
            CurrentScreen::Practice => {
                if let Some(ps) = &mut self.state.screens.practice_state {
                    ps.gameplay.presentation.refresh_frame(&mut ps.gameplay.stage, &self.frame_config);
                    gameplay_segments = Some(crate::gameplay_runtime::push_practice_actors(
                        &mut actors,
                        ps,
                        &self.asset_manager,
                        arrow_effect_time_s,
                        (),
                    ));
                }
            }
            CurrentScreen::Options => {
                let change = self.updater_view.refresh();
                options::sync_updater_panels(
                    &mut self.state.screens.options_state,
                    self.updater_view.view(),
                    change.update,
                    change.ffmpeg,
                    change.workshop,
                );
                let options_state = &self.state.screens.options_state;
                if let Some(presentation) = &mut self.state.screens.system_options_presentation {
                    use deadsync_theme::views::SystemOptionsPhase;

                    let (phase, overlay_alpha) = match self.state.shell.transition {
                        TransitionState::Idle => (SystemOptionsPhase::Steady, 1.0),
                        TransitionState::ActorsFadeIn { elapsed, duration }
                        | TransitionState::FadingIn { elapsed, duration } => (
                            SystemOptionsPhase::Entering(elapsed),
                            (elapsed / duration).clamp(0.0, 1.0),
                        ),
                        TransitionState::ActorsFadeOut { elapsed, duration, .. }
                        | TransitionState::FadingOut { elapsed, duration, .. } => (
                            SystemOptionsPhase::Leaving(elapsed),
                            1.0 - (elapsed / duration).clamp(0.0, 1.0),
                        ),
                    };
                    presentation.with_renderer(
                        phase,
                        arrow_effect_time_s,
                        &self.asset_manager,
                        &mut |renderer| {
                            options::push_actors_with_layout(
                                &mut actors,
                                options_state,
                                &self.asset_manager,
                                overlay_alpha,
                                visual_policy,
                                Some(renderer),
                            );
                        },
                    );
                } else {
                    options::push_actors(
                        &mut actors,
                        options_state,
                        &self.asset_manager,
                        screen_alpha_multiplier,
                        visual_policy,
                    );
                }
            }
            CurrentScreen::ContentBrowser => content_browser::push_actors(
                &mut actors,
                &self.state.screens.content_browser_state,
                &self.asset_manager,
                visual_policy,
            ),
            CurrentScreen::Credits => credits::push_actors(
                &mut actors,
                &self.state.screens.credits_state,
                visual_policy,
            ),
            CurrentScreen::ManageLocalProfiles => manage_local_profiles::push_actors(
                &mut actors,
                &self.state.screens.manage_local_profiles_state,
                &self.asset_manager,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::Mappings => mappings::push_actors(
                &mut actors,
                &self.state.screens.mappings_state,
                &self.asset_manager,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::Input => input_screen::push_actors(
                &mut actors,
                &self.state.screens.input_state,
                policy.game_flag,
                visual_policy,
            ),
            CurrentScreen::ConfigurePads => {
                screens::pad_config::push_actors(
                    &mut actors,
                    &self.state.screens.pad_config_state,
                    visual_policy,
                );
            }
            CurrentScreen::TestLights => test_lights::push_actors(
                &mut actors,
                &self.state.screens.test_lights_state,
                lights_test_view(self.lights.state_snapshot(), self.lights.mode()),
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::OverscanAdjustment => overscan_adjustment::push_actors(
                &mut actors,
                &self.state.screens.overscan_adjustment_state,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::SmxAssignPads => screens::smx_assign::push_actors(
                &mut actors,
                &self.state.screens.smx_assign_state,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::PlayerOptions => {
                if let Some(pos) = &mut self.state.screens.player_options_state {
                    pos.push_actors(
                        &mut actors,
                        &self.asset_manager,
                        visual_policy,
                        arrow_effect_time_s,
                        &self.state.shell.transition,
                    );
                }
            }
            CurrentScreen::SelectProfile => {
                let state = &self.state.screens.select_profile_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    ActiveTheme::with_profile_picker_view(state, screen_alpha_multiplier, |view| {
                        selection.profile_picker()(&mut actors, view, false);
                    });
                } else {
                    ActiveTheme::push_profile_picker_actors(
                        &mut actors,
                        state,
                        &self.asset_manager,
                        screen_alpha_multiplier,
                        visual_policy,
                    );
                }
            }
            CurrentScreen::SelectColor => select_color::push_actors(
                &mut actors,
                self.state.screens.select_color(),
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::ArrowCloudLogin => screens::arrowcloud_login::push_actors(
                &mut actors,
                &self.state.screens.arrowcloud_login_state,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::GrooveStatsLogin => screens::groovestats_login::push_actors(
                &mut actors,
                &self.state.screens.groovestats_login_state,
                screen_alpha_multiplier,
                visual_policy,
            ),
            CurrentScreen::SelectStyle => {
                let screens = &mut self.state.screens;
                if let Some(selection) = &mut screens.selection_presentation {
                    select_style::with_play_selection_view(&screens.select_style_state, |view| {
                        selection.push_play_selection(&mut actors, view, arrow_effect_time_s);
                    });
                } else {
                    select_style::push_actors(&mut actors, &screens.select_style_state, visual_policy);
                }
            }
            CurrentScreen::SelectPlayMode => {
                let screens = &mut self.state.screens;
                if let Some(selection) = &mut screens.selection_presentation {
                    select_mode::with_play_selection_view(&screens.select_play_mode_state, |view| {
                        selection.push_play_selection(&mut actors, view, arrow_effect_time_s);
                    });
                } else {
                    select_mode::push_actors(
                        &mut actors,
                        &screens.select_play_mode_state,
                        &self.asset_manager,
                        visual_policy,
                    );
                }
            }
            CurrentScreen::ProfileLoad => {
                let state = &self.state.screens.profile_load_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    selection.push_profile_load(
                        &mut actors,
                        &deadsync_theme_simply_love::i18n::tr("Common", "Loading"),
                        profile_load::elapsed_seconds(state),
                    );
                } else {
                    profile_load::push_actors(&mut actors, state, visual_policy);
                }
            }
            CurrentScreen::SelectMusic => {
                let state = &self.state.screens.select_music_state;
                let stage_number = self.state.session.played_stages.len() + 1;
                if let Some(selection) = self.state.screens.wheel(CurrentScreen::SelectMusic) {
                    let loaded_banner = self.dynamic_media.loaded_banner_key()
                        .filter(|_| policy.show_select_music_banners);
                    let view = select_music::select_music_view(state, stage_number, loaded_banner);
                    selection.push_music(
                        &mut actors,
                        view,
                        self.wheel_media_frame(policy.show_select_music_banners),
                    );
                    select_music::push_select_music_overlays(
                        &mut actors,
                        state,
                        &self.asset_manager,
                        visual_policy,
                        false,
                        self.state.screens.selection_presentation.as_deref()
                            .map(|selection| selection.profile_picker()),
                    );
                } else {
                    select_music::push_actors(
                        &mut actors, state, &self.asset_manager, stage_number, visual_policy,
                    );
                }
            }
            CurrentScreen::SelectCourse => {
                let state = &self.state.screens.select_course_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    let loaded_banner = self.dynamic_media.loaded_banner_key()
                        .filter(|_| policy.show_select_music_banners);
                    let view = select_course::select_course_view(state, loaded_banner);
                    selection.push_course(
                        &mut actors,
                        view,
                        self.wheel_media_frame(policy.show_select_music_banners),
                    );
                    select_course::push_exit_prompt(&mut actors, state, visual_policy);
                } else {
                    select_course::push_actors(
                        &mut actors,
                        state,
                        &self.asset_manager,
                        visual_policy,
                    );
                }
            }
            CurrentScreen::Sandbox => sandbox::push_actors(
                &mut actors,
                &self.state.screens.sandbox_state,
                visual_policy,
            ),
            CurrentScreen::Init => {
                let screens = &mut self.state.screens;
                if screens.startup_load.is_loading() {
                    screens.startup_screen.push_loading(
                        &mut actors,
                        screens.startup_load.view(),
                        &self.frame_config,
                    );
                } else if let Some(intro) = &mut screens.attract {
                    if let Some(demo) = intro.demo.as_mut() {
                        let music_time = demo.stage.current_music_time_display();
                        intro.timeline.push_demo_underlay(&mut actors, music_time);
                        demo.stage.presentation.refresh_frame(&mut demo.stage.stage, &self.frame_config);
                        gameplay_segments = Some(crate::gameplay_runtime::push_actors(
                            &mut actors,
                            &mut demo.stage,
                            &self.asset_manager,
                            GameplayRenderView {
                                hide_gameplay_hud: demo.request.hide_gameplay_hud,
                                ..Default::default()
                            },
                            arrow_effect_time_s,
                            (),
                        ));
                        intro.timeline.push_demo_overlay(&mut actors, music_time);
                    } else {
                        intro.timeline.push_actors(&mut actors, intro.video_key.as_ref());
                    }
                } else {
                    screens.startup_screen.push_intro(&mut actors, &self.frame_config);
                }
            }
            CurrentScreen::Evaluation => {
                let screens = &mut self.state.screens;
                let departure_elapsed = match self.state.shell.transition {
                    TransitionState::FadingOut { elapsed, .. }
                        if screens.evaluation_departure.is_some() => Some(elapsed),
                    _ => None,
                };
                let overview = screens.evaluation_overview.as_ref().and_then(|page| {
                    let frame = ActiveTheme::evaluation_capture_view(&screens.evaluation_state);
                    (frame.overview || departure_elapsed.is_some()).then_some((page, frame.elapsed))
                });
                if let Some((page, elapsed)) = overview
                    && let Some(presentation) = screens.stage_presentation.evaluation_overview()
                {
                    presentation.push_overview(
                        &mut actors,
                        &self.asset_manager,
                        page.view(
                            &self.asset_manager,
                            self.evaluation_policy.context().translated_titles,
                            elapsed,
                            departure_elapsed,
                        ),
                    );
                    ActiveTheme::push_evaluation_overlays(
                        &mut actors,
                        &screens.evaluation_state,
                        &self.asset_manager,
                    );
                } else {
                    ActiveTheme::push_evaluation_actors(
                        &mut actors,
                        &screens.evaluation_state,
                        &self.asset_manager,
                        visual_policy,
                    );
                }
            }
            screen @ (CurrentScreen::EvaluationSummary
            | CurrentScreen::Initials
            | CurrentScreen::GameOver)
                if self.state.screens.session_end.is_some() =>
            {
                self.state.screens.session_end.as_ref().unwrap().push(
                    screen,
                    &mut actors,
                    &self.asset_manager,
                    &self.state.shell.transition,
                );
            }
            CurrentScreen::EvaluationSummary => {
                let stages = PostSelectStageView::new(
                    &self.state.session.played_stages,
                    &self.post_select_stage_indices,
                );
                evaluation_summary::sync_stage_rows(
                    &mut self.state.screens.evaluation_summary_state,
                    stages,
                );
                evaluation_summary::push_actors(
                    &mut actors,
                    &self.state.screens.evaluation_summary_state,
                    stages,
                    &self.asset_manager,
                    visual_policy,
                );
            }
            CurrentScreen::Initials => {
                let stages = PostSelectStageView::new(
                    &self.state.session.played_stages,
                    &self.post_select_stage_indices,
                );
                initials::sync_stage_texts(&mut self.state.screens.initials_state, stages);
                initials::push_actors(
                    &mut actors,
                    &self.state.screens.initials_state,
                    &self.asset_manager,
                    visual_policy,
                );
            }
            CurrentScreen::GameOver => {
                gameover::sync_text(
                    &mut self.state.screens.gameover_state,
                    &self.state.session.played_stages,
                );
                gameover::push_actors(
                    &mut actors,
                    &self.state.screens.gameover_state,
                    &self.asset_manager,
                    visual_policy,
                );
            }
        }

        if self.frame_config.twitch.enabled {
            let screen = self.state.screens.current_screen;
            let sides = self.overlay_sides(screen);
            let (entries, revision) = self.twitch.snapshot();
            self.twitch_chat.push_chat(
                &mut actors,
                &self.asset_manager,
                deadsync_theme::views::TwitchChatView {
                    screen,
                    gameplay: self.state.screens.gameplay_state.as_ref().and_then(|state| {
                        state.presentation.chat_layout(&state.stage, &state.lobby_session)
                    }),
                    tournament: self.frame_config.tournament.enabled,
                    sides,
                    entries,
                    revision,
                    options: self.frame_config.twitch,
                },
            );
        }

        if self.state.shell.overlay_mode.shows_fps() {
            screens::components::shared::stats_overlay::push(
                &mut actors,
                self.backend_type,
                self.state.shell.last_fps,
                self.state.shell.last_vpf,
                self.stats_overlay_timing(),
            );
            if self.state.shell.overlay_mode.shows_stutter() {
                let now_seconds = Instant::now()
                    .duration_since(self.state.shell.start_time)
                    .as_secs_f32();
                let stutters = self.state.shell.stutter_samples.visible(now_seconds);
                screens::components::shared::stats_overlay::push_stutter(&mut actors, &stutters);
            }
        }

        if let Some(arena) = &self.arena {
            arena.draw(
                &mut actors,
                self.state.screens.current_screen,
                &self.state.screens.select_music_state,
            );
        }
        self.push_frame_stats_overlay(&mut actors);

        // Bottom-corner build watermark so videos / screenshots always
        // carry the running version. Default on; user-toggleable via
        // Options, with a separate Left/Right side preference.
        if policy.show_version_overlay {
            screens::components::shared::version_overlay::push(
                &mut actors,
                policy.version_overlay_side,
                policy.log_level,
                deadsync_version::current_static(),
                option_env!("DEADSYNC_BUILD_HASH"),
            );
        }

        // Gamepad connection overlay (always on top of screen, but below transitions)
        if let Some(message) = self.state.shell.interaction.shared_message() {
            let params = screens::components::shared::gamepad_overlay::Params {
                message: Arc::clone(message),
            };
            screens::components::shared::gamepad_overlay::push(&mut actors, params);
        }
        self.append_gameplay_offset_prompt_actors(&mut actors);

        match &self.state.shell.transition {
            TransitionState::FadingOut { target, elapsed, .. } => {
                if let Some(outro) = self.state.screens.gameplay_outro.as_ref() {
                    outro.push_actors(&mut actors, *elapsed);
                } else if let Some(exit) = self.state.screens.evaluation_departure.as_ref() {
                    (exit.push_overlay)(&mut actors, *elapsed);
                } else {
                    let (out_actors, _) =
                        self.get_out_transition_for_route(self.state.screens.current_screen, *target);
                    actors.extend(out_actors);
                }
            }
            TransitionState::FadingIn { .. } => {
                let (in_actors, _) =
                    self.get_in_transition_for_screen(self.state.screens.current_screen);
                actors.extend(in_actors);
            }
            _ => {}
        }

        if self.state.screens.current_screen == CurrentScreen::Menu {
            self.state.screens.menu_state.push_exit_overlay(
                &mut actors,
                &self.state.shell.transition,
                visual_policy,
            );
        }

        let now = Instant::now();
        self.push_request_toast_actors(&mut actors, now);
        self.append_screenshot_overlay_actors(&mut actors, now);

        (actors, CLEAR, gameplay_segments)
    }

    /// Joined sides for the chat and request overlays, read once per screen.
    fn overlay_sides(&mut self, screen: CurrentScreen) -> [bool; MAX_PLAYERS] {
        match self.twitch_chat_sides {
            Some((previous, sides)) if previous == screen => sides,
            _ => {
                let session = profile::get_session_snapshot();
                let sides = [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2]
                    .map(|side| session.side_joined(side));
                self.twitch_chat_sides = Some((screen, sides));
                sides
            }
        }
    }

    fn push_frame_stats_overlay(&mut self, actors: &mut Vec<Actor>) {
        use screens::components::shared::frame_stats_overlay;

        if !self.state.shell.frame_stats.enabled() {
            return;
        }

        // Target frame time for the graph reference lines: the monitor refresh period if
        // known, else the configured max-FPS cap. The controller falls back to its average.
        let refresh_ns = self.state.shell.last_present_stats.refresh_ns;
        let target_frame_us = frame_stats_target_us(
            refresh_ns,
            self.state
                .shell
                .background_frame_interval(self.state.screens.current_screen),
        );

        let in_gameplay = self.state.screens.current_screen == CurrentScreen::Gameplay;
        let display_clock = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_health())
            .unwrap_or_default();

        let audio = deadsync_audio_stream::get_output_timing_snapshot();
        let raw_callback_gap_ms =
            deadsync_audio_stream::timing_diag_last_callback_gap_ns() as f32 / 1_000_000.0;
        let fps = self.state.shell.last_fps;
        let Some(view) = self
            .state
            .shell
            .frame_stats
            .view(target_frame_us, raw_callback_gap_ms)
        else {
            return;
        };
        let summary = frame_stats_summary(
            view.metrics,
            FrameStatsSummaryContext {
                fps,
                display_error_seconds: display_clock.error_seconds,
                display_catching_up: display_clock.catching_up,
                in_gameplay,
                audio,
            },
        );
        let screen_w = deadlib_present::space::screen_width();
        let screen_h = deadlib_present::space::screen_height();
        // Always render the full overlay, including 2 players — the panel is narrow enough
        // (~half-screen) to sit in a corner or the bottom-center seam without covering either
        // notefield, so there's no need to drop to the stripped compact layout.
        frame_stats_overlay::push(
            actors,
            view.samples,
            summary,
            view.anchor,
            false,
            view.style,
            [screen_w, screen_h],
        );
    }

    #[inline(always)]
    fn record_stutter_diag_frame(
        &mut self,
        frame_host_nanos: u64,
        screen: CurrentScreen,
        frame_seconds: f32,
        pre_redraw_gap_us: u32,
        request_to_redraw_us: u32,
        redraw_request_reason: &'static str,
        maintenance_us: u32,
        input_us: u32,
        update_us: u32,
        compose_us: u32,
        upload_us: u32,
        draw_us: u32,
        draw_stats: renderer::DrawStats,
        display_error_seconds: f32,
        display_catching_up: bool,
    ) {
        if !stutter_diag_enabled() {
            return;
        }
        let expected_seconds = self.state.shell.expected_frame_seconds(screen);
        self.state.shell.stutter_diag.record_frame(
            frame_host_nanos,
            screen,
            frame_seconds,
            expected_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_error_seconds,
            display_catching_up,
        );
    }

    fn dump_stutter_diag_window(
        &self,
        now_host_nanos: u64,
        total_elapsed: f32,
        screen: CurrentScreen,
        stutter_severity: u8,
        audio_triggered: bool,
        display_triggered: bool,
    ) {
        let mut frames = Vec::with_capacity(STUTTER_DIAG_FRAME_CAPACITY);
        self.state
            .shell
            .stutter_diag
            .collect_recent(now_host_nanos, &mut frames);
        let mut audio_events = Vec::with_capacity(32);
        deadsync_audio_stream::collect_stutter_diag_events(
            now_host_nanos,
            STUTTER_DIAG_WINDOW_NS,
            &mut audio_events,
        );
        let mut display_events = Vec::with_capacity(32);
        if let Some(gameplay_state) = self.state.screens.gameplay_state.as_ref() {
            gameplay_state.collect_display_clock_stutter_diag_events(
                now_host_nanos,
                STUTTER_DIAG_WINDOW_NS,
                &mut display_events,
            );
        }
        for_each_stutter_diag_line(
            StutterDiagDumpContext {
                now_host_nanos,
                total_elapsed,
                screen,
                stutter_severity,
                audio_triggered,
                display_triggered,
            },
            &frames,
            &display_events,
            &audio_events,
            |line| trace!("{line}"),
        );
    }

    fn trace_stutter_diag_dump_if_needed(
        &mut self,
        now_host_nanos: u64,
        total_elapsed: f32,
        screen: CurrentScreen,
        frame_seconds: f32,
    ) {
        if !stutter_diag_enabled() {
            return;
        }
        if now_host_nanos == 0 {
            return;
        }
        let expected = self.state.shell.expected_frame_seconds(screen);
        let stutter_severity = stutter_severity(frame_seconds, expected);
        let audio_trigger_seq = deadsync_audio_stream::stutter_diag_trigger_seq();
        let display_trigger_seq = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_stutter_diag_trigger_seq())
            .unwrap_or(0);
        let Some((audio_triggered, display_triggered)) =
            self.state.shell.stutter_diag.take_dump_trigger(
                now_host_nanos,
                stutter_severity,
                audio_trigger_seq,
                display_trigger_seq,
            )
        else {
            return;
        };
        self.dump_stutter_diag_window(
            now_host_nanos,
            total_elapsed,
            screen,
            stutter_severity,
            audio_triggered,
            display_triggered,
        );
    }

    /* -------------------- keyboard: map -> route -------------------- */

    #[inline(always)]
    fn handle_theme_input_result(
        &mut self,
        event_loop: &ActiveEventLoop,
        result: ThemeInputResult,
        label: &str,
    ) -> bool {
        let has_effect = !matches!(result.effect, ThemeEffect::None);
        if has_effect && let Err(e) = self.handle_action(result.effect, event_loop) {
            deadlib_log::error!("Failed to handle {label} raw key action: {e}");
        }
        result.consumed || has_effect
    }

    /// Typed text, the key that typed it where the platform says, and whether
    /// it is the key repeating: the Content Browser types only with keys that
    /// are not a player's buttons.
    #[inline(always)]
    fn handle_key_text(
        &mut self,
        event_loop: &ActiveEventLoop,
        text: &str,
        typed_by: Option<deadlib_platform::input::KeyCode>,
        repeat: bool,
    ) {
        let action = match raw_key_text_route(self.state.screens.current_screen) {
            RawKeyTextRoute::ManageLocalProfiles => screens::manage_local_profiles::handle_text(
                &mut self.state.screens.manage_local_profiles_state,
                text,
            ),
            RawKeyTextRoute::ContentBrowser => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                content_browser::handle_text(
                    &mut self.state.screens.content_browser_state,
                    text,
                    typed_by,
                    repeat,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Content Browser text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::Options => {
                let ctrl_held = self.state.shell.interaction.controls().ctrl();
                debug_assert!(self.theme_effect_scratch.is_empty());
                screens::options::handle_raw_key_event(
                    &mut self.state.screens.options_state,
                    None,
                    Some(text),
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Options text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::SelectMusic => {
                let controls = self.state.shell.interaction.controls();
                let (ctrl, shift, alt, logo) = (
                    controls.ctrl(),
                    controls.shift(),
                    controls.alt(),
                    controls.logo(),
                );
                debug_assert!(self.theme_effect_scratch.is_empty());
                screens::select_music::handle_raw_key_event_with_modifiers(
                    &mut self.state.screens.select_music_state,
                    None,
                    Some(text),
                    ctrl,
                    shift,
                    alt,
                    logo,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Select Music text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::PlayerOptions => {
                let ctrl_held = self.state.shell.interaction.controls().ctrl();
                let Some(po_state) = self.state.screens.player_options_state.as_mut() else {
                    return;
                };
                debug_assert!(self.theme_effect_scratch.is_empty());
                po_state.handle_raw_key(
                    None,
                    Some(text),
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Player Options text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::Ignore => ThemeEffect::None,
        };
        if matches!(action, ThemeEffect::None) {
            return;
        }
        if let Err(e) = self.handle_action(action, event_loop) {
            deadlib_log::error!("Failed to handle text input action: {e}");
        }
    }

    #[inline(always)]
    fn handle_raw_key_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        raw_key: RawKeyboardEvent,
    ) -> bool {
        use deadlib_platform::input::KeyCode;

        self.state
            .shell
            .interaction
            .controls_mut()
            .update_modifier(raw_key.code, raw_key.pressed);

        let ctrl_held = self.state.shell.interaction.controls().ctrl();
        let shift_held = self.state.shell.interaction.controls().shift();
        let alt_held = self.state.shell.interaction.controls().alt();
        let logo_held = self.state.shell.interaction.controls().logo();

        if raw_key_alt_f4_quit(raw_key.pressed, raw_key.code, alt_held) {
            info!("Alt+F4 quit shortcut pressed. Shutting down.");
            event_loop.exit();
            return true;
        }

        match raw_key_screen_route(self.state.screens.current_screen) {
            RawKeyScreenRoute::Sandbox => {
                let action = screens::sandbox::handle_raw_key_event(
                    &mut self.state.screens.sandbox_state,
                    &raw_key,
                );
                if !matches!(action, ThemeEffect::None) {
                    if let Err(e) = self.handle_action(action, event_loop) {
                        deadlib_log::error!("Failed to handle Sandbox raw key action: {e}");
                    }
                    return true;
                }
            }
            RawKeyScreenRoute::Menu => {
                self.sync_main_menu_runtime_view();
                let action = self.state.screens.menu_state.handle_raw_key(&raw_key);
                if self.handle_theme_input_result(event_loop, action, "Menu") {
                    return true;
                }
            }
            RawKeyScreenRoute::Mappings => {
                let action = screens::mappings::handle_raw_key_event(
                    &mut self.state.screens.mappings_state,
                    &raw_key,
                );
                if !matches!(action, ThemeEffect::None)
                    && let Err(e) = self.handle_action(action, event_loop)
                {
                    deadlib_log::error!("Failed to handle Mappings raw key action: {e}");
                }
                // On the Mappings screen, arrows/Enter/Escape are handled entirely
                // via raw keycodes; do not route through the virtual keymap.
                return true;
            }
            RawKeyScreenRoute::ManageLocalProfiles => {
                let result = screens::manage_local_profiles::handle_raw_key_event(
                    &mut self.state.screens.manage_local_profiles_state,
                    &raw_key,
                );
                if self.handle_theme_input_result(event_loop, result, "ManageLocalProfiles") {
                    return true;
                }
            }
            RawKeyScreenRoute::OverscanAdjustment => {
                // The overscan screen owns the W/A/S/D/I/J/K/L adjustment keys so they
                // do not also fire as virtual P1 pad directions. Other keys (arrows,
                // Enter, Escape) fall through to the virtual keymap for menu/pad nav.
                if screens::overscan_adjustment::handle_raw_key_event(
                    &mut self.state.screens.overscan_adjustment_state,
                    &raw_key,
                ) {
                    return true;
                }
            }
            RawKeyScreenRoute::Input => {
                let action = screens::input::handle_raw_key_event(
                    &mut self.state.screens.input_state,
                    &raw_key,
                );
                if !matches!(action, ThemeEffect::None) {
                    if let Err(e) = self.handle_action(action, event_loop) {
                        deadlib_log::error!("Failed to handle Input raw key action: {e}");
                    }
                    return true;
                }
            }
            RawKeyScreenRoute::ContentBrowser => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = content_browser::handle_raw_key_event(
                    &mut self.state.screens.content_browser_state,
                    &raw_key,
                    &mut self.theme_effect_scratch,
                );
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Content Browser raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::ConfigurePads => {
                // `0` tares the focused threshold(s) to the live reading.
                if screens::pad_config::handle_raw_key_event_with_modifiers(
                    &mut self.state.screens.pad_config_state,
                    &raw_key,
                    shift_held,
                ) {
                    return true;
                }
            }
            RawKeyScreenRoute::Options => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = screens::options::handle_raw_key_event(
                    &mut self.state.screens.options_state,
                    Some(&raw_key),
                    None,
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Options raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::SelectMusic => {
                // Route screen-specific raw key handling (e.g., F7 fetch) to the screen
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = screens::select_music::handle_raw_key_event_with_modifiers(
                    &mut self.state.screens.select_music_state,
                    Some(&raw_key),
                    None,
                    ctrl_held,
                    shift_held,
                    alt_held,
                    logo_held,
                    &mut self.theme_effect_scratch,
                );
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Select Music raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::PlayerOptions => {
                // Let the setting-search overlay consume its keys first: Ctrl+F to
                // open, then Backspace/Enter/Escape/arrows/Tab while open.
                if let Some(po_state) = self.state.screens.player_options_state.as_mut() {
                    debug_assert!(self.theme_effect_scratch.is_empty());
                    let consumed = po_state.handle_raw_key(
                        Some(&raw_key),
                        None,
                        ctrl_held,
                        &mut self.theme_effect_scratch,
                    );
                    let has_effect = !self.theme_effect_scratch.is_empty();
                    if let Err(e) = self.drain_theme_effects(event_loop) {
                        deadlib_log::error!("Failed to handle Player Options search key: {e}");
                    }
                    if consumed || has_effect {
                        return true;
                    }
                }
                let returns_to_select_music = self
                    .state
                    .screens
                    .player_options_state
                    .as_ref()
                    .is_some_and(|state| {
                        state.selection().return_screen
                            == CurrentScreen::SelectMusic
                    });
                if returns_to_select_music {
                    debug_assert!(self.theme_effect_scratch.is_empty());
                    let consumed = screens::select_music::handle_player_options_mute_hotkey(
                        &mut self.state.screens.select_music_state,
                        &raw_key,
                        &mut self.theme_effect_scratch,
                    );
                    let has_effect = !self.theme_effect_scratch.is_empty();
                    if let Err(e) = self.drain_theme_effects(event_loop) {
                        deadlib_log::error!("Failed to handle Player Options mute action: {e}");
                    }
                    if consumed || has_effect {
                        return true;
                    }
                }
            }
            RawKeyScreenRoute::Practice => {
                if practice_reload_shortcut(
                    raw_key.pressed,
                    raw_key.repeat,
                    raw_key.code,
                    ctrl_held,
                    shift_held,
                    self.input_route_policy(CurrentScreen::Practice)
                        .keyboard_features,
                ) {
                    self.try_practice_reload(event_loop, "Ctrl+Shift+R");
                    return true;
                }
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = if let Some(state) = self.state.screens.practice_state.as_mut() {
                    crate::gameplay_runtime::handle_practice_raw_key(
                        state,
                        &raw_key,
                        &mut self.audio,
                        &self.gameplay_sfx,
                        &mut self.music_clock,
                        &mut self.theme_effect_scratch,
                    )
                } else {
                    false
                };
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Practice raw key action: {e}");
                }
                if consumed {
                    return true;
                }
            }
            RawKeyScreenRoute::Evaluation => {
                if self.state.screens.evaluation_departure.is_some() {
                    return true;
                }
                ActiveTheme::handle_evaluation_raw_key(
                    &mut self.state.screens.evaluation_state,
                    &raw_key,
                );
                let shortcut = evaluation_raw_key_shortcut(
                    raw_key.pressed,
                    raw_key.repeat,
                    raw_key.code,
                    ctrl_held,
                    shift_held,
                    self.input_route_policy(CurrentScreen::Evaluation)
                        .keyboard_features,
                    self.state.session.course_run.is_some(),
                    self.evaluation_submission_retry_available(),
                    !self.state.screens.course_evaluation.pages.is_empty(),
                );
                match shortcut {
                    Some(EvaluationRawKeyShortcut::GameplayRestart) => {
                        self.try_gameplay_restart(event_loop, "Ctrl+R");
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::GameplayReload) => {
                        self.try_gameplay_reload(event_loop, "Ctrl+Shift+R");
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::PracticeFromEvaluation) => {
                        if self.try_practice_from_eval(event_loop, "Ctrl+P") {
                            return true;
                        }
                    }
                    Some(EvaluationRawKeyShortcut::RetrySubmissions) => {
                        self.retry_evaluation_submissions();
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::StepCourseEvalPage(delta)) => {
                        self.step_course_eval_page(delta);
                        return true;
                    }
                    None => {}
                }
            }
            RawKeyScreenRoute::None => {}
        }
        let queued_input_plan = queued_input_flush_plan(
            self.state.screens.current_screen,
            &self.state.shell.transition,
        );

        let app_raw_shortcut = app_raw_key_shortcut(
            raw_key.pressed,
            raw_key.repeat,
            raw_key.code,
            ctrl_held,
            shift_held,
            alt_held,
            self.state.shell.frame_stats.enabled(),
        );
        if raw_key.pressed && raw_key.code == KeyCode::F3 {
            if matches!(
                app_raw_shortcut,
                Some(AppRawKeyShortcut::FrameStatsCycleAnchor)
            ) {
                // Ctrl+Shift+F3: move the frame-stats overlay to the next corner (runtime only).
                if !raw_key.repeat && self.state.shell.frame_stats.enabled() {
                    let num_players = self
                        .state
                        .screens
                        .gameplay_state
                        .as_ref()
                        .map(|state| state.num_players())
                        .unwrap_or(1);
                    let two_player = frame_stats_two_player(
                        deadsync_profile::compat::get_session_play_style(),
                        num_players,
                    );
                    let anchor = self.state.shell.frame_stats.cycle_anchor(two_player);
                    config::runtime_update::update_frame_stats_overlay_anchor(anchor.to_key());
                    debug!("Frame stats overlay corner {anchor:?}");
                }
            } else if matches!(
                app_raw_shortcut,
                Some(AppRawKeyShortcut::FrameStatsToggleStyle)
            ) {
                // Ctrl+Alt+F3: switch the overlay presentation (detailed ↔ minimal).
                if !raw_key.repeat && self.state.shell.frame_stats.enabled() {
                    let style = self.state.shell.frame_stats.toggle_style();
                    config::runtime_update::update_frame_stats_overlay_style(style.label());
                    debug!("Frame stats overlay style {}", style.label());
                }
            } else if matches!(app_raw_shortcut, Some(AppRawKeyShortcut::FrameStatsToggle)) {
                if !raw_key.repeat {
                    let on = self.state.shell.frame_stats.toggle();
                    // Only auto-place when the user hasn't positioned it themselves; otherwise
                    // restore the remembered corner (persisted across toggles and restarts).
                    if on {
                        self.state.shell.frame_stats.use_default_anchor();
                    }
                    debug!("Frame stats overlay {}", if on { "ON" } else { "OFF" });
                }
            } else if matches!(app_raw_shortcut, Some(AppRawKeyShortcut::CycleOverlayMode)) {
                let mode = self.state.shell.cycle_overlay_mode();
                debug!("Overlay {}", self.state.shell.overlay_mode.label());
                config::runtime_update::update_show_stats_mode(mode);
                options::sync_show_stats_mode(&mut self.state.screens.options_state, mode);
            }
        }
        if matches!(
            app_raw_shortcut,
            Some(AppRawKeyShortcut::ToggleTranslatedTitles)
        ) {
            let new_value = !config::runtime::get().translated_titles;
            config::runtime_update::update_translated_titles(new_value);
            options::sync_translated_titles(&mut self.state.screens.options_state, new_value);
            self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
        }
        // Screen-specific Escape handling resides in per-screen raw handlers now

        if queued_input_plan.is_none() {
            self.input.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
            return true;
        }
        false
    }

    #[inline(always)]
    fn handle_live_key_event(&mut self, event_loop: &ActiveEventLoop, raw_key: RawKeyboardEvent) {
        let gameplay_screen = self.state.screens.current_screen == CurrentScreen::Gameplay;
        let handled_started = self
            .state
            .shell
            .gameplay_input_trace
            .handler_started(gameplay_screen);

        let key = self.input.key_event(raw_key);
        let controls = self.state.shell.interaction.controls_mut();
        if key.system_mask & VirtualAction::system_fast_forward.bit() != 0 {
            controls.set_fast_forward(raw_key.pressed);
        }
        if key.system_mask & VirtualAction::system_slow_down.bit() != 0 {
            controls.set_slow_down(raw_key.pressed);
        }
        let start_screen = self.state.screens.current_screen;
        if !self.handle_raw_key_event(event_loop, raw_key)
            && start_screen == self.state.screens.current_screen
        {
            if gameplay_screen {
                let start_screen = self.state.screens.current_screen;
                if let Some(gameplay_ev) = gameplay_raw_key_event(&raw_key)
                    && let Err(e) = self.route_gameplay_event(event_loop, gameplay_ev)
                {
                    deadlib_log::error!("Failed to handle gameplay raw key: {e}");
                    event_loop.exit();
                    return;
                }
                if !gameplay_dispatch_continues(
                    start_screen,
                    self.state.screens.current_screen,
                    &self.state.shell.transition,
                ) {
                    return;
                }
            }

            let Some(plan) = queued_input_flush_plan(start_screen, &self.state.shell.transition)
            else {
                return;
            };
            let mut batch = QueuedInputBatchState::new();
            let events = self.input.map_key(key, Instant::now);
            if let Err(e) = self.dispatch_input_batch(event_loop, plan, &mut batch, events) {
                deadlib_log::error!("Failed to handle input: {e}");
                event_loop.exit();
                return;
            }
        }

        if let Some(handled_started) = handled_started {
            self.state.shell.gameplay_input_trace.note_key_handler(
                gameplay_screen,
                raw_key.repeat,
                elapsed_us_since(handled_started),
            );
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[inline(always)]
    fn handle_unix_window_keyboard(
        &mut self,
        event_loop: &ActiveEventLoop,
        key_event: &deadlib_window::event::KeyEvent<'_>,
    ) {
        if !self.accepts_live_input() {
            return;
        }
        if let Some(raw_key) =
            crate::input::window_keyboard_event(key_event, Instant::now(), host_time::now_nanos())
            && self.keyboard_handover.window_key(&raw_key)
        {
            self.handle_live_key_event(event_loop, raw_key);
        }
    }

    /* -------------------- pad event routing -------------------- */

    #[inline(always)]
    fn handle_pad_event(&mut self, event_loop: &ActiveEventLoop, ev: PadEvent) {
        // Press-feedback gif: on any SMX panel press/release outside gameplay, play
        // the pack's `press` animation on that panel's low-priority layer. Gated on
        // smx_panel_lights; gated on non-gameplay so the judgement/sustain layers
        // (which are higher priority) own gameplay fully.
        let current_screen = self.state.screens.current_screen;
        if current_screen != CurrentScreen::Gameplay {
            let input_policy = self.input_route_policy(current_screen);
            if let Some(plan) = smx_panel_press_feedback_plan(
                input_policy.smx_input,
                input_policy.smx_panel_lights,
                current_screen,
                &self.smx_blackout_synced,
                &ev,
            ) {
                self.smx_panels
                    .on_raw_panel(plan.pad_slot, plan.panel, plan.pressed);
            }
        }

        let Some(plan) = queued_input_flush_plan(current_screen, &self.state.shell.transition)
        else {
            self.input.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
            return;
        };
        let mut batch = QueuedInputBatchState::new();
        let events = self.input.map_pad(&ev, Instant::now);
        if let Err(e) = self.dispatch_input_batch(event_loop, plan, &mut batch, events) {
            error!("Failed to handle pad input: {e}");
            event_loop.exit();
        }
    }

    // legacy virtual-action dispatcher removed; screens own their input

    #[cfg(any())]
    #[inline(always)]
    fn poll_gamepad_and_dispatch(&mut self, _event_loop: &ActiveEventLoop) {}

    fn handle_audio_and_profile_on_fade(
        &mut self,
        prev: CurrentScreen,
        target: CurrentScreen,
    ) -> Vec<Command> {
        let config = config::runtime::get();
        let from_player_options = prev == CurrentScreen::PlayerOptions;
        let player_options = if from_player_options {
            let session = profile::get_session_snapshot();
            self.state
                .screens
                .player_options_state
                .as_ref()
                .map(|state| {
                    let selection = state.selection();
                    (selection.scroll_speeds, selection.preferred, selection.music_rate)
                })
                .or_else(|| {
                    self.state.pending_stage.as_ref().map(|start| {
                        (
                            start.options.scroll_speeds,
                            start.chart_difficulty_index,
                            start.options.music_rate,
                        )
                    })
                })
                .map(|(scroll_speed, chart_difficulty_index, music_rate)| PlayerOptionsTransition {
                    scroll_speed,
                    chart_difficulty_index,
                    music_rate,
                    play_style: session.play_style,
                    player_side: session.player_side,
                })
        } else {
            None
        };
        let submitted_music_rate = player_options.as_ref().map(|options| options.music_rate);
        let entry_music = (target == CurrentScreen::Evaluation).then(|| {
            use deadsync_theme::TransitionMusic;
            if prev == target {
                TransitionMusic::Keep
            } else {
                self.state.screens.stage_presentation.evaluation_audio().music_loop.map_or(
                    TransitionMusic::Stop,
                    |asset| TransitionMusic::Play {
                        path: deadsync_assets::resolve_asset_path(asset),
                        looping: true,
                    },
                )
            }
        });
        let transitions = self.state.screens.transitions;
        let plan = transition_effect_plan(
            TransitionEffectContext {
                previous: prev,
                target,
                entry_music,
                player_options,
                select_music_preferred_difficulty: (prev == CurrentScreen::SelectMusic)
                    .then_some(self.state.screens.select_music_state.preferred_difficulty_index),
            },
            |from, to| (transitions.music)(from, to, deadsync_theme::TransitionKind::Global, &config),
            transitions.stop_screen_sfx_on_exit,
        );
        // Lua Sound actors and their detached overlapping voices belong to the
        // outgoing gameplay screen, including an authored gameplay reload.
        if plan.stop_screen_sfx {
            self.audio.stop_screen_sfx();
            self.ui_sfx.screen.clear();
        }
        if plan.clear_play_background
            && let Some(backend) = self.backend.as_mut()
        {
            self.dynamic_media
                .set_background(&mut self.asset_manager, backend, None, 0.0, false);
        }
        if from_player_options {
            for command in &plan.commands {
                if let Command::UpdateScrollSpeed { side, setting } = command {
                    debug!("Saved scroll speed ({side:?}): {setting}");
                }
            }
            if let Some(rate) = submitted_music_rate {
                debug!("Session music rate set to {rate:.2}x");
            }
        }
        if let Some(preferred) = plan.preferred_difficulty_index {
            self.state.session.preferred_difficulty_index = preferred;
            if from_player_options {
                debug!("Updated preferred difficulty index to {preferred} from PlayerOptions");
            }
        }
        plan.commands
    }

    /// Begin a new play session: start the session timer, clear per-session state,
    /// and drop the SMX managed-config resolve signatures so each connected pad's
    /// default is reasserted for the new session. (A manual Apply from a prior
    /// session writes the pad + marker but not the resolve signature, so without
    /// the reset the override would persist into the next session — unlike a full
    /// app restart, which always resolves fresh.) No-op if a session is active.
    fn begin_play_session(&mut self) {
        if !self.state.session.begin_play_session(Instant::now()) {
            return;
        }
        let coin = config::runtime::get().coin;
        if matches!(coin.mode, config::coin::CoinMode::Home) {
            let _ = self.state.coin.begin_play(coin);
        }
        self.pad_config_sync.reset_signatures();
        debug!("Session timer started.");
    }

    fn sync_profile_load_state(
        &mut self,
        profiles: &[profile_data::Profile; profile_data::PLAYER_SLOTS],
    ) {
        self.state.session.combo_carry = profile::combo_carry_for_profiles(profiles);
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let active_side = session.player_side;
        let active_ix = profile_data::player_side_index(active_side);
        self.state.session.preferred_difficulty_index =
            profile::preferred_difficulty_for_profile(&profiles[active_ix], play_style);

        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                profile_data::PlayerSide::P1,
                profiles[0].avatar_path.clone(),
            );
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                profile_data::PlayerSide::P2,
                profiles[1].avatar_path.clone(),
            );
        }
    }

    fn prepare_screen_state(&mut self, prev: CurrentScreen, target: CurrentScreen) {
        // A preview's audio stops with the screen; its download stops here,
        // and so does a pack sync measure that is still running. So does a
        // rip still looking for songs -- every counted request it would go on
        // to make is for a stage nobody is watching. A kept rip carries on.
        if prev == CurrentScreen::ContentBrowser && target != CurrentScreen::ContentBrowser {
            deadsync_online::smo_songs::runtime_preview_stop();
            deadsync_online::rip_packs::runtime_stop_search();
            self.sync_analysis
                .cancel(SyncOwner::ContentBrowserPack);
        }
        if prev == CurrentScreen::SelectColor {
            let idx = self.state.screens.select_color().active_color_index;
            self.sync_screen_color_index(idx);
        } else if prev == CurrentScreen::Options {
            let idx = self.state.screens.options_state.active_color_index;
            self.sync_screen_color_index(idx);
        }

        if target == CurrentScreen::Menu {
            self.state.session.reset_for_menu(profile::combo_carry());
            self.state.screens.course_evaluation.reset();
            self.state.screens.menu_state.reset();
        } else if target == CurrentScreen::Init {
            let active_color_index = self.state.screens.menu_state.color_index();
            self.state.screens.startup_screen.reset_intro(active_color_index);
            if matches!(prev, CurrentScreen::Menu | CurrentScreen::GameOver)
                && let Some(intro) = self.state.screens.attract.as_mut()
            {
                let (song_limit, course_limit) = intro.timeline.record_limits();
                intro.timeline.start_idle(
                    deadsync_profile_gameplay::cabinet_records::recent_records(song_limit, course_limit),
                );
            }
        } else if target == CurrentScreen::Options {
            self.reset_options_state_for_entry(prev);
        } else if target == CurrentScreen::ContentBrowser {
            content_browser::on_enter(&mut self.state.screens.content_browser_state);
            // Ready by the first preview: a Lua skin can take a moment to
            // compile, and the window should not open on bare squares.
            self.browser_skin
                .want(browser_skin::preview_noteskin_name());
            self.state.screens.content_browser_state.active_color_index =
                self.state.screens.menu_state.color_index();
        } else if target == CurrentScreen::Credits {
            self.state.screens.credits_state = credits::init();
            self.state.screens.credits_state.active_color_index =
                self.state.screens.options_state.active_color_index;
        } else if target == CurrentScreen::ConfigurePads {
            deadsync_reflex::refresh();
            screens::pad_config::set_fsr_enabled(
                &mut self.state.screens.pad_config_state,
                config::runtime::get().use_fsrs || deadsync_reflex::connected(),
            );
        } else if target == CurrentScreen::ManageLocalProfiles {
            let color_index = self.state.screens.options_state.active_color_index;
            self.state.screens.manage_local_profiles_state =
                manage_local_profiles::init(crate::local_profiles::view());
            self.state
                .screens
                .manage_local_profiles_state
                .active_color_index = color_index;
        } else if target == CurrentScreen::Mappings {
            let color_index = self.state.screens.options_state.active_color_index;
            self.state.screens.mappings_state = mappings::init(crate::mappings::runtime_view());
            self.state.screens.mappings_state.active_color_index = color_index;
        } else if target == CurrentScreen::Input {
            let config = config::runtime::get();
            screens::input::on_enter(
                &mut self.state.screens.input_state,
                config.three_key_navigation && config.only_dedicated_menu_buttons,
            );
        } else if target == CurrentScreen::TestLights {
            let color_index = self.state.screens.options_state.active_color_index;
            self.state.screens.test_lights_state = test_lights::init();
            self.state.screens.test_lights_state.active_color_index = color_index;
            test_lights::on_enter(&mut self.state.screens.test_lights_state);
            self.lights.set_test_auto_cycle();
        } else if target == CurrentScreen::OverscanAdjustment {
            let color_index = self.state.screens.options_state.active_color_index;
            self.state.screens.overscan_adjustment_state = overscan_adjustment::init();
            self.state
                .screens
                .overscan_adjustment_state
                .active_color_index = color_index;
            overscan_adjustment::on_enter(
                &mut self.state.screens.overscan_adjustment_state,
                screen_nav::overscan_view(),
            );
        } else if target == CurrentScreen::SmxAssignPads {
            let color_index = self.state.screens.options_state.active_color_index;
            self.state.screens.smx_assign_state = screens::smx_assign::init();
            self.state.screens.smx_assign_state.active_color_index = color_index;
            screens::smx_assign::on_enter(
                &mut self.state.screens.smx_assign_state,
                &crate::smx_config::smx_assignment_view(),
                prev,
            );
        } else if target == CurrentScreen::SelectProfile {
            let color_index =
                ActiveTheme::profile_picker_color_index(&self.state.screens.select_profile_state);
            let view = crate::local_profiles::picker_view();
            let context = crate::screen_flow::profile_picker_context(
                prev,
                color_index,
                self.state.session.menu_start_side,
                || {
                    let session = profile::get_session_snapshot();
                    [
                        session.side_joined(profile_data::PlayerSide::P1),
                        session.side_joined(profile_data::PlayerSide::P2),
                    ]
                },
            );
            self.state.screens.select_profile_state = ActiveTheme::init_profile_picker(view, context);
        } else if target == CurrentScreen::SelectStyle {
            if let Some(selection) = self.state.screens.selection_presentation.as_mut() {
                selection.enter_play_selection();
            }
            let current_color_index = self.state.screens.select_style_state.active_color_index;
            self.state.screens.select_style_state =
                select_style::init(crate::select_flow::runtime_view());
            self.state.screens.select_style_state.active_color_index = current_color_index;
        } else if target == CurrentScreen::SelectPlayMode {
            if let Some(selection) = self.state.screens.selection_presentation.as_mut() {
                selection.enter_play_selection();
            }
            let current_color_index = match prev {
                CurrentScreen::SelectStyle => {
                    self.state.screens.select_style_state.active_color_index
                }
                CurrentScreen::SelectProfile => {
                    ActiveTheme::profile_picker_color_index(&self.state.screens.select_profile_state)
                }
                CurrentScreen::Menu => self.state.screens.menu_state.color_index(),
                _ => self.state.screens.select_play_mode_state.active_color_index,
            };
            self.state.screens.select_play_mode_state =
                select_mode::init(crate::select_flow::runtime_view());
            self.state.screens.select_play_mode_state.active_color_index = current_color_index;
            select_mode::on_enter(&mut self.state.screens.select_play_mode_state);
            if let Some(menu) = self.state.screens.selection_presentation.as_ref()
                .and_then(|selection| selection.play_mode_menu())
            {
                select_mode::set_menu(
                    &mut self.state.screens.select_play_mode_state,
                    menu,
                    self.state.session.preferred_difficulty_index,
                );
            }
        } else if target == CurrentScreen::ProfileLoad {
            let current_color_index = match prev {
                CurrentScreen::SelectPlayMode => {
                    self.state.screens.select_play_mode_state.active_color_index
                }
                CurrentScreen::SelectStyle => {
                    self.state.screens.select_style_state.active_color_index
                }
                CurrentScreen::SelectProfile => {
                    ActiveTheme::profile_picker_color_index(&self.state.screens.select_profile_state)
                }
                CurrentScreen::Menu => self.state.screens.menu_state.color_index(),
                _ => self.state.screens.profile_load_state.active_color_index,
            };
            self.state.screens.profile_load_state = profile_load::init();
            self.state.screens.profile_load_state.active_color_index = current_color_index;
            let profiles =
                profile_data::app_runtime::load_default_profiles_for_joined_sides_with_defaults(
                    crate::local_profiles::configured_default_profiles(),
                );
            let profiles = if let Some(index) = self.state.session.pending_difficulty_index.take() {
                let session = profile::get_session_snapshot();
                for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
                    if session.side_joined(side) {
                        profile::update_preferred_difficulty_for_side(side, session.play_style, index);
                    }
                }
                std::array::from_fn(|side| profile::get_for_side(profile_data::player_side_for_index(side)))
            } else {
                profiles
            };
            self.sync_profile_load_state(&profiles);
            let play_mode = profile::get_session_play_mode();
            let select_music =
                self.coin_select_music_init_view(crate::select_music::init_view(&self.dirs));
            self.profile_load.start(play_mode, select_music);
        } else if target == CurrentScreen::PlayerOptions {
            if prev == CurrentScreen::SelectCourse {
                if !self.start_course_run_from_selected(StageLaunchTarget::PlayerOptions) {
                    self.state.screens.player_options_state = None;
                    return;
                }
                let color_index = self.state.screens.select_course_state.active_color_index;
                if !self.prepare_course_stage(color_index, true) {
                    self.state.screens.player_options_state = None;
                    warn!("Unable to prepare PlayerOptions for the selected course.");
                }
            } else {
                let selection = (prev == CurrentScreen::SelectMusic)
                    .then(|| self.take_ready_song_selection(StageLaunchTarget::PlayerOptions))
                    .flatten()
                    .or_else(|| {
                        select_music::selected_song_choice(&self.state.screens.select_music_state)
                    })
                    .expect("cannot open player options without a selected song");
                let (chart_steps_index, preferred_difficulty_index) = selection.resolved_chart_slots(
                    gameplay_play_style_from_profile(profile::get_session_play_style()),
                );

                let color_index = self.state.screens.select_music_state.active_color_index;
                let return_screen = if prev == CurrentScreen::Practice {
                    CurrentScreen::Practice
                } else {
                    CurrentScreen::SelectMusic
                };
                self.state.screens.player_options_state =
                    Some(crate::player_options::PlayerOptionsState::new(
                        PlayerOptionsEntry {
                            song: selection.song,
                            steps: chart_steps_index,
                            preferred: preferred_difficulty_index,
                            color_index,
                            return_screen,
                            fixed_stepchart_label: None,
                            noteskin_catalog: noteskin_catalog_view(&self.dirs),
                            smx_gif_catalog: crate::smx_config::smx_gif_catalog_view(),
                            heart_rate_devices: crate::heart_rate::devices_view(),
                            view: crate::player_options::init_view(),
                            scroll_speeds: None,
                        },
                        self.state.screens.player_options_layout.as_ref(),
                    ));
            }
        } else if target == CurrentScreen::Gameplay && prev == CurrentScreen::Gameplay {
            if self.state.session.course_run.is_some() && self.pending_song_lua_reload.is_none() {
                let color_index = self.state.screens.gameplay_state.as_ref().map_or(
                    self.state.screens.select_course_state.active_color_index,
                    |gs| gs.gameplay.active_color_index(),
                );
                if !self.prepare_course_stage(color_index, false) {
                    self.state.pending_stage = None;
                    warn!("Unable to prepare gameplay for the next course stage.");
                }
            }
        } else if matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && (prev == CurrentScreen::SelectMusic
                || (target == CurrentScreen::Gameplay && prev == CurrentScreen::SelectCourse))
            && self.state.screens.player_options_state.is_none()
            && self.state.pending_stage.is_none()
        {
            if prev == CurrentScreen::SelectCourse {
                if !self.start_course_run_from_selected(StageLaunchTarget::Gameplay) {
                    warn!("Unable to start gameplay: selected course has no playable stages.");
                    return;
                }
                let color_index = self.state.screens.select_course_state.active_color_index;
                if !self.prepare_course_stage(color_index, false) {
                    warn!("Unable to prepare gameplay for the selected course stage.");
                }
            } else {
                let selection = self
                    .take_ready_song_selection(StageLaunchTarget::Gameplay)
                    .or_else(|| {
                        select_music::selected_song_choice(&self.state.screens.select_music_state)
                    })
                    .expect("cannot start Gameplay or Practice without a selected song");
                self.state.pending_stage = Some(self.stage_start_for_song_selection(selection));
            }
        }
        if target == CurrentScreen::PlayerOptions
            && let Some(state) = self.state.screens.player_options_state.as_mut()
        {
            state.prepare(&self.asset_manager);
        }
    }

    fn sync_screen_color_index(&mut self, idx: i32) {
        self.state.screens.menu_state.set_color_index(idx);
        ActiveTheme::set_profile_picker_color_index(&mut self.state.screens.select_profile_state, idx);
        self.state.screens.select_style_state.active_color_index = idx;
        self.state.screens.select_play_mode_state.active_color_index = idx;
        self.state.screens.profile_load_state.active_color_index = idx;
        self.state.screens.select_music_state.active_color_index = idx;
        self.state.screens.select_course_state.active_color_index = idx;
        self.state.screens.options_state.active_color_index = idx;
        self.state.screens.credits_state.active_color_index = idx;
        self.state
            .screens
            .manage_local_profiles_state
            .active_color_index = idx;
        self.state.screens.input_state.active_color_index = idx;
        self.state.screens.pad_config_state.active_color_index = idx;
        self.state.screens.test_lights_state.active_color_index = idx;
        self.state
            .screens
            .evaluation_summary_state
            .active_color_index = idx;
        self.state.screens.initials_state.active_color_index = idx;
        self.state.screens.gameover_state.active_color_index = idx;
        if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
            gs.set_color_indices(idx, idx);
        }
    }

    fn handle_screen_entry_on_fade(
        &mut self,
        prev: CurrentScreen,
        target: CurrentScreen,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        if target == CurrentScreen::PlayerOptions
            && self.state.screens.player_options_state.is_some()
        {
            self.ui_sfx.play_cue(&mut self.audio, UiCue::OpenPlayerOptions);
        }
        if matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice) {
            // The shared SRPG background is hidden for the whole stage. Clear
            // its key once on entry instead of taking its global mutex every
            // gameplay frame.
            screens::components::shared::visual_style_bg::set_srpg_background_key(None);
        }
        if matches!(prev, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && !matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && target != CurrentScreen::Evaluation
            && let Some(backend) = self.backend.as_mut()
        {
            self.dynamic_media
                .clear_gameplay_backgrounds(&mut self.asset_manager, backend);
        }
        if prev == CurrentScreen::Gameplay
            && !matches!(
                target,
                CurrentScreen::Gameplay | CurrentScreen::Evaluation | CurrentScreen::Practice
            )
            && self
                .state
                .screens
                .gameplay_state
                .as_ref()
                .is_some_and(|gameplay| gameplay.should_finalize_stage_result())
            && let Some(mut gameplay) = self.state.screens.gameplay_state.take()
        {
            crate::gameplay_runtime::exit(&mut gameplay, &mut self.state.screens.gameplay_telemetry);
            self.update_combo_carry_from_gameplay(&gameplay);
            self.finalize_gameplay_scores(&gameplay);
            let stage = Self::gameplay_stage_result(&gameplay.stage);
            let failed =
                stage_stats::all_players_failed(&stage, gameplay.setup.session.joined_sides);
            if self
                .record_stage_result(stage, failed, &config::runtime::get(), true)
                .is_some()
            {
                self.state.screens.course_evaluation.stages.clear();
            }
        }
        if target == CurrentScreen::Practice {
            self.audio.stop_music();
            if let Some((start, options_screen)) = self.take_stage_start() {
                // Preserve the editor cursor/selection across a returning
                // PlayerOptions->Practice trip and across an in-place Practice
                // chart reload (Ctrl+Shift+R re-enters Practice from Practice).
                let edit_snapshot = ((prev == CurrentScreen::PlayerOptions
                    && start.return_screen == CurrentScreen::Practice)
                    || prev == CurrentScreen::Practice)
                    .then(|| {
                        self.state
                            .screens
                            .practice_state
                            .as_ref()
                            .map(crate::gameplay_runtime::practice_edit_snapshot)
                    })
                    .flatten();
                let song_arc = Arc::clone(&start.song);
                let session = profile::get_session_snapshot();
                let play_style = session.play_style;
                let player_side = session.player_side;
                let chart_plan = gameplay_chart_entry_plan(
                    &song_arc,
                    start.options.chart_steps_index,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let mut charts = chart_plan.charts;
                let chart_ixs = chart_plan.chart_indices;
                let resolved_steps_index = chart_plan.resolved_steps_index;
                let last_played_idx = profile_data::player_side_index(player_side);

                let cfg = config::runtime::get();
                self.state.play_input_policy = InputRoutePolicy::from_config(&cfg);
                let global_offset_seconds = cfg.global_offset_seconds;
                let pack_sync_offset_seconds =
                    song_loading::pack_sync_offset_for_song(song_arc.as_ref(), &cfg);
                let cabinet_light_plan = cabinet_light_plan(song_arc.as_ref(), chart_ixs[0]);
                let mut requested_chart_ixs = chart_ixs.to_vec();
                let light_payload_start = requested_chart_ixs.len();
                if let Some(plan) = cabinet_light_plan.as_ref() {
                    requested_chart_ixs.extend(plan.request_chart_ixs());
                }

                let payload_started = Instant::now();
                let gameplay_song = match song_loading::load_gameplay_charts(
                    song_arc.as_ref(),
                    &requested_chart_ixs,
                    global_offset_seconds,
                ) {
                    Ok(gameplay_song) => gameplay_song,
                    Err(e) => {
                        error!(
                            "Failed to load practice payload for '{}': {}",
                            song_arc.title, e
                        );
                        self.recover_player_options(start, options_screen);
                        return commands;
                    }
                };
                if let Some(plan) = cabinet_light_plan.as_ref() {
                    let (key, events) = cabinet_light_chart_from_loaded(
                        song_arc.as_ref(),
                        plan,
                        &gameplay_song[light_payload_start..],
                        global_offset_seconds,
                        pack_sync_offset_seconds,
                    );
                    self.gameplay_lights.set_cabinet_chart(key, events);
                }
                let mut gameplay_charts = take_player_charts(gameplay_song);
                let payload_ms = payload_started.elapsed().as_secs_f64() * 1000.0;

                if play_style.is_versus() {
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index = start.chart_difficulty_index[0];
                    self.state.screens.select_music_state.selected_steps_index =
                        resolved_steps_index[0];
                    self.state
                        .screens
                        .select_music_state
                        .p2_preferred_difficulty_index = start.chart_difficulty_index[1];
                    self.state
                        .screens
                        .select_music_state
                        .p2_selected_steps_index = resolved_steps_index[1];
                } else {
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index =
                        start.chart_difficulty_index[last_played_idx];
                    self.state.screens.select_music_state.selected_steps_index =
                        resolved_steps_index[last_played_idx];
                }

                let stage_options = start.options;
                let music_rate = stage_options.music_rate;
                let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
                    crate::player_options::active_profiles(),
                    &song_arc,
                    stage_options,
                    cfg.tournament,
                    play_style,
                    false,
                    cfg.enable_golf,
                );

                let mut gameplay_session = gameplay_session();
                let presentation_init = gameplay_presentation_init(&player_profiles);
                let presentation = self.practice_gameplay_presentation;
                let mut gameplay_startup = crate::gameplay_runtime::prepare_startup(
                    lobby_views::refresh(),
                    &charts,
                    &player_profiles,
                    &gameplay_session,
                    &mut self.state.screens.gameplay_score_cursor,
                );
                let practice_init =
                    crate::gameplay_runtime::practice_init(&cfg, &presentation_init.hud);
                let init_started = Instant::now();
                let metrics = self.state.shell.metrics;
                let viewport = gameplay_viewport(metrics);
                let display_size = space::current_window_px();
                let color_index = start.color_index;
                let loading = SongLuaLoading::for_song(&song_arc, cfg.song_lua_mode, color_index);
                let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
                let has_song_lua = !song_arc.background_lua_changes.is_empty()
                    || !song_arc.foreground_lua_changes.is_empty();
                let init_config = cfg.clone();
                let init = move || -> Result<GameplayState, String> {
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(display_size.0, display_size.1);
                    let prepared_song_lua = crate::gameplay_entry::prepare_song_lua(
                        SONG_LUA_MEDIA_PROBES,
                        &song_arc,
                        &charts,
                        std::array::from_fn(|p| &gameplay_charts[p].timing),
                        &player_profiles,
                        &scroll_speeds,
                        music_rate,
                        viewport,
                        display_size,
                        init_config.display_aspect_ratio,
                        0.0,
                        &gameplay_session,
                        &gameplay_config_from_config(&init_config),
                        &init_config.video_renderer.to_string(),
                        song_lua_seed(),
                        init_config.song_lua_mode,
                        bake_progress,
                    );
                    if apply_song_lua_reload(
                        &song_arc, &mut charts, &mut gameplay_charts, &prepared_song_lua,
                        &mut gameplay_session,
                        |song, indices| {
                            song_loading::load_gameplay_charts(
                                song, indices, init_config.global_offset_seconds,
                            )
                        },
                    )? {
                        crate::gameplay_runtime::refresh_chart_scores(
                            &mut gameplay_startup, &charts, &player_profiles, &gameplay_session,
                        );
                    }
                    let (mut prepared, scene) = prepare_gameplay_stage(GameplayStageInput {
                        song: song_arc,
                        charts,
                        gameplay_charts,
                        viewport,
                        session: gameplay_session,
                        config: gameplay_config_from_config(&init_config),
                        active_color_index: color_index,
                        music_rate,
                        scroll_speed: scroll_speeds,
                        player_profiles,
                        replay_edges: None,
                        replay_offsets: None,
                        lead_in_timing: Some(LeadInTiming {
                            min_seconds_to_step: 0.0,
                            min_seconds_to_music: 0.0,
                        }),
                        course_display_carry: None,
                        course_display_totals: None,
                        course_display_timing: None,
                        course_modifiers: None,
                        course_life_config: [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
                        include_post_fail_passes: false,
                        combo_carry: [0; MAX_PLAYERS],
                        song_lua_data: prepared_song_lua,
                        mini_indicator: std::mem::take(&mut gameplay_startup.mini_indicator),
                    });
                    prepared.resolve_song_backgrounds(init_config.random_background_mode);
                    let view = GameplayStageView {
                        intro: GameplayStageIntro::Practice,
                        replay: None,
                        course: None,
                    };
                    (presentation.prepare)(&mut prepared);
                    let gs = crate::gameplay_runtime::present_stage(
                        prepared,
                        scene,
                        None,
                        gameplay_startup,
                        |stage, assets, scores| {
                            (presentation.build)(stage, assets, &view, &init_config, Some(presentation_init), scores)
                        },
                    );
                    Ok(gs)
                };
                let finish = PracticeInitFinish {
                    started: init_started,
                    payload_ms,
                    config: cfg,
                    init: practice_init,
                    edit_snapshot,
                };
                if has_song_lua {
                    self.state.screens.practice_state = None;
                    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                    std::thread::Builder::new()
                        .name("practice-song-lua-prepare".to_string())
                        .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
                        .spawn(move || {
                            let _ = sender.send(init());
                        })
                        .expect("failed to start practice song Lua preparation worker");
                    self.pending_gameplay_init = Some(PendingGameplayInit {
                        receiver,
                        finish: PendingGameplayFinish::Practice(finish),
                        loading,
                        stage_card: None,
                        ready: None,
                    });
                } else {
                    match init() {
                        Ok(gs) => commands.extend(self.finish_practice_init(gs, finish)),
                        Err(error) => {
                            self.fail_gameplay_init(error);
                            return commands;
                        }
                    }
                }
            } else {
                panic!("Navigating to Practice without a stage selection!");
            }
        }
        if target == CurrentScreen::Gameplay {
            let retained_scene = self.pending_song_lua_reload.take();
            let lua_reload = retained_scene.is_some();
            let (retained_scene, held_inputs) = retained_scene.map_or_else(
                || (None, deadsync_input::HeldCallbackInputs::default()), |(scene, held)| (Some(scene), held));

            self.audio.stop_music();
            if prev != CurrentScreen::Gameplay {
                self.state.session.gameplay_restart_count = 0;
                self.state.session.restart_pending = false;
            }
            let mut course_display_carry = None;
            // The session cursor already points past the active stage. A Lua
            // screen replacement reloads that stage without recording it.
            let course_run = self.state.session.course_run.as_ref().map(|course| &course.run);
            let entry_course = course_run.map(|run| run.entry(lua_reload));
            let course_display_totals = course_run.map(|run| run.course_display_totals);
            let course_display_timing = entry_course.map(CourseEntry::display_timing);
            let course_modifiers = entry_course
                .and_then(CourseEntry::next_stage)
                .map(|stage| Arc::<str>::from(stage.modifiers.as_str()));
            let course_life_config = entry_course.map_or(
                [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
                |entry| entry.life_config(profile::get_session_play_style().chart_type()),
            );
            let lead_in_timing = entry_course.and_then(CourseEntry::lead_in_timing);
            let course_intro = entry_course.map(|entry| {
                (entry.stage_number(), entry.finite_stage_count())
            });
            if prev == CurrentScreen::Gameplay
                && !lua_reload
                && self.state.session.course_run.is_some()
                && let Some(gs) = self.state.screens.gameplay_state.as_mut()
            {
                crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry);
            }
            if prev == CurrentScreen::Gameplay
                && !lua_reload
                && self.state.session.course_run.is_some()
                && let Some(gameplay_results) = self.state.screens.gameplay_state.take()
            {
                self.update_combo_carry_from_gameplay(&gameplay_results);
                course_display_carry = Some(gameplay_results.course_display_carry());
                let color_idx = gameplay_results.active_color_index();
                self.finalize_gameplay_scores(&gameplay_results);
                let config = config::runtime::get();
                let stage = Self::gameplay_stage_result(&gameplay_results.stage);
                let evaluation_stage = EvaluationStage::from_gameplay_result(&gameplay_results.stage.gameplay, &stage);
                let failed = stage_stats::all_players_failed(
                    &stage,
                    gameplay_results.setup.session.joined_sides,
                );
                let stage_number = self.state.session.active_stage_number();
                let _ = self.record_stage_result(stage.clone(), failed, &config, false);
                let (init_view, context) =
                    Self::evaluation_entry(&gameplay_results, &stage, stage_number, &config);
                let overview = evaluation_views::prepare_overview(
                    self.state.screens.stage_presentation.evaluation_overview().is_some(),
                    &init_view.score_info,
                    init_view.routine_shared_score_percent,
                    init_view.stage_number,
                    context.play_style,
                    context.player_side,
                );
                let capture = EvaluationCapture::from_scores(&init_view.score_info);
                let eval_state = ActiveTheme::init_evaluation(init_view, context, color_idx);
                self.state.screens.course_evaluation.stages.push(CourseEvaluationPage {
                    view: eval_state,
                    overview,
                    stage: evaluation_stage,
                    capture,
                });
            }

            if let Some((mut start, options_screen)) = self.take_stage_start() {
                let (replay_edges, replay_offsets, replay) =
                    if let Some(mut replay) = start.replay.take() {
                        let view = GameplayReplayView {
                            name: std::mem::take(&mut replay.name),
                            score_10000: replay.score,
                        };
                        let (edges, offsets) =
                            deadsync_profile_gameplay::stage_replay::prepare_stage_replay(replay);
                        (Some(edges), Some(offsets), Some(view))
                    } else {
                        (None, None, None)
                    };
                let song_arc = Arc::clone(&start.song);
                let session = profile::get_session_snapshot();
                let play_style = session.play_style;
                let player_side = session.player_side;
                let chart_plan = gameplay_chart_entry_plan(
                    &song_arc,
                    start.options.chart_steps_index,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let last_played_commands = gameplay_last_played_commands(
                    song_arc.as_ref(),
                    &chart_plan,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let mut charts = chart_plan.charts;
                let chart_ixs = chart_plan.chart_indices;
                let resolved_steps_index = chart_plan.resolved_steps_index;
                let last_played_idx = profile_data::player_side_index(player_side);

                let gameplay_entry_started = Instant::now();
                let cfg = config::runtime::get();
                self.state.play_input_policy = InputRoutePolicy::from_config(&cfg);
                let global_offset_seconds = cfg.global_offset_seconds;
                let pack_sync_offset_seconds =
                    song_loading::pack_sync_offset_for_song(song_arc.as_ref(), &cfg);
                let cabinet_light_plan = cabinet_light_plan(song_arc.as_ref(), chart_ixs[0]);
                let cabinet_light_key = cabinet_light_plan.as_ref().map(|plan| {
                    cabinet_light_key(
                        song_arc.as_ref(),
                        plan,
                        global_offset_seconds,
                        pack_sync_offset_seconds,
                    )
                });
                let reused_gameplay_charts =
                    if prev == CurrentScreen::Gameplay && self.state.session.course_run.is_none() {
                        self.state
                            .screens
                            .gameplay_state
                            .as_ref()
                            .filter(|current| {
                                deadsync_simfile::runtime_cache::can_reuse_quick_restart_payload(
                                    current.song(),
                                    [
                                        current.charts()[0].short_hash.as_str(),
                                        current.charts()[1].short_hash.as_str(),
                                    ],
                                    song_arc.as_ref(),
                                    [charts[0].short_hash.as_str(), charts[1].short_hash.as_str()],
                                )
                            })
                            .map(|current| current.gameplay_charts().clone())
                    } else {
                        None
                    };
                let reusing_gameplay_payload = reused_gameplay_charts.is_some();
                let payload_started = Instant::now();
                let mut preloaded_payload_ms = None;
                let mut prepared_song_lua = None;
                let mut gameplay_charts = if let Some(gameplay_charts) = reused_gameplay_charts {
                    debug!(
                        "Reusing gameplay payload for quick restart '{}'",
                        song_arc.title
                    );
                    match (cabinet_light_plan.as_ref(), cabinet_light_key.as_ref()) {
                        (Some(_), Some(key)) if self.gameplay_lights.cabinet_key_matches(key) => {
                            self.gameplay_lights.restart_cabinet_chart();
                        }
                        (Some(plan), _) => match load_cabinet_light_chart(
                            song_arc.as_ref(),
                            plan,
                            global_offset_seconds,
                            pack_sync_offset_seconds,
                        ) {
                            Ok((key, events)) => {
                                self.gameplay_lights.set_cabinet_chart(key, events);
                            }
                            Err(error) => {
                                warn!(
                                    "Failed to load cabinet light chart for '{}': {}",
                                    song_arc.title, error
                                );
                                self.gameplay_lights.clear();
                            }
                        },
                        _ => self.gameplay_lights.clear(),
                    }
                    gameplay_charts
                } else {
                    let mut requested_chart_ixs = chart_ixs.to_vec();
                    let light_payload_start = requested_chart_ixs.len();
                    if let Some(plan) = cabinet_light_plan.as_ref() {
                        requested_chart_ixs.extend(plan.request_chart_ixs());
                    }
                    let preload = (prev == CurrentScreen::SelectMusic).then(|| {
                        self.take_gameplay_preload(song_arc.as_ref(), &requested_chart_ixs)
                    });
                    let gameplay_song = if let Some(preload) = preload.flatten() {
                        preloaded_payload_ms = Some(preload.payload_ms);
                        prepared_song_lua = (preload.song_lua_mode == cfg.song_lua_mode)
                            .then_some(preload.song_lua);
                        preload.gameplay_song
                    } else {
                        match song_loading::load_gameplay_charts(
                            song_arc.as_ref(),
                            &requested_chart_ixs,
                            global_offset_seconds,
                        ) {
                            Ok(gameplay_song) => gameplay_song,
                            Err(e) => {
                                if self.interrupt_course_loading(&e) {
                                    commands.extend(
                                        self.prepare_global_fade_entry(CurrentScreen::Evaluation).1,
                                    );
                                    return commands;
                                }
                                error!(
                                    "Failed to load gameplay payload for '{}': {}",
                                    song_arc.title, e
                                );
                                self.recover_player_options(start, options_screen);
                                return commands;
                            }
                        }
                    };
                    if let Some(plan) = cabinet_light_plan.as_ref() {
                        let (key, events) = cabinet_light_chart_from_loaded(
                            song_arc.as_ref(),
                            plan,
                            &gameplay_song[light_payload_start..],
                            global_offset_seconds,
                            pack_sync_offset_seconds,
                        );
                        self.gameplay_lights.set_cabinet_chart(key, events);
                    } else {
                        self.gameplay_lights.clear();
                    }
                    take_player_charts(gameplay_song)
                };
                let payload_ms = preloaded_payload_ms
                    .unwrap_or_else(|| payload_started.elapsed().as_secs_f64() * 1000.0);

                // Keep SelectMusic's current stepchart in sync with what we're about to play.
                if play_style.is_versus() {
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index = start.chart_difficulty_index[0];
                    self.state.screens.select_music_state.selected_steps_index =
                        resolved_steps_index[0];
                    self.state
                        .screens
                        .select_music_state
                        .p2_preferred_difficulty_index = start.chart_difficulty_index[1];
                    self.state
                        .screens
                        .select_music_state
                        .p2_selected_steps_index = resolved_steps_index[1];
                } else {
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index =
                        start.chart_difficulty_index[last_played_idx];
                    self.state.screens.select_music_state.selected_steps_index =
                        resolved_steps_index[last_played_idx];
                }

                commands.extend(last_played_commands);

                let color_index = start.color_index;
                let course = self
                    .state
                    .session
                    .course_run
                    .as_ref()
                    .map(|course| Arc::clone(&course.song));
                let intro = if let Some((number, total)) = course_intro {
                    GameplayStageIntro::Course { number, total }
                } else if cfg.keyboard_features && self.state.session.gameplay_restart_count > 0 {
                    GameplayStageIntro::Restart(self.state.session.gameplay_restart_count)
                } else {
                    GameplayStageIntro::Song {
                        round: (!cfg.coin.event_mode())
                            .then(|| self.state.session.active_stage_number()),
                        event_name: deadsync_simfile::event_intro::song_event_name(&song_arc)
                            .map(Arc::from),
                    }
                };
                let combo_carry = self.state.session.combo_carry;
                let stage_options = start.options;
                let music_rate = stage_options.music_rate;
                let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
                    crate::player_options::active_profiles(),
                    &song_arc,
                    stage_options,
                    cfg.tournament,
                    play_style,
                    replay_offsets.is_some(),
                    cfg.enable_golf,
                );
                let mut gameplay_session = gameplay_session();
                let presentation_init = gameplay_presentation_init(&player_profiles);
                let presentation = self.gameplay_presentation;
                let mut gameplay_startup = crate::gameplay_runtime::prepare_startup(
                    self.gameplay_lobby.refresh_now(),
                    &charts,
                    &player_profiles,
                    &gameplay_session,
                    &mut self.state.screens.gameplay_score_cursor,
                );
                let include_post_fail_passes = self.state.session.course_run.is_some()
                    && cfg.autosubmit_course_scores_individually
                    && cfg.autosubmit_course_post_fail_passes;
                let init_started = Instant::now();
                let has_song_lua = !song_arc.background_lua_changes.is_empty()
                    || song_arc
                        .foreground_lua_changes
                        .iter()
                        .any(|change| change.path.is_file());
                let viewport = gameplay_viewport(self.state.shell.metrics);
                let gameplay_config = gameplay_config_from_config(&cfg);
                let video_renderer = cfg.video_renderer;
                let song_lua_prepared = prepared_song_lua.is_some();
                let init_config = cfg.clone();
                let finish = GameplayInitFinish {
                    started: init_started,
                    entry_started: gameplay_entry_started,
                    payload_ms,
                    restart: prev == CurrentScreen::Gameplay,
                    lua_reload,
                    reused_payload: reusing_gameplay_payload,
                    config: cfg,
                };
                let metrics = self.state.shell.metrics;
                let (pixel_width, pixel_height) = space::current_window_px();
                let display_aspect_ratio = finish.config.display_aspect_ratio;
                let song_lua_mode = finish.config.song_lua_mode;
                let stage_card = (!lua_reload && !finish.restart)
                    .then(|| self.begin_stage_card(finish.config.coin, &song_arc, music_rate))
                    .flatten();
                let loading = if !lua_reload && !song_lua_prepared {
                    SongLuaLoading::for_song(&song_arc, song_lua_mode, color_index)
                } else {
                    None
                };
                let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
                let init = move || {
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(pixel_width, pixel_height);
                    let prepared_song_lua = if let Some(scene) = retained_scene {
                        deadsync_song_lua::playback::reload_song_lua(
                            &song_arc, scene, deadsync_assets::song_lua::reload_song_lua,
                        )?
                    } else {
                        prepared_song_lua.unwrap_or_else(|| {
                        crate::gameplay_entry::prepare_song_lua(
                            SONG_LUA_MEDIA_PROBES,
                            &song_arc,
                            &charts,
                            std::array::from_fn(|p| &gameplay_charts[p].timing),
                            &player_profiles,
                            &scroll_speeds,
                            music_rate,
                            viewport,
                            (pixel_width, pixel_height),
                            display_aspect_ratio,
                            0.0,
                            &gameplay_session,
                            &gameplay_config,
                            &video_renderer.to_string(),
                            song_lua_seed(),
                            song_lua_mode,
                            bake_progress,
                        )
                        })
                    };
                    if apply_song_lua_reload(
                        &song_arc, &mut charts, &mut gameplay_charts, &prepared_song_lua,
                        &mut gameplay_session,
                        |song, indices| {
                            song_loading::load_gameplay_charts(
                                song, indices, gameplay_config.global_offset_seconds,
                            )
                        },
                    )? {
                        crate::gameplay_runtime::refresh_chart_scores(
                            &mut gameplay_startup, &charts, &player_profiles, &gameplay_session,
                        );
                    }
                    let (mut prepared, scene) = prepare_gameplay_stage(GameplayStageInput {
                        song: song_arc,
                        charts,
                        gameplay_charts,
                        viewport,
                        session: gameplay_session,
                        config: gameplay_config,
                        active_color_index: color_index,
                        music_rate,
                        scroll_speed: scroll_speeds,
                        player_profiles,
                        replay_edges,
                        replay_offsets,
                        lead_in_timing,
                        course_display_carry,
                        course_display_totals,
                        course_display_timing,
                        course_modifiers,
                        course_life_config,
                        include_post_fail_passes,
                        combo_carry,
                        song_lua_data: prepared_song_lua,
                        mini_indicator: std::mem::take(&mut gameplay_startup.mini_indicator),
                    });
                    prepared.resolve_song_backgrounds(init_config.random_background_mode);
                    let course_title = course.as_ref().map(|course| course.title.as_str());
                    let view = GameplayStageView { intro, replay, course: course.clone() };
                    (presentation.prepare)(&mut prepared);
                    let mut state = crate::gameplay_runtime::present_stage(
                        prepared,
                        scene,
                        course_title,
                        gameplay_startup,
                        |stage, assets, scores| {
                            (presentation.build)(stage, assets, &view, &init_config, Some(presentation_init), scores)
                        },
                    );
                    state.song_lua.restore_held_inputs(held_inputs);
                    Ok(state)
                };
                if stage_card.is_some() || lua_reload || (has_song_lua && !song_lua_prepared) {
                    self.state.screens.gameplay_state = None;
                    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                    std::thread::Builder::new()
                        .name("song-lua-prepare".to_string())
                        .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
                        .spawn(move || {
                            let _ = sender.send(init());
                        })
                        .expect("failed to start song Lua preparation worker");
                    self.pending_gameplay_init = Some(PendingGameplayInit {
                        receiver,
                        finish: PendingGameplayFinish::Gameplay(finish),
                        loading,
                        stage_card,
                        ready: None,
                    });
                } else {
                    match init() {
                        Ok(gs) => commands.extend(self.finish_gameplay_init(gs, &finish)),
                        Err(error) => {
                            if self.interrupt_course_loading(&error) {
                                commands.extend(
                                    self.prepare_global_fade_entry(CurrentScreen::Evaluation).1,
                                );
                            } else {
                                self.fail_gameplay_init(error);
                            }
                        }
                    }
                }
            } else {
                panic!("Navigating to Gameplay without a stage selection!");
            }
        }

        if target == CurrentScreen::Evaluation {
            let config = config::runtime::get();
            if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry);
            }
            let gameplay_results = self.state.screens.gameplay_state.take();
            if let Some(gs) = gameplay_results.as_ref() {
                self.update_combo_carry_from_gameplay(gs);
            }
            if let (Some(backend), Some(gs)) = (self.backend.as_mut(), gameplay_results.as_ref())
                && let Some(path) = gs.song().banner_path.as_ref()
            {
                media_cache::ensure_banner_texture(
                    &mut self.asset_manager, backend, path, banner_cache_options,
                );
            }
            let color_idx = gameplay_results.as_ref().map_or(
                ActiveTheme::evaluation_color_index(&self.state.screens.evaluation_state),
                |gs| gs.gameplay.active_color_index(),
            );
            if let Some(gameplay) = gameplay_results.as_ref() {
                self.finalize_gameplay_scores(gameplay);
            }
            let in_course_run = self.state.session.course_run.is_some();
            self.state.screens.evaluation_origin = if in_course_run {
                EvaluationOrigin::Course
            } else {
                EvaluationOrigin::Song
            };
            let ((init_view, context), evaluation_stage, failed, completed_course) = if let Some(gameplay) =
                gameplay_results.as_ref()
            {
                let stage = Self::gameplay_stage_result(&gameplay.stage);
                let failed =
                    stage_stats::all_players_failed(&stage, gameplay.setup.session.joined_sides);
                let stage_number = self.state.session.active_stage_number();
                let completed = self.record_stage_result(stage.clone(), failed, &config, true);
                (
                    Self::evaluation_entry(gameplay, &stage, stage_number, &config),
                    EvaluationStage::from_gameplay_result(&gameplay.stage.gameplay, &stage),
                    failed,
                    completed,
                )
            } else {
                let completed = self.finish_course_result(false);
                if completed.is_some() {
                    self.state.coin.record_course_stage();
                }
                ((Default::default(), Default::default()), None, false, completed)
            };
            self.state.screens.evaluation_overview = evaluation_views::prepare_overview(
                self.state.screens.stage_presentation.evaluation_overview().is_some(),
                &init_view.score_info,
                init_view.routine_shared_score_percent,
                init_view.stage_number,
                context.play_style,
                context.player_side,
            );
            self.state.screens.evaluation_capture = EvaluationCapture::from_scores(&init_view.score_info);
            self.state.screens.evaluation_state =
                ActiveTheme::init_evaluation(init_view, context, color_idx);
            self.state.screens.evaluation_stage = evaluation_stage;
            let session_elapsed = self.state.session.session_start_time.map_or(0.0, |start| {
                Instant::now().duration_since(start).as_secs_f32()
            });
            let gameplay_elapsed =
                stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
            ActiveTheme::sync_evaluation_elapsed(
                &mut self.state.screens.evaluation_state,
                session_elapsed,
                gameplay_elapsed,
            );
            if in_course_run && gameplay_results.is_some() {
                self.state
                    .screens
                    .course_evaluation
                    .stages
                    .push(CourseEvaluationPage {
                        view: self.state.screens.evaluation_state.clone(),
                        overview: self.state.screens.evaluation_overview.clone(),
                        stage: self.state.screens.evaluation_stage.clone(),
                        capture: self.state.screens.evaluation_capture,
                    });
            }
            self.finalize_entered_evaluation(&config, failed, completed_course);
            self.evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
            self.mark_evaluation_runtime_dirty();
            self.sync_evaluation_runtime_view(self.evaluation_policy, Instant::now());
        }

        if target == CurrentScreen::EvaluationSummary {
            let color_idx = match prev {
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.active_color_index
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.active_color_index
                }
                CurrentScreen::Evaluation => ActiveTheme::evaluation_color_index(
                    &self.state.screens.evaluation_state,
                ),
                _ => {
                    self.state
                        .screens
                        .evaluation_summary_state
                        .active_color_index
                }
            };
            let return_to = evaluation_summary_return_to(
                prev,
                std::mem::take(&mut self.state.session.pending_post_select_summary_exit),
            );
            self.state.screens.evaluation_summary_state =
                evaluation_summary::init_for_return(crate::post_song::runtime_view(), return_to);
            self.state
                .screens
                .evaluation_summary_state
                .active_color_index = color_idx;

            let display_stages = self
                .post_select_display_stages(config::runtime::get().show_course_individual_scores)
                .into_owned();
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                let session = profile::get_session_snapshot();
                ending.enter_summary(&display_stages, return_to, deadsync_theme::select_music::SessionStyleView {
                    double: session.play_style.is_double(),
                    versus: session.play_style.is_versus(),
                    primary_side: profile_data::player_side_index(session.player_side),
                });
            }
            if let Some(backend) = self.backend.as_mut() {
                for stage in display_stages.iter() {
                    if let Some(path) = stage.song.banner_path.as_ref() {
                        media_cache::ensure_banner_texture(
                            &mut self.asset_manager, backend, path, banner_cache_options,
                        );
                    }
                }
            }
        }

        if target == CurrentScreen::Initials {
            let color_idx = match prev {
                CurrentScreen::EvaluationSummary => {
                    self.state
                        .screens
                        .evaluation_summary_state
                        .active_color_index
                }
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.active_color_index
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.active_color_index
                }
                CurrentScreen::Evaluation => ActiveTheme::evaluation_color_index(
                    &self.state.screens.evaluation_state,
                ),
                _ => self.state.screens.initials_state.active_color_index,
            };
            let display_stages = self
                .post_select_display_stages(config::runtime::get().show_course_individual_scores)
                .into_owned();
            let runtime = crate::post_song::initials_runtime_view(&display_stages);
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                let records = crate::post_song::name_entry_records(&display_stages, &runtime);
                ending.enter_names(
                    runtime.players.each_ref().map(|player| player.name_entry_eligible),
                    runtime.players.each_ref().map(|player| player.player_initials.as_str()),
                    runtime.play_style.is_pump(),
                    matches!(runtime.play_style, profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble),
                    records,
                );
            }
            self.state.screens.initials_state = initials::init(runtime);
            self.state.screens.initials_state.active_color_index = color_idx;
            initials::set_highscore_lists(&mut self.state.screens.initials_state, &display_stages);

            if let Some(backend) = self.backend.as_mut() {
                for stage in display_stages.iter() {
                    if let Some(path) = stage.song.banner_path.as_ref() {
                        media_cache::ensure_banner_texture(
                            &mut self.asset_manager, backend, path, banner_cache_options,
                        );
                    }
                }
            }
        }

        if target == CurrentScreen::GameOver {
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                ending.enter_game_over();
            }
            let color_idx = match prev {
                CurrentScreen::Initials => self.state.screens.initials_state.active_color_index,
                CurrentScreen::EvaluationSummary => {
                    self.state
                        .screens
                        .evaluation_summary_state
                        .active_color_index
                }
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.active_color_index
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.active_color_index
                }
                CurrentScreen::Evaluation => ActiveTheme::evaluation_color_index(
                    &self.state.screens.evaluation_state,
                ),
                _ => self.state.screens.gameover_state.active_color_index,
            };
            self.state.screens.gameover_state =
                gameover::init(crate::post_song::gameover_runtime_view());
            self.state.screens.gameover_state.active_color_index = color_idx;
        }

        if target == CurrentScreen::SelectMusic {
            self.state.clear_course_runtime();
            self.begin_play_session();
            self.requestline.sync_library();
            let profile_session = profile::get_session_snapshot();
            if matches!(
                profile_session.play_mode,
                profile_data::PlayMode::PremiumFree
            ) && !self.state.coin.premium_free_active()
            {
                self.state.coin.start_premium_free(Instant::now());
            }

            match prev {
                CurrentScreen::PlayerOptions => {
                    select_music::release_chance_lock(&mut self.state.screens.select_music_state);
                    select_music::sync_profile_picker(
                        &mut self.state.screens.select_music_state,
                        crate::local_profiles::picker_view(),
                    );
                    let preferred = self.state.session.preferred_difficulty_index;
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index = preferred;

                    if let Some(po) = self.state.screens.player_options_state.as_ref() {
                        let po = po.selection();
                        match profile_session.play_style {
                            profile_data::PlayStyle::Versus
                            | profile_data::PlayStyle::PumpVersus
                            | profile_data::PlayStyle::Couple
                            | profile_data::PlayStyle::PumpCouple
                            | profile_data::PlayStyle::Routine
                            | profile_data::PlayStyle::PumpRoutine => {
                                self.state.screens.select_music_state.selected_steps_index =
                                    po.steps[0];
                                self.state
                                    .screens
                                    .select_music_state
                                    .p2_selected_steps_index = po.steps[1];
                                self.state
                                    .screens
                                    .select_music_state
                                    .preferred_difficulty_index = po.preferred[0];
                                self.state
                                    .screens
                                    .select_music_state
                                    .p2_preferred_difficulty_index = po.preferred[1];
                            }
                            profile_data::PlayStyle::Single
                            | profile_data::PlayStyle::Double
                            | profile_data::PlayStyle::PumpSingle
                            | profile_data::PlayStyle::PumpDouble => {
                                let idx =
                                    profile_data::player_side_index(profile_session.player_side);
                                self.state.screens.select_music_state.selected_steps_index =
                                    po.steps[idx];
                                self.state
                                    .screens
                                    .select_music_state
                                    .preferred_difficulty_index = po.preferred[idx];
                            }
                        }
                    }

                    let desired_steps_index =
                        self.state.screens.select_music_state.selected_steps_index;

                    if let Some(song) =
                        select_music::focused_song(&self.state.screens.select_music_state)
                    {
                        let chart_type = profile_session.play_style.chart_type();
                        if song
                            .chart_for_steps_index(chart_type, desired_steps_index)
                            .is_none()
                        {
                            let mut best_match_index = None;
                            let mut min_diff = i32::MAX;
                            for i in 0..STANDARD_DIFFICULTY_COUNT {
                                if select_music::is_difficulty_playable(song, chart_type, i) {
                                    let diff = (i as i32 - preferred as i32).abs();
                                    if diff < min_diff {
                                        min_diff = diff;
                                        best_match_index = Some(i);
                                    }
                                }
                            }
                            if let Some(idx) = best_match_index {
                                self.state.screens.select_music_state.selected_steps_index = idx;
                            }
                        }
                    }

                    select_music::trigger_immediate_refresh(
                        &mut self.state.screens.select_music_state,
                    );
                }
                previous if resumes_music_wheel(previous) => {
                    select_music::reset_preview_after_gameplay(
                        &mut self.state.screens.select_music_state,
                        crate::select_music::history_view(),
                    );
                }
                CurrentScreen::EvaluationSummary => {
                    select_music::trigger_immediate_refresh(
                        &mut self.state.screens.select_music_state,
                    );
                }
                CurrentScreen::ProfileLoad => {
                    select_music::trigger_immediate_refresh(
                        &mut self.state.screens.select_music_state,
                    );
                }
                _ => {
                    let current_color_index =
                        self.state.screens.select_music_state.active_color_index;
                    let init_view = self.coin_select_music_init_view(
                        crate::select_music::prepared_init_view(&self.dirs),
                    );
                    let mut refreshed = select_music::init(init_view);
                    select_music::adopt_song_search_generation(
                        &mut refreshed,
                        &self.state.screens.select_music_state,
                    );
                    self.state.screens.select_music_state = refreshed;
                    self.state.screens.select_music_state.active_color_index = current_color_index;
                    let preferred = self.state.session.preferred_difficulty_index;
                    self.state.screens.select_music_state.selected_steps_index = preferred;
                    self.state
                        .screens
                        .select_music_state
                        .preferred_difficulty_index = preferred;

                    let p2_pref = profile::preferred_difficulty_for_side(
                        profile_data::PlayerSide::P2,
                        profile_session.play_style,
                    );
                    self.state
                        .screens
                        .select_music_state
                        .p2_selected_steps_index = p2_pref;
                    self.state
                        .screens
                        .select_music_state
                        .p2_preferred_difficulty_index = p2_pref;

                    // Treat the initial selection as already "settled" so preview/graphs can start
                    // immediately after the transition, matching ITG/Simply Love behavior.
                    select_music::trigger_immediate_refresh(
                        &mut self.state.screens.select_music_state,
                    );
                }
            }
            let (session_elapsed, _) =
                select_music::elapsed_times(&self.state.screens.select_music_state);
            let gameplay_elapsed =
                stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
            select_music::sync_elapsed(
                &mut self.state.screens.select_music_state,
                session_elapsed,
                gameplay_elapsed,
            );
            let coin_options = config::runtime::get().coin;
            let premium_seconds_left = matches!(
                profile::get_session_play_mode(),
                profile_data::PlayMode::PremiumFree
            )
            .then(|| {
                self.state
                    .coin
                    .premium_seconds_left(coin_options, Instant::now())
                    .unwrap_or_else(|| coin_options.premium_free_seconds())
            });
            select_music::sync_premium_free_countdown(
                &mut self.state.screens.select_music_state,
                premium_seconds_left,
            );

            // Prime the delayed panes (tech counts, breakdown, etc.) for the selected chart so they
            // render immediately on entry (no initial debounce delay).
            select_music::prime_displayed_chart_data(&mut self.state.screens.select_music_state);

            let state = &self.state.screens.select_music_state;
            let song = select_music::focused_song(state);
            // Load the selected entry's banner during the fade-in so it appears immediately.
            let banner_path = song.map_or_else(
                || wheel_banner_path(state.entries.get(state.selected_index)),
                |song| song.banner_path.clone(),
            );
            commands.push(Command::SetBanner(banner_path));
            commands.push(Command::SetCdTitle(
                song.and_then(|song| song.cdtitle_path.clone()),
            ));

            // Pre-render the density graph during the fade-in so the panel isn't blank on entry.
            let chart_type = profile_session.play_style.chart_type();
            let chart_to_graph = |steps_index| {
                let song = song?;
                let chart = song.chart_for_steps_index(chart_type, steps_index)?;
                Some(DensityGraphSource {
                    max_nps: chart.max_nps,
                    measure_nps_vec: chart.measure_nps_vec.clone(),
                    measure_seconds_vec: chart.measure_seconds_vec.clone(),
                    first_second: chart.first_second,
                    last_second: song.precise_last_second(),
                })
            };
            commands.push(Command::SetDensityGraph {
                slot: DensityGraphSlot::SelectMusicP1,
                chart_opt: chart_to_graph(state.selected_steps_index),
            });

            if profile_session.play_style.is_versus() {
                commands.push(Command::SetDensityGraph {
                    slot: DensityGraphSlot::SelectMusicP2,
                    chart_opt: chart_to_graph(state.p2_selected_steps_index),
                });
            }

            // PlayerOptions state is tied to a specific song selection; once we're back on
            // SelectMusic, drop it so direct Gameplay starts cannot reuse stale song data.
            self.state.screens.player_options_state = None;
        }

        if target == CurrentScreen::SelectCourse {
            let restore_course_selection = self
                .state
                .session
                .course_run
                .as_ref()
                .map(|course| {
                    (
                        course.run.path.clone(),
                        Some(course.run.course_difficulty_name.clone()),
                    )
                })
                .or_else(|| {
                    self.state
                        .session
                        .last_course_wheel_path
                        .as_ref()
                        .map(|path| {
                            (
                                path.clone(),
                                self.state.session.last_course_wheel_difficulty_name.clone(),
                            )
                        })
                });
            self.state.clear_course_runtime();
            self.begin_play_session();

            match prev {
                CurrentScreen::ProfileLoad | CurrentScreen::EvaluationSummary => {
                    select_course::trigger_immediate_refresh(
                        &mut self.state.screens.select_course_state,
                    );
                }
                _ => {
                    let current_color_index =
                        self.state.screens.select_course_state.active_color_index;
                    self.state.screens.select_course_state =
                        crate::profile_load::prepare_course_screen();
                    self.state.screens.select_course_state.active_color_index = current_color_index;
                    select_course::trigger_immediate_refresh(
                        &mut self.state.screens.select_course_state,
                    );
                }
            }
            if let Some((course_path, course_diff_name)) = restore_course_selection.as_ref() {
                select_course::restore_selection_for_course(
                    &mut self.state.screens.select_course_state,
                    course_path.as_path(),
                    course_diff_name.as_deref(),
                );
            }

            let banner_path = wheel_banner_path(
                self.state
                    .screens
                    .select_course_state
                    .entries
                    .get(self.state.screens.select_course_state.selected_index),
            );
            commands.push(Command::SetBanner(banner_path));
            commands.push(Command::SetCdTitle(None));
        }
        if prev == CurrentScreen::PlayerOptions && target != CurrentScreen::PlayerOptions {
            self.state.screens.player_options_state = None;
        }
        commands
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        self.keyboard_handover
            .begin_batch(deadlib_input_native::unix_raw_keyboard_owner());
        self.state
            .shell
            .gameplay_input_trace
            .note_new_events_if_enabled();
        if self.gameplay_preload_holds_frame() {
            self.request_redraw_if_needed("gameplay_preload_poll");
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::GamepadSystem(ev) => {
                if matches!(
                    &ev,
                    deadsync_input::devices::GamepadSystemEvent::Connected {
                        backend: deadsync_input::devices::GamepadBackend::Reflex,
                        ..
                    }
                ) {
                    self.sync_reflex_mappings();
                }
                let plan = gamepad_system_event_plan(self.state.screens.current_screen, &ev);
                if plan.forward_to_sandbox {
                    let view = gamepad_system_view(&ev);
                    screens::sandbox::handle_gamepad_system_event(
                        &mut self.state.screens.sandbox_state,
                        &view,
                    );
                }
                if let Some(message) = plan.log_message {
                    debug!("{message}");
                }
                if plan.refresh_smx_underglow {
                    crate::smx_config::apply_smx_underglow();
                }
                if let Some(message) = plan.user_message {
                    self.state
                        .shell
                        .interaction
                        .show_message(message, Instant::now());
                }
            }
            UserEvent::Pad(ev, _delivery) => {
                if !self.accepts_live_input() {
                    return;
                }
                let gameplay_screen = self.state.screens.current_screen == CurrentScreen::Gameplay;
                let handled_started = self
                    .state
                    .shell
                    .gameplay_input_trace
                    .handler_started(gameplay_screen);
                let mut raw_pad_consumed = false;
                match raw_pad_screen_route(self.state.screens.current_screen) {
                    RawPadScreenRoute::Sandbox => {
                        screens::sandbox::handle_raw_pad_event(
                            &mut self.state.screens.sandbox_state,
                            &ev,
                        );
                    }
                    RawPadScreenRoute::Mappings => {
                        let (consumed, action) = screens::mappings::handle_raw_pad_event(
                            &mut self.state.screens.mappings_state,
                            &ev,
                        );
                        raw_pad_consumed = consumed;
                        if !matches!(action, ThemeEffect::None)
                            && let Err(e) = self.handle_action(action, event_loop)
                        {
                            deadlib_log::error!("Failed to handle Mappings raw pad action: {e}");
                        }
                    }
                    RawPadScreenRoute::Input => {
                        screens::input::handle_raw_pad_event(
                            &mut self.state.screens.input_state,
                            &ev,
                        );
                    }
                    RawPadScreenRoute::SelectMusic => {
                        screens::select_music::handle_raw_pad_event(
                            &mut self.state.screens.select_music_state,
                            &ev,
                        );
                    }
                    RawPadScreenRoute::Evaluation => {
                        ActiveTheme::handle_evaluation_raw_pad(
                            &mut self.state.screens.evaluation_state,
                            &ev,
                        );
                    }
                    RawPadScreenRoute::None => {}
                }
                if !raw_pad_consumed {
                    self.handle_pad_event(event_loop, ev);
                }
                if let Some(handled_started) = handled_started {
                    self.state
                        .shell
                        .gameplay_input_trace
                        .note_pad_handler(gameplay_screen, elapsed_us_since(handled_started));
                }
            }
            UserEvent::Key(ev, _delivery) => {
                if !self.accepts_live_input() {
                    return;
                }
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                if !self.keyboard_handover.evdev_key(&ev) {
                    return;
                }
                self.handle_live_key_event(event_loop, ev);
            }
        }
    }
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.init_graphics(event_loop) {
                error!("Failed to initialize graphics: {e}");
                event_loop.exit();
                return;
            }
            if self.live_case.is_some()
                && let Err(error) = self.launch_live_case(event_loop)
            {
                error!("Failed to launch performance case: {error}");
                event_loop.exit();
                return;
            }
            // After all initial loading is complete, start network checks.
            if self.live_case.is_none() {
                deadsync_online::runtime::init();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: deadlib_window::window::WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if window_id != window.id() {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                info!("Close requested. Shutting down.");
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                let now = Instant::now();
                let plan = apply_shell_surface_active(
                    &mut self.state.shell,
                    new_size.width > 0 && new_size.height > 0,
                    now,
                );
                if plan.sync_gameplay_capture {
                    self.sync_gameplay_input_capture();
                }
                if plan.changed {
                    debug!(
                        "Window surface state changed: active={} size={}x{} screen={:?}",
                        self.state.shell.frame_loop.surface_active(),
                        new_size.width,
                        new_size.height,
                        self.state.screens.current_screen
                    );
                }
                self.sync_window_size(new_size);
                if let Some(reason) = plan.redraw_reason {
                    self.request_redraw(&window, reason);
                }
            }
            WindowEvent::Focused(focused) => {
                #[cfg(target_os = "windows")]
                match exclusive_fullscreen_focus_plan(
                    self.state.shell.display_mode,
                    focused,
                    window.is_minimized().unwrap_or(false),
                ) {
                    WindowMinimizePlan::Minimize => {
                        window.set_minimized(true);
                    }
                    WindowMinimizePlan::Restore => {
                        window.set_minimized(false);
                    }
                    WindowMinimizePlan::None => {}
                }
                self.apply_window_focus_change(focused, Instant::now(), Some(&window));
            }
            WindowEvent::Occluded(occluded) => {
                let plan =
                    apply_shell_window_occlusion(&mut self.state.shell, occluded, Instant::now());
                if plan.sync_gameplay_capture {
                    self.sync_gameplay_input_capture();
                }
                if plan.changed {
                    debug!(
                        "Window occlusion changed: occluded={} screen={:?}",
                        occluded, self.state.screens.current_screen
                    );
                }
                if let Some(reason) = plan.redraw_reason {
                    self.request_redraw(&window, reason);
                }
            }
            WindowEvent::KeyboardInput { event: key_event } => {
                if !self.accepts_live_input() {
                    return;
                }
                if key_event.pressed && let Some(text) = key_event.text {
                    self.handle_key_text(event_loop, text, key_event.code, key_event.repeat);
                }
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                self.handle_unix_window_keyboard(event_loop, &key_event);
            }
            WindowEvent::RedrawRequested => {
                let redraw_started = Instant::now();
                let (request_to_redraw_us, redraw_request_reason) =
                    self.state.shell.take_redraw_request_timing(redraw_started);
                self.run_frame(
                    event_loop,
                    window,
                    redraw_started,
                    request_to_redraw_us,
                    redraw_request_reason,
                );
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Taken before the pump starts, so the handover never settles early.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        self.keyboard_handover.pump_starting(host_time::now_nanos());
        if self.window.is_none() {
            return;
        }
        self.state
            .shell
            .gameplay_input_trace
            .finish_batch_if_enabled(self.state.screens.current_screen);
        let flushed = match self.flush_due_input_events(event_loop, true) {
            Ok(flushed) => flushed,
            Err(e) => {
                error!("Failed to handle debounced input before wait: {e}");
                event_loop.exit();
                return;
            }
        };
        // Input dispatch can replace the window. Borrow the current one only
        // after dispatch, avoiding an Arc round trip on every guard poll.
        let interval_state = self.redraw_interval_state();
        if flushed && interval_state.interval.is_none() {
            self.request_redraw_if_needed("input_debounce");
        }
        if self.gameplay_preload_holds_frame() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + GAMEPLAY_PRELOAD_POLL_INTERVAL,
            ));
            return;
        }
        let plan = self
            .state
            .shell
            .frame_loop
            .plan_wait(Instant::now(), interval_state);
        self.log_frame_loop_mode(plan.mode);
        if let Some(reason) = plan.redraw_reason {
            self.request_redraw_if_needed(reason);
        }
        match plan.control {
            FrameWaitControl::Poll => event_loop.set_control_flow(ControlFlow::Poll),
            FrameWaitControl::Wait => event_loop.set_control_flow(ControlFlow::Wait),
            FrameWaitControl::WaitUntil(deadline) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.apply_pending_pad_config_commands();
        self.fsr_monitor.shutdown_snek();
        self.fsr_monitor.flush_pending_saves();
        deadsync_reflex::shutdown();
        if let Err(error) = self.state.shell.fullscreen_state.restore() {
            warn!("Failed to restore desktop on exit: {error}");
        }
        config::runtime::flush_pending_saves();
        // The worker closes its socket so the page sees the game leave now.
        self.requestline.shutdown();
        if let Some(backend) = &mut self.backend {
            self.dynamic_media
                .destroy_assets(&mut self.asset_manager, backend);
            let mut textures = self.asset_manager.take_textures();
            backend.dispose_textures(&mut textures);
            backend.cleanup();
        }
    }
}

/// Install each service's paths before config loads or workers start.
/// The shell retains the full layout; services receive only their own roots.
pub fn init_paths(dirs: &AppDirs) -> Result<(), &'static str> {
    use deadsync_simfile::media::{BG_ANIMATIONS_DIR, RANDOM_MOVIES_DIR, SONG_MOVIES_DIR};
    let cwd = std::env::current_dir().ok();
    let media_roots = |name| dirs.media_roots(name, cwd.as_deref());
    if let Err(error) = crate::workshop::migrate(
        &dirs.workshop_dir(cwd.as_deref()),
        &media_roots("noteskin-packs"),
    ) {
        deadlib_log::warn!("Cannot relocate HURG-IIDX's Workshop: {error}");
    }
    deadsync_config::runtime::init_paths(dirs.config_path(), dirs.judgment_palettes_path())?;
    deadsync_assets::init_paths(dirs.asset_paths(cwd.as_deref()))?;
    deadsync_profile::app_runtime::init_paths(
        dirs.profiles_root(),
        dirs.default_player_options_path(),
        dirs.pad_config_path(),
    )?;
    deadsync_simfile::app_runtime::init_paths(
        deadsync_simfile::app_runtime::ScanPaths {
            song_cache: dirs.song_cache_dir(),
            extra_songs: dirs.extra_song_roots(),
            extra_courses: dirs.extra_course_roots(),
            autogen_courses: dirs.courses_dir(),
            song_movies: media_roots(SONG_MOVIES_DIR),
            random_movies: media_roots(RANDOM_MOVIES_DIR),
            bg_animations: media_roots(BG_ANIMATIONS_DIR),
        },
        deadsync_audio_stream::music_length_seconds,
    )?;
    deadsync_online::runtime::init_paths(
        dirs.downloads_dir(),
        dirs.songs_dir(),
        dirs.unlock_cache_path(),
    )?;
    deadsync_updater::init_cache_dir(dirs.cache_dir.clone())
}

/// Load machine settings and apply the initial overscan to presentation.
pub fn load_config() -> config::runtime_state::PublishedConfigEffects {
    let effects = config::runtime_load::load();
    let (translate_x, translate_y, add_width, add_height) = effects.overscan;
    space::set_overscan(translate_x, translate_y, add_width, add_height);
    effects
}

/// Load local profiles after the machine settings have been loaded.
pub fn load_profiles() {
    profile_data::app_runtime::initialize_machine_player_defaults(
        &crate::local_profiles::machine_player_options_fallback(),
    );
    profile_data::app_runtime::load_profiles(
        crate::local_profiles::configured_default_profiles(),
        config::runtime_update::update_default_profiles,
    );
}

pub fn run(
    dirs: AppDirs,
    audio: deadsync_audio_stream::AudioControl,
    music_clock: deadsync_audio_stream::MusicClock,
    live_case: Option<crate::live_case::LiveCase>,
    mount: impl FnOnce(&config::app_config::Config) -> ThemeMount,
) -> Result<(), Box<dyn std::error::Error>> {
    let (config_generation, config) = config::runtime::snapshot();
    let show_stats_mode = config.show_stats_mode.min(2);
    let color_index = config.theme_color;
    let profile_data = profile::get();
    let event_loop: EventLoop<UserEvent> = EventLoop::<UserEvent>::with_user_event().build()?;
    let mut app = App::new(
        dirs,
        show_stats_mode,
        color_index,
        config_generation,
        config,
        profile_data,
        audio,
        music_clock,
        live_case,
        mount(&config),
    );

    // Spawn background input backend threads; all input stays decoupled from frame rate.
    let proxy = event_loop.create_proxy();
    // Raw input backends default to "unfocused" until init_graphics seeds the
    // real focus state from the created window. This prevents global keyboard
    // input (e.g. Win32 RawInput RIDEV_INPUTSINK, evdev, IOHID) from being
    // routed into the game while it is launched into the background.
    app.sync_gameplay_input_capture();
    let (smx_p1_serial, smx_p2_serial) = config::runtime::smx_pad_assignment();
    if app.live_case.is_none() {
        launch_input_backends(
            proxy,
            app.pending_inputs.clone(),
            InputBackendConfig {
                data_dir: app.dirs.data_dir.clone(),
                #[cfg(target_os = "windows")]
                windows_pad_backend: config.windows_gamepad_backend,
                smx_input: config.smx_input,
                smx_p1_serial,
                smx_p2_serial,
            },
        );
    }
    event_loop.run_app(&mut app)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameScreenStepContext {
    current_screen: CurrentScreen,
    transition_step_screen: bool,
    gameplay_offset_prompt_active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameScreenStepPlan {
    step_screen: bool,
}

#[inline(always)]
const fn frame_screen_step_plan(context: FrameScreenStepContext) -> FrameScreenStepPlan {
    FrameScreenStepPlan {
        step_screen: context.transition_step_screen
            && !(matches!(context.current_screen, CurrentScreen::Gameplay)
                && context.gameplay_offset_prompt_active),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_chart::{ArrowStats, ChartData, SongData, StaminaCounts, TechCounts};
    use deadsync_theme_simply_love::screens::evaluation;

    #[test]
    fn screen_step_follows_transition_gate() {
        assert_eq!(
            frame_screen_step_plan(FrameScreenStepContext {
                current_screen: CurrentScreen::SelectMusic,
                transition_step_screen: false,
                gameplay_offset_prompt_active: false,
            }),
            FrameScreenStepPlan { step_screen: false }
        );
        assert_eq!(
            frame_screen_step_plan(FrameScreenStepContext {
                current_screen: CurrentScreen::SelectMusic,
                transition_step_screen: true,
                gameplay_offset_prompt_active: false,
            }),
            FrameScreenStepPlan { step_screen: true }
        );
    }

    #[test]
    fn gameplay_offset_prompt_blocks_only_gameplay_screen_step() {
        assert_eq!(
            frame_screen_step_plan(FrameScreenStepContext {
                current_screen: CurrentScreen::Gameplay,
                transition_step_screen: true,
                gameplay_offset_prompt_active: true,
            }),
            FrameScreenStepPlan { step_screen: false }
        );
        assert_eq!(
            frame_screen_step_plan(FrameScreenStepContext {
                current_screen: CurrentScreen::Evaluation,
                transition_step_screen: true,
                gameplay_offset_prompt_active: true,
            }),
            FrameScreenStepPlan { step_screen: true }
        );
    }

    #[test]
    fn select_music_frame_holds_only_after_entry_request_until_preload_ready() {
        assert!(holds_select_music_frame(
            CurrentScreen::SelectMusic,
            true,
            false
        ));
        assert!(!holds_select_music_frame(
            CurrentScreen::SelectMusic,
            false,
            false
        ));
        assert!(!holds_select_music_frame(
            CurrentScreen::SelectMusic,
            true,
            true
        ));
        assert!(!holds_select_music_frame(
            CurrentScreen::Gameplay,
            true,
            false
        ));
    }

    #[test]
    fn pack_save_marks_only_written_outcomes_applied() {
        let outcome = |name: &str, status| sync_offset::SongOffsetSaveOutcome {
            simfile_path: PathBuf::from(name),
            delta_seconds: 0.001,
            changed_tags: usize::from(matches!(
                &status,
                sync_offset::SongOffsetSaveStatus::Saved
                    | sync_offset::SongOffsetSaveStatus::CacheRefreshFailed(_)
            )),
            status,
        };
        let summary = sync_offset::SongOffsetSaveSummary {
            outcomes: vec![
                outcome("saved.ssc", sync_offset::SongOffsetSaveStatus::Saved),
                outcome(
                    "readonly.ssc",
                    sync_offset::SongOffsetSaveStatus::SkippedReadOnly,
                ),
                outcome(
                    "failed.ssc",
                    sync_offset::SongOffsetSaveStatus::WriteFailed("test".to_string()),
                ),
                outcome(
                    "reload-failed.ssc",
                    sync_offset::SongOffsetSaveStatus::CacheRefreshFailed("test".to_string()),
                ),
            ],
            ..sync_offset::SongOffsetSaveSummary::default()
        };

        let written = written_song_offset_changes(&summary);
        assert_eq!(written.len(), 2);
        assert_eq!(written[0].simfile_path, Path::new("saved.ssc"));
        assert_eq!(written[1].simfile_path, Path::new("reload-failed.ssc"));
    }

    #[test]
    fn options_restores_main_row_only_from_standalone_main_list_children() {
        for from_main in [false, true] {
            for screen in [CurrentScreen::ManageLocalProfiles, CurrentScreen::Credits] {
                assert!(options_entry_restores_main_selection(screen, from_main));
            }
            for screen in [CurrentScreen::Mappings, CurrentScreen::Input] {
                assert_eq!(
                    options_entry_restores_main_selection(screen, from_main),
                    from_main,
                );
            }
            for screen in [
                CurrentScreen::Menu,
                CurrentScreen::ConfigurePads,
                CurrentScreen::TestLights,
                CurrentScreen::SmxAssignPads,
            ] {
                assert!(!options_entry_restores_main_selection(screen, from_main));
            }
        }
    }

    #[test]
    fn song_play_returns_reuse_the_music_wheel() {
        for screen in [
            CurrentScreen::Gameplay,
            CurrentScreen::Practice,
            CurrentScreen::Evaluation,
        ] {
            assert!(resumes_music_wheel(screen));
        }

        for screen in [
            CurrentScreen::Menu,
            CurrentScreen::PlayerOptions,
            CurrentScreen::EvaluationSummary,
        ] {
            assert!(!resumes_music_wheel(screen));
        }
    }

    #[test]
    fn gameplay_work_caps_defer_unrelated_integration() {
        assert_eq!(
            frame_work::screen_caps(CurrentScreen::Gameplay),
            frame_work::ONLINE_VIEW
        );
        assert_eq!(frame_work::screen_caps(CurrentScreen::Practice), 0);
    }

    #[test]
    fn gameplay_background_owns_shared_banner_video_decoder() {
        let shared = Path::new("Abracadabra-bn.mp4");
        let pack = Path::new("pack-banner.mp4");
        let visible = [shared, pack];

        assert_eq!(
            independent_banner_video_paths(&visible, Some(shared)).as_slice(),
            [pack]
        );
        assert_eq!(
            independent_banner_video_paths(&visible, None).as_slice(),
            visible
        );
    }

    #[test]
    fn menu_work_caps_match_screen_ownership() {
        let options = frame_work::screen_caps(CurrentScreen::Options);
        assert_ne!(options & frame_work::OPTIONS_VIEW, 0);
        assert_ne!(options & frame_work::CONTENT_RELOAD, 0);
        assert_eq!(options & frame_work::ONLINE_VIEW, 0);

        let select_music = frame_work::screen_caps(CurrentScreen::SelectMusic);
        assert_ne!(select_music & frame_work::SELECT_MUSIC_VIEW, 0);
        assert_eq!(select_music & frame_work::SELECT_COURSE_VIEW, 0);

        let select_course = frame_work::screen_caps(CurrentScreen::SelectCourse);
        assert_ne!(select_course & frame_work::SELECT_COURSE_VIEW, 0);
        assert_eq!(select_course & frame_work::SELECT_MUSIC_VIEW, 0);

        let evaluation = frame_work::screen_caps(CurrentScreen::Evaluation);
        assert_ne!(evaluation & frame_work::ONLINE_VIEW, 0);
        assert_ne!(evaluation & frame_work::ASYNC_RESULTS, 0);
        assert_eq!(evaluation & frame_work::CONTENT_RELOAD, 0);

        // The browser's own work runs on the browser alone, not on every
        // screen that shares a bit with it.
        let browser = frame_work::screen_caps(CurrentScreen::ContentBrowser);
        assert_ne!(browser & frame_work::CONTENT_BROWSER_VIEW, 0);
        assert_ne!(browser & frame_work::CONTENT_RELOAD, 0);
        for screen in [
            CurrentScreen::Menu,
            CurrentScreen::Options,
            CurrentScreen::SelectMusic,
        ] {
            assert_eq!(
                frame_work::screen_caps(screen) & frame_work::CONTENT_BROWSER_VIEW,
                0
            );
        }
    }

    #[test]
    fn retained_runtime_views_invalidate_only_on_their_screen_entry() {
        assert_eq!(
            screen_entry_runtime_views(CurrentScreen::Evaluation),
            EVALUATION_RUNTIME_VIEWS
        );
        assert_eq!(
            screen_entry_runtime_views(CurrentScreen::SelectMusic),
            SELECT_MUSIC_RUNTIME_VIEWS
        );
        assert_eq!(
            screen_entry_runtime_views(CurrentScreen::SelectCourse),
            SELECT_COURSE_RUNTIME_VIEWS
        );
        assert_eq!(screen_entry_runtime_views(CurrentScreen::Menu), 0);
        assert_eq!(screen_entry_runtime_views(CurrentScreen::Gameplay), 0);
    }

    #[test]
    fn frame_policy_stays_compact() {
        assert!(
            std::mem::size_of::<FramePolicy>() * 2
                < std::mem::size_of::<config::app_config::Config>(),
            "frame policy must stay less than half the full config size"
        );
    }

    #[test]
    fn frame_policy_compiles_live_config_values() {
        let config = config::app_config::Config {
            smx_input: true,
            smx_panel_lights: true,
            show_video_backgrounds: false,
            show_select_music_banners: false,
            show_version_overlay: false,
            ..Default::default()
        };
        let policy = FramePolicy::from_config(&config);

        assert!(policy.smx.input);
        assert!(policy.lights.smx_panel_lights);
        assert!(!policy.show_video_backgrounds);
        assert!(policy.theme_background_video.is_none());
        assert!(!policy.show_select_music_banners);
        assert!(!policy.show_version_overlay);
        assert_eq!(policy.visual, SimplyLoveVisualPolicyView::from_config(&config));
    }

    #[test]
    fn select_course_policy_compiles_only_runtime_inputs() {
        let config = config::app_config::Config {
            show_random_courses: false,
            show_most_played_courses: false,
            music_wheel_switch_speed: 23,
            global_offset_seconds: 0.025,
            three_key_navigation: true,
            only_dedicated_menu_buttons: true,
            translated_titles: false,
            enable_groovestats: false,
            enable_arrowcloud: false,
            auto_populate_gs_scores: true,
            ..Default::default()
        };
        let policy = SelectCourseFramePolicy::from_config(&config);

        assert!(!policy.context.show_random_courses);
        assert!(!policy.context.show_most_played_courses);
        assert_eq!(policy.context.music_wheel_switch_speed, 23);
        assert_eq!(policy.context.global_offset_seconds, 0.025);
        assert!(policy.context.dedicated_three_key_nav);
        assert!(!policy.wheel.translated_titles);
        assert_eq!(policy.profile_policy(), (false, false, true));
    }

    #[test]
    fn wheel_banner_path_owns_shared_pack_banner_for_shell_command() {
        let banner: Arc<Path> = Arc::from(PathBuf::from("Packs/Test/banner.png"));
        let entry = MusicWheelEntry::PackHeader {
            name: Arc::from("Test"),
            original_index: 0,
            banner_path: Some(Arc::clone(&banner)),
            song_count: 0,
            pack_key: Some(Arc::from("Test")),
            parent_series: None,
        };

        assert_eq!(
            wheel_banner_path(Some(&entry)),
            Some(PathBuf::from("Packs/Test/banner.png"))
        );
        assert_eq!(wheel_banner_path(None), None);
    }

    fn test_chart(hash: &str) -> ChartData {
        test_chart_with("dance-single", "Hard", hash)
    }

    fn test_chart_with(chart_type: &str, difficulty: &str, hash: &str) -> ChartData {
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
            short_hash: hash.to_string(),
            stats: ArrowStats::default(),
            tech_counts: TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: StaminaCounts::default(),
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
        }
    }

    fn test_song(path: &str, offset: f32, hashes: [&str; 2]) -> SongData {
        SongData {
            simfile_path: PathBuf::from(path),
            title: "Song".to_string(),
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
            offset,
            sample_start: None,
            sample_length: None,
            min_bpm: 120.0,
            max_bpm: 120.0,
            normalized_bpms: "120.000".to_string(),
            song_timing: None,
            music_length_seconds: 0.0,
            first_second: 0.0,
            total_length_seconds: 0,
            precise_last_second_seconds: 0.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: None,
            last_second_hint: 0.0,
            charts: vec![test_chart(hashes[0]), test_chart(hashes[1])],
        }
    }

    #[test]
    fn music_preferences_snap_missing_medium() {
        let chart_type = SelectMusicSessionView::default().play_style.chart_type();
        let mut song = test_song("song.ssc", 0.0, ["hard", "unused"]);
        song.charts = vec![test_chart_with(chart_type, "Hard", "hard")];

        let mut state = select_music::init_placeholder();
        state.entries = vec![MusicWheelEntry::Song(Arc::new(song))];
        apply_music_preferences(&mut state, 2, 2);

        assert_eq!(state.selected_steps_index, 3);
        assert_eq!(state.p2_selected_steps_index, 3);
        assert_eq!(state.preferred_difficulty_index, 2);
    }

    fn profile_music_session(
        play_style: profile_data::PlayStyle,
        player_side: profile_data::PlayerSide,
    ) -> SelectMusicSessionView {
        SelectMusicSessionView {
            play_style,
            player_side,
            joined: std::array::from_fn(|side| {
                play_style.is_versus() || side == profile_data::player_side_index(player_side)
            }),
            guest: [true; MAX_PLAYERS],
            music_rate: 1.0,
        }
    }

    fn sync_profile_music_session(
        state: &mut select_music::State,
        session: SelectMusicSessionView,
    ) {
        select_music::sync_runtime_view(
            state,
            deadsync_theme_simply_love::views::SelectMusicRuntimeView {
                session: Some(session),
                ..Default::default()
            },
        );
    }

    fn profile_music_state(session: SelectMusicSessionView) -> select_music::State {
        let mut song = test_song("song.ssc", 0.0, ["easy", "expert"]);
        song.charts = vec![
            test_chart_with(session.play_style.chart_type(), "Easy", "easy"),
            test_chart_with(session.play_style.chart_type(), "Challenge", "expert"),
        ];
        for chart in &mut song.charts {
            chart.music_path = Some(PathBuf::from("song.ogg"));
        }
        let mut state = select_music::init_placeholder();
        sync_profile_music_session(&mut state, session);
        state.entries = vec![MusicWheelEntry::Song(Arc::new(song))];
        state.selected_steps_index = 4;
        state.preferred_difficulty_index = 4;
        state.p2_selected_steps_index = 1;
        state.p2_preferred_difficulty_index = 1;
        select_music::prime_displayed_chart_data(&mut state);
        state
    }

    fn apply_test_music_profile_selection(
        state: &mut select_music::State,
        previous: SelectMusicSessionView,
        selected: SelectMusicSessionView,
        changed_profiles: [bool; MAX_PLAYERS],
        preferred_difficulties: [usize; MAX_PLAYERS],
    ) {
        let updates = prepare_music_profile_selection(
            state,
            previous,
            selected,
            changed_profiles,
            preferred_difficulties,
        );
        sync_profile_music_session(state, selected);
        select_music::apply_profile_preferences(state, updates);
    }

    #[test]
    fn music_profile_selection_retains_physical_charts_when_players_unjoin_and_rejoin() {
        use profile_data::{PlayStyle, PlayerSide};
        for (single, versus) in [
            (PlayStyle::Single, PlayStyle::Versus),
            (PlayStyle::PumpSingle, PlayStyle::PumpVersus),
        ] {
            let both = profile_music_session(versus, PlayerSide::P1);
            let solo_p2 = profile_music_session(single, PlayerSide::P2);
            let mut state = profile_music_state(both);
            state.selected_steps_index = 1;
            state.preferred_difficulty_index = 1;
            state.p2_selected_steps_index = 4;
            state.p2_preferred_difficulty_index = 4;
            select_music::prime_displayed_chart_data(&mut state);

            apply_test_music_profile_selection(&mut state, both, solo_p2, [false; 2], [2; 2]);
            assert_eq!(
                (state.selected_steps_index, state.preferred_difficulty_index),
                (4, 4)
            );

            apply_test_music_profile_selection(&mut state, solo_p2, both, [true, false], [2; 2]);
            assert_eq!(
                (state.selected_steps_index, state.p2_selected_steps_index),
                (1, 4)
            );
            assert_eq!(
                (
                    state.preferred_difficulty_index,
                    state.p2_preferred_difficulty_index
                ),
                (2, 4)
            );
        }
    }

    #[test]
    fn music_profile_selection_preserves_current_charts_when_switching_to_guest() {
        use profile_data::{PlayStyle, PlayerSide};
        let guest = profile_music_session(PlayStyle::Versus, PlayerSide::P1);
        let local = SelectMusicSessionView {
            guest: [false; 2],
            ..guest
        };
        for (selected, changed) in [(guest, [true; 2]), (local, [false; 2])] {
            let mut state = profile_music_state(local);
            apply_test_music_profile_selection(&mut state, local, selected, changed, [2; 2]);
            assert_eq!(
                (state.selected_steps_index, state.p2_selected_steps_index),
                (4, 1)
            );
            assert_eq!(
                (
                    state.preferred_difficulty_index,
                    state.p2_preferred_difficulty_index
                ),
                (4, 1)
            );
        }
    }

    #[test]
    fn music_profile_selection_applies_local_preferences_only_to_changed_physical_side() {
        use profile_data::{PlayStyle, PlayerSide};
        for style in [PlayStyle::Single, PlayStyle::Versus, PlayStyle::PumpVersus] {
            for side in [PlayerSide::P1, PlayerSide::P2] {
                let guest = profile_music_session(style, side);
                let local = SelectMusicSessionView {
                    guest: [false; 2],
                    ..guest
                };
                let mut state = profile_music_state(guest);
                let mut changed = [false; 2];
                changed[profile_data::player_side_index(side)] = true;
                apply_test_music_profile_selection(&mut state, guest, local, changed, [2, 4]);
                let expected = match (style.is_versus(), side) {
                    (true, PlayerSide::P1) => (1, 1),
                    (true, PlayerSide::P2) => (4, 4),
                    (false, PlayerSide::P1) => (1, 1),
                    (false, PlayerSide::P2) => (4, 1),
                };
                assert_eq!(
                    (state.selected_steps_index, state.p2_selected_steps_index),
                    expected
                );
            }
        }
    }

    #[test]
    fn music_profile_selection_new_solo_guest_starts_on_first_available_chart() {
        use profile_data::{PlayStyle, PlayerSide};
        for (old_side, new_side) in [
            (PlayerSide::P1, PlayerSide::P2),
            (PlayerSide::P2, PlayerSide::P1),
        ] {
            let previous = profile_music_session(PlayStyle::Single, old_side);
            let selected = profile_music_session(PlayStyle::Single, new_side);
            let mut state = profile_music_state(previous);
            apply_test_music_profile_selection(&mut state, previous, selected, [false; 2], [2; 2]);
            assert_eq!(
                (state.selected_steps_index, state.preferred_difficulty_index),
                (1, 2)
            );
        }
    }

    fn test_score_info(
        song: Arc<SongData>,
        side: profile_data::PlayerSide,
        hash: &str,
        speed_mod: ScrollSpeedSetting,
        music_rate: f32,
    ) -> crate::session_results::EvaluationScoreView {
        deadsync_theme::views::EvaluationView {
            song: song.clone(),
            chart: Arc::new(test_chart(hash)),
            course_graph_stages: Vec::new(),
            side,
            profile_name: String::new(),
            score_valid: true,
            disqualified: false,
            expected_groovestats_submit: false,
            expected_arrowcloud_submit: false,
            groovestats: score_data::GrooveStatsEvalState::default(),
            itl: score_data::ItlEvalState::default(),
            judgment_counts: [0; judgment_rules::JUDGE_GRADE_COUNT],
            score_percent: 0.0,
            numeric_score: 0,
            radar_achievement: None,
            stages_passed: 0,
            earned_grade_points: 0,
            possible_grade_points: 0,
            grade: score_data::Grade::Tier01,
            speed_mod,
            mods_text: {
                let profile = profile::get_for_side(side);
                profile_data::evaluation_mods_text(&profile, speed_mod)
            },
            max_combo: 0,
            combo_runs: Arc::from([]),
            jumps: [0, 0],
            hands_achieved: 0,
            hands_total: 0,
            holds_held: 0,
            holds_held_for_score: 0,
            dropped_hold_or_roll: false,
            holds_total: 0,
            rolls_held: 0,
            rolls_held_for_score: 0,
            rolls_total: 0,
            mines_hit_for_score: 0,
            mines_avoided: 0,
            mines_total: 0,
            timing: timing_rules::TimingStats::default(),
            arrow_timing: deadsync_rules::timing::ArrowTimingStats::default(),
            scatter: Vec::new(),
            scatter_worst_window_ms: 45.0,
            histogram: timing_rules::HistogramMs::default(),
            graph_first_second: 0.0,
            graph_last_second: song.precise_last_second(),
            music_rate,
            life_history: Vec::new(),
            steps_life: Default::default(),
            fail_time: None,
            window_counts: timing_rules::WindowCounts::default(),
            window_counts_10ms: timing_rules::WindowCounts::default(),
            ex_score_percent: 0.0,
            hard_ex_score_percent: 0.0,
            calories_burned: 0.0,
            column_judgments: SmallVec::default(),
            noteskin: None,
            show_fa_plus_window: false,
            show_ex_score: false,
            show_hard_ex_score: false,
            show_fa_plus_pane: false,
            track_early_judgments: false,
            dim_post_fail_scatter: true,
            golf_score: None,
            golf_par: None,
            disabled_timing_windows: [false; 5],
            machine_records: Vec::new(),
            machine_record_highlight_rank: None,
            personal_records: Vec::new(),
            personal_record_highlight_rank: None,
            show_machine_personal_split: false,
        }
    }

    fn test_song_with_duration(path: &str, hash: &str, seconds: f32) -> Arc<SongData> {
        let mut song = test_song(path, 0.0, [hash, hash]);
        song.music_length_seconds = seconds;
        song.total_length_seconds = seconds.round() as i32;
        song.precise_last_second_seconds = seconds;
        Arc::new(song)
    }

    #[test]
    fn evaluation_barely_animates_while_graph_actors_stay_cached() {
        use deadlib_present::actors::Actor;
        use deadsync_profile::{PlayStyle, PlayerSide};
        use deadsync_theme_simply_love::views::EvaluationContextView;

        let assets = RenderAssets::new();
        let label = deadsync_theme_simply_love::i18n::tr("Evaluation", "Barely");
        for (style, side) in [
            (PlayStyle::Single, PlayerSide::P1),
            (PlayStyle::Single, PlayerSide::P2),
            (PlayStyle::Versus, PlayerSide::P1),
        ] {
            let mut score = test_score_info(
                test_song_with_duration("barely.ssc", "barely", 100.0),
                side,
                "barely",
                ScrollSpeedSetting::default(),
                1.0,
            );
            score.life_history = vec![(0.0, 0.5), (50.0, 0.05), (100.0, 0.5)];
            let second = style.is_versus().then(|| {
                let mut second = score.clone();
                second.side = PlayerSide::P2;
                second
            });
            let mut state = evaluation::init_from_score_info(
                [Some(score), second],
                None,
                100.0,
                EvaluationContextView {
                    play_style: style,
                    player_side: side,
                    ..Default::default()
                },
            );
            let count = if style.is_versus() { 2 } else { 1 };
            let mut cached_graphs = Vec::new();
            for (elapsed_us, alpha) in [
                (0_i64, 0.0),
                (2_100_000, 0.25),
                (2_600_000, 1.0),
                (3_000_000, 1.0),
            ] {
                state.screen_elapsed = elapsed_us as f32 / 1e6;
                let actors = evaluation::get_actors(&state, &assets);
                let graphs: Vec<_> = actors
                    .iter()
                    .filter_map(|actor| match actor {
                        Actor::SharedFrame {
                            z: 101, children, ..
                        } => Some(Arc::clone(children)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(graphs.len(), count);
                if !cached_graphs.is_empty() {
                    for (previous, current) in cached_graphs.iter().zip(&graphs) {
                        assert!(Arc::ptr_eq(previous, current), "static graph was rebuilt");
                    }
                }
                cached_graphs = graphs;
                let markers: Vec<_> = actors
                    .iter()
                    .filter_map(|actor| match actor {
                        Actor::Text {
                            content,
                            color,
                            offset,
                            ..
                        } if content.as_str() == label.as_ref() => Some((color[3], offset)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    markers.len(),
                    count,
                    "missing marker for {style:?}/{side:?}"
                );
                for (actual, _) in &markers {
                    assert!((actual - alpha).abs() < 0.00001, "at {elapsed_us}us");
                }
                if style.is_versus() {
                    assert!((markers[1].1[0] - markers[0].1[0] - 310.0).abs() < 0.0001);
                }
            }
        }
    }

    fn test_course_stage(song: Arc<SongData>) -> CourseStageRuntime {
        CourseStageRuntime {
            song,
            steps_index: [0; MAX_PLAYERS],
            jumps: [0; MAX_PLAYERS],
            preferred_difficulty_index: [0; MAX_PLAYERS],
            modifiers: String::new(),
            gain_seconds: 0.0,
            gain_lives: -1,
        }
    }

    fn test_player_stage_summary(
        chart: Arc<ChartData>,
        grade: score_data::Grade,
        score_percent: f64,
        earned_grade_points: i32,
        possible_grade_points: i32,
    ) -> stage_stats::PlayerStageSummary {
        stage_stats::PlayerStageSummary {
            judgment_counts: [0; 6],
            column_judgments: deadsync_score::ColumnJudgmentList::new(),
            fail_stream_progress: None,
            profile_name: "P1".to_string(),
            chart,
            score_valid: true,
            disqualified: false,
            groovestats: score_data::GrooveStatsEvalState::default(),
            itl: score_data::ItlEvalState::default(),
            grade,
            score_percent,
            numeric_score: 0,
            radar_achievement: None,
            stages_passed: u32::from(grade != score_data::Grade::Failed),
            earned_grade_points,
            possible_grade_points,
            ex_score_percent: 100.0,
            hard_ex_score_percent: 100.0,
            max_combo: 20,
            combo_runs: Arc::from([]),
            jumps: [0, 0],
            hands_achieved: 1,
            hands_total: 1,
            holds_held: 2,
            holds_held_for_score: 2,
            dropped_hold_or_roll: false,
            holds_total: 2,
            rolls_held: 1,
            rolls_held_for_score: 1,
            rolls_total: 1,
            mines_hit_for_score: 0,
            mines_avoided: 3,
            mines_total: 3,
            notes_hit: 20,
            calories_burned: 12.5,
            window_counts: timing_rules::WindowCounts {
                w0: 20,
                ..Default::default()
            },
            window_counts_10ms: timing_rules::WindowCounts {
                w0: 16,
                w1: 4,
                ..Default::default()
            },
            timing: timing_rules::TimingStats {
                mean_abs_ms: 10.0,
                mean_ms: 10.0,
                stddev_ms: 0.0,
                max_abs_ms: 10.0,
            },
            arrow_timing: deadsync_rules::timing::ArrowTimingStats::default(),
            scatter: vec![timing_rules::ScatterPoint {
                time_sec: 12.0,
                offset_ms: Some(10.0),
                direction_code: 1,
                miss_because_held: false,
                row_index: 0,
                quantization_idx: 0,
                parity_foot: timing_rules::ScatterFoot::Unknown,
            }],
            scatter_worst_window_ms: 45.0,
            histogram: timing_rules::HistogramMs {
                bins: vec![(10, 1)],
                smoothed: Vec::new(),
                max_count: 1,
                worst_observed_ms: 10.0,
                worst_window_ms: 45.0,
            },
            graph_first_second: 0.0,
            graph_last_second: 60.0,
            life_history: vec![(0.0, 1.0), (60.0, 0.0)],
            steps_life: Default::default(),
            fail_time: Some(60.0),
            show_w0: true,
            show_ex_score: true,
            show_hard_ex_score: true,
            show_fa_plus_pane: true,
            track_early_judgments: true,
            dim_post_fail_scatter: true,
            golf_score: None,
            golf_par: None,
        }
    }

    #[test]
    fn course_eval_final_on_completion_or_failure() {
        assert!(!stage_stats::course_eval_is_final(1, 3, false));
        assert!(stage_stats::course_eval_is_final(1, 3, true));
        assert!(stage_stats::course_eval_is_final(3, 3, false));
    }

    #[test]
    fn course_summary_uses_trail_totals_and_keeps_timing_graphs() {
        crate::tests::init_paths();
        let song_a = test_song_with_duration("Songs/Test/a.ssc", "a", 60.0);
        let song_b = test_song_with_duration("Songs/Test/b.ssc", "b", 90.0);
        let mut chart = test_chart("stage-a");
        chart.step_artist = "Stage Artist".to_string();
        chart.description = "Stage Description".to_string();
        chart.chart_name = "Stage Chart Name".to_string();
        let chart = Arc::new(chart);
        let mut stage_players: [Option<stage_stats::PlayerStageSummary>; MAX_PLAYERS] =
            std::array::from_fn(|_| None);
        stage_players[0] = Some(test_player_stage_summary(
            chart,
            score_data::Grade::Failed,
            1.0,
            500,
            500,
        ));

        let mut course_display_totals = [CourseDisplayTotals::default(); MAX_PLAYERS];
        course_display_totals[0] = CourseDisplayTotals {
            possible_grade_points: 1000,
            total_steps: 40,
            holds_total: 4,
            rolls_total: 2,
            mines_total: 6,
        };
        let course = CourseRunState {
            endless_source: None,
            song: {
                let mut song = song_a.as_ref().clone();
                song.title = "Test Course".into();
                song.banner_path = None;
                Arc::new(song)
            },
            run: CourseRun {
                path: PathBuf::from("Courses/Test.crs"),
                score_hash: "course-hash".to_string(),
                course_difficulty_name: "Hard".to_string(),
                course_meter: Some(12),
                course_type: deadsync_rules::course::CourseType::Nonstop,
                lives: -1,
                stages: vec![test_course_stage(song_a.clone()), test_course_stage(song_b)],
                course_display_totals,
                progress: CourseProgress::new(1),
            },
            stage_summaries: vec![stage_stats::StageSummary {
                song: song_a,
                music_rate: 1.0,
                duration_seconds: 60.0,
                players: stage_players,
            }],
        };

        let summary = build_course_summary_stage(&course).expect("course summary");
        let player = summary.players[0].as_ref().expect("P1 summary");
        assert!((summary.duration_seconds - 150.0).abs() <= f32::EPSILON);
        assert!((player.score_percent - 0.5).abs() <= f64::EPSILON);
        assert_eq!(player.earned_grade_points, 500);
        assert_eq!(player.possible_grade_points, 1000);
        assert_eq!(player.holds_total, 4);
        assert_eq!(player.rolls_total, 2);
        assert_eq!(player.mines_total, 6);
        assert_eq!(player.grade, score_data::Grade::Failed);
        assert!(player.chart.step_artist.is_empty());
        assert!(player.chart.description.is_empty());
        assert!(player.chart.chart_name.is_empty());
        assert_eq!(player.scatter.len(), 1);
        assert!(!player.histogram.bins.is_empty());
        assert!((player.timing.mean_ms - 10.0).abs() <= f32::EPSILON);

        let course_page =
            score_info_from_stage(&summary, profile_data::PlayerSide::P1).expect("course page");
        let song_page =
            score_info_from_stage(&course.stage_summaries[0], profile_data::PlayerSide::P1)
                .expect("song page");
        assert!((course_page.score_percent - 0.5).abs() <= f64::EPSILON);
        assert!((song_page.score_percent - 1.0).abs() <= f64::EPSILON);
        assert!(!course_page.histogram.bins.is_empty());
        assert_eq!(course_page.scatter.len(), 1);
    }

    #[test]
    fn routine_course_saves_and_highlights_only_the_shared_master_result() {
        crate::tests::init_paths();
        let song = test_song_with_duration("Songs/Test/a.ssc", "a", 60.0);
        let chart = Arc::new(test_chart("stage-a"));
        let stage = stage_stats::StageSummary {
            song: song.clone(),
            music_rate: 1.0,
            duration_seconds: 60.0,
            players: [
                Some(test_player_stage_summary(
                    chart.clone(),
                    score_data::Grade::Tier01,
                    1.0,
                    100,
                    100,
                )),
                Some(test_player_stage_summary(
                    chart,
                    score_data::Grade::Tier01,
                    0.4,
                    20,
                    50,
                )),
            ],
        };
        // An Endless cycle of two songs that ended after the first.
        let course = CourseRunState {
            endless_source: None,
            song: {
                let mut song = song.as_ref().clone();
                song.title = "Test Course".into();
                song.banner_path = None;
                Arc::new(song)
            },
            run: CourseRun {
                path: PathBuf::from("Courses/Test.crs"),
                score_hash: "routine-course-hash".to_string(),
                course_difficulty_name: "Hard".to_string(),
                course_meter: Some(12),
                course_type: deadsync_rules::course::CourseType::Endless,
                lives: -1,
                stages: vec![test_course_stage(song.clone()), test_course_stage(song)],
                course_display_totals: [
                    CourseDisplayTotals {
                        possible_grade_points: 200,
                        ..CourseDisplayTotals::default()
                    },
                    CourseDisplayTotals {
                        possible_grade_points: 100,
                        ..CourseDisplayTotals::default()
                    },
                ],
                progress: CourseProgress::new(1),
            },
            stage_summaries: vec![stage],
        };
        let summary = build_course_summary_stage(&course).expect("course summary");

        assert!(
            routine_shared_course_player(&course, &summary, profile_data::PlayStyle::Versus)
                .is_none()
        );
        let shared =
            routine_shared_course_player(&course, &summary, profile_data::PlayStyle::Routine)
                .expect("shared result");
        // The played songs only, as each participant's own result.
        assert_eq!(shared.possible_grade_points, 150);
        assert!((shared.score_percent - 0.8).abs() < 1e-12);

        let records = course_summary_records(&summary, Some(&shared));
        assert!(records[0].is_some_and(|record| std::ptr::eq(record, &shared)));
        assert!(records[1].is_none());
        let own = course_summary_records(&summary, None);
        assert!(own[0].is_some() && own[1].is_some());

        let graphs = std::array::from_fn(|_| Vec::new());
        let profiles = course_summary_profiles(
            &summary, profile_data::PlayStyle::Routine, profile_data::PlayerSide::P1,
        );
        let score_info = build_course_summary_score_info(
            &summary,
            Some(&shared),
            &graphs,
            profile_data::PlayStyle::Routine,
            &profiles,
        );
        let [Some(master), Some(partner)] = &score_info else {
            panic!("both course pages");
        };
        // Each page keeps its own percent beside its judgments.
        assert!((master.score_percent - 1.0).abs() < 1e-12);
        assert!((partner.score_percent - 0.4).abs() < 1e-12);
        // Nothing is saved for the partner, so it highlights no record.
        assert!(partner.machine_record_highlight_rank.is_none());
        assert!(partner.personal_record_highlight_rank.is_none());
    }

    #[test]
    fn course_results_accumulate_without_evaluation_pages() {
        let song = test_song_with_duration("Songs/Test/course.ssc", "course", 60.0);
        let player = test_player_stage_summary(
            Arc::new(test_chart("stage")),
            score_data::Grade::Tier01,
            1.0,
            100,
            100,
        );
        let mut first_p2 = player.clone();
        first_p2.column_judgments = vec![
            deadsync_score::ColumnJudgments {
                w0: 1,
                w1: 2,
                early_w1: 1,
                early_total_w0: 1,
                held_miss: 1,
                ..Default::default()
            },
            deadsync_score::ColumnJudgments {
                w2: 3,
                miss: 1,
                early_w2: 2,
                early_total_w2: 2,
                ..Default::default()
            },
        ]
        .into();
        let mut second_p2 = player.clone();
        second_p2.column_judgments = vec![
            deadsync_score::ColumnJudgments {
                w0: 4,
                w3: 5,
                early_w3: 1,
                early_total_w3: 1,
                held_miss: 2,
                ..Default::default()
            },
            deadsync_score::ColumnJudgments::default(),
            deadsync_score::ColumnJudgments {
                w5: 6,
                early_w5: 3,
                early_total_w5: 4,
                ..Default::default()
            },
        ]
        .into();
        let mut ignored_p1 = player;
        ignored_p1.column_judgments = vec![deadsync_score::ColumnJudgments {
            w4: 1000,
            ..Default::default()
        }]
        .into();
        let stages = [
            stage_stats::StageSummary {
                song: song.clone(),
                music_rate: 1.0,
                duration_seconds: 60.0,
                players: [Some(ignored_p1), Some(first_p2)],
            },
            stage_stats::StageSummary {
                song: song.clone(),
                music_rate: 1.0,
                duration_seconds: 60.0,
                players: [None, Some(second_p2)],
            },
        ];
        let course = CourseRunState {
            endless_source: None,
            song: {
                let mut song = song.as_ref().clone();
                song.title = "Test Course".into();
                song.banner_path = None;
                Arc::new(song)
            },
            run: CourseRun {
                path: PathBuf::from("Courses/Test.crs"),
                score_hash: "course-hash".into(),
                course_difficulty_name: "Hard".into(),
                course_meter: Some(12),
                course_type: deadsync_rules::course::CourseType::Nonstop,
                lives: -1,
                stages: vec![test_course_stage(song.clone()), test_course_stage(song)],
                course_display_totals: [CourseDisplayTotals::default(); MAX_PLAYERS],
                progress: CourseProgress::new(1),
            },
            stage_summaries: Vec::new(),
        };
        let mut session = SessionState::new(0, [0; MAX_PLAYERS]);
        session.record_stage_result(stages[0].clone());
        assert_eq!(session.active_stage_number(), 2);
        session.course_run = Some(course.clone());
        assert_eq!(session.active_stage_number(), 1);
        session.record_stage_result(stages[0].clone());
        assert!(session.take_final_course(false).is_none());
        session
            .course_run
            .as_mut()
            .expect("active course")
            .run
            .progress
            .finish_entry(false);
        assert_eq!(session.active_stage_number(), 2);
        session.record_stage_result(stages[1].clone());
        let completed = session.take_final_course(false).expect("completed course");
        assert!(session.course_run.is_none());
        assert_eq!(session.played_stages.len(), 3);
        assert_eq!(session.course_individual_stage_indices, [1, 2]);
        let summary = build_course_summary_stage(&completed).expect("canonical course result");
        let player = summary.players[1].as_ref().expect("P2 result");
        assert_eq!(player.calories_burned, 25.0);
        assert_eq!(player.notes_hit, 40);
        assert_eq!(player.earned_grade_points, 200);
        let columns = &player.column_judgments;
        assert_eq!(columns.len(), 3);
        assert_eq!(columns[0].w0, 5);
        assert_eq!(columns[0].w1, 2);
        assert_eq!(columns[0].w3, 5);
        assert_eq!(columns[0].w4, 0);
        assert_eq!(columns[0].early_w1, 1);
        assert_eq!(columns[0].early_w3, 1);
        assert_eq!(columns[0].early_total_w0, 1);
        assert_eq!(columns[0].early_total_w3, 1);
        assert_eq!(columns[0].held_miss, 3);
        assert_eq!(columns[1].w2, 3);
        assert_eq!(columns[1].miss, 1);
        assert_eq!(columns[1].early_w2, 2);
        assert_eq!(columns[1].early_total_w2, 2);
        assert_eq!(columns[2].w5, 6);
        assert_eq!(columns[2].early_w5, 3);
        assert_eq!(columns[2].early_total_w5, 4);
        // Early failure finalizes from the same data with no evaluation screen.
        let mut failed = SessionState::new(0, [0; MAX_PLAYERS]);
        failed.course_run = Some(course);
        failed.record_stage_result(stages[0].clone());
        let completed = failed.take_final_course(true).expect("failed course");
        assert_eq!(completed.stage_summaries.len(), 1);
        assert!(build_course_summary_stage(&completed).is_some());
    }

    #[test]
    fn evaluation_restart_payload_uses_result_side_for_single_p2() {
        let song = Arc::new(test_song("Songs/Test/song.ssc", 0.0, ["p1", "p2"]));
        let stage = stage_stats::StageSummary {
            song: Arc::clone(&song),
            players: [None, Some(test_player_stage_summary(
                Arc::new(test_chart("p2hash")), score_data::Grade::Tier01, 1.0, 100, 100,
            ))],
            music_rate: 1.5,
            duration_seconds: 60.0,
        };
        let player = Some((profile_data::PlayerSide::P2, ScrollSpeedSetting::MMod(777.0)));
        let payload = EvaluationStage::from_stage_result(&stage, [player, None])
            .expect("stage result should restart");

        assert!(Arc::ptr_eq(&payload.song, &song));
        assert_eq!(payload.chart_hashes(), ["", "p2hash"]);
        assert_eq!(payload.player_chart_queries(), [Some((profile_data::PlayerSide::P2, "p2hash")), None]);
        assert!((payload.music_rate - 1.5).abs() < f32::EPSILON);
        assert_eq!(payload.scroll_speed[0], ScrollSpeedSetting::default());
        assert_eq!(payload.scroll_speed[1], ScrollSpeedSetting::MMod(777.0));

        let versus = EvaluationStage::from_stage_result(&stage, [None, player]).unwrap();
        assert_eq!(versus.player_chart_queries(), [None, Some((profile_data::PlayerSide::P2, "p2hash"))]);
    }

    #[test]
    fn evaluation_summary_return_to_stays_in_select_music_for_set_summary() {
        assert_eq!(
            evaluation_summary_return_to(CurrentScreen::SelectMusic, false),
            CurrentScreen::SelectMusic,
        );
    }

    #[test]
    fn evaluation_summary_return_to_keeps_exit_flow_moving() {
        assert_eq!(
            evaluation_summary_return_to(CurrentScreen::SelectMusic, true),
            CurrentScreen::Initials,
        );
        assert_eq!(
            evaluation_summary_return_to(CurrentScreen::SelectCourse, true),
            CurrentScreen::Initials,
        );
    }
}
