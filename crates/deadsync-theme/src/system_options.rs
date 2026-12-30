use deadlib_assets::AssetView;
use deadsync_chart::SongData;
use std::path::PathBuf;
use std::sync::Arc;

use crate::views::{
    AppPathsView, AudioOptionsView, GraphicsMonitorView, GraphicsOptionsView, NoteskinCatalogView,
    SmxAssignmentView, SmxGifCatalogView, SystemOptionsPhase, SystemOptionsRenderer,
    SystemOptionsServiceRow, SystemOptionsTiming,
};
use crate::{
    DisplayModeChoice, FullscreenChoice, PresentPolicyChoice, RendererChoice, ThemeEffect,
    ThemeTransitions,
};

#[derive(Clone, Copy, Default)]
pub struct SystemOptionsLayout {
    pub split_graphics: bool,
    pub service_order: &'static [SystemOptionsServiceRow],
    pub timing: Option<SystemOptionsTiming>,
    pub return_overscan_to_graphics: bool,
}

pub trait SystemOptionsPresentation<A> {
    fn layout(&self) -> SystemOptionsLayout;
    fn reset(&mut self);
    fn with_renderer(
        &mut self,
        phase: SystemOptionsPhase,
        now_seconds: f64,
        assets: &dyn AssetView,
        draw: &mut dyn FnMut(SystemOptionsRenderer<'_, A>),
    );
}

/// Shell-prepared song packs used by Options import and Pack Sync submenus.
#[derive(Clone, Debug)]
pub struct OptionsSongPackView {
    pub group_name: String,
    pub display_name: String,
    pub songs: Vec<Arc<SongData>>,
}

/// Shell-prepared profile selection used when Options builds Pack Sync targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsPackSyncView {
    pub target_chart_type: String,
    pub preferred_difficulty_index: usize,
}

impl Default for OptionsPackSyncView {
    fn default() -> Self {
        Self {
            target_chart_type: "dance-single".to_owned(),
            preferred_difficulty_index: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BookkeepingView {
    pub coins_inserted: u64,
    pub credits_spent: u64,
    pub plays_started: u64,
    pub stages_played: u64,
}

/// Host capabilities used to decide which updater options rows are available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdaterCapabilities {
    pub app_update: bool,
    pub ffmpeg_install: bool,
}

/// Coarse updater failure category used by localized updater overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateErrorKind {
    Network,
    RateLimited,
    HttpStatus,
    Parse,
    NoAssetForHost,
    Checksum,
    Io,
}

/// Release metadata needed by updater presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseView {
    pub tag: String,
    pub html_url: String,
    pub published_at: Option<String>,
}

/// Release-asset metadata shown before a download begins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAssetView {
    pub size: u64,
    pub digest: Option<String>,
}

/// Prepared app-update state rendered by Options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    ConfirmDownload {
        current_tag: String,
        info: ReleaseView,
        asset: ReleaseAssetView,
    },
    UpToDate {
        tag: String,
    },
    RollbackChecking,
    RollbackPick {
        current_tag: String,
        candidates: Vec<ReleaseView>,
        selected: usize,
    },
    RollbackEmpty,
    AvailableNoInstall {
        info: ReleaseView,
    },
    Downloading {
        info: ReleaseView,
        written: u64,
        total: Option<u64>,
        eta_secs: Option<u64>,
    },
    Ready {
        info: ReleaseView,
    },
    Applying {
        info: ReleaseView,
    },
    AppliedRestartRequired {
        info: ReleaseView,
        detail: String,
    },
    Error {
        kind: UpdateErrorKind,
        detail: String,
    },
}

/// Prepared FFmpeg-install state rendered by Options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FfmpegPhase {
    Idle,
    Checking,
    Confirm {
        version: String,
        origin: String,
        total: Option<u64>,
        already_available: bool,
    },
    Downloading {
        version: String,
        written: u64,
        total: Option<u64>,
        eta_secs: Option<u64>,
        speed_bps: Option<u64>,
    },
    Extracting {
        version: String,
    },
    Installed {
        version: String,
    },
    Unsupported,
    AlreadyAvailable,
    Error {
        kind: UpdateErrorKind,
        detail: String,
    },
}

/// Workshop installation progress prepared by the shell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WorkshopPhase {
    #[default]
    Idle,
    Downloading {
        written: u64,
        total: u64,
    },
    Preparing {
        done: usize,
        total: usize,
    },
    Publishing,
    Cancelling,
    Installed,
    Error {
        detail: String,
    },
}

/// One shell-prepared snapshot of updater services used by Options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdaterView {
    pub update: UpdatePhase,
    pub ffmpeg: FfmpegPhase,
    pub workshop: WorkshopPhase,
}

impl Default for UpdaterView {
    fn default() -> Self {
        Self {
            update: UpdatePhase::Idle,
            ffmpeg: FfmpegPhase::Idle,
            workshop: WorkshopPhase::Idle,
        }
    }
}

/// Shell-prepared machine state used to construct the Options screen.
#[derive(Clone, Debug)]
pub struct OptionsInitView<Config, Palettes, PlayerOpts, ImportProfile> {
    pub config: Config,
    /// Mount basic and advanced pages over the same graphics settings.
    pub split_graphics: bool,
    pub service_order: &'static [SystemOptionsServiceRow],
    pub page_timing: Option<SystemOptionsTiming>,
    pub judgment_palettes: Palettes,
    pub updater_capabilities: UpdaterCapabilities,
    pub app_paths: AppPathsView,
    pub audio: AudioOptionsView,
    pub graphics: GraphicsOptionsView,
    pub song_packs: Vec<OptionsSongPackView>,
    pub pack_sync: OptionsPackSyncView,
    pub noteskins: NoteskinCatalogView,
    pub machine_player_options: PlayerOpts,
    pub smx_assignment: SmxAssignmentView,
    pub smx_gifs: SmxGifCatalogView,
    pub score_import_profiles: Vec<ImportProfile>,
    pub bookkeeping: BookkeepingView,
}

/// Concrete-theme contract for the system Options screen.
pub trait ThemeSystemOptions: ThemeTransitions {
    type OptionsState;
    type OptionsVisualPolicy: Copy;
    type OptionsInput;
    type OptionsRawKey;
    type OptionsAssets: ?Sized;
    type OptionsConfig;
    type OptionsJudgmentPalettes;
    type OptionsPlayerOptions;
    type OptionsScoreImportProfile;
    type OptionsScoreImportEvent;
    type OptionsReloadEvent;
    type OptionsReplayGainEvent;
    type OptionsSyncEvent;
    type OptionsRequestlineStatus;
    type OptionsStepManiaOnlineSnapshot;

    fn init_options(
        view: OptionsInitView<
            Self::OptionsConfig,
            Self::OptionsJudgmentPalettes,
            Self::OptionsPlayerOptions,
            Self::OptionsScoreImportProfile,
        >,
    ) -> Self::OptionsState;
    fn options_color_index(state: &Self::OptionsState) -> i32;
    fn set_options_color_index(state: &mut Self::OptionsState, color_index: i32);
    fn options_selected(state: &Self::OptionsState) -> usize;
    fn options_is_main_view(state: &Self::OptionsState) -> bool;
    fn restore_options_main_selection(state: &mut Self::OptionsState, selected: usize);
    fn options_page_transition_seconds(state: &Self::OptionsState) -> f32;
    fn open_options_input_submenu(state: &mut Self::OptionsState);
    fn open_options_lights_submenu(state: &mut Self::OptionsState);
    fn open_options_graphics_submenu(state: &mut Self::OptionsState);
    fn open_options_smx_config_submenu(state: &mut Self::OptionsState);
    fn options_is_smx_config_view(state: &Self::OptionsState) -> bool;
    fn update_options(
        state: &mut Self::OptionsState,
        delta_time: f32,
        assets: &Self::OptionsAssets,
        smx_assignment: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_options_input(
        state: &mut Self::OptionsState,
        assets: &Self::OptionsAssets,
        updater: &UpdaterView,
        event: &Self::OptionsInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_options_raw_key(
        state: &mut Self::OptionsState,
        key: Option<&Self::OptionsRawKey>,
        text: Option<&str>,
        ctrl_held: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool;
    fn sync_options_updater_panels(
        state: &mut Self::OptionsState,
        updater: &UpdaterView,
        update_changed: bool,
        ffmpeg_changed: bool,
        workshop_changed: bool,
    );
    fn sync_options_song_packs(
        state: &mut Self::OptionsState,
        song_packs: Vec<OptionsSongPackView>,
    );
    fn sync_options_reload_events(
        state: &mut Self::OptionsState,
        events: Vec<Self::OptionsReloadEvent>,
    );
    fn sync_options_requestline_status(
        state: &mut Self::OptionsState,
        status: Self::OptionsRequestlineStatus,
    );
    fn sync_options_stepmaniaonline(
        state: &mut Self::OptionsState,
        snapshot: Arc<Self::OptionsStepManiaOnlineSnapshot>,
        ready_song_dirs: Vec<PathBuf>,
    );
    fn apply_options_score_import_events(
        state: &mut Self::OptionsState,
        events: Vec<Self::OptionsScoreImportEvent>,
    );
    fn apply_options_replaygain_events(
        state: &mut Self::OptionsState,
        events: Vec<Self::OptionsReplayGainEvent>,
    );
    fn apply_options_sync_analysis_events(
        state: &mut Self::OptionsState,
        events: &mut Vec<Self::OptionsSyncEvent>,
    );
    fn update_options_monitor_specs(
        state: &mut Self::OptionsState,
        specs: Vec<GraphicsMonitorView>,
    );
    fn sync_options_video_renderer(state: &mut Self::OptionsState, renderer: RendererChoice);
    fn sync_options_display_mode(
        state: &mut Self::OptionsState,
        mode: DisplayModeChoice,
        fullscreen_type: FullscreenChoice,
        monitor: usize,
        monitor_count: usize,
    );
    fn sync_options_display_resolution(state: &mut Self::OptionsState, width: u32, height: u32);
    fn sync_options_refresh_rate(state: &mut Self::OptionsState, millihertz: u32);
    fn sync_options_display_aspect_ratio(state: &mut Self::OptionsState, aspect_ratio: f32);
    fn sync_options_show_stats_mode(state: &mut Self::OptionsState, mode: u8);
    fn sync_options_translated_titles(state: &mut Self::OptionsState, enabled: bool);
    fn sync_options_max_fps(state: &mut Self::OptionsState, max_fps: u16);
    fn sync_options_vsync(state: &mut Self::OptionsState, enabled: bool);
    fn sync_options_high_dpi(state: &mut Self::OptionsState, enabled: bool);
    fn sync_options_hide_mouse_cursor(state: &mut Self::OptionsState, enabled: bool);
    fn sync_options_present_mode_policy(
        state: &mut Self::OptionsState,
        mode: PresentPolicyChoice,
    );
    fn push_options_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::OptionsState,
        assets: &Self::OptionsAssets,
        alpha_multiplier: f32,
        visual_policy: Self::OptionsVisualPolicy,
        renderer: Option<SystemOptionsRenderer<'_, Self::Actor>>,
    );
}
