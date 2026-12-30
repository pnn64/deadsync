//! Connects the installed pre-song selection flow screens to the shell.

use crate::ThemeScreen as Screen;
use crate::standard_selection::{
    StandardProfileLoad, StandardSelectPlayMode, StandardSelectStyle,
};
use deadlib_assets::AssetView;
use deadlib_present::actors::Actor;
use deadsync_assets::language::LanguageBundle;
use deadsync_config::app_config::Config;
use deadsync_config::theme::GameFlag;
use deadsync_input::InputEvent;
use deadsync_profile::{PlayMode, PlayStyle};
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::selection::{PlayModeMenu, SelectFlowHostView, ThemeSelectionFlow};
use deadsync_theme::views::PlaySelectionView;

pub type SelectFlowHostRuntime = SelectFlowHostView<GameFlag, PlayStyle, PlayMode>;

#[derive(Clone, Copy)]
pub struct SelectionFlowMount {
    pub init_style: fn(SelectFlowHostRuntime, &Config, &LanguageBundle) -> InstalledSelectStyle,
    pub init_mode: fn(SelectFlowHostRuntime, &Config, &LanguageBundle) -> InstalledSelectPlayMode,
    pub init_color: Option<fn(SelectFlowHostRuntime, &Config) -> InstalledSelectColor>,
    pub init_profile_load: fn(&Config) -> InstalledProfileLoad,
}

pub const STANDARD_SELECTION_FLOW: SelectionFlowMount = SelectionFlowMount {
    init_style: |runtime, _, language| InstalledSelectStyle::standard(runtime, language),
    init_mode: |runtime, _, language| InstalledSelectPlayMode::standard(runtime, language),
    init_color: None,
    init_profile_load: |_| InstalledProfileLoad::standard(),
};

pub struct InstalledSelectStyle {
    inner: Box<dyn SelectStyleRuntime>,
}

impl InstalledSelectStyle {
    pub fn mount<T>(
        runtime: SelectFlowHostRuntime,
        config: &Config,
        policy: fn(&Config) -> T::SelectFlowVisualPolicy,
        adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    ) -> Self
    where
        T: ThemeSelectionFlow<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectFlowInput = InputEvent,
            > + 'static,
        T::SelectStyleState: 'static,
        T::SelectFlowVisualPolicy: Copy + 'static,
    {
        let state = T::init_select_style(adapter(runtime));
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedSelectStyle::<T> {
                state,
                policy,
                adapter,
                cached_policy,
            }),
        }
    }

    pub fn standard(runtime: SelectFlowHostRuntime, language: &LanguageBundle) -> Self {
        Self {
            inner: Box::new(StandardSelectStyle::new(runtime, language)),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.inner.color_index()
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.inner.sync_runtime(runtime);
    }

    pub(crate) fn set_selected_index(&mut self, index: usize) {
        self.inner.set_selected_index(index);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn with_view(&self, mut draw: impl FnMut(PlaySelectionView<'_>)) {
        self.inner.with_view(&mut draw);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>) {
        self.inner.push_actors(actors);
    }
}

trait SelectStyleRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime);
    fn set_selected_index(&mut self, index: usize);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>));
    fn push_actors(&self, actors: &mut Vec<Actor>);
}

struct MountedSelectStyle<T: ThemeSelectionFlow> {
    state: T::SelectStyleState,
    policy: fn(&Config) -> T::SelectFlowVisualPolicy,
    adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    cached_policy: T::SelectFlowVisualPolicy,
}

impl<T> SelectStyleRuntime for MountedSelectStyle<T>
where
    T: ThemeSelectionFlow<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectFlowInput = InputEvent,
        >,
    T::SelectFlowVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::select_style_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_select_style_color_index(&mut self.state, color_index);
    }

    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        T::sync_select_style_runtime(&mut self.state, (self.adapter)(runtime));
    }

    fn set_selected_index(&mut self, index: usize) {
        T::set_select_style_selected_index(&mut self.state, index);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_select_style(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_select_style_input(&mut self.state, input)
    }

    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        T::with_select_style_view(&self.state, |view| draw(view));
    }

    fn push_actors(&self, actors: &mut Vec<Actor>) {
        T::push_select_style_actors(actors, &self.state, self.cached_policy);
    }
}

impl SelectStyleRuntime for StandardSelectStyle {
    fn refresh_visual_policy(&mut self, _config: &Config) {}

    fn color_index(&self) -> i32 {
        self.color_index()
    }

    fn set_color_index(&mut self, color_index: i32) {
        self.set_color_index(color_index);
    }

    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.sync_runtime(runtime);
    }

    fn set_selected_index(&mut self, index: usize) {
        self.set_selected_index(index);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.update(delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.handle_input(input)
    }

    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        self.with_view(draw);
    }

    fn push_actors(&self, _actors: &mut Vec<Actor>) {}
}

pub struct InstalledSelectPlayMode {
    inner: Box<dyn SelectModeRuntime>,
}

impl InstalledSelectPlayMode {
    pub fn mount<T>(
        runtime: SelectFlowHostRuntime,
        config: &Config,
        policy: fn(&Config) -> T::SelectFlowVisualPolicy,
        adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    ) -> Self
    where
        T: ThemeSelectionFlow<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectFlowInput = InputEvent,
            > + 'static,
        T::SelectModeState: 'static,
        T::SelectFlowVisualPolicy: Copy + 'static,
    {
        let state = T::init_select_mode(adapter(runtime));
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedSelectMode::<T> {
                state,
                policy,
                adapter,
                cached_policy,
            }),
        }
    }

    pub fn standard(runtime: SelectFlowHostRuntime, language: &LanguageBundle) -> Self {
        Self {
            inner: Box::new(StandardSelectPlayMode::new(runtime, language)),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.inner.color_index()
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn on_enter(&mut self) {
        self.inner.on_enter();
    }

    pub(crate) fn set_menu(&mut self, menu: &'static PlayModeMenu, preferred_difficulty: usize) {
        self.inner.set_menu(menu, preferred_difficulty);
    }

    pub(crate) fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.inner.sync_runtime(runtime);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn with_view(&self, mut draw: impl FnMut(PlaySelectionView<'_>)) {
        self.inner.with_view(&mut draw);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        self.inner.push_actors(actors, assets);
    }
}

trait SelectModeRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self);
    fn set_menu(&mut self, menu: &'static PlayModeMenu, preferred_difficulty: usize);
    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>));
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
}

struct MountedSelectMode<T: ThemeSelectionFlow> {
    state: T::SelectModeState,
    policy: fn(&Config) -> T::SelectFlowVisualPolicy,
    adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    cached_policy: T::SelectFlowVisualPolicy,
}

impl<T> SelectModeRuntime for MountedSelectMode<T>
where
    T: ThemeSelectionFlow<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectFlowInput = InputEvent,
        >,
    T::SelectFlowVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::select_mode_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_select_mode_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self) {
        T::on_enter_select_mode(&mut self.state);
    }

    fn set_menu(&mut self, menu: &'static PlayModeMenu, preferred_difficulty: usize) {
        T::set_select_mode_menu(&mut self.state, menu, preferred_difficulty);
    }

    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        T::sync_select_mode_runtime(&mut self.state, (self.adapter)(runtime));
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_select_mode(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_select_mode_input(&mut self.state, input)
    }

    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        T::with_select_mode_view(&self.state, |view| draw(view));
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_select_mode_actors(actors, &self.state, assets, self.cached_policy);
    }
}

impl SelectModeRuntime for StandardSelectPlayMode {
    fn refresh_visual_policy(&mut self, _config: &Config) {}

    fn color_index(&self) -> i32 {
        self.color_index()
    }

    fn set_color_index(&mut self, color_index: i32) {
        self.set_color_index(color_index);
    }

    fn on_enter(&mut self) {
        self.on_enter();
    }

    fn set_menu(&mut self, menu: &'static PlayModeMenu, preferred_difficulty: usize) {
        self.set_menu(menu, preferred_difficulty);
    }

    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.sync_runtime(runtime);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.update(delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.handle_input(input)
    }

    fn with_view(&self, draw: &mut dyn FnMut(PlaySelectionView<'_>)) {
        self.with_view(draw);
    }

    fn push_actors(&self, _actors: &mut Vec<Actor>, _assets: &dyn AssetView) {}
}

pub struct InstalledSelectColor {
    inner: Box<dyn SelectColorRuntime>,
}

impl InstalledSelectColor {
    pub fn mount<T>(
        runtime: SelectFlowHostRuntime,
        config: &Config,
        policy: fn(&Config) -> T::SelectFlowVisualPolicy,
        adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    ) -> Self
    where
        T: ThemeSelectionFlow<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectFlowInput = InputEvent,
            > + 'static,
        T::SelectColorState: 'static,
        T::SelectFlowVisualPolicy: Copy + 'static,
    {
        let state = T::init_select_color(adapter(runtime));
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedSelectColor::<T> {
                state,
                policy,
                adapter,
                cached_policy,
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.inner.color_index()
    }

    pub(crate) fn on_enter(&mut self) {
        self.inner.on_enter();
    }

    pub(crate) fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        self.inner.sync_runtime(runtime);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        self.inner.push_actors(actors, alpha_multiplier);
    }
}

trait SelectColorRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn on_enter(&mut self);
    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32);
}

struct MountedSelectColor<T: ThemeSelectionFlow> {
    state: T::SelectColorState,
    policy: fn(&Config) -> T::SelectFlowVisualPolicy,
    adapter: fn(SelectFlowHostRuntime) -> T::SelectFlowRuntime,
    cached_policy: T::SelectFlowVisualPolicy,
}

impl<T> SelectColorRuntime for MountedSelectColor<T>
where
    T: ThemeSelectionFlow<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectFlowInput = InputEvent,
        >,
    T::SelectFlowVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::select_color_index(&self.state)
    }

    fn on_enter(&mut self) {
        T::on_enter_select_color(&mut self.state);
    }

    fn sync_runtime(&mut self, runtime: SelectFlowHostRuntime) {
        T::sync_select_color_runtime(&mut self.state, (self.adapter)(runtime));
    }

    fn update(&mut self, delta_time: f32) {
        T::update_select_color(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_select_color_input(&mut self.state, input)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, alpha_multiplier: f32) {
        T::push_select_color_actors(actors, &self.state, alpha_multiplier, self.cached_policy);
    }
}

pub struct InstalledProfileLoad {
    inner: Box<dyn ProfileLoadRuntime>,
}

impl InstalledProfileLoad {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::SelectFlowVisualPolicy,
    ) -> Self
    where
        T: ThemeSelectionFlow<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectFlowInput = InputEvent,
            > + 'static,
        T::ProfileLoadState: 'static,
        T::SelectFlowVisualPolicy: Copy + 'static,
    {
        let state = T::init_profile_load();
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedProfileLoad::<T> {
                state,
                policy,
                cached_policy,
            }),
        }
    }

    pub fn standard() -> Self {
        Self {
            inner: Box::new(StandardProfileLoad::new()),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.inner.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.inner.color_index()
    }

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn elapsed_seconds(&self) -> f32 {
        self.inner.elapsed_seconds()
    }

    pub(crate) fn sync_ready(&mut self, next: Screen) {
        self.inner.sync_ready(next);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>) {
        self.inner.push_actors(actors);
    }
}

trait ProfileLoadRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn elapsed_seconds(&self) -> f32;
    fn sync_ready(&mut self, next: Screen);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>);
}

struct MountedProfileLoad<T: ThemeSelectionFlow> {
    state: T::ProfileLoadState,
    policy: fn(&Config) -> T::SelectFlowVisualPolicy,
    cached_policy: T::SelectFlowVisualPolicy,
}

impl<T> ProfileLoadRuntime for MountedProfileLoad<T>
where
    T: ThemeSelectionFlow<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectFlowInput = InputEvent,
        >,
    T::SelectFlowVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::profile_load_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_profile_load_color_index(&mut self.state, color_index);
    }

    fn elapsed_seconds(&self) -> f32 {
        T::profile_load_elapsed_seconds(&self.state)
    }

    fn sync_ready(&mut self, next: Screen) {
        T::sync_profile_load_ready(&mut self.state, next);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_profile_load(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_profile_load_input(&mut self.state, input)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>) {
        T::push_profile_load_actors(actors, &self.state, self.cached_policy);
    }
}

impl ProfileLoadRuntime for StandardProfileLoad {
    fn refresh_visual_policy(&mut self, _config: &Config) {}

    fn color_index(&self) -> i32 {
        self.color_index()
    }

    fn set_color_index(&mut self, color_index: i32) {
        self.set_color_index(color_index);
    }

    fn elapsed_seconds(&self) -> f32 {
        self.elapsed_seconds()
    }

    fn sync_ready(&mut self, next: Screen) {
        self.sync_ready(next);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.update(delta_time)
    }

    fn handle_input(&mut self, _input: &InputEvent) -> AppEffect {
        deadsync_theme::ThemeEffect::None
    }

    fn push_actors(&self, _actors: &mut Vec<Actor>) {}
}
