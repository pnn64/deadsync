//! Connects the mounted Select Music screen to the shell.

use crate::ThemeScreen as Screen;
use crate::mounted_select_course::MusicWheelRuntimeRequestRuntime;
use deadlib_assets::AssetView;
use deadlib_platform::input::{PadEvent, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_assets::progress::ContentReloadEvent;
use deadsync_chart::{SongData, SongPack};
use deadsync_config::app_config::Config;
use deadsync_config::requestline::RequestlineVisual;
use deadsync_config::theme::{SelectMusicWheelScoreMode, SelectMusicWheelScoreType};
use deadsync_gameplay::song_launch::SongSelection;
use deadsync_gameplay::stage_launch::StageLaunchPrompt;
use deadsync_input::InputEvent;
use deadsync_input::fsr::{HostPadAction, PadDeviceId, PadView};
use deadsync_online::gameplay_lobby::LobbyRuntimeView;
use deadsync_online::requestline::{QueueSnapshot, Status as RequestlineStatus};
use deadsync_online::srpg_shop::SrpgShopSnapshot;
use deadsync_profile::pad_config_sync::{AppliedPadConfig, PadConfigIntent};
use deadsync_profile::picker::ProfilePickerView;
use deadsync_profile::{FavoriteSnapshot, KnownPackSnapshot, PlayStyle, PlayerSide};
use deadsync_score::MachineReplayEntry;
use deadsync_theme::app_requests::{
    AppEffect, RuntimeRequest, SongSearchResult, SyncEvent, SyncOwner,
};
use deadsync_theme::profile_picker::ProfilePickerScreenView;
use deadsync_theme::select_music::{
    DensityGraphSlot, MusicWheelRuntimeToken, SelectMusicHistoryView, SelectMusicInitHostView,
    SelectMusicLeaderboardRequest, SelectMusicPadProfileView, SelectMusicRequestlineView,
    SelectMusicRuntimeHostView, SelectMusicScoreboxRequest, SelectMusicSessionView,
    SelectMusicView, SmxPadProfileEvent, ThemeSelectMusic,
};
use deadsync_theme::service_screens::PadCommand;
use deadsync_theme::views::{
    DensityGraphView, HeartRateView, PadProfileEntry, SmxAssignmentPadView, SmxAssignmentView,
};
#[cfg(test)]
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type SelectMusicSessionRuntime = SelectMusicSessionView<PlayStyle, PlayerSide>;
pub type SelectMusicRequestlineRuntime =
    SelectMusicRequestlineView<PlayerSide, RequestlineVisual, RequestlineStatus, QueueSnapshot>;
pub type SelectMusicWheelToken = MusicWheelRuntimeToken<PlayStyle>;
pub type SelectMusicInitHostRuntime = SelectMusicInitHostView<
    PlayStyle,
    PlayerSide,
    ProfilePickerView,
    FavoriteSnapshot,
    KnownPackSnapshot,
>;
pub type SelectMusicSettingsHost = (Config, bool, bool);
pub type SelectMusicRuntimeHost = SelectMusicRuntimeHostView<
    PlayStyle,
    PlayerSide,
    SelectMusicWheelScoreType,
    FavoriteSnapshot,
    LobbyRuntimeView,
    SrpgShopSnapshot,
    RequestlineVisual,
    RequestlineStatus,
    QueueSnapshot,
    SelectMusicSettingsHost,
>;

#[derive(Clone, Copy)]
pub struct SelectMusicMount {
    pub init_placeholder: fn(&Config) -> InstalledSelectMusic,
    pub init: fn(SelectMusicInitHostRuntime, &Config) -> InstalledSelectMusic,
}

pub struct InstalledSelectMusic {
    inner: Box<dyn SelectMusicRuntimeTrait + Send>,
}

impl InstalledSelectMusic {
    pub fn mount_placeholder<T>(
        config: &Config,
        policy: fn(&Config) -> T::SelectMusicVisualPolicy,
        adapt_runtime: fn(SelectMusicRuntimeHost) -> T::SelectMusicRuntime,
    ) -> Self
    where
        T: ThemeSelectMusic<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectMusicInput = InputEvent,
                SelectMusicRawKey = RawKeyboardEvent,
                SelectMusicRawPad = PadEvent,
                SelectMusicAssets = dyn AssetView,
                SelectMusicStyle = PlayStyle,
                SelectMusicSide = PlayerSide,
                SelectMusicWheelMode = SelectMusicWheelScoreMode,
                SelectMusicScoreType = SelectMusicWheelScoreType,
                SelectMusicProfilePicker = ProfilePickerView,
                SelectMusicSongSelection = SongSelection,
                SelectMusicLaunchPrompt = StageLaunchPrompt,
                SelectMusicReloadEvent = ContentReloadEvent,
                SelectMusicSearchResult = SongSearchResult,
                SelectMusicSyncOwner = SyncOwner,
                SelectMusicSyncEvent = SyncEvent,
                SelectMusicPadView = PadView,
                SelectMusicPadDeviceId = PadDeviceId,
                SelectMusicPadHostAction = HostPadAction,
                SelectMusicPadIntent = PadConfigIntent,
                SelectMusicAppliedPadConfig = AppliedPadConfig,
            > + 'static,
        T::SelectMusicState: Send + 'static,
        T::SelectMusicVisualPolicy: Copy + Send + 'static,
    {
        Self {
            inner: Box::new(MountedSelectMusic::<T> {
                state: T::init_select_music_placeholder(),
                policy,
                cached_policy: policy(config),
                adapt_runtime,
            }),
        }
    }

    pub fn mount<T>(
        init_view: T::SelectMusicInit,
        config: &Config,
        policy: fn(&Config) -> T::SelectMusicVisualPolicy,
        adapt_runtime: fn(SelectMusicRuntimeHost) -> T::SelectMusicRuntime,
    ) -> Self
    where
        T: ThemeSelectMusic<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectMusicInput = InputEvent,
                SelectMusicRawKey = RawKeyboardEvent,
                SelectMusicRawPad = PadEvent,
                SelectMusicAssets = dyn AssetView,
                SelectMusicStyle = PlayStyle,
                SelectMusicSide = PlayerSide,
                SelectMusicWheelMode = SelectMusicWheelScoreMode,
                SelectMusicScoreType = SelectMusicWheelScoreType,
                SelectMusicProfilePicker = ProfilePickerView,
                SelectMusicSongSelection = SongSelection,
                SelectMusicLaunchPrompt = StageLaunchPrompt,
                SelectMusicReloadEvent = ContentReloadEvent,
                SelectMusicSearchResult = SongSearchResult,
                SelectMusicSyncOwner = SyncOwner,
                SelectMusicSyncEvent = SyncEvent,
                SelectMusicPadView = PadView,
                SelectMusicPadDeviceId = PadDeviceId,
                SelectMusicPadHostAction = HostPadAction,
                SelectMusicPadIntent = PadConfigIntent,
                SelectMusicAppliedPadConfig = AppliedPadConfig,
            > + 'static,
        T::SelectMusicState: Send + 'static,
        T::SelectMusicVisualPolicy: Copy + Send + 'static,
    {
        Self {
            inner: Box::new(MountedSelectMusic::<T> {
                state: T::init_select_music(init_view),
                policy,
                cached_policy: policy(config),
                adapt_runtime,
            }),
        }
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn downcast_ref<S: 'static>(&self) -> &S {
        self.inner
            .as_any()
            .downcast_ref::<S>()
            .expect("mounted Select Music state type mismatch")
    }

    #[cfg(test)]
    pub(crate) fn downcast_mut<S: 'static>(&mut self) -> &mut S {
        self.inner
            .as_any_mut()
            .downcast_mut::<S>()
            .expect("mounted Select Music state type mismatch")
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

    pub(crate) fn step_slots(&self) -> [(usize, usize); 2] {
        self.inner.step_slots()
    }

    pub(crate) fn set_step_slot(
        &mut self,
        slot: usize,
        steps_index: usize,
        preferred_difficulty: usize,
    ) {
        self.inner
            .set_step_slot(slot, steps_index, preferred_difficulty);
    }

    pub(crate) fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool) {
        self.inner.set_banner_key(loaded, had_path);
    }

    pub(crate) fn set_cdtitle_key(&mut self, key: Option<Arc<str>>) {
        self.inner.set_cdtitle_key(key);
    }

    pub(crate) fn banner_path(&self) -> Option<PathBuf> {
        self.inner.banner_path()
    }

    pub(crate) fn video_banner_path(&self) -> Option<&Path> {
        self.inner.video_banner_path()
    }

    pub(crate) fn adopt_song_search_generation(&mut self, previous: &Self) {
        self.inner
            .set_song_search_generation(previous.inner.song_search_generation());
    }

    pub(crate) fn selection_anim_beat(&self) -> f32 {
        self.inner.selection_anim_beat()
    }

    pub(crate) fn elapsed_times(&self) -> (f32, f32) {
        self.inner.elapsed_times()
    }

    pub(crate) fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32) {
        self.inner.sync_elapsed(session_elapsed, gameplay_elapsed);
    }

    pub(crate) fn sync_premium_free_countdown(&mut self, seconds_left: Option<u32>) {
        self.inner.sync_premium_free_countdown(seconds_left);
    }

    pub(crate) fn has_selectable_songs(&self) -> bool {
        self.inner.has_selectable_songs()
    }

    pub(crate) fn allows_late_join(&self) -> bool {
        self.inner.allows_late_join()
    }

    pub(crate) fn focused_song(&self) -> Option<&Arc<SongData>> {
        self.inner.focused_song()
    }

    pub(crate) fn highlighted_song(&self) -> Option<Arc<SongData>> {
        self.inner.highlighted_song()
    }

    pub(crate) fn selected_song_choice(&self) -> Option<SongSelection> {
        self.inner.selected_song_choice()
    }

    pub(crate) fn downloads_overlay_visible(&self) -> bool {
        self.inner.downloads_overlay_visible()
    }

    pub(crate) fn srpg_shop_overlay_visible(&self) -> bool {
        self.inner.srpg_shop_overlay_visible()
    }

    pub(crate) fn local_profile_ids(&self) -> &[Option<Arc<str>>; 2] {
        self.inner.local_profile_ids()
    }

    pub(crate) fn pad_profile_menu_visible(&self) -> bool {
        self.inner.pad_profile_menu_visible()
    }

    pub(crate) fn pad_profile_rows(&self, pad: usize) -> &[SelectMusicPadProfileView] {
        self.inner.pad_profile_rows(pad)
    }

    pub(crate) fn smx_pads(&self) -> &[SmxAssignmentPadView; 2] {
        self.inner.smx_pads()
    }

    pub(crate) fn test_input_overlay_visible(&self) -> bool {
        self.inner.test_input_overlay_visible()
    }

    pub(crate) fn music_wheel_runtime_token(&self) -> SelectMusicWheelToken {
        self.inner.music_wheel_runtime_token()
    }

    pub(crate) fn scorebox_runtime_request(&self) -> SelectMusicScoreboxRequest<'_> {
        self.inner.scorebox_runtime_request()
    }

    pub(crate) fn leaderboard_runtime_request(&self) -> Option<SelectMusicLeaderboardRequest<'_>> {
        self.inner.leaderboard_runtime_request()
    }

    pub(crate) fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_> {
        self.inner.music_wheel_runtime_request()
    }

    pub(crate) fn sync_runtime_view(&mut self, host: SelectMusicRuntimeHost) {
        self.inner.sync_runtime_view(host);
    }

    pub(crate) fn sync_profile_picker(&mut self, view: ProfilePickerView) {
        self.inner.sync_profile_picker(view);
    }

    pub(crate) fn set_density_graph(
        &mut self,
        slot: DensityGraphSlot,
        chart_opt: Option<DensityGraphView>,
    ) {
        self.inner.set_density_graph(slot, chart_opt);
    }

    pub(crate) fn set_heart_rate_view(&mut self, view: HeartRateView) {
        self.inner.set_heart_rate_view(view);
    }

    pub(crate) fn set_snek_sensor_state(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        self.inner
            .set_snek_sensor_state(connected, read_error, sensors, revision);
    }

    pub(crate) fn apply_profile_preferences(&mut self, preferred_difficulties: [Option<usize>; 2]) {
        self.inner.apply_profile_preferences(preferred_difficulties);
    }

    pub(crate) fn apply_player_join(
        &mut self,
        session: SelectMusicSessionRuntime,
        join_side: PlayerSide,
        preferred_difficulties: [usize; 2],
    ) {
        self.inner
            .apply_player_join(session, join_side, preferred_difficulties);
    }

    pub(crate) fn open_late_join_profile_overlay(
        &mut self,
        joining_side: PlayerSide,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner
            .open_late_join_profile_overlay(joining_side, effects);
    }

    pub(crate) fn sync_reload_events(
        &mut self,
        events: impl IntoIterator<Item = ContentReloadEvent>,
    ) {
        self.inner.sync_reload_events(events.into_iter().collect());
    }

    pub(crate) fn refresh_from_song_packs(&mut self, song_packs: Vec<SongPack>) {
        self.inner.refresh_from_song_packs(song_packs);
    }

    pub(crate) fn finish_song_deletion(&mut self, result: Result<Vec<SongPack>, String>) {
        self.inner.finish_song_deletion(result);
    }

    pub(crate) fn apply_song_search_result(&mut self, result: SongSearchResult) {
        self.inner.apply_song_search_result(result);
    }

    pub(crate) fn apply_sync_analysis_events(
        &mut self,
        owner: SyncOwner,
        events: &mut Vec<SyncEvent>,
    ) {
        self.inner.apply_sync_analysis_events(owner, events);
    }

    pub(crate) fn sync_machine_replays(&mut self, entries: Vec<MachineReplayEntry>) {
        self.inner.sync_machine_replays(entries);
    }

    pub(crate) fn trigger_immediate_refresh(&mut self) {
        self.inner.trigger_immediate_refresh();
    }

    pub(crate) fn release_chance_lock(&mut self) {
        self.inner.release_chance_lock();
    }

    pub(crate) fn reset_preview_after_gameplay(&mut self, history: SelectMusicHistoryView) {
        self.inner.reset_preview_after_gameplay(history);
    }

    pub(crate) fn prime_displayed_chart_data(&mut self) {
        self.inner.prime_displayed_chart_data();
    }

    pub(crate) fn sync_song_launch_prompt(&mut self, prompt: StageLaunchPrompt) {
        self.inner.sync_song_launch_prompt(prompt);
    }

    pub(crate) fn stop_song_launch_preview(&mut self, effects: &mut Vec<AppEffect>) {
        self.inner.stop_song_launch_preview(effects);
    }

    pub(crate) fn arena_joined_sides(&self) -> [bool; 2] {
        self.inner.arena_joined_sides()
    }

    pub(crate) fn hard_tech_arena_selection(
        &self,
        cmod: [bool; 2],
    ) -> Option<(bool, [Option<u32>; 2])> {
        self.inner.hard_tech_arena_selection(cmod)
    }

    pub(crate) fn set_hard_tech_arena_enabled(&mut self, enabled: bool) {
        self.inner.set_hard_tech_arena_enabled(enabled);
    }

    pub(crate) fn take_hard_tech_arena_requested(&mut self) -> bool {
        self.inner.take_hard_tech_arena_requested()
    }

    pub(crate) fn pad_config_visible(&self) -> bool {
        self.inner.pad_config_visible()
    }

    pub(crate) fn set_pad_config_fsr_enabled(&mut self, enabled: bool) {
        self.inner.set_pad_config_fsr_enabled(enabled);
    }

    pub(crate) fn take_pad_config_pads(&mut self) -> Vec<PadView> {
        self.inner.take_pad_config_pads()
    }

    pub(crate) fn set_pad_config_pads(&mut self, pads: Vec<PadView>) {
        self.inner.set_pad_config_pads(pads);
    }

    pub(crate) fn take_pad_config_commands(&mut self) -> Vec<PadCommand<PadDeviceId, HostPadAction>> {
        self.inner.take_pad_config_commands()
    }

    pub(crate) fn pad_config_selected_device(&self) -> Option<PadDeviceId> {
        self.inner.pad_config_selected_device()
    }

    pub(crate) fn set_pad_config_managed_active(&mut self, active: bool) {
        self.inner.set_pad_config_managed_active(active);
    }

    pub(crate) fn set_pad_config_save_available(&mut self, available: bool) {
        self.inner.set_pad_config_save_available(available);
    }

    pub(crate) fn set_pad_config_profiles(&mut self, profiles: Vec<PadProfileEntry>) {
        self.inner.set_pad_config_profiles(profiles);
    }

    pub(crate) fn take_pad_config_intents(&mut self) -> Vec<PadConfigIntent> {
        self.inner.take_pad_config_intents()
    }

    pub(crate) fn smx_applied(&self) -> &[Option<AppliedPadConfig>; 2] {
        self.inner.smx_applied()
    }

    pub(crate) fn set_smx_applied(&mut self, applied: [Option<AppliedPadConfig>; 2]) {
        self.inner.set_smx_applied(applied);
    }

    pub(crate) fn push_smx_pad_profile_event(&mut self, event: SmxPadProfileEvent) {
        self.inner.push_smx_pad_profile_event(event);
    }

    pub(crate) fn update(
        &mut self,
        delta_time: f32,
        smx: &SmxAssignmentView,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.update(delta_time, smx, effects);
    }

    pub(crate) fn handle_input(
        &mut self,
        event: &InputEvent,
        fine: bool,
        effects: &mut Vec<AppEffect>,
    ) {
        self.inner.handle_input(event, fine, effects);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        self.inner.handle_raw_key(
            key,
            text,
            ctrl_held,
            shift_held,
            alt_held,
            logo_held,
            effects,
        )
    }

    pub(crate) fn handle_player_options_mute_hotkey(
        &mut self,
        key: &RawKeyboardEvent,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        self.inner.handle_player_options_mute_hotkey(key, effects)
    }

    pub(crate) fn handle_raw_pad(&mut self, event: &PadEvent) {
        self.inner.handle_raw_pad(event);
    }

    pub(crate) fn select_music_view<'a>(
        &'a self,
        stage_number: usize,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectMusicView<'a> {
        self.inner.select_music_view(stage_number, loaded_banner)
    }

    pub(crate) fn push_overlays(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        show_launch_prompt: bool,
        profile_picker_renderer: Option<fn(&mut Vec<Actor>, ProfilePickerScreenView<'_>, bool)>,
    ) {
        self.inner
            .push_overlays(actors, assets, show_launch_prompt, profile_picker_renderer);
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        stage_number: usize,
    ) {
        self.inner.push_actors(actors, assets, stage_number);
    }
}

trait SelectMusicRuntimeTrait {
    #[cfg(all(test, feature = "reference-tests"))]
    fn as_any(&self) -> &dyn Any;
    #[cfg(test)]
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn step_slots(&self) -> [(usize, usize); 2];
    fn set_step_slot(&mut self, slot: usize, steps_index: usize, preferred_difficulty: usize);
    fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool);
    fn set_cdtitle_key(&mut self, key: Option<Arc<str>>);
    fn banner_path(&self) -> Option<PathBuf>;
    fn video_banner_path(&self) -> Option<&Path>;
    fn song_search_generation(&self) -> u64;
    fn set_song_search_generation(&mut self, generation: u64);
    fn selection_anim_beat(&self) -> f32;
    fn elapsed_times(&self) -> (f32, f32);
    fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32);
    fn sync_premium_free_countdown(&mut self, seconds_left: Option<u32>);
    fn has_selectable_songs(&self) -> bool;
    fn allows_late_join(&self) -> bool;
    fn focused_song(&self) -> Option<&Arc<SongData>>;
    fn highlighted_song(&self) -> Option<Arc<SongData>>;
    fn selected_song_choice(&self) -> Option<SongSelection>;
    fn downloads_overlay_visible(&self) -> bool;
    fn srpg_shop_overlay_visible(&self) -> bool;
    fn local_profile_ids(&self) -> &[Option<Arc<str>>; 2];
    fn pad_profile_menu_visible(&self) -> bool;
    fn pad_profile_rows(&self, pad: usize) -> &[SelectMusicPadProfileView];
    fn smx_pads(&self) -> &[SmxAssignmentPadView; 2];
    fn test_input_overlay_visible(&self) -> bool;
    fn music_wheel_runtime_token(&self) -> SelectMusicWheelToken;
    fn scorebox_runtime_request(&self) -> SelectMusicScoreboxRequest<'_>;
    fn leaderboard_runtime_request(&self) -> Option<SelectMusicLeaderboardRequest<'_>>;
    fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_>;
    fn sync_runtime_view(&mut self, host: SelectMusicRuntimeHost);
    fn sync_profile_picker(&mut self, view: ProfilePickerView);
    fn set_density_graph(&mut self, slot: DensityGraphSlot, chart_opt: Option<DensityGraphView>);
    fn set_heart_rate_view(&mut self, view: HeartRateView);
    fn set_snek_sensor_state(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    );
    fn apply_profile_preferences(&mut self, preferred_difficulties: [Option<usize>; 2]);
    fn apply_player_join(
        &mut self,
        session: SelectMusicSessionRuntime,
        join_side: PlayerSide,
        preferred_difficulties: [usize; 2],
    );
    fn open_late_join_profile_overlay(
        &mut self,
        joining_side: PlayerSide,
        effects: &mut Vec<AppEffect>,
    );
    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>);
    fn refresh_from_song_packs(&mut self, song_packs: Vec<SongPack>);
    fn finish_song_deletion(&mut self, result: Result<Vec<SongPack>, String>);
    fn apply_song_search_result(&mut self, result: SongSearchResult);
    fn apply_sync_analysis_events(&mut self, owner: SyncOwner, events: &mut Vec<SyncEvent>);
    fn sync_machine_replays(&mut self, entries: Vec<MachineReplayEntry>);
    fn trigger_immediate_refresh(&mut self);
    fn release_chance_lock(&mut self);
    fn reset_preview_after_gameplay(&mut self, history: SelectMusicHistoryView);
    fn prime_displayed_chart_data(&mut self);
    fn sync_song_launch_prompt(&mut self, prompt: StageLaunchPrompt);
    fn stop_song_launch_preview(&mut self, effects: &mut Vec<AppEffect>);
    fn arena_joined_sides(&self) -> [bool; 2];
    fn hard_tech_arena_selection(&self, cmod: [bool; 2]) -> Option<(bool, [Option<u32>; 2])>;
    fn set_hard_tech_arena_enabled(&mut self, enabled: bool);
    fn take_hard_tech_arena_requested(&mut self) -> bool;
    fn pad_config_visible(&self) -> bool;
    fn set_pad_config_fsr_enabled(&mut self, enabled: bool);
    fn take_pad_config_pads(&mut self) -> Vec<PadView>;
    fn set_pad_config_pads(&mut self, pads: Vec<PadView>);
    fn take_pad_config_commands(&mut self) -> Vec<PadCommand<PadDeviceId, HostPadAction>>;
    fn pad_config_selected_device(&self) -> Option<PadDeviceId>;
    fn set_pad_config_managed_active(&mut self, active: bool);
    fn set_pad_config_save_available(&mut self, available: bool);
    fn set_pad_config_profiles(&mut self, profiles: Vec<PadProfileEntry>);
    fn take_pad_config_intents(&mut self) -> Vec<PadConfigIntent>;
    fn smx_applied(&self) -> &[Option<AppliedPadConfig>; 2];
    fn set_smx_applied(&mut self, applied: [Option<AppliedPadConfig>; 2]);
    fn push_smx_pad_profile_event(&mut self, event: SmxPadProfileEvent);
    fn update(&mut self, delta_time: f32, smx: &SmxAssignmentView, effects: &mut Vec<AppEffect>);
    fn handle_input(&mut self, event: &InputEvent, fine: bool, effects: &mut Vec<AppEffect>);
    #[allow(clippy::too_many_arguments)]
    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool;
    fn handle_player_options_mute_hotkey(
        &mut self,
        key: &RawKeyboardEvent,
        effects: &mut Vec<AppEffect>,
    ) -> bool;
    fn handle_raw_pad(&mut self, event: &PadEvent);
    fn select_music_view<'a>(
        &'a self,
        stage_number: usize,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectMusicView<'a>;
    fn push_overlays(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        show_launch_prompt: bool,
        profile_picker_renderer: Option<fn(&mut Vec<Actor>, ProfilePickerScreenView<'_>, bool)>,
    );
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        stage_number: usize,
    );
}

struct MountedSelectMusic<T: ThemeSelectMusic> {
    state: T::SelectMusicState,
    policy: fn(&Config) -> T::SelectMusicVisualPolicy,
    cached_policy: T::SelectMusicVisualPolicy,
    adapt_runtime: fn(SelectMusicRuntimeHost) -> T::SelectMusicRuntime,
}

impl<T> SelectMusicRuntimeTrait for MountedSelectMusic<T>
where
    T: ThemeSelectMusic<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectMusicInput = InputEvent,
            SelectMusicRawKey = RawKeyboardEvent,
            SelectMusicRawPad = PadEvent,
            SelectMusicAssets = dyn AssetView,
            SelectMusicStyle = PlayStyle,
            SelectMusicSide = PlayerSide,
            SelectMusicWheelMode = SelectMusicWheelScoreMode,
            SelectMusicScoreType = SelectMusicWheelScoreType,
            SelectMusicProfilePicker = ProfilePickerView,
            SelectMusicSongSelection = SongSelection,
            SelectMusicLaunchPrompt = StageLaunchPrompt,
            SelectMusicReloadEvent = ContentReloadEvent,
            SelectMusicSearchResult = SongSearchResult,
            SelectMusicSyncOwner = SyncOwner,
            SelectMusicSyncEvent = SyncEvent,
            SelectMusicPadView = PadView,
            SelectMusicPadDeviceId = PadDeviceId,
            SelectMusicPadHostAction = HostPadAction,
            SelectMusicPadIntent = PadConfigIntent,
            SelectMusicAppliedPadConfig = AppliedPadConfig,
        >,
    T::SelectMusicState: 'static,
    T::SelectMusicVisualPolicy: Copy,
{
    #[cfg(all(test, feature = "reference-tests"))]
    fn as_any(&self) -> &dyn Any {
        &self.state
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> &mut dyn Any {
        &mut self.state
    }

    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::select_music_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_select_music_color_index(&mut self.state, color_index);
    }

    fn step_slots(&self) -> [(usize, usize); 2] {
        T::select_music_step_slots(&self.state)
    }

    fn set_step_slot(&mut self, slot: usize, steps_index: usize, preferred_difficulty: usize) {
        T::set_select_music_step_slot(&mut self.state, slot, steps_index, preferred_difficulty);
    }

    fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool) {
        T::set_select_music_banner_key(&mut self.state, loaded, had_path);
    }

    fn set_cdtitle_key(&mut self, key: Option<Arc<str>>) {
        T::set_select_music_cdtitle_key(&mut self.state, key);
    }

    fn banner_path(&self) -> Option<PathBuf> {
        T::select_music_banner_path(&self.state)
    }

    fn video_banner_path(&self) -> Option<&Path> {
        T::select_music_video_banner_path(&self.state)
    }

    fn song_search_generation(&self) -> u64 {
        T::select_music_song_search_generation(&self.state)
    }

    fn set_song_search_generation(&mut self, generation: u64) {
        T::set_select_music_song_search_generation(&mut self.state, generation);
    }

    fn selection_anim_beat(&self) -> f32 {
        T::select_music_selection_anim_beat(&self.state)
    }

    fn elapsed_times(&self) -> (f32, f32) {
        T::select_music_elapsed_times(&self.state)
    }

    fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32) {
        T::sync_select_music_elapsed(&mut self.state, session_elapsed, gameplay_elapsed);
    }

    fn sync_premium_free_countdown(&mut self, seconds_left: Option<u32>) {
        T::sync_select_music_premium_free_countdown(&mut self.state, seconds_left);
    }

    fn has_selectable_songs(&self) -> bool {
        T::select_music_has_selectable_songs(&self.state)
    }

    fn allows_late_join(&self) -> bool {
        T::select_music_allows_late_join(&self.state)
    }

    fn focused_song(&self) -> Option<&Arc<SongData>> {
        T::select_music_focused_song(&self.state)
    }

    fn highlighted_song(&self) -> Option<Arc<SongData>> {
        T::select_music_highlighted_song(&self.state)
    }

    fn selected_song_choice(&self) -> Option<SongSelection> {
        T::select_music_selected_song_choice(&self.state)
    }

    fn downloads_overlay_visible(&self) -> bool {
        T::select_music_downloads_overlay_visible(&self.state)
    }

    fn srpg_shop_overlay_visible(&self) -> bool {
        T::select_music_srpg_shop_overlay_visible(&self.state)
    }

    fn local_profile_ids(&self) -> &[Option<Arc<str>>; 2] {
        T::select_music_local_profile_ids(&self.state)
    }

    fn pad_profile_menu_visible(&self) -> bool {
        T::select_music_pad_profile_menu_visible(&self.state)
    }

    fn pad_profile_rows(&self, pad: usize) -> &[SelectMusicPadProfileView] {
        T::select_music_pad_profile_rows(&self.state, pad)
    }

    fn smx_pads(&self) -> &[SmxAssignmentPadView; 2] {
        T::select_music_smx_pads(&self.state)
    }

    fn test_input_overlay_visible(&self) -> bool {
        T::select_music_test_input_overlay_visible(&self.state)
    }

    fn music_wheel_runtime_token(&self) -> SelectMusicWheelToken {
        T::select_music_wheel_token(&self.state)
    }

    fn scorebox_runtime_request(&self) -> SelectMusicScoreboxRequest<'_> {
        T::select_music_scorebox_request(&self.state)
    }

    fn leaderboard_runtime_request(&self) -> Option<SelectMusicLeaderboardRequest<'_>> {
        T::select_music_leaderboard_request(&self.state)
    }

    fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_> {
        T::select_music_wheel_request(&self.state)
    }

    fn sync_runtime_view(&mut self, host: SelectMusicRuntimeHost) {
        let view = (self.adapt_runtime)(host);
        T::sync_select_music_runtime(&mut self.state, view);
    }

    fn sync_profile_picker(&mut self, view: ProfilePickerView) {
        T::sync_select_music_profile_picker(&mut self.state, view);
    }

    fn set_density_graph(&mut self, slot: DensityGraphSlot, chart_opt: Option<DensityGraphView>) {
        T::set_select_music_density_graph(&mut self.state, slot, chart_opt);
    }

    fn set_heart_rate_view(&mut self, view: HeartRateView) {
        T::set_select_music_heart_rate(&mut self.state, view);
    }

    fn set_snek_sensor_state(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        T::set_select_music_snek_sensors(&mut self.state, connected, read_error, sensors, revision);
    }

    fn apply_profile_preferences(&mut self, preferred_difficulties: [Option<usize>; 2]) {
        T::apply_select_music_profile_preferences(&mut self.state, preferred_difficulties);
    }

    fn apply_player_join(
        &mut self,
        session: SelectMusicSessionRuntime,
        join_side: PlayerSide,
        preferred_difficulties: [usize; 2],
    ) {
        T::apply_select_music_player_join(
            &mut self.state,
            session,
            join_side,
            preferred_difficulties,
        );
    }

    fn open_late_join_profile_overlay(
        &mut self,
        joining_side: PlayerSide,
        effects: &mut Vec<AppEffect>,
    ) {
        T::open_select_music_late_join_profile_overlay(&mut self.state, joining_side, effects);
    }

    fn sync_reload_events(&mut self, events: Vec<ContentReloadEvent>) {
        T::sync_select_music_reload_events(&mut self.state, events);
    }

    fn refresh_from_song_packs(&mut self, song_packs: Vec<SongPack>) {
        T::refresh_select_music_from_song_packs(&mut self.state, song_packs);
    }

    fn finish_song_deletion(&mut self, result: Result<Vec<SongPack>, String>) {
        T::finish_select_music_song_deletion(&mut self.state, result);
    }

    fn apply_song_search_result(&mut self, result: SongSearchResult) {
        T::apply_select_music_song_search_result(&mut self.state, result);
    }

    fn apply_sync_analysis_events(&mut self, owner: SyncOwner, events: &mut Vec<SyncEvent>) {
        T::apply_select_music_sync_analysis_events(&mut self.state, owner, events);
    }

    fn sync_machine_replays(&mut self, entries: Vec<MachineReplayEntry>) {
        T::sync_select_music_machine_replays(&mut self.state, entries);
    }

    fn trigger_immediate_refresh(&mut self) {
        T::trigger_select_music_immediate_refresh(&mut self.state);
    }

    fn release_chance_lock(&mut self) {
        T::release_select_music_chance_lock(&mut self.state);
    }

    fn reset_preview_after_gameplay(&mut self, history: SelectMusicHistoryView) {
        T::reset_select_music_preview_after_gameplay(&mut self.state, history);
    }

    fn prime_displayed_chart_data(&mut self) {
        T::prime_select_music_displayed_chart_data(&mut self.state);
    }

    fn sync_song_launch_prompt(&mut self, prompt: StageLaunchPrompt) {
        T::sync_select_music_launch_prompt(&mut self.state, prompt);
    }

    fn stop_song_launch_preview(&mut self, effects: &mut Vec<AppEffect>) {
        T::stop_select_music_launch_preview(&mut self.state, effects);
    }

    fn arena_joined_sides(&self) -> [bool; 2] {
        T::select_music_arena_joined_sides(&self.state)
    }

    fn hard_tech_arena_selection(&self, cmod: [bool; 2]) -> Option<(bool, [Option<u32>; 2])> {
        T::select_music_hard_tech_arena_selection(&self.state, cmod)
    }

    fn set_hard_tech_arena_enabled(&mut self, enabled: bool) {
        T::set_select_music_hard_tech_arena_enabled(&mut self.state, enabled);
    }

    fn take_hard_tech_arena_requested(&mut self) -> bool {
        T::take_select_music_hard_tech_arena_requested(&mut self.state)
    }

    fn pad_config_visible(&self) -> bool {
        T::select_music_pad_config_visible(&self.state)
    }

    fn set_pad_config_fsr_enabled(&mut self, enabled: bool) {
        T::set_select_music_pad_config_fsr_enabled(&mut self.state, enabled);
    }

    fn take_pad_config_pads(&mut self) -> Vec<PadView> {
        T::take_select_music_pad_config_pads(&mut self.state)
    }

    fn set_pad_config_pads(&mut self, pads: Vec<PadView>) {
        T::set_select_music_pad_config_pads(&mut self.state, pads);
    }

    fn take_pad_config_commands(&mut self) -> Vec<PadCommand<PadDeviceId, HostPadAction>> {
        T::take_select_music_pad_config_commands(&mut self.state)
    }

    fn pad_config_selected_device(&self) -> Option<PadDeviceId> {
        T::select_music_pad_config_selected_device(&self.state)
    }

    fn set_pad_config_managed_active(&mut self, active: bool) {
        T::set_select_music_pad_config_managed_active(&mut self.state, active);
    }

    fn set_pad_config_save_available(&mut self, available: bool) {
        T::set_select_music_pad_config_save_available(&mut self.state, available);
    }

    fn set_pad_config_profiles(&mut self, profiles: Vec<PadProfileEntry>) {
        T::set_select_music_pad_config_profiles(&mut self.state, profiles);
    }

    fn take_pad_config_intents(&mut self) -> Vec<PadConfigIntent> {
        T::take_select_music_pad_config_intents(&mut self.state)
    }

    fn smx_applied(&self) -> &[Option<AppliedPadConfig>; 2] {
        T::select_music_smx_applied(&self.state)
    }

    fn set_smx_applied(&mut self, applied: [Option<AppliedPadConfig>; 2]) {
        T::set_select_music_smx_applied(&mut self.state, applied);
    }

    fn push_smx_pad_profile_event(&mut self, event: SmxPadProfileEvent) {
        T::push_select_music_smx_pad_profile_event(&mut self.state, event);
    }

    fn update(&mut self, delta_time: f32, smx: &SmxAssignmentView, effects: &mut Vec<AppEffect>) {
        T::update_select_music(&mut self.state, delta_time, smx, effects);
    }

    fn handle_input(&mut self, event: &InputEvent, fine: bool, effects: &mut Vec<AppEffect>) {
        T::handle_select_music_input(&mut self.state, event, fine, effects);
    }

    fn handle_raw_key(
        &mut self,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        T::handle_select_music_raw_key(
            &mut self.state,
            key,
            text,
            ctrl_held,
            shift_held,
            alt_held,
            logo_held,
            effects,
        )
    }

    fn handle_player_options_mute_hotkey(
        &mut self,
        key: &RawKeyboardEvent,
        effects: &mut Vec<AppEffect>,
    ) -> bool {
        T::handle_select_music_player_options_mute_hotkey(&mut self.state, key, effects)
    }

    fn handle_raw_pad(&mut self, event: &PadEvent) {
        T::handle_select_music_raw_pad(&mut self.state, event);
    }

    fn select_music_view<'a>(
        &'a self,
        stage_number: usize,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectMusicView<'a> {
        T::select_music_view(&self.state, stage_number, loaded_banner)
    }

    fn push_overlays(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        show_launch_prompt: bool,
        profile_picker_renderer: Option<fn(&mut Vec<Actor>, ProfilePickerScreenView<'_>, bool)>,
    ) {
        T::push_select_music_overlays(
            actors,
            &self.state,
            assets,
            self.cached_policy,
            show_launch_prompt,
            profile_picker_renderer,
        );
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        assets: &(dyn AssetView + 'static),
        stage_number: usize,
    ) {
        T::push_select_music_actors(actors, &self.state, assets, stage_number, self.cached_policy);
    }
}
