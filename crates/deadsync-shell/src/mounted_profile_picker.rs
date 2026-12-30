//! Connects the installed profile-picker presentation to the shared session flow.

use crate::ThemeScreen as Screen;
use crate::standard_selection::StandardProfilePicker;
use deadlib_assets::AssetView;
use deadlib_present::actors::Actor;
use deadsync_assets::language::LanguageBundle;
use deadsync_config::app_config::Config;
use deadsync_input::InputEvent;
use deadsync_profile::picker::ProfilePickerView;
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::profile_picker::{
    ProfilePickerContext, ProfilePickerScreenView, ThemeProfilePicker,
};

pub type ProfilePickerFactory = fn(
    ProfilePickerView,
    ProfilePickerContext,
    &Config,
    &LanguageBundle,
) -> InstalledProfilePicker;

pub fn standard_profile_picker(
    view: ProfilePickerView,
    context: ProfilePickerContext,
    _config: &Config,
    language: &LanguageBundle,
) -> InstalledProfilePicker {
    InstalledProfilePicker::standard(view, context, language)
}

pub struct InstalledProfilePicker {
    picker: Box<dyn ProfilePickerRuntime>,
}

impl InstalledProfilePicker {
    pub fn mount<T>(
        view: ProfilePickerView,
        context: ProfilePickerContext,
        config: &Config,
        policy: fn(&Config) -> T::ProfilePickerVisualPolicy,
    ) -> Self
    where
        T: ThemeProfilePicker<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ProfilePickerView = ProfilePickerView,
                ProfilePickerInput = InputEvent,
                ProfilePickerAssets = dyn AssetView,
            > + 'static,
        T::ProfilePickerState: 'static,
        T::ProfilePickerVisualPolicy: Copy + 'static,
    {
        let state = T::init_profile_picker(view, context);
        let cached_policy = policy(config);
        Self {
            picker: Box::new(MountedProfilePicker::<T> {
                state,
                policy,
                cached_policy,
            }),
        }
    }

    pub fn standard(
        view: ProfilePickerView,
        context: ProfilePickerContext,
        language: &LanguageBundle,
    ) -> Self {
        Self {
            picker: Box::new(StandardProfilePicker::new(view, context, language)),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.picker.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.picker.color_index()
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.picker.set_color_index(color_index);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.picker.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.picker.handle_input(input, effects);
    }

    pub(crate) fn with_view(
        &self,
        alpha: f32,
        mut draw: impl FnMut(ProfilePickerScreenView<'_>),
    ) {
        self.picker.with_view(alpha, &mut draw);
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        self.picker.push_actors(actors, assets, alpha_multiplier);
    }
}

trait ProfilePickerRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, input: &InputEvent, effects: &mut Vec<AppEffect>);
    fn with_view(&self, alpha: f32, draw: &mut dyn FnMut(ProfilePickerScreenView<'_>));
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    );
}

struct MountedProfilePicker<T: ThemeProfilePicker> {
    state: T::ProfilePickerState,
    policy: fn(&Config) -> T::ProfilePickerVisualPolicy,
    cached_policy: T::ProfilePickerVisualPolicy,
}

impl<T> ProfilePickerRuntime for MountedProfilePicker<T>
where
    T: ThemeProfilePicker<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ProfilePickerView = ProfilePickerView,
            ProfilePickerInput = InputEvent,
            ProfilePickerAssets = dyn AssetView,
        >,
    T::ProfilePickerVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::profile_picker_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_profile_picker_color_index(&mut self.state, color_index);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_profile_picker(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, input: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_profile_picker_input(&mut self.state, input, effects);
    }

    fn with_view(&self, alpha: f32, draw: &mut dyn FnMut(ProfilePickerScreenView<'_>)) {
        T::with_profile_picker_view(&self.state, alpha, |view| draw(view));
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
    ) {
        T::push_profile_picker_actors(
            actors,
            &self.state,
            assets,
            alpha_multiplier,
            self.cached_policy,
        );
    }
}

impl ProfilePickerRuntime for StandardProfilePicker {
    fn refresh_visual_policy(&mut self, _config: &Config) {}

    fn color_index(&self) -> i32 {
        self.color_index()
    }

    fn set_color_index(&mut self, color_index: i32) {
        self.set_color_index(color_index);
    }

    fn update(&mut self, delta_time: f32) {
        self.update(delta_time);
    }

    fn handle_input(&mut self, input: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.handle_input(input, effects);
    }

    fn with_view(&self, alpha: f32, draw: &mut dyn FnMut(ProfilePickerScreenView<'_>)) {
        self.with_view(alpha, draw);
    }

    fn push_actors(
        &self,
        _actors: &mut Vec<Actor>,
        _assets: &(dyn AssetView + 'static),
        _alpha_multiplier: f32,
    ) {
    }
}
