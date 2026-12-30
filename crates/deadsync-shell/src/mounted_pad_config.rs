//! Connects the mounted FSR pad configuration screen to the shell.

use crate::ThemeScreen as Screen;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::Actor;
use deadsync_config::app_config::Config;
use deadsync_input::InputEvent;
use deadsync_input::fsr::{HostPadAction, PadDeviceId, PadView};
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
pub use deadsync_theme::service_screens::PadFilter;
use deadsync_theme::service_screens::ThemePadConfig;
use deadsync_theme::views::PadProfileEntry;

pub type PadCommand = deadsync_theme::service_screens::PadCommand<PadDeviceId, HostPadAction>;

#[derive(Clone, Copy)]
pub struct PadConfigMount {
    pub init: fn(&Config) -> InstalledPadConfig,
}

pub struct InstalledPadConfig {
    inner: Box<dyn PadConfigRuntime>,
}

impl InstalledPadConfig {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::PadConfigVisualPolicy,
    ) -> Self
    where
        T: ThemePadConfig<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                PadConfigInput = InputEvent,
                PadConfigRawKey = RawKeyboardEvent,
                PadConfigPadView = PadView,
                PadConfigDeviceId = PadDeviceId,
                PadConfigHostAction = HostPadAction,
            > + 'static,
        T::PadConfigState: 'static,
        T::PadConfigVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedPadConfig::<T> {
                state: T::init_pad_config(),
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

    pub(crate) fn set_return_screen(&mut self, screen: Screen) {
        self.inner.set_return_screen(screen);
    }

    pub(crate) fn set_filter(&mut self, filter: PadFilter) {
        self.inner.set_filter(filter);
    }

    pub(crate) fn reset_modes(&mut self) {
        self.inner.reset_modes();
    }

    pub(crate) fn set_fsr_enabled(&mut self, enabled: bool) {
        self.inner.set_fsr_enabled(enabled);
    }

    pub(crate) fn set_managed_active(&mut self, active: bool) {
        self.inner.set_managed_active(active);
    }

    pub(crate) fn set_save_available(&mut self, available: bool) {
        self.inner.set_save_available(available);
    }

    pub(crate) fn take_pads(&mut self) -> Vec<PadView> {
        self.inner.take_pads()
    }

    pub(crate) fn set_pads(&mut self, pads: Vec<PadView>) {
        self.inner.set_pads(pads);
    }

    pub(crate) fn take_commands(&mut self) -> Vec<PadCommand> {
        self.inner.take_commands()
    }

    pub(crate) fn selected_device(&self) -> Option<PadDeviceId> {
        self.inner.selected_device()
    }

    pub(crate) fn set_profiles(&mut self, profiles: Vec<PadProfileEntry>) {
        self.inner.set_profiles(profiles);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, fine: bool) -> AppEffect {
        self.inner.handle_input(event, fine)
    }

    pub(crate) fn handle_raw_key(&mut self, event: &RawKeyboardEvent, shift_held: bool) -> bool {
        self.inner.handle_raw_key(event, shift_held)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>) {
        self.inner.push_actors(actors);
    }
}

trait PadConfigRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn set_return_screen(&mut self, screen: Screen);
    fn set_filter(&mut self, filter: PadFilter);
    fn reset_modes(&mut self);
    fn set_fsr_enabled(&mut self, enabled: bool);
    fn set_managed_active(&mut self, active: bool);
    fn set_save_available(&mut self, available: bool);
    fn take_pads(&mut self) -> Vec<PadView>;
    fn set_pads(&mut self, pads: Vec<PadView>);
    fn take_commands(&mut self) -> Vec<PadCommand>;
    fn selected_device(&self) -> Option<PadDeviceId>;
    fn set_profiles(&mut self, profiles: Vec<PadProfileEntry>);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, event: &InputEvent, fine: bool) -> AppEffect;
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent, shift_held: bool) -> bool;
    fn push_actors(&self, actors: &mut Vec<Actor>);
}

struct MountedPadConfig<T: ThemePadConfig> {
    state: T::PadConfigState,
    policy: fn(&Config) -> T::PadConfigVisualPolicy,
    cached_policy: T::PadConfigVisualPolicy,
}

impl<T> PadConfigRuntime for MountedPadConfig<T>
where
    T: ThemePadConfig<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PadConfigInput = InputEvent,
            PadConfigRawKey = RawKeyboardEvent,
            PadConfigPadView = PadView,
            PadConfigDeviceId = PadDeviceId,
            PadConfigHostAction = HostPadAction,
        >,
    T::PadConfigVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_pad_config_color_index(&mut self.state, color_index);
    }

    fn set_return_screen(&mut self, screen: Screen) {
        T::set_pad_config_return_screen(&mut self.state, screen);
    }

    fn set_filter(&mut self, filter: PadFilter) {
        T::set_pad_config_filter(&mut self.state, filter);
    }

    fn reset_modes(&mut self) {
        T::reset_pad_config_modes(&mut self.state);
    }

    fn set_fsr_enabled(&mut self, enabled: bool) {
        T::set_pad_config_fsr_enabled(&mut self.state, enabled);
    }

    fn set_managed_active(&mut self, active: bool) {
        T::set_pad_config_managed_active(&mut self.state, active);
    }

    fn set_save_available(&mut self, available: bool) {
        T::set_pad_config_save_available(&mut self.state, available);
    }

    fn take_pads(&mut self) -> Vec<PadView> {
        T::take_pad_config_pads(&mut self.state)
    }

    fn set_pads(&mut self, pads: Vec<PadView>) {
        T::set_pad_config_pads(&mut self.state, pads);
    }

    fn take_commands(&mut self) -> Vec<PadCommand> {
        T::take_pad_config_commands(&mut self.state)
    }

    fn selected_device(&self) -> Option<PadDeviceId> {
        T::pad_config_selected_device(&self.state)
    }

    fn set_profiles(&mut self, profiles: Vec<PadProfileEntry>) {
        T::set_pad_config_profiles(&mut self.state, profiles);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_pad_config(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, event: &InputEvent, fine: bool) -> AppEffect {
        T::handle_pad_config_input(&mut self.state, event, fine)
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent, shift_held: bool) -> bool {
        T::handle_pad_config_raw_key(&mut self.state, event, shift_held)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>) {
        T::push_pad_config_actors(actors, &self.state, self.cached_policy);
    }
}
