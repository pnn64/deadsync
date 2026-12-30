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
mod actions;
mod actors;
mod background_polls;
mod frame_loop;
mod raw_input;
mod runtime_sync;
mod screen_entry;
mod stage_lifecycle;
#[cfg(test)]
mod tests;

#[cfg(test)]
use self::frame_loop::{FrameScreenStepContext, FrameScreenStepPlan, frame_screen_step_plan};


use self::evaluation_views::CourseEvaluationPage;
use self::lua_loading::{SongLuaLoading, StageCardVisit};
use self::screenshot::EvaluationCapture;
use self::stage_start::{StageSelection, StageStart};
use crate::content_reload::StartupLoad;
use crate::{ThemeScreen as CurrentScreen, TransitionState};
use crate::mounted_theme::{
    BrowserInstalledPack, BrowserPackShift, BrowserRipRequest, BrowserServices, BrowserSongRequest,
    EvaluationMount, GameplayPresentationMount, InstalledArrowCloudLogin,
    InstalledContentBrowser, InstalledCredits, InstalledEvaluation, InstalledEvaluationSummary,
    InstalledGameOver, InstalledGrooveStatsLogin, InstalledInitials, InstalledManageLocalProfiles,
    InstalledMappings, InstalledOptions, InstalledOverscanAdjustment, InstalledPadConfig,
    InstalledProfileLoad, InstalledProfilePicker, InstalledSandbox, InstalledSelectColor,
    InstalledSelectCourse, InstalledSelectMusic, InstalledSelectPlayMode, InstalledSelectStyle,
    InstalledSmxAssign, InstalledTestInput, InstalledTestLights, MountedGameplay, MountedPractice,
    MusicWheelRuntime, MusicWheelRuntimeRequestRuntime, MusicWheelSlotRuntime, OptionsInitRuntime,
    OptionsMount, PlayerOptionsEditorMount, PlayerOptionsLayoutFactory, PostSongMount,
    PracticePresentationFactory, ProfilePickerFactory, ScreenTransitionMount,
    SelectCourseContextRuntime, SelectCourseMount, SelectCourseRuntime,
    SelectMusicInitHostRuntime, SelectMusicMount, SelectMusicSessionRuntime, SelectionFlowMount,
    ServiceScreensMount, StartupScreen, ThemeLocaleMount, ThemeMount, ThemeOverlaysMount,
    ThemePaletteMount, ThemeResourcesMount,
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
#[cfg(test)]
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
use deadsync_theme::service_screens::QrLoginProfileTarget;
use deadsync_theme::system_options::{
    BookkeepingView, OptionsPackSyncView, OptionsSongPackView,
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
use deadsync_theme::color::JudgmentPalettePreset;
use deadsync_assets::gameplay_presentation::{
    GameplayPresentationInit, GameplayRenderView, GameplayTextPrewarm,
};
use crate::mounted_evaluation::EvaluationHostContext;
use deadsync_theme::evaluation::EvaluationPlayerView;
use deadsync_theme::main_menu::{MainMenuFrame, MainMenuPhase, MenuBackgroundMovie};
use deadsync_theme::player_options::PlayerOptionsEntry;
use deadsync_theme::post_game::PostSelectStageView;
use deadsync_theme::profile_picker::ProfilePickerContext;
use deadsync_theme::select_music::{
    DensityGraphSlot, MUSIC_WHEEL_SLOT_COUNT, MusicWheelRankSource, MusicWheelSlotRuntimeRequest,
    SelectCoursePolicyView, SelectCourseRuntimeToken, SelectCourseScoreRequest,
    SelectCourseScoreView, SmxPadProfileEvent,
};
use deadsync_theme::selection::SelectFlowPlayerView;
use deadsync_theme::{
    AudioRequest, PlatformRequest, RevealPathKind, TransitionCompletion, UiCue,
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
    fn from_config(
        config: &config::app_config::Config,
        background_video: Option<fn(&config::app_config::Config, bool) -> Option<&'static str>>,
    ) -> Self {
        Self {
            smx: SmxFramePolicy::from_config(config),
            lights: LightingFramePolicy::from_config(config),
            theme_background_video: background_video
                .and_then(|resolve| resolve(config, config.show_video_backgrounds)),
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
    source: SelectCourseRuntimeToken,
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
        source: SelectCourseRuntimeToken,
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
        source: SelectCourseRuntimeToken,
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
type PracticeState = PracticeHost<GameplayState, MountedPractice>;
pub(crate) type EvaluationState = InstalledEvaluation;
type PracticeEditSnapshot = crate::gameplay_runtime::PracticeEditSnapshot<
    <MountedPractice as PracticeLivePresentation<MountedGameplay>>::EditSnapshot,
>;

fn gameplay_presentation_init(
    profiles: &[profile_data::Profile; MAX_PLAYERS],
    judgment_preset: JudgmentPalettePreset,
) -> GameplayPresentationInit {
    let hud = profile::gameplay_hud_snapshot();
    let catalog = config::judgment_palettes::runtime_catalog(judgment_preset);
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
    options_mount: OptionsMount,
    options_state: InstalledOptions,
    system_options_presentation: Option<Box<dyn deadsync_theme::system_options::SystemOptionsPresentation<Actor>>>,
    service_screens_mount: ServiceScreensMount,
    content_browser_state: InstalledContentBrowser,
    credits_state: InstalledCredits,
    manage_local_profiles_state: InstalledManageLocalProfiles,
    mappings_state: InstalledMappings,
    input_state: InstalledTestInput,
    pad_config_state: InstalledPadConfig,
    test_lights_state: InstalledTestLights,
    overscan_adjustment_state: InstalledOverscanAdjustment,
    smx_assign_state: InstalledSmxAssign,
    /// Latched while a same-jumper SMX conflict is being auto-prompted, so the
    /// assignment screen is only opened once per conflict episode (cleared when
    /// the conflict resolves). See `App::maybe_autoprompt_smx_assign`.
    smx_autoprompt_latched: bool,
    smx_options_light_preview: deadsync_smx::OptionsLightPreview,
    smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview,
    player_options_state: Option<crate::player_options::PlayerOptionsState>,
    player_options_editor: PlayerOptionsEditorMount,
    player_options_layout: Option<PlayerOptionsLayoutFactory>,
    startup_load: StartupLoad,
    startup_screen: Box<StartupScreen>,
    transitions: ScreenTransitionMount,
    attract: Option<attract_demo::AttractRuntime>,
    profile_picker_factory: ProfilePickerFactory,
    select_profile_state: InstalledProfilePicker,
    selection_flow_mount: SelectionFlowMount,
    select_color_state: Option<InstalledSelectColor>,
    arrowcloud_login_state: InstalledArrowCloudLogin,
    groovestats_login_state: InstalledGrooveStatsLogin,
    select_style_state: InstalledSelectStyle,
    select_play_mode_state: InstalledSelectPlayMode,
    selection_presentation: Option<Box<dyn deadsync_theme::selection::SelectionPresentation<Actor>>>,
    music_wheel: Option<Box<dyn deadsync_theme::selection::MusicWheelPresentation<Actor>>>,
    profile_load_state: InstalledProfileLoad,
    select_music_mount: SelectMusicMount,
    select_music_state: InstalledSelectMusic,
    stage_launch: StageLaunch<StageSelection>,
    select_course_mount: SelectCourseMount,
    select_course_state: InstalledSelectCourse,
    sandbox_state: InstalledSandbox,
    evaluation_mount: EvaluationMount,
    evaluation_state: EvaluationState,
    evaluation_overview: Option<evaluation_views::ResultOverview>,
    evaluation_origin: EvaluationOrigin,
    evaluation_stage: Option<EvaluationStage>,
    evaluation_capture: EvaluationCapture,
    course_evaluation: evaluation_views::CourseEvaluationPages,
    post_song: Option<PostSongScreens>,
}

struct PostSongScreens {
    mount: PostSongMount,
    evaluation_summary: InstalledEvaluationSummary,
    initials: InstalledInitials,
    gameover: InstalledGameOver,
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
    profile: &profile_data::MusicProfileSnapshot,
    judgment_preset: JudgmentPalettePreset,
) -> EvaluationHostContext {
    let profiles = &profile.scorebox;
    let judgment_palettes = deadsync_config::judgment_palettes::runtime_catalog(judgment_preset);
    EvaluationHostContext {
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
    evaluation_mount: EvaluationMount,
    stage: &stage_stats::StageSummary,
    routine_shared: Option<&stage_stats::PlayerStageSummary>,
    course_graph_stages: &[Vec<deadsync_theme::views::CourseGraphStageView>; MAX_PLAYERS],
    active_color_index: i32,
    config: &config::app_config::Config,
    mounted_overview: bool,
    judgment_preset: JudgmentPalettePreset,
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
    let state = (evaluation_mount.init_course)(
        scores,
        routine_percent,
        stage.duration_seconds,
        evaluation_context_view(&profile, judgment_preset),
        config,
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

#[cfg(test)]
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
    judgment_preset: JudgmentPalettePreset,
) -> OptionsInitRuntime {
    OptionsInitRuntime {
        config: config::runtime::get(),
        split_graphics: layout.split_graphics,
        service_order: layout.service_order,
        page_timing: layout.timing,
        judgment_palettes: (*deadsync_config::judgment_palettes::runtime_catalog(judgment_preset))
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
    fn select_color(&self) -> &InstalledSelectColor {
        self.select_color_state.as_ref().expect("Select Color is mounted")
    }

    fn select_color_mut(&mut self) -> &mut InstalledSelectColor {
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

    pub(super) fn refresh_visual_policies(&mut self, config: &config::app_config::Config) {
        self.menu_state.refresh_visual_policy(config);
        self.select_profile_state.refresh_visual_policy(config);
        if let Some(pos) = self.player_options_state.as_mut() {
            pos.refresh_visual_policy(config);
        }
        self.evaluation_state.refresh_visual_policy(config);
        self.select_style_state.refresh_visual_policy(config);
        self.select_play_mode_state.refresh_visual_policy(config);
        if let Some(color) = self.select_color_state.as_mut() {
            color.refresh_visual_policy(config);
        }
        self.profile_load_state.refresh_visual_policy(config);
        if let Some(post_song) = self.post_song.as_mut() {
            post_song.evaluation_summary.refresh_visual_policy(config);
            post_song.initials.refresh_visual_policy(config);
            post_song.gameover.refresh_visual_policy(config);
        }
        self.content_browser_state.refresh_visual_policy(config);
        self.credits_state.refresh_visual_policy(config);
        self.manage_local_profiles_state
            .refresh_visual_policy(config);
        self.mappings_state.refresh_visual_policy(config);
        self.input_state.refresh_visual_policy(config);
        self.pad_config_state.refresh_visual_policy(config);
        self.test_lights_state.refresh_visual_policy(config);
        self.overscan_adjustment_state.refresh_visual_policy(config);
        self.smx_assign_state.refresh_visual_policy(config);
        self.arrowcloud_login_state.refresh_visual_policy(config);
        self.groovestats_login_state.refresh_visual_policy(config);
        self.sandbox_state.refresh_visual_policy(config);
        self.options_state.refresh_visual_policy(config);
        self.select_music_state.refresh_visual_policy(config);
        self.select_course_state.refresh_visual_policy(config);
    }

    fn new(
        dirs: &AppDirs,
        cfg: &config::app_config::Config,
        color_index: i32,
        preferred_difficulty_index: usize,
        dedicated_three_key_nav: bool,
        audio_options: AudioOptionsView,
        bookkeeping: crate::coin::Bookkeeping,
        language: &deadsync_assets::language::LanguageBundle,
        mount: ThemeMount,
    ) -> Self {
        let judgment_preset = mount.palette.judgment_preset;
        let menu_state = (mount.title)(color_index, cfg);
        let profile_picker_factory = mount.profile_picker;
        let selection_flow_mount = mount.selection_flow;
        let select_course_mount = mount.select_course;
        let select_music_mount = mount.select_music;
        let player_options_editor = mount.player_options_editor;
        let evaluation_mount = mount.evaluation;
        let post_song_mount = mount.post_song;
        let service_screens_mount = mount.service_screens;
        let options_mount = mount.options;
        let pad_config_mount = mount.pad_config;
        let content_browser_mount = mount.content_browser;

        let select_profile_state = (profile_picker_factory)(
            crate::local_profiles::picker_view(),
            ProfilePickerContext {
                color_index,
                joined: None,
                fast_switch: false,
            },
            cfg,
            language,
        );

        let select_flow_view = crate::select_flow::runtime_view();
        let select_color_state = mount
            .session_screen_support
            .show_select_color
            .then_some(selection_flow_mount.init_color)
            .flatten()
            .map(|init_color| {
                let mut view = select_flow_view.clone();
                view.color_index = color_index;
                init_color(view, cfg)
            });

        let arrowcloud_login_state =
            (service_screens_mount.init_arrowcloud_login)(color_index, dedicated_three_key_nav, cfg);

        let groovestats_login_state = (service_screens_mount.init_groovestats_login)(
            color_index,
            dedicated_three_key_nav,
            cfg,
        );

        let mut select_music_state = (select_music_mount.init_placeholder)(cfg);
        select_music_state.set_color_index(color_index);
        select_music_state.set_step_slot(0, preferred_difficulty_index, preferred_difficulty_index);

        let mut select_course_state =
            crate::profile_load::prepare_course_screen(select_course_mount, cfg);
        select_course_state.set_color_index(color_index);

        let mut select_style_state =
            (selection_flow_mount.init_style)(select_flow_view.clone(), cfg, language);
        select_style_state.set_color_index(color_index);

        let mut select_play_mode_state =
            (selection_flow_mount.init_mode)(select_flow_view, cfg, language);
        select_play_mode_state.set_color_index(color_index);

        let mut profile_load_state = (selection_flow_mount.init_profile_load)(cfg);
        profile_load_state.set_color_index(color_index);

        let system_options_presentation = mount.system_options;
        let options_layout = system_options_presentation
            .as_ref()
            .map_or_else(Default::default, |presentation| presentation.layout());
        let mut options_state = (options_mount.init)(
            options_init_view(
                dirs,
                audio_options,
                bookkeeping,
                options_layout,
                judgment_preset,
            ),
            cfg,
        );
        options_state.set_color_index(color_index);

        let mut content_browser_state = (content_browser_mount.init)(cfg);
        content_browser_state.set_color_index(color_index);
        let mut credits_state = (service_screens_mount.init_credits)(cfg);
        credits_state.set_color_index(color_index);

        let mut manage_local_profiles_state = (service_screens_mount.init_manage_local_profiles)(
            crate::local_profiles::view(),
            cfg,
        );
        manage_local_profiles_state.set_color_index(color_index);

        let mut mappings_state =
            (service_screens_mount.init_mappings)(crate::mappings::runtime_view(), cfg);
        mappings_state.set_color_index(color_index);

        let mut input_state = (service_screens_mount.init_test_input)(cfg);
        input_state.set_color_index(color_index);

        let mut test_lights_state = (service_screens_mount.init_test_lights)(cfg);
        test_lights_state.set_color_index(color_index);

        let mut overscan_adjustment_state = (service_screens_mount.init_overscan_adjustment)(cfg);
        overscan_adjustment_state.set_color_index(color_index);

        let mut smx_assign_state = (service_screens_mount.init_smx_assign)(cfg);
        smx_assign_state.set_color_index(color_index);

        let mut pad_config_state = (pad_config_mount.init)(cfg);
        pad_config_state.set_color_index(color_index);

        let sandbox_state = (service_screens_mount.init_sandbox)(cfg);

        let evaluation_state =
            (evaluation_mount.init)(Default::default(), None, cfg, color_index);

        debug_assert!(
            mount.session_end.is_some() || post_song_mount.is_some(),
            "theme must provide either session_end or post_song",
        );
        let post_song = if mount.session_end.is_none() {
            post_song_mount.map(|mount| {
                let mut evaluation_summary = (mount.init_summary)(None, cfg);
                evaluation_summary.set_color_index(color_index);

                let mut initials = (mount.init_initials)(None, cfg);
                initials.set_color_index(color_index);

                let mut gameover = (mount.init_gameover)(None, cfg);
                gameover.set_color_index(color_index);

                PostSongScreens {
                    mount,
                    evaluation_summary,
                    initials,
                    gameover,
                }
            })
        } else {
            None
        };

        Self {
            current_screen: CurrentScreen::Init,
            menu_state,
            gameplay_state: None,
            practice_state: None,
            gameplay_score_cursor: crate::gameplay_runtime::ScoreRuntimeCursor::default(),
            gameplay_telemetry: crate::gameplay_runtime::GameplayTelemetryCursor::default(),
            options_mount,
            options_state,
            system_options_presentation,
            service_screens_mount,
            content_browser_state,
            credits_state,
            manage_local_profiles_state,
            mappings_state,
            input_state,
            pad_config_state,
            test_lights_state,
            overscan_adjustment_state,
            smx_assign_state,
            smx_autoprompt_latched: false,
            smx_options_light_preview: deadsync_smx::OptionsLightPreview::default(),
            smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview::default(),
            player_options_state: None,
            player_options_editor,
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
            profile_picker_factory,
            select_profile_state,
            selection_flow_mount,
            select_color_state,
            arrowcloud_login_state,
            groovestats_login_state,
            select_style_state,
            select_play_mode_state,
            selection_presentation: mount.selection,
            music_wheel: mount.music_wheel,
            profile_load_state,
            select_music_mount,
            select_music_state,
            stage_launch: StageLaunch::default(),
            select_course_mount,
            select_course_state,
            sandbox_state,
            evaluation_mount,
            evaluation_state,
            evaluation_overview: None,
            evaluation_origin: EvaluationOrigin::Song,
            evaluation_stage: None,
            evaluation_capture: EvaluationCapture::default(),
            course_evaluation: Default::default(),
            post_song,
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
                self.options_state.update(
                    delta_time,
                    asset_manager,
                    smx_assignment.expect("Options requires the live SMX assignment view"),
                    effects,
                );
                (None, false)
            }
            CurrentScreen::ContentBrowser => {
                self.content_browser_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::Credits => {
                self.credits_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::ManageLocalProfiles => {
                self.manage_local_profiles_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::Mappings => (Some(self.mappings_state.update(delta_time)), false),
            CurrentScreen::Input => (self.input_state.update(delta_time), false),
            CurrentScreen::ConfigurePads => (self.pad_config_state.update(delta_time), false),
            CurrentScreen::TestLights => (self.test_lights_state.update(delta_time), false),
            CurrentScreen::OverscanAdjustment => {
                self.overscan_adjustment_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SmxAssignPads => {
                self.smx_assign_state.update(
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
                self.sandbox_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SelectProfile => {
                self.select_profile_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SelectColor => {
                self.select_color_mut().update(delta_time);
                (None, false)
            }
            CurrentScreen::ArrowCloudLogin => {
                self.arrowcloud_login_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::GrooveStatsLogin => {
                self.groovestats_login_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::SelectStyle => (self.select_style_state.update(delta_time), false),
            CurrentScreen::SelectPlayMode => {
                (self.select_play_mode_state.update(delta_time), false)
            }
            CurrentScreen::ProfileLoad => (self.profile_load_state.update(delta_time), false),
            CurrentScreen::Evaluation => {
                let (session_elapsed, _) = self.evaluation_state.elapsed_times();
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                self.evaluation_state
                    .sync_elapsed(session_elapsed, gameplay_elapsed);
                (Some(self.evaluation_state.update(delta_time)), false)
            }
            CurrentScreen::EvaluationSummary => {
                if let Some(post_song) = self.post_song.as_mut() {
                    post_song.evaluation_summary.update(delta_time);
                }
                (None, false)
            }
            CurrentScreen::Initials => {
                if let Some(post_song) = self.post_song.as_mut() {
                    post_song.initials.update(delta_time, effects);
                }
                (None, false)
            }
            CurrentScreen::GameOver => (
                self.post_song
                    .as_mut()
                    .and_then(|post_song| post_song.gameover.update(delta_time)),
                false,
            ),
            CurrentScreen::SelectMusic => {
                let (session_elapsed, _) = self.select_music_state.elapsed_times();
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                self.select_music_state
                    .sync_elapsed(session_elapsed, gameplay_elapsed);
                self.select_music_state
                    .sync_premium_free_countdown(premium_seconds_left);
                if premium_seconds_left.is_some()
                    && !self.select_music_state.has_selectable_songs()
                {
                    (Some(ThemeEffect::Navigate(CurrentScreen::Menu)), false)
                } else {
                    self.select_music_state.update(
                        delta_time,
                        smx_assignment.expect("Select Music requires the live SMX assignment view"),
                        effects,
                    );
                    (None, false)
                }
            }
            CurrentScreen::SelectCourse => {
                if let Some(start) = session.session_start_time {
                    self.select_course_state
                        .sync_session_elapsed(now.duration_since(start).as_secs_f32());
                }
                self.select_course_state.update(delta_time, effects);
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
        language: &deadsync_assets::language::LanguageBundle,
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
            &cfg,
            color_index,
            preferred,
            cfg.three_key_navigation && cfg.only_dedicated_menu_buttons,
            audio_options,
            coin.bookkeeping(),
            language,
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
    theme_resources: ThemeResourcesMount,
    theme_palette: ThemePaletteMount,
    theme_locale: ThemeLocaleMount,
    language: Arc<deadsync_assets::language::LanguageBundle>,
    loading_label: Arc<str>,
    theme_overlays: Option<ThemeOverlaysMount>,
    gameplay_presentation: GameplayPresentationMount,
    practice_gameplay_presentation: GameplayPresentationMount,
    practice_presentation: PracticePresentationFactory,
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
    select_music_reflex_connected: bool,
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

fn apply_music_preferences(state: &mut InstalledSelectMusic, p1: usize, p2: usize) {
    state.apply_profile_preferences([Some(p1), Some(p2)]);
}

fn music_session_view(
    session: profile_data::SessionSnapshot,
    guest: [bool; MAX_PLAYERS],
) -> SelectMusicSessionRuntime {
    SelectMusicSessionRuntime {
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
    state: &mut InstalledSelectMusic,
    previous: SelectMusicSessionRuntime,
    selected: SelectMusicSessionRuntime,
    changed_profiles: [bool; MAX_PLAYERS],
    preferred_difficulties: [usize; MAX_PLAYERS],
) -> [Option<usize>; MAX_PLAYERS] {
    let previous_versus = previous.play_style.is_versus();
    let selected_versus = selected.play_style.is_versus();
    let previous_side = profile_data::player_side_index(previous.player_side);
    let selected_side = profile_data::player_side_index(selected.player_side);
    let slots = state.step_slots();
    let retained: [Option<(usize, usize)>; MAX_PLAYERS] = std::array::from_fn(|side| {
        (previous.joined[side] && (previous_versus || side == previous_side))
            .then_some(slots[if previous_versus { side } else { 0 }])
    });
    let same_chart_type = previous.play_style.chart_type() == selected.play_style.chart_type();
    if same_chart_type && !previous_versus && selected_versus && retained[previous_side].is_some() {
        state.apply_player_join(
            SelectMusicSessionRuntime {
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
                    let first = state
                        .focused_song()
                        .and_then(|song| song.best_steps_index(selected.play_style.chart_type(), 0))
                        .unwrap_or(preferred_difficulties[side]);
                    (first, preferred_difficulties[side])
                })
            });
            if let Some((steps, preferred)) = selection {
                state.set_step_slot(slot, steps, preferred);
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
            let steps = state.step_slots()[slot].0;
            state.set_step_slot(slot, steps, preferred);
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
        language: Arc<deadsync_assets::language::LanguageBundle>,
        theme: ThemeMount,
    ) -> Self {
        let backend_type = config.video_renderer;
        let software_renderer_threads = config.software_renderer_threads;
        let gfx_debug_enabled = config.gfx_debug;
        let frame_policy = FramePolicy::from_config(
            &config,
            theme.overlays.map(|overlays| overlays.background_video),
        );
        let select_music_policy = select_music_views::SelectMusicFramePolicy::from_config(&config);
        let select_course_policy = SelectCourseFramePolicy::from_config(&config);
        let evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
        // Share Rips as the machine starts with it; every later change comes
        // with the config snapshot in the frame loop.
        deadsync_online::rip_packs::runtime_set_sharing(config.share_rips);
        let theme_resources = theme.resources;
        let theme_palette = theme.palette;
        let theme_locale = theme.locale;
        let theme_overlays = theme.overlays;
        let select_music_mount = theme.select_music;
        let select_course_mount = theme.select_course;
        let gameplay_presentation = theme.gameplay;
        let practice_gameplay_presentation = theme.practice_gameplay;
        let practice_presentation = theme.practice;
        let browser_skin = browser_skin::Service::default();
        let twitch_chat = (theme.chat)();
        let request_toast = (theme.request_toast)();
        let ui_sfx = audio_requests::UiSfx::prepare(
            &mut audio,
            theme_resources.base_sounds,
            theme_resources.sounds,
        );
        let loading_label = language.tr_or("Common", "Loading", "Loading");
        let audio_options = audio_requests::options_view(&audio);
        let state = AppState::new(
            &dirs,
            config,
            profile_data,
            overlay_mode,
            color_index,
            audio_options,
            &language,
            theme,
        );
        Self {
            theme_resources,
            theme_palette,
            theme_locale,
            language,
            loading_label,
            theme_overlays,
            gameplay_presentation,
            practice_gameplay_presentation,
            practice_presentation,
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
            browser_skin,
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
            select_music_reflex_connected: false,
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
            profile_load: crate::profile_load::Service::new(
                select_music_mount,
                select_course_mount,
            ),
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
                    self.state
                        .screens
                        .sandbox_state
                        .handle_gamepad_system(&view);
                }
                if let Some(message) = plan.log_message {
                    debug!("{message}");
                }
                if plan.refresh_smx_underglow {
                    crate::smx_config::apply_smx_underglow(self.theme_palette.underglow_rgba);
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
                        self.state.screens.sandbox_state.handle_raw_pad(&ev);
                    }
                    RawPadScreenRoute::Mappings => {
                        let (consumed, action) =
                            self.state.screens.mappings_state.handle_raw_pad(&ev);
                        raw_pad_consumed = consumed;
                        if !matches!(action, ThemeEffect::None)
                            && let Err(e) = self.handle_action(action, event_loop)
                        {
                            deadlib_log::error!("Failed to handle Mappings raw pad action: {e}");
                        }
                    }
                    RawPadScreenRoute::Input => {
                        self.state.screens.input_state.handle_raw_pad(&ev);
                    }
                    RawPadScreenRoute::SelectMusic => {
                        self.state.screens.select_music_state.handle_raw_pad(&ev);
                    }
                    RawPadScreenRoute::Evaluation => {
                        self.state.screens.evaluation_state.handle_raw_pad(&ev);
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
    language: Arc<deadsync_assets::language::LanguageBundle>,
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
        language,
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

