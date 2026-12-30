//! Connects the mounted Content Browser screen and preview noteskin hooks to the shell.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_assets::noteskin::Noteskin;
use deadsync_assets::progress::ContentReloadEvent;
use deadsync_chart::{SongData, SyncPref};
use deadsync_config::app_config::Config;
use deadsync_input::InputEvent;
use deadsync_online::ContentBrowserSnapshots;
use deadsync_online::rip_packs::RipOptions;
use deadsync_online::smo_describe::View as DescribeView;
use deadsync_theme::AudioRequest;
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest, SyncEvent, SyncRequest};
pub use deadsync_theme::service_screens::{
    BrowserInstalledPack, BrowserPackShift, BrowserServicesView, BrowserSongRequest,
};
use deadsync_theme::service_screens::ThemeContentBrowser;
use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

pub type BrowserRipRequest = deadsync_theme::service_screens::BrowserRipRequest<RipOptions>;
pub type BrowserServices = BrowserServicesView<ContentBrowserSnapshots>;
pub type BrowserPreviewSkinModels = Box<dyn Any + Send>;

#[derive(Clone, Copy)]
pub struct BrowserSkinMount {
    pub textures: fn(&Noteskin) -> Vec<(Arc<str>, bool)>,
    pub models: fn(&Noteskin) -> BrowserPreviewSkinModels,
}

#[derive(Clone, Copy)]
pub struct ContentBrowserMount {
    pub init: fn(&Config) -> InstalledContentBrowser,
    pub skin: BrowserSkinMount,
}

pub struct InstalledContentBrowser {
    inner: Box<dyn ContentBrowserRuntime>,
}

impl InstalledContentBrowser {
    pub fn mount<T>(
        config: &Config,
        policy: fn(&Config) -> T::ContentBrowserVisualPolicy,
    ) -> Self
    where
        T: ThemeContentBrowser<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                ContentBrowserInput = InputEvent,
                ContentBrowserRawKey = RawKeyboardEvent,
                ContentBrowserKeyCode = KeyCode,
                ContentBrowserAssets = dyn AssetView,
                ContentBrowserOnline = ContentBrowserSnapshots,
                ContentBrowserDescribeView = DescribeView,
                ContentBrowserRipOptions = RipOptions,
                ContentBrowserNoteskin = Noteskin,
                ContentBrowserReloadEvent = ContentReloadEvent,
                ContentBrowserSyncRequest = SyncRequest,
                ContentBrowserSyncEvent = SyncEvent,
            > + 'static,
        T::ContentBrowserState: 'static,
        T::ContentBrowserVisualPolicy: Copy + 'static,
    {
        Self {
            inner: Box::new(MountedContentBrowser::<T> {
                state: T::init_content_browser(),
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

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        self.inner.handle_input(event)
    }

    pub(crate) fn handle_raw_key(
        &mut self,
        event: &RawKeyboardEvent,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        self.inner.handle_raw_key(event, effects)
    }

    pub(crate) fn handle_text(
        &mut self,
        text: &str,
        typed_by: Option<KeyCode>,
        repeat: bool,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.handle_text(text, typed_by, repeat, effects);
    }

    pub(crate) fn sync_services(
        &mut self,
        services: BrowserServices,
        ready_song_dirs: Vec<PathBuf>,
        installed_groups: Option<Vec<BrowserInstalledPack>>,
    ) {
        self.inner
            .sync_services(services, ready_song_dirs, installed_groups);
    }

    pub(crate) fn wanted_pack_page(&self) -> Option<u64> {
        self.inner.wanted_pack_page()
    }

    pub(crate) fn wanted_search(&self) -> Option<&str> {
        self.inner.wanted_search()
    }

    pub(crate) fn wants_more_pages(&self) -> bool {
        self.inner.wants_more_pages()
    }

    pub(crate) fn wants_beginner_walk(&self) -> bool {
        self.inner.wants_beginner_walk()
    }

    pub(crate) fn beginner_candidates(&self) -> Vec<u64> {
        self.inner.beginner_candidates()
    }

    pub(crate) fn beginner_showing(&self) -> bool {
        self.inner.beginner_showing()
    }

    pub(crate) fn wanted_descriptions(&self) -> Vec<(u64, &str)> {
        self.inner.wanted_descriptions()
    }

    pub(crate) fn wanted_view(&self) -> Option<DescribeView> {
        self.inner.wanted_view()
    }

    pub(crate) fn wanted_banners(&self) -> Vec<(u64, String)> {
        self.inner.wanted_banners()
    }

    pub(crate) fn rip_showing(&self) -> bool {
        self.inner.rip_showing()
    }

    pub(crate) fn take_rip_requests(&mut self) -> Vec<BrowserRipRequest> {
        self.inner.take_rip_requests()
    }

    pub(crate) fn rip_refused(&mut self, reason: String) {
        self.inner.rip_refused(reason);
    }

    pub(crate) fn wanted_pack_check(&mut self) -> Option<String> {
        self.inner.wanted_pack_check()
    }

    pub(crate) fn set_pack_check(&mut self, group_name: &str, result: Result<(), String>) {
        self.inner.set_pack_check(group_name, result);
    }

    pub(crate) fn take_pack_shift(&mut self) -> Option<BrowserPackShift> {
        self.inner.take_pack_shift()
    }

    pub(crate) fn begin_pack_measure(
        &mut self,
        group_name: &str,
        songs: &[Arc<SongData>],
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<SyncRequest> {
        self.inner.begin_pack_measure(
            group_name,
            songs,
            chart_type,
            preferred_difficulty_index,
        )
    }

    pub(crate) fn pack_sync_group(&self) -> Option<&str> {
        self.inner.pack_sync_group()
    }

    pub(crate) fn measured_settled_simfiles(&self) -> Vec<PathBuf> {
        self.inner.measured_settled_simfiles()
    }

    pub(crate) fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>) {
        self.inner.apply_sync_analysis_events(events);
    }

    pub(crate) fn finish_pack_sync(
        &mut self,
        group_name: &str,
        recorded: Option<SyncPref>,
        result: Result<String, String>,
    ) {
        self.inner.finish_pack_sync(group_name, recorded, result);
    }

    pub(crate) fn finish_pack_deletion(&mut self, result: Result<usize, String>) {
        self.inner.finish_pack_deletion(result);
    }

    pub(crate) fn take_song_requests(&mut self) -> Vec<BrowserSongRequest> {
        self.inner.take_song_requests()
    }

    pub(crate) fn song_request_refused(&mut self, reason: String) {
        self.inner.song_request_refused(reason);
    }

    pub(crate) fn take_audio_requests(&mut self) -> Vec<AudioRequest> {
        self.inner.take_audio_requests()
    }

    pub(crate) fn preview_active(&self) -> bool {
        self.inner.preview_active()
    }

    pub(crate) fn set_music_time(&mut self, seconds: Option<f32>) {
        self.inner.set_music_time(seconds);
    }

    pub(crate) fn set_preview_skin(
        &mut self,
        skin: Option<Arc<Noteskin>>,
        models: Option<BrowserPreviewSkinModels>,
    ) {
        self.inner.set_preview_skin(skin, models);
    }

    pub(crate) fn take_pending_reload_dirs(&mut self) -> Vec<PathBuf> {
        self.inner.take_pending_reload_dirs()
    }

    pub(crate) fn sync_reload_events(
        &mut self,
        events: impl IntoIterator<Item = ContentReloadEvent>,
    ) -> bool {
        self.inner.sync_reload_events(events.into_iter().collect())
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static)) {
        self.inner.push_actors(actors, assets);
    }
}

trait ContentBrowserRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn set_color_index(&mut self, color_index: i32);
    fn on_enter(&mut self);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, event: &InputEvent) -> AppEffect;
    fn handle_raw_key(&mut self, event: &RawKeyboardEvent, effects: &mut Vec<AppEffect>) -> bool;
    fn handle_text(
        &mut self,
        text: &str,
        typed_by: Option<KeyCode>,
        repeat: bool,
        effects: &mut Vec<AppEffect>,
    );
    fn sync_services(
        &mut self,
        services: BrowserServices,
        ready_song_dirs: Vec<PathBuf>,
        installed_groups: Option<Vec<BrowserInstalledPack>>,
    );
    fn wanted_pack_page(&self) -> Option<u64>;
    fn wanted_search(&self) -> Option<&str>;
    fn wants_more_pages(&self) -> bool;
    fn wants_beginner_walk(&self) -> bool;
    fn beginner_candidates(&self) -> Vec<u64>;
    fn beginner_showing(&self) -> bool;
    fn wanted_descriptions(&self) -> Vec<(u64, &str)>;
    fn wanted_view(&self) -> Option<DescribeView>;
    fn wanted_banners(&self) -> Vec<(u64, String)>;
    fn rip_showing(&self) -> bool;
    fn take_rip_requests(&mut self) -> Vec<BrowserRipRequest>;
    fn rip_refused(&mut self, reason: String);
    fn wanted_pack_check(&mut self) -> Option<String>;
    fn set_pack_check(&mut self, group_name: &str, result: Result<(), String>);
    fn take_pack_shift(&mut self) -> Option<BrowserPackShift>;
    fn begin_pack_measure(
        &mut self,
        group_name: &str,
        songs: &[Arc<SongData>],
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<SyncRequest>;
    fn pack_sync_group(&self) -> Option<&str>;
    fn measured_settled_simfiles(&self) -> Vec<PathBuf>;
    fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>);
    fn finish_pack_sync(
        &mut self,
        group_name: &str,
        recorded: Option<SyncPref>,
        result: Result<String, String>,
    );
    fn finish_pack_deletion(&mut self, result: Result<usize, String>);
    fn take_song_requests(&mut self) -> Vec<BrowserSongRequest>;
    fn song_request_refused(&mut self, reason: String);
    fn take_audio_requests(&mut self) -> Vec<AudioRequest>;
    fn preview_active(&self) -> bool;
    fn set_music_time(&mut self, seconds: Option<f32>);
    fn set_preview_skin(
        &mut self,
        skin: Option<Arc<Noteskin>>,
        models: Option<BrowserPreviewSkinModels>,
    );
    fn take_pending_reload_dirs(&mut self) -> Vec<PathBuf>;
    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>) -> bool;
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static));
}

struct MountedContentBrowser<T: ThemeContentBrowser> {
    state: T::ContentBrowserState,
    policy: fn(&Config) -> T::ContentBrowserVisualPolicy,
    cached_policy: T::ContentBrowserVisualPolicy,
}

impl<T> ContentBrowserRuntime for MountedContentBrowser<T>
where
    T: ThemeContentBrowser<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            ContentBrowserInput = InputEvent,
            ContentBrowserRawKey = RawKeyboardEvent,
            ContentBrowserKeyCode = KeyCode,
            ContentBrowserAssets = dyn AssetView,
            ContentBrowserOnline = ContentBrowserSnapshots,
            ContentBrowserDescribeView = DescribeView,
            ContentBrowserRipOptions = RipOptions,
            ContentBrowserNoteskin = Noteskin,
            ContentBrowserReloadEvent = ContentReloadEvent,
            ContentBrowserSyncRequest = SyncRequest,
            ContentBrowserSyncEvent = SyncEvent,
        >,
    T::ContentBrowserVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_content_browser_color_index(&mut self.state, color_index);
    }

    fn on_enter(&mut self) {
        T::on_enter_content_browser(&mut self.state);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_content_browser(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, event: &InputEvent) -> AppEffect {
        T::handle_content_browser_input(&mut self.state, event)
    }

    fn handle_raw_key(&mut self, event: &RawKeyboardEvent, effects: &mut Vec<AppEffect>) -> bool {
        T::handle_content_browser_raw_key(&mut self.state, event, effects)
    }

    fn handle_text(
        &mut self,
        text: &str,
        typed_by: Option<KeyCode>,
        repeat: bool,
        effects: &mut Vec<AppEffect>,
    ) {
        T::handle_content_browser_text(&mut self.state, text, typed_by, repeat, effects);
    }

    fn sync_services(
        &mut self,
        services: BrowserServices,
        ready_song_dirs: Vec<PathBuf>,
        installed_groups: Option<Vec<BrowserInstalledPack>>,
    ) {
        T::sync_content_browser_services(&mut self.state, services, ready_song_dirs, installed_groups);
    }

    fn wanted_pack_page(&self) -> Option<u64> {
        T::content_browser_wanted_pack_page(&self.state)
    }

    fn wanted_search(&self) -> Option<&str> {
        T::content_browser_wanted_search(&self.state)
    }

    fn wants_more_pages(&self) -> bool {
        T::content_browser_wants_more_pages(&self.state)
    }

    fn wants_beginner_walk(&self) -> bool {
        T::content_browser_wants_beginner_walk(&self.state)
    }

    fn beginner_candidates(&self) -> Vec<u64> {
        T::content_browser_beginner_candidates(&self.state)
    }

    fn beginner_showing(&self) -> bool {
        T::content_browser_beginner_showing(&self.state)
    }

    fn wanted_descriptions(&self) -> Vec<(u64, &str)> {
        T::content_browser_wanted_descriptions(&self.state)
    }

    fn wanted_view(&self) -> Option<DescribeView> {
        T::content_browser_wanted_view(&self.state)
    }

    fn wanted_banners(&self) -> Vec<(u64, String)> {
        T::content_browser_wanted_banners(&self.state)
    }

    fn rip_showing(&self) -> bool {
        T::content_browser_rip_showing(&self.state)
    }

    fn take_rip_requests(&mut self) -> Vec<BrowserRipRequest> {
        T::take_content_browser_rip_requests(&mut self.state)
    }

    fn rip_refused(&mut self, reason: String) {
        T::content_browser_rip_refused(&mut self.state, reason);
    }

    fn wanted_pack_check(&mut self) -> Option<String> {
        T::content_browser_wanted_pack_check(&mut self.state)
    }

    fn set_pack_check(&mut self, group_name: &str, result: Result<(), String>) {
        T::set_content_browser_pack_check(&mut self.state, group_name, result);
    }

    fn take_pack_shift(&mut self) -> Option<BrowserPackShift> {
        T::take_content_browser_pack_shift(&mut self.state)
    }

    fn begin_pack_measure(
        &mut self,
        group_name: &str,
        songs: &[Arc<SongData>],
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<SyncRequest> {
        T::begin_content_browser_pack_measure(
            &mut self.state,
            group_name,
            songs,
            chart_type,
            preferred_difficulty_index,
        )
    }

    fn pack_sync_group(&self) -> Option<&str> {
        T::content_browser_pack_sync_group(&self.state)
    }

    fn measured_settled_simfiles(&self) -> Vec<PathBuf> {
        T::content_browser_measured_settled_simfiles(&self.state)
    }

    fn apply_sync_analysis_events(&mut self, events: &mut Vec<SyncEvent>) {
        T::apply_content_browser_sync_analysis_events(&mut self.state, events);
    }

    fn finish_pack_sync(
        &mut self,
        group_name: &str,
        recorded: Option<SyncPref>,
        result: Result<String, String>,
    ) {
        T::finish_content_browser_pack_sync(&mut self.state, group_name, recorded, result);
    }

    fn finish_pack_deletion(&mut self, result: Result<usize, String>) {
        T::finish_content_browser_pack_deletion(&mut self.state, result);
    }

    fn take_song_requests(&mut self) -> Vec<BrowserSongRequest> {
        T::take_content_browser_song_requests(&mut self.state)
    }

    fn song_request_refused(&mut self, reason: String) {
        T::content_browser_song_request_refused(&mut self.state, reason);
    }

    fn take_audio_requests(&mut self) -> Vec<AudioRequest> {
        T::take_content_browser_audio_requests(&mut self.state)
    }

    fn preview_active(&self) -> bool {
        T::content_browser_preview_active(&self.state)
    }

    fn set_music_time(&mut self, seconds: Option<f32>) {
        T::set_content_browser_music_time(&mut self.state, seconds);
    }

    fn set_preview_skin(
        &mut self,
        skin: Option<Arc<Noteskin>>,
        models: Option<BrowserPreviewSkinModels>,
    ) {
        T::set_content_browser_preview_skin(&mut self.state, skin, models);
    }

    fn take_pending_reload_dirs(&mut self) -> Vec<PathBuf> {
        T::take_content_browser_pending_reload_dirs(&mut self.state)
    }

    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>) -> bool {
        T::sync_content_browser_reload_events(&mut self.state, events)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static)) {
        T::push_content_browser_actors(actors, &self.state, assets, self.cached_policy);
    }
}
