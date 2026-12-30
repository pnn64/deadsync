//! Theme contracts for utility, hardware, profile-management, and browser screens.

use crate::profile_picker::ManageLocalProfilesView;
use crate::views::{GamepadSystemView, LightsTestView, PadProfileEntry, SmxAssignmentView};
use crate::{AudioRequest, Screen, ThemeEffect, ThemeInputResult, ThemeTransitions};
use deadsync_chart::{SongData, SyncPref};
use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

/// Shell-prepared overscan values edited by the overscan adjustment screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverscanAdjustmentView {
    pub translate_x: i32,
    pub translate_y: i32,
    pub add_width: i32,
    pub add_height: i32,
}

/// Optional per-profile target carried into a QR login screen from Manage Local Profiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrLoginProfileTarget {
    pub id: String,
    pub display_name: String,
}

/// Runtime-independent keymap snapshot prepared by the shell for the Mappings screen.
#[derive(Clone, Debug)]
pub struct MappingsHostView<Keymap, Game> {
    pub keymap: Keymap,
    pub game: Game,
    pub input_debounce_seconds: f32,
    pub dedicated_three_key_nav: bool,
}

/// Which pads the FSR configuration screen displays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadFilter {
    #[default]
    All,
    Sides {
        p1: bool,
        p2: bool,
    },
}

/// Queued hardware edit emitted by the FSR pad configuration screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadCommand<Dev, Action> {
    SensorThresholdPair {
        device: Dev,
        button: usize,
        sensor: usize,
        press: u16,
        release: u16,
    },
    HostControl {
        device: Dev,
        action: Action,
    },
    Threshold {
        device: Dev,
        button: usize,
        sensor: Option<usize>,
        value: u16,
    },
    ThresholdPair {
        device: Dev,
        button: usize,
        press: u16,
        release: u16,
    },
    SensorEnabled {
        device: Dev,
        button: usize,
        sensor: usize,
        enabled: bool,
    },
    AutoRecalibration {
        device: Dev,
        enabled: bool,
    },
    Debounce {
        device: Dev,
        micros: u16,
    },
}

impl<Dev: Copy, Action> PadCommand<Dev, Action> {
    #[inline(always)]
    #[must_use]
    pub fn device(self) -> Dev {
        match self {
            Self::SensorThresholdPair { device, .. }
            | Self::HostControl { device, .. }
            | Self::Threshold { device, .. }
            | Self::ThresholdPair { device, .. }
            | Self::SensorEnabled { device, .. }
            | Self::AutoRecalibration { device, .. }
            | Self::Debounce { device, .. } => device,
        }
    }
}

/// Installed song pack metadata supplied to the Content Browser library grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserInstalledPack {
    pub name: String,
    pub lower: String,
    pub songs: usize,
    pub sync: SyncPref,
    pub banner: Option<String>,
}

/// Preview or single-song install request queued by the Content Browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserSongRequest {
    Preview {
        pack_id: u64,
        title: String,
        artist: String,
    },
    StopPreview,
    GetSong {
        pack_id: u64,
        title: String,
        artist: String,
        itg_sync: bool,
    },
}

/// Pack-wide ITG/NULL sync shift requested from the Content Browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserPackShift {
    pub group_name: String,
    pub to_null: bool,
}

/// Booster-pack rip action queued by the Content Browser Rip Packs tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserRipRequest<Opt> {
    Rip { options: Opt, exclude: Vec<String> },
    Keep,
    Reset,
    RetryAuthors,
}

/// Per-frame runtime snapshots and machine flags supplied to the Content Browser.
#[derive(Clone, Debug)]
pub struct BrowserServicesView<Online> {
    pub online: Online,
    pub pack_ini_offsets_on: bool,
    pub pack_sync_confidence: u8,
    pub only_dedicated_menu_buttons: bool,
    pub three_key_navigation: bool,
}

/// Concrete-theme contract for utility, hardware-test, login, and profile-management screens.
pub trait ThemeServiceScreens: ThemeTransitions {
    type ServiceVisualPolicy: Copy;
    type ServiceInput;
    type ServiceVirtualAction;
    type ServiceRawKey;
    type ServiceRawPad;
    type ServiceGame: Copy;
    type ServiceAssets: ?Sized;
    type MappingsRuntime;
    type QrLoginRequest;
    type QrLoginEvent;
    type LocalProfileEvent;
    type ProfileImportEvent;

    type CreditsState;
    type SandboxState;
    type OverscanAdjustmentState;
    type TestLightsState;
    type TestInputState;
    type SmxAssignState;
    type ArrowCloudLoginState;
    type GrooveStatsLoginState;
    type MappingsState;
    type ManageLocalProfilesState;

    fn map_menu_action(
        action: Self::ServiceVirtualAction,
        game: Self::ServiceGame,
        only_dedicated_menu_buttons: bool,
    ) -> Self::ServiceVirtualAction;

    // --- Credits ---
    fn init_credits() -> Self::CreditsState;
    fn set_credits_color_index(state: &mut Self::CreditsState, color_index: i32);
    fn update_credits(state: &mut Self::CreditsState, delta_time: f32);
    fn handle_credits_input(
        state: &mut Self::CreditsState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_credits_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::CreditsState,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Sandbox ---
    fn init_sandbox() -> Self::SandboxState;
    fn update_sandbox(state: &mut Self::SandboxState, delta_time: f32);
    fn handle_sandbox_input(
        state: &mut Self::SandboxState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_sandbox_raw_key(
        state: &mut Self::SandboxState,
        event: &Self::ServiceRawKey,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_sandbox_raw_pad(state: &mut Self::SandboxState, event: &Self::ServiceRawPad);
    fn handle_sandbox_gamepad_system(state: &mut Self::SandboxState, event: &GamepadSystemView);
    fn push_sandbox_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SandboxState,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Overscan Adjustment ---
    fn init_overscan_adjustment() -> Self::OverscanAdjustmentState;
    fn set_overscan_adjustment_color_index(
        state: &mut Self::OverscanAdjustmentState,
        color_index: i32,
    );
    fn on_enter_overscan_adjustment(
        state: &mut Self::OverscanAdjustmentState,
        view: OverscanAdjustmentView,
    );
    fn update_overscan_adjustment(state: &mut Self::OverscanAdjustmentState, delta_time: f32);
    fn handle_overscan_adjustment_raw_key(
        state: &mut Self::OverscanAdjustmentState,
        event: &Self::ServiceRawKey,
    ) -> bool;
    fn handle_overscan_adjustment_input(
        state: &mut Self::OverscanAdjustmentState,
        event: &Self::ServiceInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn push_overscan_adjustment_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::OverscanAdjustmentState,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Test Lights ---
    fn init_test_lights() -> Self::TestLightsState;
    fn set_test_lights_color_index(state: &mut Self::TestLightsState, color_index: i32);
    fn on_enter_test_lights(state: &mut Self::TestLightsState);
    fn update_test_lights(
        state: &mut Self::TestLightsState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_test_lights_input(
        state: &mut Self::TestLightsState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_test_lights_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::TestLightsState,
        lights: LightsTestView,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Test Input ---
    fn init_test_input() -> Self::TestInputState;
    fn set_test_input_color_index(state: &mut Self::TestInputState, color_index: i32);
    fn on_enter_test_input(state: &mut Self::TestInputState, dedicated_three_key_nav: bool);
    fn update_test_input(
        state: &mut Self::TestInputState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_test_input_input(
        state: &mut Self::TestInputState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_test_input_raw_key(
        state: &mut Self::TestInputState,
        event: &Self::ServiceRawKey,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_test_input_raw_pad(state: &mut Self::TestInputState, event: &Self::ServiceRawPad);
    fn set_test_input_snek_sensors(
        state: &mut Self::TestInputState,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    );
    fn push_test_input_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::TestInputState,
        game: Self::ServiceGame,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- SMX Assign Pads ---
    fn init_smx_assign() -> Self::SmxAssignState;
    fn set_smx_assign_color_index(state: &mut Self::SmxAssignState, color_index: i32);
    fn on_enter_smx_assign(
        state: &mut Self::SmxAssignState,
        view: &SmxAssignmentView,
        return_screen: Screen,
    );
    fn update_smx_assign(
        state: &mut Self::SmxAssignState,
        delta_time: f32,
        view: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_smx_assign_input(
        state: &mut Self::SmxAssignState,
        event: &Self::ServiceInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn push_smx_assign_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SmxAssignState,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- ArrowCloud Login ---
    fn init_arrowcloud_login(
        color_index: i32,
        dedicated_three_key_nav: bool,
    ) -> Self::ArrowCloudLoginState;
    fn set_arrowcloud_login_color_index(state: &mut Self::ArrowCloudLoginState, color_index: i32);
    fn arrowcloud_login_target_profile(
        state: &Self::ArrowCloudLoginState,
    ) -> Option<&QrLoginProfileTarget>;
    fn set_arrowcloud_login_target_profile(
        state: &mut Self::ArrowCloudLoginState,
        target: Option<QrLoginProfileTarget>,
    );
    fn on_enter_arrowcloud_login(
        state: &mut Self::ArrowCloudLoginState,
        request: Self::QrLoginRequest,
        dedicated_three_key_nav: bool,
    );
    fn update_arrowcloud_login(
        state: &mut Self::ArrowCloudLoginState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn apply_arrowcloud_login_events(
        state: &mut Self::ArrowCloudLoginState,
        events: Vec<Self::QrLoginEvent>,
    );
    fn handle_arrowcloud_login_input(
        state: &mut Self::ArrowCloudLoginState,
        event: &Self::ServiceInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn push_arrowcloud_login_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::ArrowCloudLoginState,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- GrooveStats Login ---
    fn init_groovestats_login(
        color_index: i32,
        dedicated_three_key_nav: bool,
    ) -> Self::GrooveStatsLoginState;
    fn set_groovestats_login_color_index(state: &mut Self::GrooveStatsLoginState, color_index: i32);
    fn groovestats_login_target_profile(
        state: &Self::GrooveStatsLoginState,
    ) -> Option<&QrLoginProfileTarget>;
    fn set_groovestats_login_target_profile(
        state: &mut Self::GrooveStatsLoginState,
        target: Option<QrLoginProfileTarget>,
    );
    fn on_enter_groovestats_login(
        state: &mut Self::GrooveStatsLoginState,
        request: Self::QrLoginRequest,
        show_arrowcloud_next: bool,
        dedicated_three_key_nav: bool,
    );
    fn update_groovestats_login(
        state: &mut Self::GrooveStatsLoginState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn apply_groovestats_login_events(
        state: &mut Self::GrooveStatsLoginState,
        events: Vec<Self::QrLoginEvent>,
    );
    fn handle_groovestats_login_input(
        state: &mut Self::GrooveStatsLoginState,
        event: &Self::ServiceInput,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn push_groovestats_login_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::GrooveStatsLoginState,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Mappings ---
    fn init_mappings(runtime: Self::MappingsRuntime) -> Self::MappingsState;
    fn set_mappings_color_index(state: &mut Self::MappingsState, color_index: i32);
    fn update_mappings(
        state: &mut Self::MappingsState,
        delta_time: f32,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_mappings_input(
        state: &mut Self::MappingsState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_mappings_raw_key(
        state: &mut Self::MappingsState,
        event: &Self::ServiceRawKey,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_mappings_raw_pad(
        state: &mut Self::MappingsState,
        event: &Self::ServiceRawPad,
    ) -> (bool, ThemeEffect<Self::Screen, Self::RuntimeRequest>);
    fn push_mappings_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::MappingsState,
        assets: &Self::ServiceAssets,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );

    // --- Manage Local Profiles ---
    fn init_manage_local_profiles(view: ManageLocalProfilesView) -> Self::ManageLocalProfilesState;
    fn set_manage_local_profiles_color_index(
        state: &mut Self::ManageLocalProfilesState,
        color_index: i32,
    );
    fn sync_manage_local_profiles_runtime(
        state: &mut Self::ManageLocalProfilesState,
        view: ManageLocalProfilesView,
    );
    fn update_manage_local_profiles(
        state: &mut Self::ManageLocalProfilesState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn apply_manage_local_profile_event(
        state: &mut Self::ManageLocalProfilesState,
        event: Self::LocalProfileEvent,
    );
    fn apply_manage_local_profile_import_events(
        state: &mut Self::ManageLocalProfilesState,
        events: Vec<Self::ProfileImportEvent>,
    );
    fn handle_manage_local_profiles_input(
        state: &mut Self::ManageLocalProfilesState,
        event: &Self::ServiceInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_manage_local_profiles_raw_key(
        state: &mut Self::ManageLocalProfilesState,
        event: &Self::ServiceRawKey,
    ) -> ThemeInputResult<Self::Screen, Self::RuntimeRequest>;
    fn handle_manage_local_profiles_text(
        state: &mut Self::ManageLocalProfilesState,
        text: &str,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_manage_local_profiles_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::ManageLocalProfilesState,
        assets: &Self::ServiceAssets,
        alpha_multiplier: f32,
        visual_policy: Self::ServiceVisualPolicy,
    );
}

/// Concrete-theme contract for the FSR pad configuration screen.
pub trait ThemePadConfig: ThemeTransitions {
    type PadConfigState;
    type PadConfigVisualPolicy: Copy;
    type PadConfigInput;
    type PadConfigRawKey;
    type PadConfigPadView;
    type PadConfigDeviceId: Copy;
    type PadConfigHostAction: Copy;

    fn init_pad_config() -> Self::PadConfigState;
    fn set_pad_config_color_index(state: &mut Self::PadConfigState, color_index: i32);
    fn set_pad_config_return_screen(state: &mut Self::PadConfigState, screen: Screen);
    fn set_pad_config_filter(state: &mut Self::PadConfigState, filter: PadFilter);
    fn reset_pad_config_modes(state: &mut Self::PadConfigState);
    fn set_pad_config_fsr_enabled(state: &mut Self::PadConfigState, enabled: bool);
    fn set_pad_config_managed_active(state: &mut Self::PadConfigState, active: bool);
    fn set_pad_config_save_available(state: &mut Self::PadConfigState, available: bool);
    fn take_pad_config_pads(state: &mut Self::PadConfigState) -> Vec<Self::PadConfigPadView>;
    fn set_pad_config_pads(state: &mut Self::PadConfigState, pads: Vec<Self::PadConfigPadView>);
    fn take_pad_config_commands(
        state: &mut Self::PadConfigState,
    ) -> Vec<PadCommand<Self::PadConfigDeviceId, Self::PadConfigHostAction>>;
    fn pad_config_selected_device(state: &Self::PadConfigState) -> Option<Self::PadConfigDeviceId>;
    fn set_pad_config_profiles(state: &mut Self::PadConfigState, profiles: Vec<PadProfileEntry>);
    fn update_pad_config(
        state: &mut Self::PadConfigState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_pad_config_input(
        state: &mut Self::PadConfigState,
        event: &Self::PadConfigInput,
        fine: bool,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_pad_config_raw_key(
        state: &mut Self::PadConfigState,
        event: &Self::PadConfigRawKey,
        shift_held: bool,
    ) -> bool;
    fn push_pad_config_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::PadConfigState,
        visual_policy: Self::PadConfigVisualPolicy,
    );
}

/// Concrete-theme contract for the Content Browser screen and its preview noteskin loader hooks.
pub trait ThemeContentBrowser: ThemeTransitions {
    type ContentBrowserState;
    type ContentBrowserVisualPolicy: Copy;
    type ContentBrowserInput;
    type ContentBrowserRawKey;
    type ContentBrowserKeyCode;
    type ContentBrowserAssets: ?Sized;
    type ContentBrowserOnline;
    type ContentBrowserDescribeView;
    type ContentBrowserRipOptions;
    type ContentBrowserNoteskin;
    type ContentBrowserReloadEvent;
    type ContentBrowserSyncRequest;
    type ContentBrowserSyncEvent;

    fn preview_skin_textures(skin: &Self::ContentBrowserNoteskin) -> Vec<(Arc<str>, bool)>;
    fn preview_skin_models(skin: &Self::ContentBrowserNoteskin) -> Box<dyn Any + Send>;

    fn init_content_browser() -> Self::ContentBrowserState;
    fn set_content_browser_color_index(state: &mut Self::ContentBrowserState, color_index: i32);
    fn on_enter_content_browser(state: &mut Self::ContentBrowserState);
    fn update_content_browser(state: &mut Self::ContentBrowserState, delta_time: f32);
    fn handle_content_browser_input(
        state: &mut Self::ContentBrowserState,
        event: &Self::ContentBrowserInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn handle_content_browser_raw_key(
        state: &mut Self::ContentBrowserState,
        event: &Self::ContentBrowserRawKey,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool;
    fn handle_content_browser_text(
        state: &mut Self::ContentBrowserState,
        text: &str,
        typed_by: Option<Self::ContentBrowserKeyCode>,
        repeat: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn sync_content_browser_services(
        state: &mut Self::ContentBrowserState,
        services: BrowserServicesView<Self::ContentBrowserOnline>,
        ready_song_dirs: Vec<PathBuf>,
        installed_groups: Option<Vec<BrowserInstalledPack>>,
    );
    fn content_browser_wanted_pack_page(state: &Self::ContentBrowserState) -> Option<u64>;
    fn content_browser_wanted_search(state: &Self::ContentBrowserState) -> Option<&str>;
    fn content_browser_wants_more_pages(state: &Self::ContentBrowserState) -> bool;
    fn content_browser_wants_beginner_walk(state: &Self::ContentBrowserState) -> bool;
    fn content_browser_beginner_candidates(state: &Self::ContentBrowserState) -> Vec<u64>;
    fn content_browser_beginner_showing(state: &Self::ContentBrowserState) -> bool;
    fn content_browser_wanted_descriptions(state: &Self::ContentBrowserState) -> Vec<(u64, &str)>;
    fn content_browser_wanted_view(
        state: &Self::ContentBrowserState,
    ) -> Option<Self::ContentBrowserDescribeView>;
    fn content_browser_wanted_banners(state: &Self::ContentBrowserState) -> Vec<(u64, String)>;
    fn content_browser_rip_showing(state: &Self::ContentBrowserState) -> bool;
    fn take_content_browser_rip_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<BrowserRipRequest<Self::ContentBrowserRipOptions>>;
    fn content_browser_rip_refused(state: &mut Self::ContentBrowserState, reason: String);
    fn content_browser_wanted_pack_check(state: &mut Self::ContentBrowserState) -> Option<String>;
    fn set_content_browser_pack_check(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        result: Result<(), String>,
    );
    fn take_content_browser_pack_shift(
        state: &mut Self::ContentBrowserState,
    ) -> Option<BrowserPackShift>;
    fn begin_content_browser_pack_measure(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        songs: &[Arc<SongData>],
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<Self::ContentBrowserSyncRequest>;
    fn content_browser_pack_sync_group(state: &Self::ContentBrowserState) -> Option<&str>;
    fn content_browser_measured_settled_simfiles(
        state: &Self::ContentBrowserState,
    ) -> Vec<PathBuf>;
    fn apply_content_browser_sync_analysis_events(
        state: &mut Self::ContentBrowserState,
        events: &mut Vec<Self::ContentBrowserSyncEvent>,
    );
    fn finish_content_browser_pack_sync(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        recorded: Option<SyncPref>,
        result: Result<String, String>,
    );
    fn finish_content_browser_pack_deletion(
        state: &mut Self::ContentBrowserState,
        result: Result<usize, String>,
    );
    fn take_content_browser_song_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<BrowserSongRequest>;
    fn content_browser_song_request_refused(state: &mut Self::ContentBrowserState, reason: String);
    fn take_content_browser_audio_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<AudioRequest>;
    fn content_browser_preview_active(state: &Self::ContentBrowserState) -> bool;
    fn set_content_browser_music_time(
        state: &mut Self::ContentBrowserState,
        seconds: Option<f32>,
    );
    fn set_content_browser_preview_skin(
        state: &mut Self::ContentBrowserState,
        skin: Option<Arc<Self::ContentBrowserNoteskin>>,
        models: Option<Box<dyn Any + Send>>,
    );
    fn take_content_browser_pending_reload_dirs(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<PathBuf>;
    fn sync_content_browser_reload_events(
        state: &mut Self::ContentBrowserState,
        events: Vec<Self::ContentBrowserReloadEvent>,
    ) -> bool;
    fn push_content_browser_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::ContentBrowserState,
        assets: &Self::ContentBrowserAssets,
        visual_policy: Self::ContentBrowserVisualPolicy,
    );
}
