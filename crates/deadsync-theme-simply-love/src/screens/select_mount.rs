//! Mount adapters implementing the Select Course and Select Music theme contracts.

use crate::SimplyLoveTheme;
use crate::screens::{pad_config, select_course, select_music};
use crate::views::{
    MusicWheelRuntimeRequest, ProfilePickerView, SelectCourseContextView,
    SelectCoursePresentationInitView, SelectCourseRuntimeView, SelectMusicInitView,
    SelectMusicRuntimeView, SelectMusicSessionView, SimplyLoveVisualPolicyView,
};
use deadlib_assets::AssetView;
use deadlib_platform::input::{PadEvent, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_assets::progress::ContentReloadEvent;
use deadsync_chart::{SongData, SongPack};
use deadsync_config::theme::{SelectMusicWheelScoreMode, SelectMusicWheelScoreType};
use deadsync_gameplay::music_wheel::MusicWheelEntry;
use deadsync_gameplay::song_launch::SongSelection;
use deadsync_gameplay::stage_launch::StageLaunchPrompt;
use deadsync_input::InputEvent;
use deadsync_input::fsr::{HostPadAction, PadDeviceId, PadView};
use deadsync_profile::pad_config_sync::{AppliedPadConfig, PadConfigIntent};
use deadsync_profile::{PlayStyle, PlayerSide};
use deadsync_score::MachineReplayEntry;
use deadsync_simfile::course_selection::{PreparedCourseCatalog, PreparedCourseStart};
use deadsync_theme::ThemeEffect;
use deadsync_theme::profile_picker::ProfilePickerScreenView;
use deadsync_theme::select_music::{
    DensityGraphSlot, MusicWheelRuntimeToken, SelectCourseRuntimeToken, SelectCourseScoreRequest,
    SelectCourseView, SelectMusicHistoryView, SelectMusicLeaderboardRequest,
    SelectMusicPadProfileView, SelectMusicScoreboxRequest, SelectMusicView, SmxPadProfileEvent,
    ThemeSelectCourse, ThemeSelectMusic,
};
use deadsync_theme::service_screens::PadCommand;
use deadsync_theme::views::{
    DensityGraphView, HeartRateView, PadProfileEntry, SmxAssignmentPadView, SmxAssignmentView,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn wheel_entry_banner_path(entry: Option<&MusicWheelEntry>) -> Option<PathBuf> {
    match entry {
        Some(MusicWheelEntry::Song(song)) => song.banner_path.clone(),
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => {
            banner_path.as_deref().map(Path::to_path_buf)
        }
        _ => None,
    }
}

impl ThemeSelectCourse for SimplyLoveTheme {
    type SelectCourseState = select_course::State;
    type SelectCourseVisualPolicy = SimplyLoveVisualPolicyView;
    type SelectCourseInput = InputEvent;
    type SelectCourseAssets = dyn AssetView;
    type SelectCourseStyle = PlayStyle;
    type SelectCourseSide = PlayerSide;
    type SelectCourseWheelMode = SelectMusicWheelScoreMode;
    type SelectCourseScoreType = SelectMusicWheelScoreType;
    type SelectCourseCatalog = PreparedCourseCatalog;
    type SelectCourseStart = PreparedCourseStart;
    type SelectCourseLaunchPrompt = StageLaunchPrompt;

    fn course_stepchart_label(difficulty_name: &str, meter: Option<u32>) -> String {
        select_course::course_stepchart_label(difficulty_name, meter)
    }

    fn init_select_course_prepared(
        catalog: PreparedCourseCatalog,
        init_view: SelectCoursePresentationInitView,
    ) -> Self::SelectCourseState {
        select_course::init_prepared(catalog, init_view)
    }

    fn select_course_color_index(state: &Self::SelectCourseState) -> i32 {
        state.active_color_index
    }

    fn set_select_course_color_index(state: &mut Self::SelectCourseState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn set_select_course_banner_key(state: &mut Self::SelectCourseState, key: Arc<str>) {
        state.current_banner_key = key;
    }

    fn select_course_has_selected(state: &Self::SelectCourseState) -> bool {
        select_course::has_selected_course(state)
    }

    fn select_course_start(state: &Self::SelectCourseState) -> Option<PreparedCourseStart> {
        select_course::selected_course_choice(state)
            .and_then(|choice| select_course::course_catalog(state).start(choice))
    }

    fn select_course_allows_late_join(state: &Self::SelectCourseState) -> bool {
        select_course::allows_late_join(state)
    }

    fn select_course_banner_path(state: &Self::SelectCourseState) -> Option<PathBuf> {
        wheel_entry_banner_path(state.entries.get(state.selected_index))
    }

    fn select_course_video_banner_path(state: &Self::SelectCourseState) -> Option<&Path> {
        if !state.banner_high_quality_requested {
            return None;
        }
        match state.entries.get(state.selected_index) {
            Some(MusicWheelEntry::Song(song)) => song.banner_path.as_deref(),
            Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.as_deref(),
            _ => None,
        }
    }

    fn select_course_runtime_token(state: &Self::SelectCourseState) -> SelectCourseRuntimeToken {
        select_course::runtime_token(state)
    }

    fn select_course_wheel_request(
        state: &Self::SelectCourseState,
    ) -> MusicWheelRuntimeRequest<'_> {
        select_course::music_wheel_runtime_request(state)
    }

    fn select_course_score_request(state: &Self::SelectCourseState) -> SelectCourseScoreRequest<'_> {
        select_course::score_runtime_request(state)
    }

    fn sync_select_course_context(
        state: &mut Self::SelectCourseState,
        context: SelectCourseContextView,
    ) {
        select_course::sync_context(state, context);
    }

    fn sync_select_course_runtime(
        state: &mut Self::SelectCourseState,
        view: SelectCourseRuntimeView,
    ) {
        select_course::sync_runtime_view(state, view);
    }

    fn sync_select_course_session_elapsed(state: &mut Self::SelectCourseState, elapsed: f32) {
        select_course::sync_session_elapsed(state, elapsed);
    }

    fn sync_select_course_launch_prompt(
        state: &mut Self::SelectCourseState,
        prompt: StageLaunchPrompt,
    ) {
        select_course::sync_stage_launch_prompt(state, prompt);
    }

    fn trigger_select_course_immediate_refresh(state: &mut Self::SelectCourseState) {
        select_course::trigger_immediate_refresh(state);
    }

    fn restore_select_course_selection(
        state: &mut Self::SelectCourseState,
        course_path: &Path,
        difficulty_name: Option<&str>,
    ) {
        select_course::restore_selection_for_course(state, course_path, difficulty_name);
    }

    fn update_select_course(
        state: &mut Self::SelectCourseState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_course::update(state, delta_time, effects);
    }

    fn handle_select_course_input(
        state: &mut Self::SelectCourseState,
        event: &InputEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_course::handle_input(state, event, effects);
    }

    fn select_course_view<'a>(
        state: &'a Self::SelectCourseState,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectCourseView<'a> {
        select_course::select_course_view(state, loaded_banner)
    }

    fn push_select_course_exit_prompt(
        actors: &mut Vec<Actor>,
        state: &Self::SelectCourseState,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        select_course::push_exit_prompt(actors, state, visual_policy);
    }

    fn push_select_course_actors(
        actors: &mut Vec<Actor>,
        state: &Self::SelectCourseState,
        assets: &dyn AssetView,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        select_course::push_actors(actors, state, assets, visual_policy);
    }
}

impl ThemeSelectMusic for SimplyLoveTheme {
    type SelectMusicState = select_music::State;
    type SelectMusicVisualPolicy = SimplyLoveVisualPolicyView;
    type SelectMusicInput = InputEvent;
    type SelectMusicRawKey = RawKeyboardEvent;
    type SelectMusicRawPad = PadEvent;
    type SelectMusicAssets = dyn AssetView;
    type SelectMusicStyle = PlayStyle;
    type SelectMusicSide = PlayerSide;
    type SelectMusicWheelMode = SelectMusicWheelScoreMode;
    type SelectMusicScoreType = SelectMusicWheelScoreType;
    type SelectMusicInit = SelectMusicInitView;
    type SelectMusicRuntime = SelectMusicRuntimeView;
    type SelectMusicProfilePicker = ProfilePickerView;
    type SelectMusicSongSelection = SongSelection;
    type SelectMusicLaunchPrompt = StageLaunchPrompt;
    type SelectMusicReloadEvent = ContentReloadEvent;
    type SelectMusicSearchResult = crate::SimplyLoveSongSearchResult;
    type SelectMusicSyncOwner = crate::SimplyLoveSyncOwner;
    type SelectMusicSyncEvent = crate::SimplyLoveSyncEvent;
    type SelectMusicPadView = PadView;
    type SelectMusicPadDeviceId = PadDeviceId;
    type SelectMusicPadHostAction = HostPadAction;
    type SelectMusicPadIntent = PadConfigIntent;
    type SelectMusicAppliedPadConfig = AppliedPadConfig;

    fn resolve_wheel_banner(loaded: Option<Arc<str>>, had_path: bool, color_index: i32) -> Arc<str> {
        select_music::resolve_wheel_banner(loaded, had_path, color_index)
    }

    fn init_select_music_placeholder() -> Self::SelectMusicState {
        select_music::init_placeholder()
    }

    fn init_select_music(init_view: SelectMusicInitView) -> Self::SelectMusicState {
        select_music::init(init_view)
    }

    fn select_music_color_index(state: &Self::SelectMusicState) -> i32 {
        state.active_color_index
    }

    fn set_select_music_color_index(state: &mut Self::SelectMusicState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn select_music_step_slots(state: &Self::SelectMusicState) -> [(usize, usize); 2] {
        [
            (state.selected_steps_index, state.preferred_difficulty_index),
            (
                state.p2_selected_steps_index,
                state.p2_preferred_difficulty_index,
            ),
        ]
    }

    fn set_select_music_step_slot(
        state: &mut Self::SelectMusicState,
        slot: usize,
        steps_index: usize,
        preferred_difficulty: usize,
    ) {
        if slot == 0 {
            state.selected_steps_index = steps_index;
            state.preferred_difficulty_index = preferred_difficulty;
        } else {
            state.p2_selected_steps_index = steps_index;
            state.p2_preferred_difficulty_index = preferred_difficulty;
        }
    }

    fn set_select_music_banner_key(state: &mut Self::SelectMusicState, key: Arc<str>) {
        state.current_banner_key = key;
    }

    fn set_select_music_cdtitle_key(state: &mut Self::SelectMusicState, key: Option<Arc<str>>) {
        state.current_cdtitle_key = key;
    }

    fn select_music_banner_path(state: &Self::SelectMusicState) -> Option<PathBuf> {
        select_music::focused_song(state).map_or_else(
            || wheel_entry_banner_path(state.entries.get(state.selected_index)),
            |song| song.banner_path.clone(),
        )
    }

    fn select_music_video_banner_path(state: &Self::SelectMusicState) -> Option<&Path> {
        if !state.banner_high_quality_requested {
            return None;
        }
        match state.entries.get(state.selected_index) {
            Some(MusicWheelEntry::Song(song)) => song.banner_path.as_deref(),
            Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.as_deref(),
            Some(MusicWheelEntry::Random(_)) => {
                select_music::focused_song(state).and_then(|song| song.banner_path.as_deref())
            }
            None => None,
        }
    }

    fn select_music_song_search_generation(state: &Self::SelectMusicState) -> u64 {
        select_music::song_search_generation(state)
    }

    fn set_select_music_song_search_generation(
        state: &mut Self::SelectMusicState,
        generation: u64,
    ) {
        select_music::set_song_search_generation(state, generation);
    }

    fn select_music_selection_anim_beat(state: &Self::SelectMusicState) -> f32 {
        select_music::selection_anim_beat(state)
    }

    fn select_music_elapsed_times(state: &Self::SelectMusicState) -> (f32, f32) {
        select_music::elapsed_times(state)
    }

    fn sync_select_music_elapsed(
        state: &mut Self::SelectMusicState,
        session_elapsed: f32,
        gameplay_elapsed: f32,
    ) {
        select_music::sync_elapsed(state, session_elapsed, gameplay_elapsed);
    }

    fn sync_select_music_premium_free_countdown(
        state: &mut Self::SelectMusicState,
        seconds_left: Option<u32>,
    ) {
        select_music::sync_premium_free_countdown(state, seconds_left);
    }

    fn select_music_has_selectable_songs(state: &Self::SelectMusicState) -> bool {
        select_music::has_selectable_songs(state)
    }

    fn select_music_allows_late_join(state: &Self::SelectMusicState) -> bool {
        select_music::allows_late_join(state)
    }

    fn select_music_focused_song(state: &Self::SelectMusicState) -> Option<&Arc<SongData>> {
        select_music::focused_song(state)
    }

    fn select_music_highlighted_song(state: &Self::SelectMusicState) -> Option<Arc<SongData>> {
        select_music::highlighted_song(state)
    }

    fn select_music_selected_song_choice(state: &Self::SelectMusicState) -> Option<SongSelection> {
        select_music::selected_song_choice(state)
    }

    fn select_music_downloads_overlay_visible(state: &Self::SelectMusicState) -> bool {
        select_music::downloads_overlay_visible(state)
    }

    fn select_music_srpg_shop_overlay_visible(state: &Self::SelectMusicState) -> bool {
        select_music::srpg_shop_overlay_visible(state)
    }

    fn select_music_local_profile_ids(state: &Self::SelectMusicState) -> &[Option<Arc<str>>; 2] {
        select_music::local_profile_ids(state)
    }

    fn select_music_pad_profile_menu_visible(state: &Self::SelectMusicState) -> bool {
        select_music::pad_profile_menu_visible(state)
    }

    fn select_music_pad_profile_rows(
        state: &Self::SelectMusicState,
        pad: usize,
    ) -> &[SelectMusicPadProfileView] {
        select_music::pad_profile_rows(state, pad)
    }

    fn select_music_smx_pads(state: &Self::SelectMusicState) -> &[SmxAssignmentPadView; 2] {
        &state.smx_pads
    }

    fn select_music_test_input_overlay_visible(state: &Self::SelectMusicState) -> bool {
        state.test_input_overlay_visible
    }

    fn select_music_wheel_token(
        state: &Self::SelectMusicState,
    ) -> MusicWheelRuntimeToken<PlayStyle> {
        select_music::music_wheel_runtime_token(state)
    }

    fn select_music_scorebox_request(
        state: &Self::SelectMusicState,
    ) -> SelectMusicScoreboxRequest<'_> {
        select_music::scorebox_runtime_request(state)
    }

    fn select_music_leaderboard_request(
        state: &Self::SelectMusicState,
    ) -> Option<SelectMusicLeaderboardRequest<'_>> {
        select_music::leaderboard_runtime_request(state)
    }

    fn select_music_wheel_request(
        state: &Self::SelectMusicState,
    ) -> MusicWheelRuntimeRequest<'_> {
        select_music::music_wheel_runtime_request(state)
    }

    fn sync_select_music_runtime(
        state: &mut Self::SelectMusicState,
        view: SelectMusicRuntimeView,
    ) {
        select_music::sync_runtime_view(state, view);
    }

    fn sync_select_music_profile_picker(
        state: &mut Self::SelectMusicState,
        view: ProfilePickerView,
    ) {
        select_music::sync_profile_picker(state, view);
    }

    fn set_select_music_density_graph(
        state: &mut Self::SelectMusicState,
        slot: DensityGraphSlot,
        chart_opt: Option<DensityGraphView>,
    ) {
        select_music::set_density_graph(state, slot, chart_opt);
    }

    fn set_select_music_heart_rate(state: &mut Self::SelectMusicState, view: HeartRateView) {
        select_music::set_heart_rate_view(state, view);
    }

    fn set_select_music_snek_sensors(
        state: &mut Self::SelectMusicState,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; 2],
        revision: u64,
    ) {
        select_music::set_snek_sensor_state(state, connected, read_error, sensors, revision);
    }

    fn apply_select_music_profile_preferences(
        state: &mut Self::SelectMusicState,
        preferred_difficulties: [Option<usize>; 2],
    ) {
        select_music::apply_profile_preferences(state, preferred_difficulties);
    }

    fn apply_select_music_player_join(
        state: &mut Self::SelectMusicState,
        session: SelectMusicSessionView,
        join_side: PlayerSide,
        preferred_difficulties: [usize; 2],
    ) {
        select_music::apply_player_join(state, session, join_side, preferred_difficulties);
    }

    fn open_select_music_late_join_profile_overlay(
        state: &mut Self::SelectMusicState,
        joining_side: PlayerSide,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_music::open_late_join_profile_overlay(state, joining_side, effects);
    }

    fn sync_select_music_reload_events(
        state: &mut Self::SelectMusicState,
        events: Vec<ContentReloadEvent>,
    ) {
        select_music::sync_reload_events(state, events);
    }

    fn refresh_select_music_from_song_packs(
        state: &mut Self::SelectMusicState,
        song_packs: Vec<SongPack>,
    ) {
        select_music::refresh_from_song_packs(state, song_packs);
    }

    fn finish_select_music_song_deletion(
        state: &mut Self::SelectMusicState,
        result: Result<Vec<SongPack>, String>,
    ) {
        select_music::finish_song_deletion(state, result);
    }

    fn apply_select_music_song_search_result(
        state: &mut Self::SelectMusicState,
        result: crate::SimplyLoveSongSearchResult,
    ) {
        select_music::apply_song_search_result(state, result);
    }

    fn apply_select_music_sync_analysis_events(
        state: &mut Self::SelectMusicState,
        owner: crate::SimplyLoveSyncOwner,
        events: &mut Vec<crate::SimplyLoveSyncEvent>,
    ) {
        select_music::apply_sync_analysis_events(state, owner, events);
    }

    fn sync_select_music_machine_replays(
        state: &mut Self::SelectMusicState,
        entries: Vec<MachineReplayEntry>,
    ) {
        select_music::sync_machine_replays(state, entries);
    }

    fn trigger_select_music_immediate_refresh(state: &mut Self::SelectMusicState) {
        select_music::trigger_immediate_refresh(state);
    }

    fn release_select_music_chance_lock(state: &mut Self::SelectMusicState) {
        select_music::release_chance_lock(state);
    }

    fn reset_select_music_preview_after_gameplay(
        state: &mut Self::SelectMusicState,
        history: SelectMusicHistoryView,
    ) {
        select_music::reset_preview_after_gameplay(state, history);
    }

    fn prime_select_music_displayed_chart_data(state: &mut Self::SelectMusicState) {
        select_music::prime_displayed_chart_data(state);
    }

    fn sync_select_music_launch_prompt(
        state: &mut Self::SelectMusicState,
        prompt: StageLaunchPrompt,
    ) {
        select_music::sync_song_launch_prompt(state, prompt);
    }

    fn stop_select_music_launch_preview(
        state: &mut Self::SelectMusicState,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_music::stop_song_launch_preview(state, effects);
    }

    fn select_music_arena_joined_sides(state: &Self::SelectMusicState) -> [bool; 2] {
        select_music::arena_joined_sides(state)
    }

    fn select_music_hard_tech_arena_selection(
        state: &Self::SelectMusicState,
        cmod: [bool; 2],
    ) -> Option<(bool, [Option<u32>; 2])> {
        select_music::hard_tech_arena_selection(state, cmod)
    }

    fn set_select_music_hard_tech_arena_enabled(state: &mut Self::SelectMusicState, enabled: bool) {
        state.hard_tech_arena_enabled = enabled;
        if !enabled {
            state.hard_tech_arena_requested = false;
        }
    }

    fn take_select_music_hard_tech_arena_requested(state: &mut Self::SelectMusicState) -> bool {
        std::mem::take(&mut state.hard_tech_arena_requested)
    }

    fn select_music_pad_config_visible(state: &Self::SelectMusicState) -> bool {
        state.pad_config_overlay_visible
    }

    fn set_select_music_pad_config_fsr_enabled(state: &mut Self::SelectMusicState, enabled: bool) {
        pad_config::set_fsr_enabled(&mut state.pad_config_overlay, enabled);
    }

    fn take_select_music_pad_config_pads(state: &mut Self::SelectMusicState) -> Vec<PadView> {
        pad_config::take_pads(&mut state.pad_config_overlay)
    }

    fn set_select_music_pad_config_pads(state: &mut Self::SelectMusicState, pads: Vec<PadView>) {
        pad_config::set_pads(&mut state.pad_config_overlay, pads);
    }

    fn take_select_music_pad_config_commands(
        state: &mut Self::SelectMusicState,
    ) -> Vec<PadCommand<PadDeviceId, HostPadAction>> {
        pad_config::take_commands(&mut state.pad_config_overlay)
    }

    fn select_music_pad_config_selected_device(
        state: &Self::SelectMusicState,
    ) -> Option<PadDeviceId> {
        pad_config::selected_device(&state.pad_config_overlay)
    }

    fn set_select_music_pad_config_managed_active(
        state: &mut Self::SelectMusicState,
        active: bool,
    ) {
        pad_config::set_managed_active(&mut state.pad_config_overlay, active);
    }

    fn set_select_music_pad_config_save_available(
        state: &mut Self::SelectMusicState,
        available: bool,
    ) {
        pad_config::set_save_available(&mut state.pad_config_overlay, available);
    }

    fn set_select_music_pad_config_profiles(
        state: &mut Self::SelectMusicState,
        profiles: Vec<PadProfileEntry>,
    ) {
        pad_config::set_profiles(&mut state.pad_config_overlay, profiles);
    }

    fn take_select_music_pad_config_intents(
        state: &mut Self::SelectMusicState,
    ) -> Vec<PadConfigIntent> {
        std::mem::take(&mut state.pad_config_intents)
    }

    fn select_music_smx_applied(
        state: &Self::SelectMusicState,
    ) -> &[Option<AppliedPadConfig>; 2] {
        &state.smx_applied
    }

    fn set_select_music_smx_applied(
        state: &mut Self::SelectMusicState,
        applied: [Option<AppliedPadConfig>; 2],
    ) {
        state.smx_applied = applied;
    }

    fn push_select_music_smx_pad_profile_event(
        state: &mut Self::SelectMusicState,
        event: SmxPadProfileEvent,
    ) {
        state.smx_pad_profile_events.push(event);
    }

    fn update_select_music(
        state: &mut Self::SelectMusicState,
        delta_time: f32,
        smx: &SmxAssignmentView,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_music::update(state, delta_time, smx, effects);
    }

    fn handle_select_music_input(
        state: &mut Self::SelectMusicState,
        event: &InputEvent,
        fine: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) {
        select_music::handle_input(state, event, fine, effects);
    }

    fn handle_select_music_raw_key(
        state: &mut Self::SelectMusicState,
        key: Option<&RawKeyboardEvent>,
        text: Option<&str>,
        ctrl_held: bool,
        shift_held: bool,
        alt_held: bool,
        logo_held: bool,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool {
        select_music::handle_raw_key_event_with_modifiers(
            state,
            key,
            text,
            ctrl_held,
            shift_held,
            alt_held,
            logo_held,
            effects,
        )
    }

    fn handle_select_music_player_options_mute_hotkey(
        state: &mut Self::SelectMusicState,
        key: &RawKeyboardEvent,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    ) -> bool {
        select_music::handle_player_options_mute_hotkey(state, key, effects)
    }

    fn handle_select_music_raw_pad(state: &mut Self::SelectMusicState, event: &PadEvent) {
        select_music::handle_raw_pad_event(state, event);
    }

    fn select_music_view<'a>(
        state: &'a Self::SelectMusicState,
        stage_number: usize,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectMusicView<'a> {
        select_music::select_music_view(state, stage_number, loaded_banner)
    }

    fn push_select_music_overlays(
        actors: &mut Vec<Actor>,
        state: &Self::SelectMusicState,
        assets: &dyn AssetView,
        visual_policy: SimplyLoveVisualPolicyView,
        show_launch_prompt: bool,
        profile_picker_renderer: Option<
            fn(&mut Vec<Actor>, ProfilePickerScreenView<'_>, bool),
        >,
    ) {
        select_music::push_select_music_overlays(
            actors,
            state,
            assets,
            visual_policy,
            show_launch_prompt,
            profile_picker_renderer,
        );
    }

    fn push_select_music_actors(
        actors: &mut Vec<Actor>,
        state: &Self::SelectMusicState,
        assets: &dyn AssetView,
        stage_number: usize,
        visual_policy: SimplyLoveVisualPolicyView,
    ) {
        select_music::push_actors(actors, state, assets, stage_number, visual_policy);
    }
}
