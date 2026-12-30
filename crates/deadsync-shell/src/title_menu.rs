//! Connects the installed title presentation to the shared session flow.

use crate::{ThemeScreen as Screen, TransitionState};
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::Actor;
use deadsync_config::app_config::Config;
use deadsync_input::InputEvent;
use deadsync_theme::app_requests::{AppEffect, AppInputResult};
use deadsync_theme::main_menu::{MainMenuFrame, MainMenuPhase, MenuBackgroundMovie, ThemeMainMenu};

type Runtime = crate::main_menu::MainMenuRuntimeView;

pub struct InstalledMenu {
    title: Box<dyn TitlePresentation>,
}

impl InstalledMenu {
    pub fn mount<T>(
        color_index: i32,
        config: &Config,
        policy: fn(&Config) -> T::MenuVisualPolicy,
    ) -> Self
    where
        T: ThemeMainMenu<
                Screen = Screen,
                Actor = Actor,
                MenuRuntimeView = Runtime,
                MenuInput = InputEvent,
                MenuRawKey = RawKeyboardEvent,
            > + 'static,
        T::MenuState: 'static,
        T::MenuVisualPolicy: Copy + 'static,
        for<'a> T::EntryContext<'a>: Default,
    {
        Self::mount_state::<T>(T::init_menu(color_index), config, policy)
    }

    pub fn mount_state<T>(
        state: T::MenuState,
        config: &Config,
        policy: fn(&Config) -> T::MenuVisualPolicy,
    ) -> Self
    where
        T: ThemeMainMenu<
                Screen = Screen,
                Actor = Actor,
                MenuRuntimeView = Runtime,
                MenuInput = InputEvent,
                MenuRawKey = RawKeyboardEvent,
            > + 'static,
        T::MenuState: 'static,
        T::MenuVisualPolicy: Copy + 'static,
        for<'a> T::EntryContext<'a>: Default,
    {
        let cached_policy = policy(config);
        Self {
            title: Box::new(MountedTitle::<T> {
                state,
                policy,
                cached_policy,
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.title.refresh_visual_policy(config);
    }

    pub(crate) fn background_movie(&self) -> Option<MenuBackgroundMovie> {
        self.title.background_movie()
    }

    pub(crate) fn entry_transition(&self) -> (Vec<Actor>, f32) {
        self.title.entry_transition()
    }

    pub(crate) fn exit_transition(&self, target: Screen) -> (Vec<Actor>, f32) {
        self.title.exit_transition(target)
    }

    pub(crate) fn actor_entry(&self) -> TransitionState {
        self.title
            .entry_duration()
            .map_or(TransitionState::Idle, |duration| {
                TransitionState::ActorsFadeIn {
                    elapsed: 0.0,
                    duration,
                }
            })
    }

    pub(crate) fn actor_exit(&self, target: Screen) -> TransitionState {
        TransitionState::ActorsFadeOut {
            elapsed: 0.0,
            duration: self.title.exit_duration(),
            target,
        }
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.title.color_index()
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.title.set_color_index(color_index);
    }

    pub(crate) fn reset(&mut self) {
        self.title.reset();
    }

    pub(crate) fn sync_runtime(&mut self, view: Runtime) {
        self.title.sync_runtime(view);
    }

    pub(crate) fn update(&mut self, dt: f32, phase: MainMenuPhase) -> AppEffect {
        self.title.update(dt, phase)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.title.input(input)
    }

    pub(crate) fn handle_raw_key(&mut self, key: &RawKeyboardEvent) -> AppInputResult {
        self.title.raw_key(key)
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        frame: MainMenuFrame<'_, Screen, ()>,
    ) {
        self.title.push_actors(actors, frame);
    }

    pub(crate) fn push_exit_overlay(
        &self,
        actors: &mut Vec<Actor>,
        transition: &TransitionState,
    ) {
        self.title.push_exit_overlay(actors, transition);
    }
}

trait TitlePresentation {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn background_movie(&self) -> Option<MenuBackgroundMovie>;
    fn entry_transition(&self) -> (Vec<Actor>, f32);
    fn exit_transition(&self, target: Screen) -> (Vec<Actor>, f32);
    fn entry_duration(&self) -> Option<f32>;
    fn exit_duration(&self) -> f32;
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, index: i32);
    fn reset(&mut self);
    fn sync_runtime(&mut self, view: Runtime);
    fn update(&mut self, dt: f32, phase: MainMenuPhase) -> AppEffect;
    fn input(&mut self, input: &InputEvent) -> AppEffect;
    fn raw_key(&mut self, key: &RawKeyboardEvent) -> AppInputResult;
    fn push_actors(&self, actors: &mut Vec<Actor>, frame: MainMenuFrame<'_, Screen, ()>);
    fn push_exit_overlay(&self, actors: &mut Vec<Actor>, transition: &TransitionState);
}

struct MountedTitle<T: ThemeMainMenu> {
    state: T::MenuState,
    policy: fn(&Config) -> T::MenuVisualPolicy,
    cached_policy: T::MenuVisualPolicy,
}

impl<T> TitlePresentation for MountedTitle<T>
where
    T: ThemeMainMenu<
            Screen = Screen,
            Actor = Actor,
            MenuRuntimeView = Runtime,
            MenuInput = InputEvent,
            MenuRawKey = RawKeyboardEvent,
        >,
    T::MenuVisualPolicy: Copy,
    for<'a> T::EntryContext<'a>: Default,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }
    fn background_movie(&self) -> Option<MenuBackgroundMovie> {
        T::MENU_BACKGROUND_MOVIE
    }

    fn entry_transition(&self) -> (Vec<Actor>, f32) {
        T::in_transition(Screen::Menu, Default::default())
    }

    fn exit_transition(&self, target: Screen) -> (Vec<Actor>, f32) {
        T::out_transition(Screen::Menu, target)
    }

    fn entry_duration(&self) -> Option<f32> {
        T::actor_entry_duration(Screen::Menu)
    }

    fn exit_duration(&self) -> f32 {
        T::actor_exit_duration(Screen::Menu)
    }

    fn color_index(&self) -> i32 {
        T::menu_color_index(&self.state)
    }

    fn set_color_index(&mut self, index: i32) {
        T::set_menu_color_index(&mut self.state, index);
    }

    fn reset(&mut self) {
        T::reset_menu(&mut self.state);
    }

    fn sync_runtime(&mut self, view: Runtime) {
        T::sync_menu_runtime(&mut self.state, view);
    }

    fn update(&mut self, dt: f32, phase: MainMenuPhase) -> AppEffect {
        T::update_menu(&mut self.state, dt, phase)
    }

    fn input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_menu_input(&mut self.state, input)
    }

    fn raw_key(&mut self, key: &RawKeyboardEvent) -> AppInputResult {
        T::handle_menu_raw_key(&mut self.state, key)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, frame: MainMenuFrame<'_, Screen, ()>) {
        T::push_menu_actors(
            actors,
            &self.state,
            MainMenuFrame {
                update_banner_tag: frame.update_banner_tag,
                background_key: frame.background_key,
                alpha_multiplier: frame.alpha_multiplier,
                transition: frame.transition,
                visual_policy: self.cached_policy,
            },
        );
    }

    fn push_exit_overlay(&self, actors: &mut Vec<Actor>, transition: &TransitionState) {
        T::push_menu_exit_overlay(actors, &self.state, transition, self.cached_policy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_config::theme::ThemeFlag;
    use deadsync_core::input::InputSource;
    use deadsync_input::VirtualAction;
    use deadsync_theme::{ThemeEffect, UiCue};
    use std::time::Instant;

    #[test]
    fn installed_title_menus_request_profile_selection_from_p2() {
        let config = Config::default();
        for flag in ThemeFlag::CHOICES {
            let mut menu = (crate::theme_registry::mount(flag).title)(2, &config);
            let now = Instant::now();
            let start = InputEvent::new(
                VirtualAction::p2_start,
                0,
                true,
                InputSource::Keyboard,
                now,
                0,
                now,
                now,
            );
            let mut effects = Vec::new();
            menu.handle_input(&start).append_to(&mut effects);
            assert!(matches!(
                effects.as_slice(),
                [
                    ThemeEffect::UiCue(UiCue::Confirm),
                    ThemeEffect::Navigate(Screen::SelectProfile)
                ]
            ));
        }
    }
}
