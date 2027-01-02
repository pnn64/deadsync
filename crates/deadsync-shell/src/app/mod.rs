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
mod policy;
mod screens;
mod views;
pub use screens::ScreensState;
use policy::*;
use views::*;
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
    #[cfg(any(
        all(windows, target_pointer_width = "64", not(target_vendor = "win7")),
        target_os = "linux",
        target_os = "freebsd"
    ))]
    refresh_sampler: Option<deadlib_window::monitor::RefreshSampler>,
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
            #[cfg(any(
                all(windows, target_pointer_width = "64", not(target_vendor = "win7")),
                target_os = "linux",
                target_os = "freebsd"
            ))]
            refresh_sampler: None,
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
                let mut redraw_started = Instant::now();
                let (request_to_redraw_us, redraw_request_reason) =
                    self.state.shell.take_redraw_request_timing(redraw_started);
                if self.state.shell.vsync_enabled
                    && !self.state.shell.should_skip_compose_and_draw()
                    && !self.gameplay_preload_holds_frame()
                    && let Some(backend) = &mut self.backend
                {
                    backend.prepare_frame();
                    redraw_started = Instant::now();
                }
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

/// Prepare single-threaded display environment hints before worker threads or
/// graphics drivers start.
///
/// On multi-monitor X11 setups, NVIDIA's Vulkan X11 driver defaults `FIFO`
/// vblank sync to the X11 primary monitor even when the window runs on a
/// higher-refresh secondary output. Setting `__GL_SYNC_DISPLAY_DEVICE` to the
/// configured XRandR output name (when the user has not overridden it) aligns
/// driver vblank sync with the selected monitor; Mesa and non-NVIDIA drivers
/// ignore this variable.
pub fn prepare_display_env(monitor_index: usize) {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var_os("__GL_SYNC_DISPLAY_DEVICE").is_some_and(|v| !v.is_empty()) {
            return;
        }
        if let Some(output) = deadlib_window::display::x11_sync_display_device(monitor_index) {
            info!(
                "X11 display sync target: __GL_SYNC_DISPLAY_DEVICE={output} (monitor={monitor_index})"
            );
            // SAFETY: called once during single-threaded startup before any
            // worker threads are spawned.
            unsafe {
                std::env::set_var("__GL_SYNC_DISPLAY_DEVICE", &output);
            }
        }
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let _ = monitor_index;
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

