//! Connects the mounted system Options screen to the shell.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::Actor;
use deadsync_assets::progress::{ApplyReplayGainEvent, ContentReloadEvent};
use deadsync_config::app_config::Config;
use deadsync_config::judgment_palettes::JudgmentPaletteCatalog;
use deadsync_input::InputEvent;
use deadsync_online::requestline::Status as RequestlineStatus;
use deadsync_online::stepmaniaonline::Snapshot as StepManiaOnlineSnapshot;
use deadsync_profile::PlayerOptionsData;
use deadsync_theme::app_requests::{
    AppEffect, RuntimeRequest, ScoreImportEvent, ScoreImportProfile, SyncEvent,
};
use deadsync_theme::system_options::{
    OptionsInitView, OptionsSongPackView, ThemeSystemOptions, UpdaterView,
};
use deadsync_theme::views::{GraphicsMonitorView, SmxAssignmentView, SystemOptionsRenderer};
use deadsync_theme::{
    DisplayModeChoice, FullscreenChoice, PresentPolicyChoice, RendererChoice,
};
use std::path::PathBuf;
use std::sync::Arc;

pub type OptionsInitRuntime =
    OptionsInitView<Config, JudgmentPaletteCatalog, PlayerOptionsData, ScoreImportProfile>;

#[derive(Clone, Copy)]
pub struct OptionsMount {
    pub init: fn(OptionsInitRuntime, &Config) -> InstalledOptions,
}

pub struct InstalledOptions {
    inner: Box<dyn OptionsRuntime>,
}

impl InstalledOptions {
    pub fn mount<T>(
        view: OptionsInitRuntime,
        config: &Config,
        policy: fn(&Config) -> T::OptionsVisualPolicy,
    ) -> Self
    where
        T: ThemeSystemOptions<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                OptionsInput = InputEvent,
                OptionsRawKey = RawKeyboardEvent,
                OptionsAssets = dyn AssetView,
                OptionsConfig = Config,
                OptionsJudgmentPalettes = JudgmentPaletteCatalog,
                OptionsPlayerOptions = PlayerOptionsData,
                OptionsScoreImportProfile = ScoreImportProfile,
                OptionsScoreImportEvent = ScoreImportEvent,
                OptionsReloadEvent = ContentReloadEvent,
                OptionsReplayGainEvent = ApplyReplayGainEvent,
                OptionsSyncEvent = SyncEvent,
                OptionsRequestlineStatus = RequestlineStatus,
                OptionsStepManiaOnlineSnapshot = StepManiaOnlineSnapshot,
            > + 'static,
        T::OptionsState: 'static,
        T::OptionsVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedOptions::<T> {
                state: T::init_options(view),
                policy,
                cached_policy: policy(config),
            }),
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

    pub(crate) fn selected(&self) -> usize {
        self.inner.selected()
    }

    pub(crate) fn is_main_view(&self) -> bool {
        self.inner.is_main_view()
    }

    pub(crate) fn restore_main_selection(&mut self, selected: usize) {
        self.inner.restore_main_selection(selected);
    }

    pub(crate) fn page_transition_seconds(&self) -> f32 {
        self.inner.page_transition_seconds()
    }

    pub(crate) fn open_input_submenu(&mut self) {
        self.inner.open_input_submenu();
    }

    pub(crate) fn open_lights_submenu(&mut self) {
        self.inner.open_lights_submenu();
    }

    pub(crate) fn open_graphics_submenu(&mut self) {
        self.inner.open_graphics_submenu();
    }

    pub(crate) fn open_smx_config_submenu(&mut self) {
        self.inner.open_smx_config_submenu();
    }

    pub(crate) fn is_smx_config_view(&self) -> bool {
        self.inner.is_smx_config_view()
    }

    pub(crate) fn update(
        &mut self,
        delta_time: f32,
        assets: &(dyn AssetView + 'static),
        smx_assignment: &SmxAssignmentView,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.update(delta_time, assets, smx_assignment, effects);
    }

    pub(crate) fn handle_input(
        &mut self,
        assets: &(dyn AssetView + 'static),
        updater: &UpdaterView,
        event: &InputEvent,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.handle_input(assets, updater, event, effects);
    }

    pub(crate) fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        self.inner.handle_raw_key(key, text, ctrl_held, effects)
    }

    pub(crate) fn sync_updater_panels(
        &mut self,
        updater: &UpdaterView,
        update_changed: bool,
        ffmpeg_changed: bool,
        workshop_changed: bool,
    ) {
        self.inner
            .sync_updater_panels(updater, update_changed, ffmpeg_changed, workshop_changed);
    }

    pub(crate) fn sync_song_packs(&mut self, song_packs: Vec<OptionsSongPackView>) {
        self.inner.sync_song_packs(song_packs);
    }

    pub(crate) fn sync_reload_events(
        &mut self,
        events: impl IntoIterator<Item = ContentReloadEvent>,
    ) {
        self.inner.sync_reload_events(events.into_iter().collect());
    }

    pub(crate) fn sync_requestline_status(&mut self, status: RequestlineStatus) {
        self.inner.sync_requestline_status(status);
    }

    pub(crate) fn sync_stepmaniaonline(
        &mut self,
        snapshot: Arc<StepManiaOnlineSnapshot>,
        ready_song_dirs: Vec<PathBuf>,
    ) {
        self.inner.sync_stepmaniaonline(snapshot, ready_song_dirs);
    }

    pub(crate) fn apply_score_import_events(
        &mut self,
        events: impl IntoIterator<Item = ScoreImportEvent>,
    ) {
        self.inner
            .apply_score_import_events(events.into_iter().collect());
    }

    pub(crate) fn apply_apply_replaygain_events(
        &mut self,
        events: impl IntoIterator<Item = ApplyReplayGainEvent>,
    ) {
        self.inner
            .apply_replaygain_events(events.into_iter().collect());
    }

    pub(crate) fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>) {
        self.inner.apply_sync_analysis_events(events);
    }

    pub(crate) fn update_monitor_specs(&mut self, specs: Vec<GraphicsMonitorView>) {
        self.inner.update_monitor_specs(specs);
    }

    pub(crate) fn sync_video_renderer(&mut self, renderer: RendererChoice) {
        self.inner.sync_video_renderer(renderer);
    }

    pub(crate) fn sync_display_mode(
        &mut self,
        mode: DisplayModeChoice,
        fullscreen_type: FullscreenChoice,
        monitor: usize,
        monitor_count: usize,
    ) {
        self.inner
            .sync_display_mode(mode, fullscreen_type, monitor, monitor_count);
    }

    pub(crate) fn sync_display_resolution(&mut self, width: u32, height: u32) {
        self.inner.sync_display_resolution(width, height);
    }

    pub(crate) fn sync_refresh_rate(&mut self, millihertz: u32) {
        self.inner.sync_refresh_rate(millihertz);
    }

    pub(crate) fn sync_display_aspect_ratio(&mut self, aspect_ratio: f32) {
        self.inner.sync_display_aspect_ratio(aspect_ratio);
    }

    pub(crate) fn sync_show_stats_mode(&mut self, mode: u8) {
        self.inner.sync_show_stats_mode(mode);
    }

    pub(crate) fn sync_translated_titles(&mut self, enabled: bool) {
        self.inner.sync_translated_titles(enabled);
    }

    pub(crate) fn sync_max_fps(&mut self, max_fps: u16) {
        self.inner.sync_max_fps(max_fps);
    }

    pub(crate) fn sync_vsync(&mut self, enabled: bool) {
        self.inner.sync_vsync(enabled);
    }

    pub(crate) fn sync_high_dpi(&mut self, enabled: bool) {
        self.inner.sync_high_dpi(enabled);
    }

    pub(crate) fn sync_hide_mouse_cursor(&mut self, enabled: bool) {
        self.inner.sync_hide_mouse_cursor(enabled);
    }

    pub(crate) fn sync_present_mode_policy(&mut self, mode: PresentPolicyChoice) {
        self.inner.sync_present_mode_policy(mode);
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
        renderer: Option<SystemOptionsRenderer<'_, Actor>>,
    ) {
        self.inner
            .push_actors(actors, assets, alpha_multiplier, renderer);
    }
}

trait OptionsRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn selected(&self) -> usize;
    fn is_main_view(&self) -> bool;
    fn restore_main_selection(&mut self, selected: usize);
    fn page_transition_seconds(&self) -> f32;
    fn open_input_submenu(&mut self);
    fn open_lights_submenu(&mut self);
    fn open_graphics_submenu(&mut self);
    fn open_smx_config_submenu(&mut self);
    fn is_smx_config_view(&self) -> bool;
    fn update(
        &mut self,
        delta_time: f32,
        assets: &(dyn AssetView + 'static),
        smx_assignment: &SmxAssignmentView,
        effects: &mut Vec<AppEffect>,
    );
    fn handle_input(
        &mut self,
        assets: &(dyn AssetView + 'static),
        updater: &UpdaterView,
        event: &InputEvent,
        effects: &mut Vec<AppEffect>,
    );
    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool;
    fn sync_updater_panels(
        &mut self,
        updater: &UpdaterView,
        update_changed: bool,
        ffmpeg_changed: bool,
        workshop_changed: bool,
    );
    fn sync_song_packs(&mut self, song_packs: Vec<OptionsSongPackView>);
    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>);
    fn sync_requestline_status(&mut self, status: RequestlineStatus);
    fn sync_stepmaniaonline(
        &mut self,
        snapshot: Arc<StepManiaOnlineSnapshot>,
        ready_song_dirs: Vec<PathBuf>,
    );
    fn apply_score_import_events(&mut self, events: Vec<ScoreImportEvent>);
    fn apply_replaygain_events(&mut self, events: Vec<ApplyReplayGainEvent>);
    fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>);
    fn update_monitor_specs(&mut self, specs: Vec<GraphicsMonitorView>);
    fn sync_video_renderer(&mut self, renderer: RendererChoice);
    fn sync_display_mode(
        &mut self,
        mode: DisplayModeChoice,
        fullscreen_type: FullscreenChoice,
        monitor: usize,
        monitor_count: usize,
    );
    fn sync_display_resolution(&mut self, width: u32, height: u32);
    fn sync_refresh_rate(&mut self, millihertz: u32);
    fn sync_display_aspect_ratio(&mut self, aspect_ratio: f32);
    fn sync_show_stats_mode(&mut self, mode: u8);
    fn sync_translated_titles(&mut self, enabled: bool);
    fn sync_max_fps(&mut self, max_fps: u16);
    fn sync_vsync(&mut self, enabled: bool);
    fn sync_high_dpi(&mut self, enabled: bool);
    fn sync_hide_mouse_cursor(&mut self, enabled: bool);
    fn sync_present_mode_policy(&mut self, mode: PresentPolicyChoice);
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
        renderer: Option<SystemOptionsRenderer<'_, Actor>>,
    );
}

struct MountedOptions<T: ThemeSystemOptions> {
    state: T::OptionsState,
    policy: fn(&Config) -> T::OptionsVisualPolicy,
    cached_policy: T::OptionsVisualPolicy,
}

impl<T> OptionsRuntime for MountedOptions<T>
where
    T: ThemeSystemOptions<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            OptionsInput = InputEvent,
            OptionsRawKey = RawKeyboardEvent,
            OptionsAssets = dyn AssetView,
            OptionsConfig = Config,
            OptionsJudgmentPalettes = JudgmentPaletteCatalog,
            OptionsPlayerOptions = PlayerOptionsData,
            OptionsScoreImportProfile = ScoreImportProfile,
            OptionsScoreImportEvent = ScoreImportEvent,
            OptionsReloadEvent = ContentReloadEvent,
            OptionsReplayGainEvent = ApplyReplayGainEvent,
            OptionsSyncEvent = SyncEvent,
            OptionsRequestlineStatus = RequestlineStatus,
            OptionsStepManiaOnlineSnapshot = StepManiaOnlineSnapshot,
        >,
    T::OptionsVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::options_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_options_color_index(&mut self.state, color_index);
    }

    fn selected(&self) -> usize {
        T::options_selected(&self.state)
    }

    fn is_main_view(&self) -> bool {
        T::options_is_main_view(&self.state)
    }

    fn restore_main_selection(&mut self, selected: usize) {
        T::restore_options_main_selection(&mut self.state, selected);
    }

    fn page_transition_seconds(&self) -> f32 {
        T::options_page_transition_seconds(&self.state)
    }

    fn open_input_submenu(&mut self) {
        T::open_options_input_submenu(&mut self.state);
    }

    fn open_lights_submenu(&mut self) {
        T::open_options_lights_submenu(&mut self.state);
    }

    fn open_graphics_submenu(&mut self) {
        T::open_options_graphics_submenu(&mut self.state);
    }

    fn open_smx_config_submenu(&mut self) {
        T::open_options_smx_config_submenu(&mut self.state);
    }

    fn is_smx_config_view(&self) -> bool {
        T::options_is_smx_config_view(&self.state)
    }

    fn update(
        &mut self,
        delta_time: f32,
        assets: &(dyn AssetView + 'static),
        smx_assignment: &SmxAssignmentView,
        effects: &mut Vec<AppEffect>,
    ) {
        T::update_options(&mut self.state, delta_time, assets, smx_assignment, effects);
    }

    fn handle_input(
        &mut self,
        assets: &(dyn AssetView + 'static),
        updater: &UpdaterView,
        event: &InputEvent,
        effects: &mut Vec<AppEffect>,
    ) {
        T::handle_options_input(&mut self.state, assets, updater, event, effects);
    }

    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        T::handle_options_raw_key(&mut self.state, key, text, ctrl_held, effects)
    }

    fn sync_updater_panels(
        &mut self,
        updater: &UpdaterView,
        update_changed: bool,
        ffmpeg_changed: bool,
        workshop_changed: bool,
    ) {
        T::sync_options_updater_panels(
            &mut self.state,
            updater,
            update_changed,
            ffmpeg_changed,
            workshop_changed,
        );
    }

    fn sync_song_packs(&mut self, song_packs: Vec<OptionsSongPackView>) {
        T::sync_options_song_packs(&mut self.state, song_packs);
    }

    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>) {
        T::sync_options_reload_events(&mut self.state, events);
    }

    fn sync_requestline_status(&mut self, status: RequestlineStatus) {
        T::sync_options_requestline_status(&mut self.state, status);
    }

    fn sync_stepmaniaonline(
        &mut self,
        snapshot: Arc<StepManiaOnlineSnapshot>,
        ready_song_dirs: Vec<PathBuf>,
    ) {
        T::sync_options_stepmaniaonline(&mut self.state, snapshot, ready_song_dirs);
    }

    fn apply_score_import_events(&mut self, events: Vec<ScoreImportEvent>) {
        T::apply_options_score_import_events(&mut self.state, events);
    }

    fn apply_replaygain_events(&mut self, events: Vec<ApplyReplayGainEvent>) {
        T::apply_options_replaygain_events(&mut self.state, events);
    }

    fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>) {
        T::apply_options_sync_analysis_events(&mut self.state, events);
    }

    fn update_monitor_specs(&mut self, specs: Vec<GraphicsMonitorView>) {
        T::update_options_monitor_specs(&mut self.state, specs);
    }

    fn sync_video_renderer(&mut self, renderer: RendererChoice) {
        T::sync_options_video_renderer(&mut self.state, renderer);
    }

    fn sync_display_mode(
        &mut self,
        mode: DisplayModeChoice,
        fullscreen_type: FullscreenChoice,
        monitor: usize,
        monitor_count: usize,
    ) {
        T::sync_options_display_mode(&mut self.state, mode, fullscreen_type, monitor, monitor_count);
    }

    fn sync_display_resolution(&mut self, width: u32, height: u32) {
        T::sync_options_display_resolution(&mut self.state, width, height);
    }

    fn sync_refresh_rate(&mut self, millihertz: u32) {
        T::sync_options_refresh_rate(&mut self.state, millihertz);
    }

    fn sync_display_aspect_ratio(&mut self, aspect_ratio: f32) {
        T::sync_options_display_aspect_ratio(&mut self.state, aspect_ratio);
    }

    fn sync_show_stats_mode(&mut self, mode: u8) {
        T::sync_options_show_stats_mode(&mut self.state, mode);
    }

    fn sync_translated_titles(&mut self, enabled: bool) {
        T::sync_options_translated_titles(&mut self.state, enabled);
    }

    fn sync_max_fps(&mut self, max_fps: u16) {
        T::sync_options_max_fps(&mut self.state, max_fps);
    }

    fn sync_vsync(&mut self, enabled: bool) {
        T::sync_options_vsync(&mut self.state, enabled);
    }

    fn sync_high_dpi(&mut self, enabled: bool) {
        T::sync_options_high_dpi(&mut self.state, enabled);
    }

    fn sync_hide_mouse_cursor(&mut self, enabled: bool) {
        T::sync_options_hide_mouse_cursor(&mut self.state, enabled);
    }

    fn sync_present_mode_policy(&mut self, mode: PresentPolicyChoice) {
        T::sync_options_present_mode_policy(&mut self.state, mode);
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        alpha_multiplier: f32,
        renderer: Option<SystemOptionsRenderer<'_, Actor>>,
    ) {
        T::push_options_actors(
            actors,
            &self.state,
            assets,
            alpha_multiplier,
            self.cached_policy,
            renderer,
        );
    }
}
