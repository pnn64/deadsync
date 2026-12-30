//! Connects mounted utility, hardware-test, login, and profile-management screens to the shell.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_platform::input::{PadEvent, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_config::app_config::Config;
use deadsync_config::theme::GameFlag;
use deadsync_input::{InputEvent, Keymap, VirtualAction};
use deadsync_theme::ThemeInputResult;
use deadsync_theme::app_requests::{
    AppEffect, LocalProfileEvent, ProfileImportEvent, QrLoginEvent, QrLoginRequest, RuntimeRequest,
};
use deadsync_theme::profile_picker::ManageLocalProfilesView;
use deadsync_theme::service_screens::{
    MappingsHostView, OverscanAdjustmentView, QrLoginProfileTarget, ThemeServiceScreens,
};
use deadsync_theme::views::{GamepadSystemView, LightsTestView, SmxAssignmentView};

pub type MappingsHostRuntime = MappingsHostView<Keymap, GameFlag>;
pub type MenuActionFn = fn(VirtualAction, GameFlag, bool) -> VirtualAction;

#[derive(Clone, Copy)]
pub struct ServiceScreensMount {
    pub menu_action: MenuActionFn,
    pub init_credits: fn(&Config) -> InstalledCredits,
    pub init_sandbox: fn(&Config) -> InstalledSandbox,
    pub init_overscan_adjustment: fn(&Config) -> InstalledOverscanAdjustment,
    pub init_test_lights: fn(&Config) -> InstalledTestLights,
    pub init_test_input: fn(&Config) -> InstalledTestInput,
    pub init_smx_assign: fn(&Config) -> InstalledSmxAssign,
    pub init_arrowcloud_login: fn(i32, bool, &Config) -> InstalledArrowCloudLogin,
    pub init_groovestats_login: fn(i32, bool, &Config) -> InstalledGrooveStatsLogin,
    pub init_mappings: fn(MappingsHostRuntime, &Config) -> InstalledMappings,
    pub init_manage_local_profiles: fn(ManageLocalProfilesView, &Config) -> InstalledManageLocalProfiles,
}

// ---------------------------------------------------------------------------
// Credits
// ---------------------------------------------------------------------------

pub struct InstalledCredits {
    inner: Box<dyn CreditsRuntime>,
}

impl InstalledCredits {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
            > + 'static,
        T::CreditsState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedCredits::<T> {
                state: T::init_credits(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>) {
        self.inner.push_actors(actors);
    }
}

trait CreditsRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>);
}

struct MountedCredits<T: ThemeServiceScreens> {
    state: T::CreditsState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> CreditsRuntime for MountedCredits<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_credits_color_index(&mut self.state, color_index);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_credits(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_credits_input(&mut self.state, event)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>) {
        T::push_credits_actors(actors, &self.state, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// Sandbox
// ---------------------------------------------------------------------------

pub struct InstalledSandbox {
    inner: Box<dyn SandboxRuntime>,
}

impl InstalledSandbox {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                ServiceRawKey = RawKeyboardEvent,
                ServiceRawPad = PadEvent,
            > + 'static,
        T::SandboxState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedSandbox::<T> {
                state: T::init_sandbox(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        self.inner.handle_raw_key(event)
    }

    pub(crate) fn handle_raw_pad(&mut self, event: &PadEvent) {
        self.inner.handle_raw_pad(event);
    }

    pub(crate) fn handle_gamepad_system(&mut self, event: &GamepadSystemView) {
        self.inner.handle_gamepad_system(event);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>) {
        self.inner.push_actors(actors);
    }
}

trait SandboxRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect;
    fn handle_raw_pad(&mut self, event: &PadEvent);
    fn handle_gamepad_system(&mut self, event: &GamepadSystemView);
    fn push_actors(&self, actors: &mut Vec<Actor>);
}

struct MountedSandbox<T: ThemeServiceScreens> {
    state: T::SandboxState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> SandboxRuntime for MountedSandbox<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            ServiceRawKey = RawKeyboardEvent,
            ServiceRawPad = PadEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_sandbox(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_sandbox_input(&mut self.state, event)
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        T::handle_sandbox_raw_key(&mut self.state, event)
    }

    fn handle_raw_pad(&mut self, event: &PadEvent) {
        T::handle_sandbox_raw_pad(&mut self.state, event);
    }

    fn handle_gamepad_system(&mut self, event: &GamepadSystemView) {
        T::handle_sandbox_gamepad_system(&mut self.state, event);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>) {
        T::push_sandbox_actors(actors, &self.state, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// Overscan Adjustment
// ---------------------------------------------------------------------------

pub struct InstalledOverscanAdjustment {
    inner: Box<dyn OverscanAdjustmentRuntime>,
}

impl InstalledOverscanAdjustment {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                ServiceRawKey = RawKeyboardEvent,
            > + 'static,
        T::OverscanAdjustmentState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedOverscanAdjustment::<T> {
                state: T::init_overscan_adjustment(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn on_enter(&mut self, view: OverscanAdjustmentView) {
        self.inner.on_enter(view);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> bool {
        self.inner.handle_raw_key(event)
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.inner.handle_input(event, effects);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        self.inner.push_actors(actors, alpha_multiplier);
    }
}

trait OverscanAdjustmentRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self, view: OverscanAdjustmentView);
    fn update(&mut self, delta_time: f32);
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> bool;
    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>);
    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32);
}

struct MountedOverscanAdjustment<T: ThemeServiceScreens> {
    state: T::OverscanAdjustmentState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> OverscanAdjustmentRuntime for MountedOverscanAdjustment<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            ServiceRawKey = RawKeyboardEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_overscan_adjustment_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self, view: OverscanAdjustmentView) {
        T::on_enter_overscan_adjustment(&mut self.state, view);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_overscan_adjustment(&mut self.state, delta_time);
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> bool {
        T::handle_overscan_adjustment_raw_key(&mut self.state, event)
    }

    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_overscan_adjustment_input(&mut self.state, event, effects);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        T::push_overscan_adjustment_actors(actors, &self.state, alpha_multiplier, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// Test Lights
// ---------------------------------------------------------------------------

pub struct InstalledTestLights {
    inner: Box<dyn TestLightsRuntime>,
}

impl InstalledTestLights {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
            > + 'static,
        T::TestLightsState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedTestLights::<T> {
                state: T::init_test_lights(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn on_enter(&mut self) {
        self.inner.on_enter();
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        lights: LightsTestView,
        alpha_multiplier: f32,
    ) {
        self.inner.push_actors(actors, lights, alpha_multiplier);
    }
}

trait TestLightsRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>, lights: LightsTestView, alpha_multiplier: f32);
}

struct MountedTestLights<T: ThemeServiceScreens> {
    state: T::TestLightsState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> TestLightsRuntime for MountedTestLights<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_test_lights_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self) {
        T::on_enter_test_lights(&mut self.state);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_test_lights(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_test_lights_input(&mut self.state, event)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, lights: LightsTestView, alpha_multiplier: f32) {
        T::push_test_lights_actors(
            actors,
            &self.state,
            lights,
            alpha_multiplier,
            self.cached_policy,
        );
    }
}

// ---------------------------------------------------------------------------
// Test Input
// ---------------------------------------------------------------------------

pub struct InstalledTestInput {
    inner: Box<dyn TestInputRuntime>,
}

impl InstalledTestInput {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                ServiceRawKey = RawKeyboardEvent,
                ServiceRawPad = PadEvent,
                ServiceGame = GameFlag,
            > + 'static,
        T::TestInputState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedTestInput::<T> {
                state: T::init_test_input(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn on_enter(&mut self, dedicated_three_key_nav: bool) {
        self.inner.on_enter(dedicated_three_key_nav);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        self.inner.handle_raw_key(event)
    }

    pub(crate) fn handle_raw_pad(&mut self, event: &PadEvent) {
        self.inner.handle_raw_pad(event);
    }

    pub(crate) fn set_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        self.inner
            .set_snek_sensors(connected, read_error, sensors, revision);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, game: GameFlag) {
        self.inner.push_actors(actors, game);
    }
}

trait TestInputRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self, dedicated_three_key_nav: bool);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect;
    fn handle_raw_pad(&mut self, event: &PadEvent);
    fn set_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    );
    fn push_actors(&self, actors: &mut Vec<Actor>, game: GameFlag);
}

struct MountedTestInput<T: ThemeServiceScreens> {
    state: T::TestInputState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> TestInputRuntime for MountedTestInput<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            ServiceRawKey = RawKeyboardEvent,
            ServiceRawPad = PadEvent,
            ServiceGame = GameFlag,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_test_input_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self, dedicated_three_key_nav: bool) {
        T::on_enter_test_input(&mut self.state, dedicated_three_key_nav);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_test_input(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_test_input_input(&mut self.state, event)
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        T::handle_test_input_raw_key(&mut self.state, event)
    }

    fn handle_raw_pad(&mut self, event: &PadEvent) {
        T::handle_test_input_raw_pad(&mut self.state, event);
    }

    fn set_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        T::set_test_input_snek_sensors(&mut self.state, connected, read_error, sensors, revision);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, game: GameFlag) {
        T::push_test_input_actors(actors, &self.state, game, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// SMX Assign Pads
// ---------------------------------------------------------------------------

pub struct InstalledSmxAssign {
    inner: Box<dyn SmxAssignRuntime>,
}

impl InstalledSmxAssign {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
            > + 'static,
        T::SmxAssignState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedSmxAssign::<T> {
                state: T::init_smx_assign(),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn on_enter(&mut self, view: &SmxAssignmentView, return_screen: Screen) {
        self.inner.on_enter(view, return_screen);
    }

    pub(crate) fn update(
        &mut self,
        delta_time: f32,
        view: &SmxAssignmentView,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.update(delta_time, view, effects);
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.inner.handle_input(event, effects);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        self.inner.push_actors(actors, alpha_multiplier);
    }
}

trait SmxAssignRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self, view: &SmxAssignmentView, return_screen: Screen);
    fn update(&mut self, delta_time: f32, view: &SmxAssignmentView, effects: &mut Vec<AppEffect>);
    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>);
    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32);
}

struct MountedSmxAssign<T: ThemeServiceScreens> {
    state: T::SmxAssignState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> SmxAssignRuntime for MountedSmxAssign<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_smx_assign_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self, view: &SmxAssignmentView, return_screen: Screen) {
        T::on_enter_smx_assign(&mut self.state, view, return_screen);
    }

    fn update(&mut self, delta_time: f32, view: &SmxAssignmentView, effects: &mut Vec<AppEffect>) {
        T::update_smx_assign(&mut self.state, delta_time, view, effects);
    }

    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_smx_assign_input(&mut self.state, event, effects);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        T::push_smx_assign_actors(actors, &self.state, alpha_multiplier, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// ArrowCloud Login
// ---------------------------------------------------------------------------

pub struct InstalledArrowCloudLogin {
    inner: Box<dyn ArrowCloudLoginRuntime>,
}

impl InstalledArrowCloudLogin {
    pub fn mount<T>(
        color_index: i32,
        dedicated_three_key_nav: bool,
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                QrLoginRequest = QrLoginRequest,
                QrLoginEvent = QrLoginEvent,
            > + 'static,
        T::ArrowCloudLoginState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedArrowCloudLogin::<T> {
                state: T::init_arrowcloud_login(color_index, dedicated_three_key_nav),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn target_profile(&self) -> Option<&QrLoginProfileTarget> {
        self.inner.target_profile()
    }

    pub(crate) fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>) {
        self.inner.set_target_profile(target);
    }

    pub(crate) fn on_enter(&mut self, request: QrLoginRequest, dedicated_three_key_nav: bool) {
        self.inner.on_enter(request, dedicated_three_key_nav);
    }

    pub(crate) fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        self.inner.update(delta_time, effects);
    }

    pub(crate) fn apply_events(&mut self, events: impl IntoIterator<Item = QrLoginEvent>) {
        self.inner.apply_events(events.into_iter().collect());
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.inner.handle_input(event, effects);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        self.inner.push_actors(actors, alpha_multiplier);
    }
}

trait ArrowCloudLoginRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn target_profile(&self) -> Option<&QrLoginProfileTarget>;
    fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>);
    fn on_enter(&mut self, request: QrLoginRequest, dedicated_three_key_nav: bool);
    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>);
    fn apply_events(&mut self, events: Vec<QrLoginEvent>);
    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>);
    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32);
}

struct MountedArrowCloudLogin<T: ThemeServiceScreens> {
    state: T::ArrowCloudLoginState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> ArrowCloudLoginRuntime for MountedArrowCloudLogin<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            QrLoginRequest = QrLoginRequest,
            QrLoginEvent = QrLoginEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_arrowcloud_login_color_index(&mut self.state, color_index);
    }

    fn target_profile(&self) -> Option<&QrLoginProfileTarget> {
        T::arrowcloud_login_target_profile(&self.state)
    }

    fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>) {
        T::set_arrowcloud_login_target_profile(&mut self.state, target);
    }

    fn on_enter(&mut self, request: QrLoginRequest, dedicated_three_key_nav: bool) {
        T::on_enter_arrowcloud_login(&mut self.state, request, dedicated_three_key_nav);
    }

    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        T::update_arrowcloud_login(&mut self.state, delta_time, effects);
    }

    fn apply_events(&mut self, events: Vec<QrLoginEvent>) {
        T::apply_arrowcloud_login_events(&mut self.state, events);
    }

    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_arrowcloud_login_input(&mut self.state, event, effects);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        T::push_arrowcloud_login_actors(actors, &self.state, alpha_multiplier, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// GrooveStats Login
// ---------------------------------------------------------------------------

pub struct InstalledGrooveStatsLogin {
    inner: Box<dyn GrooveStatsLoginRuntime>,
}

impl InstalledGrooveStatsLogin {
    pub fn mount<T>(
        color_index: i32,
        dedicated_three_key_nav: bool,
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                QrLoginRequest = QrLoginRequest,
                QrLoginEvent = QrLoginEvent,
            > + 'static,
        T::GrooveStatsLoginState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedGrooveStatsLogin::<T> {
                state: T::init_groovestats_login(color_index, dedicated_three_key_nav),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn target_profile(&self) -> Option<&QrLoginProfileTarget> {
        self.inner.target_profile()
    }

    pub(crate) fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>) {
        self.inner.set_target_profile(target);
    }

    pub(crate) fn on_enter(
        &mut self,
        request: QrLoginRequest,
        show_arrowcloud_next: bool,
        dedicated_three_key_nav: bool,
    ) {
        self.inner
            .on_enter(request, show_arrowcloud_next, dedicated_three_key_nav);
    }

    pub(crate) fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        self.inner.update(delta_time, effects);
    }

    pub(crate) fn apply_events(&mut self, events: impl IntoIterator<Item = QrLoginEvent>) {
        self.inner.apply_events(events.into_iter().collect());
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.inner.handle_input(event, effects);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        self.inner.push_actors(actors, alpha_multiplier);
    }
}

trait GrooveStatsLoginRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn target_profile(&self) -> Option<&QrLoginProfileTarget>;
    fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>);
    fn on_enter(
        &mut self,
        request: QrLoginRequest,
        show_arrowcloud_next: bool,
        dedicated_three_key_nav: bool,
    );
    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>);
    fn apply_events(&mut self, events: Vec<QrLoginEvent>);
    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>);
    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32);
}

struct MountedGrooveStatsLogin<T: ThemeServiceScreens> {
    state: T::GrooveStatsLoginState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> GrooveStatsLoginRuntime for MountedGrooveStatsLogin<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            QrLoginRequest = QrLoginRequest,
            QrLoginEvent = QrLoginEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_groovestats_login_color_index(&mut self.state, color_index);
    }

    fn target_profile(&self) -> Option<&QrLoginProfileTarget> {
        T::groovestats_login_target_profile(&self.state)
    }

    fn set_target_profile(&mut self, target: Option<QrLoginProfileTarget>) {
        T::set_groovestats_login_target_profile(&mut self.state, target);
    }

    fn on_enter(
        &mut self,
        request: QrLoginRequest,
        show_arrowcloud_next: bool,
        dedicated_three_key_nav: bool,
    ) {
        T::on_enter_groovestats_login(
            &mut self.state,
            request,
            show_arrowcloud_next,
            dedicated_three_key_nav,
        );
    }

    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        T::update_groovestats_login(&mut self.state, delta_time, effects);
    }

    fn apply_events(&mut self, events: Vec<QrLoginEvent>) {
        T::apply_groovestats_login_events(&mut self.state, events);
    }

    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_groovestats_login_input(&mut self.state, event, effects);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        T::push_groovestats_login_actors(actors, &self.state, alpha_multiplier, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// Mappings
// ---------------------------------------------------------------------------

pub struct InstalledMappings {
    inner: Box<dyn MappingsRuntime>,
}

impl InstalledMappings {
    pub fn mount<T>(
        runtime: MappingsHostRuntime,
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
        adapter: fn(MappingsHostRuntime, &Config) -> T::MappingsRuntime,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                ServiceRawKey = RawKeyboardEvent,
                ServiceRawPad = PadEvent,
                ServiceAssets = dyn AssetView,
            > + 'static,
        T::MappingsState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedMappings::<T> {
                state: T::init_mappings(adapter(runtime, config)),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> AppEffect {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        self.inner.handle_raw_key(event)
    }

    pub(crate) fn handle_raw_pad(&mut self, event: &PadEvent) -> (bool, AppEffect) {
        self.inner.handle_raw_pad(event)
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        self.inner.push_actors(actors, assets, alpha_multiplier);
    }
}

trait MappingsRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn update(&mut self, delta_time: f32) -> AppEffect;
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect;
    fn handle_raw_pad(&mut self, event: &PadEvent) -> (bool, AppEffect);
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    );
}

struct MountedMappings<T: ThemeServiceScreens> {
    state: T::MappingsState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> MappingsRuntime for MountedMappings<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            ServiceRawKey = RawKeyboardEvent,
            ServiceRawPad = PadEvent,
            ServiceAssets = dyn AssetView,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_mappings_color_index(&mut self.state, color_index);
    }

    fn update(&mut self, delta_time: f32) -> AppEffect {
        T::update_mappings(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_mappings_input(&mut self.state, event)
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent) -> AppEffect {
        T::handle_mappings_raw_key(&mut self.state, event)
    }

    fn handle_raw_pad(&mut self, event: &PadEvent) -> (bool, AppEffect) {
        T::handle_mappings_raw_pad(&mut self.state, event)
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        T::push_mappings_actors(actors, &self.state, assets, alpha_multiplier, self.cached_policy);
    }
}

// ---------------------------------------------------------------------------
// Manage Local Profiles
// ---------------------------------------------------------------------------

pub struct InstalledManageLocalProfiles {
    inner: Box<dyn ManageLocalProfilesRuntime>,
}

impl InstalledManageLocalProfiles {
    pub fn mount<T>(
        view: ManageLocalProfilesView,
        config: &Config,
        policy: fn(&Config) -> T::ServiceVisualPolicy,
    ) -> Self
    where
        T: ThemeServiceScreens<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ServiceInput = InputEvent,
                ServiceRawKey = RawKeyboardEvent,
                ServiceAssets = dyn AssetView,
                LocalProfileEvent = LocalProfileEvent,
                ProfileImportEvent = ProfileImportEvent,
            > + 'static,
        T::ManageLocalProfilesState: 'static,
        T::ServiceVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedManageLocalProfiles::<T> {
                state: T::init_manage_local_profiles(view),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn sync_runtime(&mut self, view: ManageLocalProfilesView) {
        self.inner.sync_runtime(view);
    }

    pub(crate) fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        self.inner.update(delta_time, effects);
    }

    pub(crate) fn apply_local_profile_event(&mut self, event: LocalProfileEvent) {
        self.inner.apply_local_profile_event(event);
    }

    pub(crate) fn apply_import_events(
        &mut self,
        events: impl IntoIterator<Item = ProfileImportEvent>,
    ) {
        self.inner.apply_import_events(events.into_iter().collect());
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn handle_raw_key(
        &mut self,
        event: &RawKeyboardEvent,
    ) -> ThemeInputResult<Screen, RuntimeRequest> {
        self.inner.handle_raw_key(event)
    }

    pub(crate) fn handle_text(&mut self, text: &str) -> AppEffect {
        self.inner.handle_text(text)
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        self.inner.push_actors(actors, assets, alpha_multiplier);
    }
}

trait ManageLocalProfilesRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn sync_runtime(&mut self, view: ManageLocalProfilesView);
    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>);
    fn apply_local_profile_event(&mut self, event: LocalProfileEvent);
    fn apply_import_events(&mut self, events: Vec<ProfileImportEvent>);
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn handle_raw_key(
        &mut self,
        event: &RawKeyboardEvent,
    ) -> ThemeInputResult<Screen, RuntimeRequest>;
    fn handle_text(&mut self, text: &str) -> AppEffect;
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    );
}

struct MountedManageLocalProfiles<T: ThemeServiceScreens> {
    state: T::ManageLocalProfilesState,
    policy: fn(&Config) -> T::ServiceVisualPolicy,
    cached_policy: T::ServiceVisualPolicy,
}

impl<T> ManageLocalProfilesRuntime for MountedManageLocalProfiles<T>
where
    T: ThemeServiceScreens<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ServiceInput = InputEvent,
            ServiceRawKey = RawKeyboardEvent,
            ServiceAssets = dyn AssetView,
            LocalProfileEvent = LocalProfileEvent,
            ProfileImportEvent = ProfileImportEvent,
        >,
    T::ServiceVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_manage_local_profiles_color_index(&mut self.state, color_index);
    }

    fn sync_runtime(&mut self, view: ManageLocalProfilesView) {
        T::sync_manage_local_profiles_runtime(&mut self.state, view);
    }

    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        T::update_manage_local_profiles(&mut self.state, delta_time, effects);
    }

    fn apply_local_profile_event(&mut self, event: LocalProfileEvent) {
        T::apply_manage_local_profile_event(&mut self.state, event);
    }

    fn apply_import_events(&mut self, events: Vec<ProfileImportEvent>) {
        T::apply_manage_local_profile_import_events(&mut self.state, events);
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_manage_local_profiles_input(&mut self.state, event)
    }

    fn handle_raw_key(
        &mut self,
        event: &RawKeyboardEvent,
    ) -> ThemeInputResult<Screen, RuntimeRequest> {
        T::handle_manage_local_profiles_raw_key(&mut self.state, event)
    }

    fn handle_text(&mut self, text: &str) -> AppEffect {
        T::handle_manage_local_profiles_text(&mut self.state, text)
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        T::push_manage_local_profiles_actors(
            actors,
            &self.state,
            assets,
            alpha_multiplier,
            self.cached_policy,
        );
    }
}
