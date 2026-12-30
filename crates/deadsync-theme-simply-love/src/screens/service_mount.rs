//! Mount adapters implementing the service, pad-config, and content-browser theme contracts.

use crate::SimplyLoveTheme;
use crate::screens::{
    arrowcloud_login, content_browser, credits, groovestats_login, input as input_screen,
    manage_local_profiles, mappings, options, overscan_adjustment, pad_config, sandbox, smx_assign,
    test_lights,
};
use crate::views::{MappingsRuntimeView, OptionsInitView, SimplyLoveVisualPolicyView};
use deadlib_assets::AssetView;
use deadlib_platform::input::{KeyCode, PadEvent, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_assets::noteskin::Noteskin;
use deadsync_assets::progress::{ApplyReplayGainEvent, ContentReloadEvent};
use deadsync_chart::{SongData, SyncPref};
use deadsync_config::app_config::Config;
use deadsync_config::judgment_palettes::JudgmentPaletteCatalog;
use deadsync_config::theme::GameFlag;
use deadsync_input::fsr::{HostPadAction, PadDeviceId, PadView};
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_online::ContentBrowserSnapshots;
use deadsync_online::requestline::Status as RequestlineStatus;
use deadsync_online::rip_packs::RipOptions;
use deadsync_online::smo_describe::View as DescribeView;
use deadsync_online::stepmaniaonline::Snapshot as StepManiaOnlineSnapshot;
use deadsync_profile::PlayerOptionsData;
use deadsync_theme::profile_picker::ManageLocalProfilesView;
use deadsync_theme::service_screens::{
    BrowserInstalledPack, BrowserPackShift, BrowserRipRequest, BrowserServicesView,
    BrowserSongRequest, OverscanAdjustmentView, PadCommand, PadFilter, QrLoginProfileTarget,
    ThemeContentBrowser, ThemePadConfig, ThemeServiceScreens,
};
use deadsync_theme::system_options::{
    OptionsSongPackView, ThemeSystemOptions, UpdaterView,
};
use deadsync_theme::views::{
    GamepadSystemView, GraphicsMonitorView, LightsTestView, PadProfileEntry, SmxAssignmentView,
    SystemOptionsRenderer,
};
use deadsync_theme::{
    AudioRequest, DisplayModeChoice, FullscreenChoice, PresentPolicyChoice, RendererChoice, Screen,
    ThemeEffect, ThemeInputResult,
};
use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

impl ThemeServiceScreens for SimplyLoveTheme {
    type ServiceVisualPolicy = SimplyLoveVisualPolicyView;
    type ServiceInput = InputEvent;
    type ServiceVirtualAction = VirtualAction;
    type ServiceRawKey = RawKeyboardEvent;
    type ServiceRawPad = PadEvent;
    type ServiceGame = GameFlag;
    type ServiceAssets = dyn AssetView;
    type MappingsRuntime = MappingsRuntimeView;
    type QrLoginRequest = crate::SimplyLoveQrLoginRequest;
    type QrLoginEvent = crate::SimplyLoveQrLoginEvent;
    type LocalProfileEvent = crate::SimplyLoveLocalProfileEvent;
    type ProfileImportEvent = crate::SimplyLoveProfileImportEvent;

    type CreditsState = credits::State;
    type SandboxState = sandbox::State;
    type OverscanAdjustmentState = overscan_adjustment::State;
    type TestLightsState = test_lights::State;
    type TestInputState = input_screen::State;
    type SmxAssignState = smx_assign::State;
    type ArrowCloudLoginState = arrowcloud_login::State;
    type GrooveStatsLoginState = groovestats_login::State;
    type MappingsState = mappings::State;
    type ManageLocalProfilesState = manage_local_profiles::State;

    fn map_menu_action(
        action: VirtualAction,
        game: GameFlag,
        only_dedicated_menu_buttons: bool,
    ) -> VirtualAction {
        input_screen::menu_action(action, game, only_dedicated_menu_buttons)
    }

    // --- Credits ---
    fn init_credits() -> Self::CreditsState {
        credits::init()
    }

    fn set_credits_color_index(state: &mut Self::CreditsState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn update_credits(state: &mut Self::CreditsState, delta_time: f32) {
        credits::update(state, delta_time);
    }

    fn handle_credits_input(
        state: &mut Self::CreditsState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        credits::handle_input(state, event)
    }

    fn push_credits_actors(
        actors: &mut Vec<Actor>,
        state: &Self::CreditsState,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        credits::push_actors(actors, state, visual_policy);
    }

    // --- Sandbox ---
    fn init_sandbox() -> Self::SandboxState {
        sandbox::init()
    }

    fn update_sandbox(state: &mut Self::SandboxState, delta_time: f32) {
        sandbox::update(state, delta_time);
    }

    fn handle_sandbox_input(
        state: &mut Self::SandboxState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        sandbox::handle_input(state, event)
    }

    fn handle_sandbox_raw_key(
        state: &mut Self::SandboxState,
        event: &RawKeyboardEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        sandbox::handle_raw_key_event(state, event)
    }

    fn handle_sandbox_raw_pad(state: &mut Self::SandboxState, event: &PadEvent) {
        sandbox::handle_raw_pad_event(state, event);
    }

    fn handle_sandbox_gamepad_system(state: &mut Self::SandboxState, event: &GamepadSystemView) {
        sandbox::handle_gamepad_system_event(state, event);
    }

    fn push_sandbox_actors(
        actors: &mut Vec<Actor>,
        state: &Self::SandboxState,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        sandbox::push_actors(actors, state, visual_policy);
    }

    // --- Overscan Adjustment ---
    fn init_overscan_adjustment() -> Self::OverscanAdjustmentState {
        overscan_adjustment::init()
    }

    fn set_overscan_adjustment_color_index(
        state: &mut Self::OverscanAdjustmentState,
        color_index: i32,
    ) {
        state.active_color_index = color_index;
    }

    fn on_enter_overscan_adjustment(
        state: &mut Self::OverscanAdjustmentState,
        view: OverscanAdjustmentView,
    ) {
        overscan_adjustment::on_enter(state, view);
    }

    fn update_overscan_adjustment(state: &mut Self::OverscanAdjustmentState, delta_time: f32) {
        overscan_adjustment::update(state, delta_time);
    }

    fn handle_overscan_adjustment_raw_key(
        state: &mut Self::OverscanAdjustmentState,
        event: &RawKeyboardEvent,
    ) -> bool {
        overscan_adjustment::handle_raw_key_event(state, event)
    }

    fn handle_overscan_adjustment_input(
        state: &mut Self::OverscanAdjustmentState,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        overscan_adjustment::handle_input(state, event, effects);
    }

    fn push_overscan_adjustment_actors(
        actors: &mut Vec<Actor>,
        state: &Self::OverscanAdjustmentState,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        overscan_adjustment::push_actors(actors, state, alpha_multiplier, visual_policy);
    }

    // --- Test Lights ---
    fn init_test_lights() -> Self::TestLightsState {
        test_lights::init()
    }

    fn set_test_lights_color_index(state: &mut Self::TestLightsState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn on_enter_test_lights(state: &mut Self::TestLightsState) {
        test_lights::on_enter(state);
    }

    fn update_test_lights(
        state: &mut Self::TestLightsState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>> {
        test_lights::update(state, delta_time)
    }

    fn handle_test_lights_input(
        state: &mut Self::TestLightsState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        test_lights::handle_input(state, event)
    }

    fn push_test_lights_actors(
        actors: &mut Vec<Actor>,
        state: &Self::TestLightsState,
        lights: LightsTestView,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        test_lights::push_actors(actors, state, lights, alpha_multiplier, visual_policy);
    }

    // --- Test Input ---
    fn init_test_input() -> Self::TestInputState {
        input_screen::init()
    }

    fn set_test_input_color_index(state: &mut Self::TestInputState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn on_enter_test_input(state: &mut Self::TestInputState, dedicated_three_key_nav: bool) {
        input_screen::on_enter(state, dedicated_three_key_nav);
    }

    fn update_test_input(
        state: &mut Self::TestInputState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>> {
        input_screen::update(state, delta_time)
    }

    fn handle_test_input_input(
        state: &mut Self::TestInputState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        input_screen::handle_input(state, event)
    }

    fn handle_test_input_raw_key(
        state: &mut Self::TestInputState,
        event: &RawKeyboardEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        input_screen::handle_raw_key_event(state, event)
    }

    fn handle_test_input_raw_pad(state: &mut Self::TestInputState, event: &PadEvent) {
        input_screen::handle_raw_pad_event(state, event);
    }

    fn set_test_input_snek_sensors(
        state: &mut Self::TestInputState,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        input_screen::set_snek_sensor_state(state, connected, read_error, sensors, revision);
    }

    fn push_test_input_actors(
        actors: &mut Vec<Actor>,
        state: &Self::TestInputState,
        game: GameFlag,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        input_screen::push_actors(actors, state, game, visual_policy);
    }

    // --- SMX Assign Pads ---
    fn init_smx_assign() -> Self::SmxAssignState {
        smx_assign::init()
    }

    fn set_smx_assign_color_index(state: &mut Self::SmxAssignState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn on_enter_smx_assign(
        state: &mut Self::SmxAssignState,
        view: &SmxAssignmentView,
        return_screen: Screen,
    ) {
        smx_assign::on_enter(state, view, return_screen);
    }

    fn update_smx_assign(
        state: &mut Self::SmxAssignState,
        delta_time: f32,
        view: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        smx_assign::update(state, delta_time, view, effects);
    }

    fn handle_smx_assign_input(
        state: &mut Self::SmxAssignState,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        smx_assign::handle_input(state, event, effects);
    }

    fn push_smx_assign_actors(
        actors: &mut Vec<Actor>,
        state: &Self::SmxAssignState,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        smx_assign::push_actors(actors, state, alpha_multiplier, visual_policy);
    }

    // --- ArrowCloud Login ---
    fn init_arrowcloud_login(
        color_index: i32,
        dedicated_three_key_nav: bool,
    ) -> Self::ArrowCloudLoginState {
        arrowcloud_login::init(color_index, dedicated_three_key_nav)
    }

    fn set_arrowcloud_login_color_index(state: &mut Self::ArrowCloudLoginState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn arrowcloud_login_target_profile(
        state: &Self::ArrowCloudLoginState,
    ) -> Option<&QrLoginProfileTarget> {
        state.target_profile.as_ref()
    }

    fn set_arrowcloud_login_target_profile(
        state: &mut Self::ArrowCloudLoginState,
        target: Option<QrLoginProfileTarget>,
    ) {
        state.target_profile = target;
    }

    fn on_enter_arrowcloud_login(
        state: &mut Self::ArrowCloudLoginState,
        request: Self::QrLoginRequest,
        dedicated_three_key_nav: bool,
    ) {
        arrowcloud_login::on_enter(state, request, dedicated_three_key_nav);
    }

    fn update_arrowcloud_login(
        state: &mut Self::ArrowCloudLoginState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        arrowcloud_login::update(state, delta_time, effects);
    }

    fn apply_arrowcloud_login_events(
        state: &mut Self::ArrowCloudLoginState,
        events: Vec<Self::QrLoginEvent>,
    ) {
        arrowcloud_login::apply_events(state, events);
    }

    fn handle_arrowcloud_login_input(
        state: &mut Self::ArrowCloudLoginState,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        arrowcloud_login::handle_input(state, event, effects);
    }

    fn push_arrowcloud_login_actors(
        actors: &mut Vec<Actor>,
        state: &Self::ArrowCloudLoginState,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        arrowcloud_login::push_actors(actors, state, alpha_multiplier, visual_policy);
    }

    // --- GrooveStats Login ---
    fn init_groovestats_login(
        color_index: i32,
        dedicated_three_key_nav: bool,
    ) -> Self::GrooveStatsLoginState {
        groovestats_login::init(color_index, dedicated_three_key_nav)
    }

    fn set_groovestats_login_color_index(
        state: &mut Self::GrooveStatsLoginState,
        color_index: i32,
    ) {
        state.active_color_index = color_index;
    }

    fn groovestats_login_target_profile(
        state: &Self::GrooveStatsLoginState,
    ) -> Option<&QrLoginProfileTarget> {
        state.target_profile.as_ref()
    }

    fn set_groovestats_login_target_profile(
        state: &mut Self::GrooveStatsLoginState,
        target: Option<QrLoginProfileTarget>,
    ) {
        state.target_profile = target;
    }

    fn on_enter_groovestats_login(
        state: &mut Self::GrooveStatsLoginState,
        request: Self::QrLoginRequest,
        show_arrowcloud_next: bool,
        dedicated_three_key_nav: bool,
    ) {
        groovestats_login::on_enter(state, request, show_arrowcloud_next, dedicated_three_key_nav);
    }

    fn update_groovestats_login(
        state: &mut Self::GrooveStatsLoginState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        groovestats_login::update(state, delta_time, effects);
    }

    fn apply_groovestats_login_events(
        state: &mut Self::GrooveStatsLoginState,
        events: Vec<Self::QrLoginEvent>,
    ) {
        groovestats_login::apply_events(state, events);
    }

    fn handle_groovestats_login_input(
        state: &mut Self::GrooveStatsLoginState,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        groovestats_login::handle_input(state, event, effects);
    }

    fn push_groovestats_login_actors(
        actors: &mut Vec<Actor>,
        state: &Self::GrooveStatsLoginState,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        groovestats_login::push_actors(actors, state, alpha_multiplier, visual_policy);
    }

    // --- Mappings ---
    fn init_mappings(runtime: MappingsRuntimeView) -> Self::MappingsState {
        mappings::init(runtime)
    }

    fn set_mappings_color_index(state: &mut Self::MappingsState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn update_mappings(
        state: &mut Self::MappingsState,
        delta_time: f32,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        mappings::update(state, delta_time)
    }

    fn handle_mappings_input(
        state: &mut Self::MappingsState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        mappings::handle_input(state, event)
    }

    fn handle_mappings_raw_key(
        state: &mut Self::MappingsState,
        event: &RawKeyboardEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        mappings::handle_raw_key_event(state, event)
    }

    fn handle_mappings_raw_pad(
        state: &mut Self::MappingsState,
        event: &PadEvent,
    ) -> (bool, ThemeEffect<Self::Screen, Self::RuntimeRequest>) {
        mappings::handle_raw_pad_event(state, event)
    }

    fn push_mappings_actors(
        actors: &mut Vec<Actor>,
        state: &Self::MappingsState,
        assets: &dyn AssetView,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        mappings::push_actors(actors, state, assets, alpha_multiplier, visual_policy);
    }

    // --- Manage Local Profiles ---
    fn init_manage_local_profiles(view: ManageLocalProfilesView) -> Self::ManageLocalProfilesState {
        manage_local_profiles::init(view)
    }

    fn set_manage_local_profiles_color_index(
        state: &mut Self::ManageLocalProfilesState,
        color_index: i32,
    ) {
        state.active_color_index = color_index;
    }

    fn sync_manage_local_profiles_runtime(
        state: &mut Self::ManageLocalProfilesState,
        view: ManageLocalProfilesView,
    ) {
        manage_local_profiles::sync_runtime_view(state, view);
    }

    fn update_manage_local_profiles(
        state: &mut Self::ManageLocalProfilesState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        manage_local_profiles::update(state, delta_time, effects);
    }

    fn apply_manage_local_profile_event(
        state: &mut Self::ManageLocalProfilesState,
        event: Self::LocalProfileEvent,
    ) {
        manage_local_profiles::apply_local_profile_event(state, event);
    }

    fn apply_manage_local_profile_import_events(
        state: &mut Self::ManageLocalProfilesState,
        events: Vec<Self::ProfileImportEvent>,
    ) {
        manage_local_profiles::apply_import_events(state, events);
    }

    fn handle_manage_local_profiles_input(
        state: &mut Self::ManageLocalProfilesState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        manage_local_profiles::handle_input(state, event)
    }

    fn handle_manage_local_profiles_raw_key(
        state: &mut Self::ManageLocalProfilesState,
        event: &RawKeyboardEvent,
    ) -> ThemeInputResult<Self::Screen, Self::RuntimeRequest> {
        manage_local_profiles::handle_raw_key_event(state, event)
    }

    fn handle_manage_local_profiles_text(
        state: &mut Self::ManageLocalProfilesState,
        text: &str,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        manage_local_profiles::handle_text(state, text)
    }

    fn push_manage_local_profiles_actors(
        actors: &mut Vec<Actor>,
        state: &Self::ManageLocalProfilesState,
        assets: &dyn AssetView,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        manage_local_profiles::push_actors(actors, state, assets, alpha_multiplier, visual_policy);
    }
}

impl ThemePadConfig for SimplyLoveTheme {
    type PadConfigState = pad_config::State;
    type PadConfigVisualPolicy = SimplyLoveVisualPolicyView;
    type PadConfigInput = InputEvent;
    type PadConfigRawKey = RawKeyboardEvent;
    type PadConfigPadView = PadView;
    type PadConfigDeviceId = PadDeviceId;
    type PadConfigHostAction = HostPadAction;

    fn init_pad_config() -> Self::PadConfigState {
        pad_config::init()
    }

    fn set_pad_config_color_index(state: &mut Self::PadConfigState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn set_pad_config_return_screen(state: &mut Self::PadConfigState, screen: Screen) {
        pad_config::set_return_screen(state, screen);
    }

    fn set_pad_config_filter(state: &mut Self::PadConfigState, filter: PadFilter) {
        pad_config::set_filter(state, filter);
    }

    fn reset_pad_config_modes(state: &mut Self::PadConfigState) {
        pad_config::reset_modes(state);
    }

    fn set_pad_config_fsr_enabled(state: &mut Self::PadConfigState, enabled: bool) {
        pad_config::set_fsr_enabled(state, enabled);
    }

    fn set_pad_config_managed_active(state: &mut Self::PadConfigState, active: bool) {
        pad_config::set_managed_active(state, active);
    }

    fn set_pad_config_save_available(state: &mut Self::PadConfigState, available: bool) {
        pad_config::set_save_available(state, available);
    }

    fn take_pad_config_pads(state: &mut Self::PadConfigState) -> Vec<PadView> {
        pad_config::take_pads(state)
    }

    fn set_pad_config_pads(state: &mut Self::PadConfigState, pads: Vec<PadView>) {
        pad_config::set_pads(state, pads);
    }

    fn take_pad_config_commands(
        state: &mut Self::PadConfigState,
    ) -> Vec<PadCommand<PadDeviceId, HostPadAction>> {
        pad_config::take_commands(state)
    }

    fn pad_config_selected_device(state: &Self::PadConfigState) -> Option<PadDeviceId> {
        pad_config::selected_device(state)
    }

    fn set_pad_config_profiles(state: &mut Self::PadConfigState, profiles: Vec<PadProfileEntry>) {
        pad_config::set_profiles(state, profiles);
    }

    fn update_pad_config(
        state: &mut Self::PadConfigState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>> {
        pad_config::update(state, delta_time)
    }

    fn handle_pad_config_input(
        state: &mut Self::PadConfigState,
        event: &InputEvent,
        fine: bool,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        pad_config::handle_input(state, event, fine)
    }

    fn handle_pad_config_raw_key(
        state: &mut Self::PadConfigState,
        event: &RawKeyboardEvent,
        shift_held: bool,
    ) -> bool {
        pad_config::handle_raw_key_event_with_modifiers(state, event, shift_held)
    }

    fn push_pad_config_actors(
        actors: &mut Vec<Actor>,
        state: &Self::PadConfigState,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        pad_config::push_actors(actors, state, visual_policy);
    }
}

impl ThemeContentBrowser for SimplyLoveTheme {
    type ContentBrowserState = content_browser::State;
    type ContentBrowserVisualPolicy = SimplyLoveVisualPolicyView;
    type ContentBrowserInput = InputEvent;
    type ContentBrowserRawKey = RawKeyboardEvent;
    type ContentBrowserKeyCode = KeyCode;
    type ContentBrowserAssets = dyn AssetView;
    type ContentBrowserOnline = ContentBrowserSnapshots;
    type ContentBrowserDescribeView = DescribeView;
    type ContentBrowserRipOptions = RipOptions;
    type ContentBrowserNoteskin = Noteskin;
    type ContentBrowserReloadEvent = ContentReloadEvent;
    type ContentBrowserSyncRequest = crate::SimplyLoveSyncRequest;
    type ContentBrowserSyncEvent = crate::SimplyLoveSyncEvent;

    fn preview_skin_textures(skin: &Noteskin) -> Vec<(Arc<str>, bool)> {
        content_browser::preview_skin_textures(skin)
    }

    fn preview_skin_models(skin: &Noteskin) -> Box<dyn Any + Send> {
        Box::new(content_browser::preview_skin_models(skin))
    }

    fn init_content_browser() -> Self::ContentBrowserState {
        content_browser::init()
    }

    fn set_content_browser_color_index(state: &mut Self::ContentBrowserState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn on_enter_content_browser(state: &mut Self::ContentBrowserState) {
        content_browser::on_enter(state);
    }

    fn update_content_browser(state: &mut Self::ContentBrowserState, delta_time: f32) {
        content_browser::update(state, delta_time);
    }

    fn handle_content_browser_input(
        state: &mut Self::ContentBrowserState,
        event: &InputEvent,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest> {
        content_browser::handle_input(state, event)
    }

    fn handle_content_browser_raw_key(
        state: &mut Self::ContentBrowserState,
        event: &RawKeyboardEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool {
        content_browser::handle_raw_key_event(state, event, effects)
    }

    fn handle_content_browser_text(
        state: &mut Self::ContentBrowserState,
        text: &str,
        typed_by: Option<KeyCode>,
        repeat: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        content_browser::handle_text(state, text, typed_by, repeat, effects);
    }

    fn sync_content_browser_services(
        state: &mut Self::ContentBrowserState,
        services: BrowserServicesView<ContentBrowserSnapshots>,
        ready_song_dirs: Vec<PathBuf>,
        installed_groups: Option<Vec<BrowserInstalledPack>>,
    ) {
        content_browser::sync_stepmaniaonline(
            state,
            content_browser::Services::from_host(services),
            ready_song_dirs,
            installed_groups,
        );
    }

    fn content_browser_wanted_pack_page(state: &Self::ContentBrowserState) -> Option<u64> {
        content_browser::wanted_pack_page(state)
    }

    fn content_browser_wanted_search(state: &Self::ContentBrowserState) -> Option<&str> {
        content_browser::wanted_search(state)
    }

    fn content_browser_wants_more_pages(state: &Self::ContentBrowserState) -> bool {
        content_browser::wants_more_pages(state)
    }

    fn content_browser_wants_beginner_walk(state: &Self::ContentBrowserState) -> bool {
        content_browser::wants_beginner_walk(state)
    }

    fn content_browser_beginner_candidates(state: &Self::ContentBrowserState) -> Vec<u64> {
        content_browser::beginner_candidates(state)
    }

    fn content_browser_beginner_showing(state: &Self::ContentBrowserState) -> bool {
        content_browser::beginner_showing(state)
    }

    fn content_browser_wanted_descriptions(state: &Self::ContentBrowserState) -> Vec<(u64, &str)> {
        content_browser::wanted_descriptions(state)
    }

    fn content_browser_wanted_view(state: &Self::ContentBrowserState) -> Option<DescribeView> {
        content_browser::wanted_view(state)
    }

    fn content_browser_wanted_banners(state: &Self::ContentBrowserState) -> Vec<(u64, String)> {
        content_browser::wanted_banners(state)
    }

    fn content_browser_rip_showing(state: &Self::ContentBrowserState) -> bool {
        content_browser::rip_showing(state)
    }

    fn take_content_browser_rip_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<BrowserRipRequest<RipOptions>> {
        content_browser::take_rip_requests(state)
    }

    fn content_browser_rip_refused(state: &mut Self::ContentBrowserState, reason: String) {
        content_browser::rip_refused(state, reason);
    }

    fn content_browser_wanted_pack_check(state: &mut Self::ContentBrowserState) -> Option<String> {
        content_browser::wanted_pack_check(state)
    }

    fn set_content_browser_pack_check(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        result: Result<(), String>,
    ) {
        content_browser::set_pack_check(state, group_name, result);
    }

    fn take_content_browser_pack_shift(
        state: &mut Self::ContentBrowserState,
    ) -> Option<BrowserPackShift> {
        content_browser::take_pack_shift(state)
    }

    fn begin_content_browser_pack_measure(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        songs: &[Arc<SongData>],
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<crate::SimplyLoveSyncRequest> {
        content_browser::begin_pack_measure(
            state,
            group_name,
            songs,
            chart_type,
            preferred_difficulty_index,
        )
    }

    fn content_browser_pack_sync_group(state: &Self::ContentBrowserState) -> Option<&str> {
        content_browser::pack_sync_group(state)
    }

    fn content_browser_measured_settled_simfiles(
        state: &Self::ContentBrowserState,
    ) -> Vec<PathBuf> {
        content_browser::measured_settled_simfiles(state)
    }

    fn apply_content_browser_sync_analysis_events(
        state: &mut Self::ContentBrowserState,
        events: &mut Vec<crate::SimplyLoveSyncEvent>,
    ) {
        content_browser::apply_sync_analysis_events(state, events);
    }

    fn finish_content_browser_pack_sync(
        state: &mut Self::ContentBrowserState,
        group_name: &str,
        recorded: Option<SyncPref>,
        result: Result<String, String>,
    ) {
        content_browser::finish_pack_sync(state, group_name, recorded, result);
    }

    fn finish_content_browser_pack_deletion(
        state: &mut Self::ContentBrowserState,
        result: Result<usize, String>,
    ) {
        content_browser::finish_pack_deletion(state, result);
    }

    fn take_content_browser_song_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<BrowserSongRequest> {
        content_browser::take_song_requests(state)
    }

    fn content_browser_song_request_refused(state: &mut Self::ContentBrowserState, reason: String) {
        content_browser::song_request_refused(state, reason);
    }

    fn take_content_browser_audio_requests(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<AudioRequest> {
        content_browser::take_audio_requests(state)
    }

    fn content_browser_preview_active(state: &Self::ContentBrowserState) -> bool {
        content_browser::preview_active(state)
    }

    fn set_content_browser_music_time(
        state: &mut Self::ContentBrowserState,
        seconds: Option<f32>,
    ) {
        content_browser::set_music_time(state, seconds);
    }

    fn set_content_browser_preview_skin(
        state: &mut Self::ContentBrowserState,
        skin: Option<Arc<Noteskin>>,
        models: Option<Box<dyn Any + Send>>,
    ) {
        let models = models.and_then(|boxed| {
            boxed
                .downcast::<content_browser::PreviewSkinModels>()
                .ok()
                .map(|boxed| *boxed)
        });
        content_browser::set_preview_skin(state, skin, models);
    }

    fn take_content_browser_pending_reload_dirs(
        state: &mut Self::ContentBrowserState,
    ) -> Vec<PathBuf> {
        content_browser::take_pending_reload_dirs(state)
    }

    fn sync_content_browser_reload_events(
        state: &mut Self::ContentBrowserState,
        events: Vec<ContentReloadEvent>,
    ) -> bool {
        content_browser::sync_reload_events(state, events)
    }

    fn push_content_browser_actors(
        actors: &mut Vec<Actor>,
        state: &Self::ContentBrowserState,
        assets: &dyn AssetView,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        content_browser::push_actors(actors, state, assets, visual_policy);
    }
}

impl ThemeSystemOptions for SimplyLoveTheme {
    type OptionsState = options::State;
    type OptionsVisualPolicy = SimplyLoveVisualPolicyView;
    type OptionsInput = InputEvent;
    type OptionsRawKey = RawKeyboardEvent;
    type OptionsAssets = dyn AssetView;
    type OptionsConfig = Config;
    type OptionsJudgmentPalettes = JudgmentPaletteCatalog;
    type OptionsPlayerOptions = PlayerOptionsData;
    type OptionsScoreImportProfile = crate::SimplyLoveScoreImportProfile;
    type OptionsScoreImportEvent = crate::SimplyLoveScoreImportEvent;
    type OptionsReloadEvent = ContentReloadEvent;
    type OptionsReplayGainEvent = ApplyReplayGainEvent;
    type OptionsSyncEvent = crate::SimplyLoveSyncEvent;
    type OptionsRequestlineStatus = RequestlineStatus;
    type OptionsStepManiaOnlineSnapshot = StepManiaOnlineSnapshot;

    fn init_options(view: OptionsInitView) -> Self::OptionsState {
        options::init(view)
    }

    fn options_color_index(state: &Self::OptionsState) -> i32 {
        state.active_color_index
    }

    fn set_options_color_index(state: &mut Self::OptionsState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn options_selected(state: &Self::OptionsState) -> usize {
        state.selected
    }

    fn options_is_main_view(state: &Self::OptionsState) -> bool {
        state.is_main_view()
    }

    fn restore_options_main_selection(state: &mut Self::OptionsState, selected: usize) {
        state.restore_main_selection(selected);
    }

    fn options_page_transition_seconds(state: &Self::OptionsState) -> f32 {
        state.page_transition_seconds()
    }

    fn open_options_input_submenu(state: &mut Self::OptionsState) {
        options::open_input_submenu(state);
    }

    fn open_options_lights_submenu(state: &mut Self::OptionsState) {
        options::open_lights_submenu(state);
    }

    fn open_options_graphics_submenu(state: &mut Self::OptionsState) {
        options::open_graphics_submenu(state);
    }

    fn open_options_smx_config_submenu(state: &mut Self::OptionsState) {
        options::open_smx_config_submenu(state);
    }

    fn options_is_smx_config_view(state: &Self::OptionsState) -> bool {
        options::is_smx_config_view(state)
    }

    fn update_options(
        state: &mut Self::OptionsState,
        delta_time: f32,
        assets: &dyn AssetView,
        smx_assignment: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        options::update(state, delta_time, assets, smx_assignment, effects);
    }

    fn handle_options_input(
        state: &mut Self::OptionsState,
        assets: &dyn AssetView,
        updater: &UpdaterView,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        options::handle_input(state, assets, updater, event, effects);
    }

    fn handle_options_raw_key(
        state: &mut Self::OptionsState,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool {
        options::handle_raw_key_event(state, key, text, ctrl_held, effects)
    }

    fn sync_options_updater_panels(
        state: &mut Self::OptionsState,
        updater: &UpdaterView,
        update_changed: bool,
        ffmpeg_changed: bool,
        workshop_changed: bool,
    ) {
        options::sync_updater_panels(state, updater, update_changed, ffmpeg_changed, workshop_changed);
    }

    fn sync_options_song_packs(
        state: &mut Self::OptionsState,
        song_packs: Vec<OptionsSongPackView>,
    ) {
        options::sync_song_packs(state, song_packs);
    }

    fn sync_options_reload_events(
        state: &mut Self::OptionsState,
        events: Vec<ContentReloadEvent>,
    ) {
        options::sync_reload_events(state, events);
    }

    fn sync_options_requestline_status(
        state: &mut Self::OptionsState,
        status: RequestlineStatus,
    ) {
        options::sync_requestline_status(state, status);
    }

    fn sync_options_stepmaniaonline(
        state: &mut Self::OptionsState,
        snapshot: Arc<StepManiaOnlineSnapshot>,
        ready_song_dirs: Vec<PathBuf>,
    ) {
        options::sync_stepmaniaonline(state, snapshot, ready_song_dirs);
    }

    fn apply_options_score_import_events(
        state: &mut Self::OptionsState,
        events: Vec<crate::SimplyLoveScoreImportEvent>,
    ) {
        options::apply_score_import_events(state, events);
    }

    fn apply_options_replaygain_events(
        state: &mut Self::OptionsState,
        events: Vec<ApplyReplayGainEvent>,
    ) {
        options::apply_apply_replaygain_events(state, events);
    }

    fn apply_options_sync_analysis_events(
        state: &mut Self::OptionsState,
        events: &mut Vec<crate::SimplyLoveSyncEvent>,
    ) {
        options::apply_sync_analysis_events(state, events);
    }

    fn update_options_monitor_specs(
        state: &mut Self::OptionsState,
        specs: Vec<GraphicsMonitorView>,
    ) {
        options::update_monitor_specs(state, specs);
    }

    fn sync_options_video_renderer(state: &mut Self::OptionsState, renderer: RendererChoice) {
        options::sync_video_renderer(state, renderer);
    }

    fn sync_options_display_mode(
        state: &mut Self::OptionsState,
        mode: DisplayModeChoice,
        fullscreen_type: FullscreenChoice,
        monitor: usize,
        monitor_count: usize,
    ) {
        options::sync_display_mode(state, mode, fullscreen_type, monitor, monitor_count);
    }

    fn sync_options_display_resolution(state: &mut Self::OptionsState, width: u32, height: u32) {
        options::sync_display_resolution(state, width, height);
    }

    fn sync_options_refresh_rate(state: &mut Self::OptionsState, millihertz: u32) {
        options::sync_refresh_rate(state, millihertz);
    }

    fn sync_options_display_aspect_ratio(state: &mut Self::OptionsState, aspect_ratio: f32) {
        options::sync_display_aspect_ratio(state, aspect_ratio);
    }

    fn sync_options_show_stats_mode(state: &mut Self::OptionsState, mode: u8) {
        options::sync_show_stats_mode(state, mode);
    }

    fn sync_options_translated_titles(state: &mut Self::OptionsState, enabled: bool) {
        options::sync_translated_titles(state, enabled);
    }

    fn sync_options_max_fps(state: &mut Self::OptionsState, max_fps: u16) {
        options::sync_max_fps(state, max_fps);
    }

    fn sync_options_vsync(state: &mut Self::OptionsState, enabled: bool) {
        options::sync_vsync(state, enabled);
    }

    fn sync_options_high_dpi(state: &mut Self::OptionsState, enabled: bool) {
        options::sync_high_dpi(state, enabled);
    }

    fn sync_options_hide_mouse_cursor(state: &mut Self::OptionsState, enabled: bool) {
        options::sync_hide_mouse_cursor(state, enabled);
    }

    fn sync_options_present_mode_policy(
        state: &mut Self::OptionsState,
        mode: PresentPolicyChoice,
    ) {
        options::sync_present_mode_policy(state, mode);
    }

    fn push_options_actors(
        actors: &mut Vec<Actor>,
        state: &Self::OptionsState,
        assets: &dyn AssetView,
        alpha_multiplier: f32,
        visual_policy: SimplyLoveVisualPolicyView,
        renderer: Option<SystemOptionsRenderer<'_, Actor>>,
    ) {
        options::push_actors_with_layout(
            actors,
            state,
            assets,
            alpha_multiplier,
            visual_policy,
            renderer,
        );
    }
}
