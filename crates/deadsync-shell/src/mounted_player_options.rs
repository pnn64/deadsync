//! Startup-selected Player Options layout and mounted editor handoff.

use crate::graphics::RenderAssets;
use crate::mounted_theme::PlayerOptionsLayoutFactory;
use crate::{ThemeScreen as Screen, TransitionState};
use deadlib_assets::AssetView;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::{Actor, TextContent};
use deadsync_assets::noteskin::Noteskin;
use deadsync_chart::SongData;
use deadsync_config::app_config::Config;
use deadsync_core::input::MAX_PLAYERS;
use deadsync_input::InputEvent;
use deadsync_profile_gameplay::stage_options::{PlayerOptionsView, StageOptions};
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::player_options::{
    HeartRateDevicesView, NoteskinPreviewRequest, PlayerOptionsEntry, PlayerOptionsLayout,
    PlayerOptionsPage, PlayerOptionsSelection, PlayerOptionsViewport, ThemePlayerOptions,
};
use std::any::Any;
use std::sync::Arc;

pub type NoteskinPreviewTexturesFn = fn(&Noteskin, u16) -> Vec<(Arc<str>, bool)>;

#[derive(Clone, Copy)]
pub struct PlayerOptionsEditorMount {
    pub init: fn(
        PlayerOptionsEntry<Screen, PlayerOptionsView>,
        &Config,
    ) -> Box<dyn PlayerOptionsEditorRuntime>,
    pub noteskin_textures: NoteskinPreviewTexturesFn,
}

pub fn mount_player_options_editor<T>(
    entry: PlayerOptionsEntry<Screen, PlayerOptionsView>,
    config: &Config,
    policy: fn(&Config) -> T::PlayerOptionsVisualPolicy,
) -> Box<dyn PlayerOptionsEditorRuntime>
where
    T: ThemePlayerOptions<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PlayerOptionsView = PlayerOptionsView,
            PlayerOptionsStage = StageOptions,
            PlayerOptionsInput = InputEvent,
            PlayerOptionsRawKey = RawKeyboardEvent,
            PlayerOptionsNoteskin = Noteskin,
            PlayerOptionsText = TextContent,
        > + 'static,
    T::PlayerOptionsState: 'static,
    T::PlayerOptionsVisualPolicy: Copy + 'static,
{
    let state = T::init_player_options(entry);
    let cached_policy = policy(config);
    Box::new(MountedPlayerOptionsEditor::<T> {
        state,
        policy,
        cached_policy,
    })
}

pub trait PlayerOptionsEditorRuntime {
    fn state_any_mut(&mut self) -> &mut dyn Any;
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_viewport(&mut self, viewport: PlayerOptionsViewport);
    fn prepare(&mut self, assets: &dyn AssetView);
    fn selection(&self) -> PlayerOptionsSelection<'_, Screen>;
    fn stage(&self) -> StageOptions;
    fn song_mut(&mut self) -> &mut Arc<SongData>;
    fn update(&mut self, dt: f32, assets: &dyn AssetView, host: &mut Vec<AppEffect>);
    fn handle_input(
        &mut self,
        assets: &dyn AssetView,
        input: &InputEvent,
        host: &mut Vec<AppEffect>,
    );
    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl: bool,
        host: &mut Vec<AppEffect>,
    ) -> bool;
    fn with_page(
        &self,
        actors: &mut Vec<Actor>,
        draw: &mut dyn FnMut(&mut Vec<Actor>, PlayerOptionsPage<'_, TextContent, Actor>),
    );
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
    fn pad_light_preview(&self) -> [Option<u8>; MAX_PLAYERS];
    fn sync_heart_rate(&mut self, devices: &HeartRateDevicesView);
    fn take_noteskin_requests(
        &mut self,
        requests: &mut Vec<NoteskinPreviewRequest>,
    ) -> Option<usize>;
    fn retain_noteskin_previews(&mut self, requests: &[NoteskinPreviewRequest]);
    fn set_noteskin_preview(&mut self, name: &str, parts: u16, skin: Option<Arc<Noteskin>>);
}

struct MountedPlayerOptionsEditor<T: ThemePlayerOptions> {
    state: T::PlayerOptionsState,
    policy: fn(&Config) -> T::PlayerOptionsVisualPolicy,
    cached_policy: T::PlayerOptionsVisualPolicy,
}

impl<T> PlayerOptionsEditorRuntime for MountedPlayerOptionsEditor<T>
where
    T: ThemePlayerOptions<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PlayerOptionsView = PlayerOptionsView,
            PlayerOptionsStage = StageOptions,
            PlayerOptionsInput = InputEvent,
            PlayerOptionsRawKey = RawKeyboardEvent,
            PlayerOptionsNoteskin = Noteskin,
            PlayerOptionsText = TextContent,
        >,
    T::PlayerOptionsState: 'static,
    T::PlayerOptionsVisualPolicy: Copy,
{
    fn state_any_mut(&mut self) -> &mut dyn Any {
        &mut self.state
    }

    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_viewport(&mut self, viewport: PlayerOptionsViewport) {
        T::set_player_options_viewport(&mut self.state, viewport);
    }

    fn prepare(&mut self, assets: &dyn AssetView) {
        T::prepare_player_options(&mut self.state, assets);
    }

    fn selection(&self) -> PlayerOptionsSelection<'_, Screen> {
        T::player_options_selection(&self.state)
    }

    fn stage(&self) -> StageOptions {
        T::player_options_stage(&self.state)
    }

    fn song_mut(&mut self) -> &mut Arc<SongData> {
        T::player_options_song_mut(&mut self.state)
    }

    fn update(&mut self, dt: f32, assets: &dyn AssetView, host: &mut Vec<AppEffect>) {
        T::update_player_options(&mut self.state, dt, assets, host);
    }

    fn handle_input(
        &mut self,
        assets: &dyn AssetView,
        input: &InputEvent,
        host: &mut Vec<AppEffect>,
    ) {
        T::handle_player_options_input(&mut self.state, assets, input, host);
    }

    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl: bool,
        host: &mut Vec<AppEffect>,
    ) -> bool {
        T::handle_player_options_raw_key(&mut self.state, key, text, ctrl, host)
    }

    fn with_page(
        &self,
        actors: &mut Vec<Actor>,
        draw: &mut dyn FnMut(&mut Vec<Actor>, PlayerOptionsPage<'_, TextContent, Actor>),
    ) {
        T::with_player_options_page(actors, &self.state, |actors, page| draw(actors, page));
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_player_options_actors(actors, &self.state, assets, self.cached_policy);
    }

    fn pad_light_preview(&self) -> [Option<u8>; MAX_PLAYERS] {
        T::player_options_pad_light_preview(&self.state)
    }

    fn sync_heart_rate(&mut self, devices: &HeartRateDevicesView) {
        T::sync_player_options_heart_rate(&mut self.state, devices);
    }

    fn take_noteskin_requests(
        &mut self,
        requests: &mut Vec<NoteskinPreviewRequest>,
    ) -> Option<usize> {
        T::take_player_options_noteskin_requests(&mut self.state, requests)
    }

    fn retain_noteskin_previews(&mut self, requests: &[NoteskinPreviewRequest]) {
        T::retain_player_options_noteskin_previews(&mut self.state, requests);
    }

    fn set_noteskin_preview(&mut self, name: &str, parts: u16, skin: Option<Arc<Noteskin>>) {
        T::set_player_options_noteskin_preview(&mut self.state, name, parts, skin);
    }
}

type Layout = Box<dyn PlayerOptionsLayout<Actor, TextContent>>;

pub(crate) struct PlayerOptionsState {
    editor: Box<dyn PlayerOptionsEditorRuntime>,
    layout: Option<Layout>,
    noteskin_textures: NoteskinPreviewTexturesFn,
}

impl PlayerOptionsState {
    pub(crate) fn new(
        mount: PlayerOptionsEditorMount,
        entry: PlayerOptionsEntry<Screen, PlayerOptionsView>,
        config: &Config,
        layout: Option<&PlayerOptionsLayoutFactory>,
    ) -> Self {
        let mut editor = (mount.init)(entry, config);
        let layout = layout.map(|mount| mount());
        if let Some(layout) = &layout {
            editor.set_viewport(layout.viewport());
        }
        Self {
            editor,
            layout,
            noteskin_textures: mount.noteskin_textures,
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.editor.refresh_visual_policy(config);
    }

    pub(crate) fn noteskin_textures_fn(&self) -> NoteskinPreviewTexturesFn {
        self.noteskin_textures
    }

    pub(crate) fn prepare(&mut self, assets: &RenderAssets) {
        self.editor.prepare(assets);
    }

    pub(crate) fn selection(&self) -> PlayerOptionsSelection<'_, Screen> {
        self.editor.selection()
    }

    pub(crate) fn stage(&self) -> StageOptions {
        self.editor.stage()
    }

    pub(crate) fn song_mut(&mut self) -> &mut Arc<SongData> {
        self.editor.song_mut()
    }

    pub(crate) fn update(
        &mut self,
        dt: f32,
        assets: &RenderAssets,
        host: &mut Vec<AppEffect>,
    ) {
        self.editor.update(dt, assets, host);
    }

    pub(crate) fn handle_input(
        &mut self,
        assets: &RenderAssets,
        input: &InputEvent,
        host: &mut Vec<AppEffect>,
    ) {
        self.editor.handle_input(assets, input, host);
    }

    pub(crate) fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl: bool,
        host: &mut Vec<AppEffect>,
    ) -> bool {
        self.editor.handle_raw_key(key, text, ctrl, host)
    }

    pub(crate) fn push_actors(
        &mut self,
        actors: &mut Vec<Actor>,
        assets: &RenderAssets,
        now: f64,
        transition: &TransitionState,
    ) {
        if let Some(layout) = &mut self.layout {
            self.editor.with_page(actors, &mut |actors, page| {
                layout.push_page(actors, page, assets, now, transition);
            });
        } else {
            self.editor.push_actors(actors, assets);
        }
    }

    pub(crate) fn pad_light_preview(&self) -> [Option<u8>; MAX_PLAYERS] {
        self.editor.pad_light_preview()
    }

    pub(crate) fn sync_heart_rate(&mut self, devices: &HeartRateDevicesView) {
        self.editor.sync_heart_rate(devices);
    }

    pub(crate) fn take_noteskin_requests(
        &mut self,
        requests: &mut Vec<NoteskinPreviewRequest>,
    ) -> Option<usize> {
        self.editor.take_noteskin_requests(requests)
    }

    pub(crate) fn retain_noteskin_previews(&mut self, requests: &[NoteskinPreviewRequest]) {
        self.editor.retain_noteskin_previews(requests);
    }

    pub(crate) fn set_noteskin_preview(&mut self, name: &str, parts: u16, skin: Option<Arc<Noteskin>>) {
        self.editor.set_noteskin_preview(name, parts, skin);
    }

    #[cfg(feature = "reference-tests")]
    #[cfg(test)]
    pub(crate) fn editor_mut<S: 'static>(&mut self) -> &mut S {
        self.editor
            .state_any_mut()
            .downcast_mut::<S>()
            .expect("player options editor state type mismatch")
    }

    pub(crate) fn entry_transition(&self) -> Option<(Vec<Actor>, f32)> {
        self.layout.as_ref().map(|layout| layout.entry_transition())
    }

    pub(crate) fn exit_transition(&self, target: Screen) -> Option<(Vec<Actor>, f32)> {
        self.layout.as_ref().map(|layout| layout.exit_transition(target))
    }
}
