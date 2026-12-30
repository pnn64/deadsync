//! Connects the mounted Select Course screen to the shell.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_present::actors::Actor;
use deadsync_config::app_config::Config;
use deadsync_config::theme::{SelectMusicWheelScoreMode, SelectMusicWheelScoreType};
use deadsync_gameplay::stage_launch::StageLaunchPrompt;
use deadsync_input::InputEvent;
use deadsync_profile::{PlayStyle, PlayerSide};
use deadsync_simfile::course_selection::{PreparedCourseCatalog, PreparedCourseStart};
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::select_music::{
    MusicWheelRuntimeRequest, MusicWheelRuntimeView, MusicWheelScoreView,
    MusicWheelSideRuntimeView, MusicWheelSlotRuntimeView, SelectCourseContextView,
    SelectCoursePresentationInitView, SelectCourseRuntimeToken, SelectCourseRuntimeView,
    SelectCourseScoreRequest, SelectCourseView, ThemeSelectCourse,
};
#[cfg(all(test, feature = "reference-tests"))]
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type MusicWheelRuntimeRequestRuntime<'a> =
    MusicWheelRuntimeRequest<'a, SelectMusicWheelScoreMode, SelectMusicWheelScoreType>;
pub type MusicWheelScoreRuntime = MusicWheelScoreView<SelectMusicWheelScoreType>;
pub type MusicWheelSideRuntime = MusicWheelSideRuntimeView<SelectMusicWheelScoreType>;
pub type MusicWheelSlotRuntime = MusicWheelSlotRuntimeView<SelectMusicWheelScoreType>;
pub type MusicWheelRuntime = MusicWheelRuntimeView<PlayStyle, SelectMusicWheelScoreType>;
pub type SelectCourseContextRuntime = SelectCourseContextView<PlayStyle, PlayerSide>;
pub type SelectCoursePresentationInitRuntime =
    SelectCoursePresentationInitView<PlayStyle, PlayerSide>;
pub type SelectCourseRuntime = SelectCourseRuntimeView<PlayStyle, SelectMusicWheelScoreType>;

#[derive(Clone, Copy)]
pub struct SelectCourseMount {
    pub init_prepared: fn(
        PreparedCourseCatalog,
        SelectCoursePresentationInitRuntime,
        &Config,
    ) -> InstalledSelectCourse,
}

pub struct InstalledSelectCourse {
    inner: Box<dyn SelectCourseRuntimeTrait + Send>,
}

impl InstalledSelectCourse {
    pub fn mount_prepared<T>(
        catalog: PreparedCourseCatalog,
        init_view: SelectCoursePresentationInitRuntime,
        config: &Config,
        policy: fn(&Config) -> T::SelectCourseVisualPolicy,
    ) -> Self
    where
        T: ThemeSelectCourse<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectCourseInput = InputEvent,
                SelectCourseAssets = dyn AssetView,
                SelectCourseStyle = PlayStyle,
                SelectCourseSide = PlayerSide,
                SelectCourseWheelMode = SelectMusicWheelScoreMode,
                SelectCourseScoreType = SelectMusicWheelScoreType,
                SelectCourseCatalog = PreparedCourseCatalog,
                SelectCourseStart = PreparedCourseStart,
                SelectCourseLaunchPrompt = StageLaunchPrompt,
            > + 'static,
        T::SelectCourseState: Send + 'static,
        T::SelectCourseVisualPolicy: Copy + Send + 'static,
    {
        Self {
            inner: Box::new(MountedSelectCourse::<T> {
                state: T::init_select_course_prepared(catalog, init_view),
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn from_state<T>(
        state: T::SelectCourseState,
        config: &Config,
        policy: fn(&Config) -> T::SelectCourseVisualPolicy,
    ) -> Self
    where
        T: ThemeSelectCourse<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                SelectCourseInput = InputEvent,
                SelectCourseAssets = dyn AssetView,
                SelectCourseStyle = PlayStyle,
                SelectCourseSide = PlayerSide,
                SelectCourseWheelMode = SelectMusicWheelScoreMode,
                SelectCourseScoreType = SelectMusicWheelScoreType,
                SelectCourseCatalog = PreparedCourseCatalog,
                SelectCourseStart = PreparedCourseStart,
                SelectCourseLaunchPrompt = StageLaunchPrompt,
            > + 'static,
        T::SelectCourseState: Send + 'static,
        T::SelectCourseVisualPolicy: Copy + Send + 'static,
    {
        Self {
            inner: Box::new(MountedSelectCourse::<T> {
                state,
                policy,
                cached_policy: policy(config),
            }),
        }
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn downcast_ref<S: 'static>(&self) -> &S {
        self.inner
            .as_any()
            .downcast_ref::<S>()
            .expect("mounted Select Course state type mismatch")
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

    pub(crate) fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool) {
        self.inner.set_banner_key(loaded, had_path);
    }

    pub(crate) fn has_selected(&self) -> bool {
        self.inner.has_selected()
    }

    pub(crate) fn selected_start(&self) -> Option<PreparedCourseStart> {
        self.inner.selected_start()
    }

    pub(crate) fn allows_late_join(&self) -> bool {
        self.inner.allows_late_join()
    }

    pub(crate) fn banner_path(&self) -> Option<PathBuf> {
        self.inner.banner_path()
    }

    pub(crate) fn video_banner_path(&self) -> Option<&Path> {
        self.inner.video_banner_path()
    }

    pub(crate) fn runtime_token(&self) -> SelectCourseRuntimeToken {
        self.inner.runtime_token()
    }

    pub(crate) fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_> {
        self.inner.music_wheel_runtime_request()
    }

    pub(crate) fn score_runtime_request(&self) -> SelectCourseScoreRequest<'_> {
        self.inner.score_runtime_request()
    }

    pub(crate) fn sync_context(&mut self, context: SelectCourseContextRuntime) {
        self.inner.sync_context(context);
    }

    pub(crate) fn sync_runtime_view(&mut self, view: SelectCourseRuntime) {
        self.inner.sync_runtime_view(view);
    }

    pub(crate) fn sync_session_elapsed(&mut self, elapsed: f32) {
        self.inner.sync_session_elapsed(elapsed);
    }

    pub(crate) fn sync_stage_launch_prompt(&mut self, prompt: StageLaunchPrompt) {
        self.inner.sync_stage_launch_prompt(prompt);
    }

    pub(crate) fn trigger_immediate_refresh(&mut self) {
        self.inner.trigger_immediate_refresh();
    }

    pub(crate) fn restore_selection_for_course(
        &mut self,
        course_path: &Path,
        difficulty_name: Option<&str>,
    ) {
        self.inner
            .restore_selection_for_course(course_path, difficulty_name);
    }

    pub(crate) fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        self.inner.update(delta_time, effects);
    }

    pub(crate) fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        self.inner.handle_input(event, effects);
    }

    pub(crate) fn select_course_view<'a>(
        &'a self,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectCourseView<'a> {
        self.inner.select_course_view(loaded_banner)
    }

    pub(crate) fn push_exit_prompt(&self, actors: &mut Vec<Actor>) {
        self.inner.push_exit_prompt(actors);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static)) {
        self.inner.push_actors(actors, assets);
    }
}

trait SelectCourseRuntimeTrait {
    #[cfg(all(test, feature = "reference-tests"))]
    fn as_any(&self) -> &dyn Any;
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool);
    fn has_selected(&self) -> bool;
    fn selected_start(&self) -> Option<PreparedCourseStart>;
    fn allows_late_join(&self) -> bool;
    fn banner_path(&self) -> Option<PathBuf>;
    fn video_banner_path(&self) -> Option<&Path>;
    fn runtime_token(&self) -> SelectCourseRuntimeToken;
    fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_>;
    fn score_runtime_request(&self) -> SelectCourseScoreRequest<'_>;
    fn sync_context(&mut self, context: SelectCourseContextRuntime);
    fn sync_runtime_view(&mut self, view: SelectCourseRuntime);
    fn sync_session_elapsed(&mut self, elapsed: f32);
    fn sync_stage_launch_prompt(&mut self, prompt: StageLaunchPrompt);
    fn trigger_immediate_refresh(&mut self);
    fn restore_selection_for_course(&mut self, course_path: &Path, difficulty_name: Option<&str>);
    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>);
    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>);
    fn select_course_view<'a>(&'a self, loaded_banner: Option<&'a Arc<str>>) -> SelectCourseView<'a>;
    fn push_exit_prompt(&self, actors: &mut Vec<Actor>);
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static));
}

struct MountedSelectCourse<T: ThemeSelectCourse> {
    state: T::SelectCourseState,
    policy: fn(&Config) -> T::SelectCourseVisualPolicy,
    cached_policy: T::SelectCourseVisualPolicy,
}

impl<T> SelectCourseRuntimeTrait for MountedSelectCourse<T>
where
    T: ThemeSelectCourse<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            SelectCourseInput = InputEvent,
            SelectCourseAssets = dyn AssetView,
            SelectCourseStyle = PlayStyle,
            SelectCourseSide = PlayerSide,
            SelectCourseWheelMode = SelectMusicWheelScoreMode,
            SelectCourseScoreType = SelectMusicWheelScoreType,
            SelectCourseCatalog = PreparedCourseCatalog,
            SelectCourseStart = PreparedCourseStart,
            SelectCourseLaunchPrompt = StageLaunchPrompt,
        >,
    T::SelectCourseState: 'static,
    T::SelectCourseVisualPolicy: Copy,
{
    #[cfg(all(test, feature = "reference-tests"))]
    fn as_any(&self) -> &dyn Any {
        &self.state
    }

    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::select_course_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_select_course_color_index(&mut self.state, color_index);
    }

    fn set_banner_key(&mut self, loaded: Option<Arc<str>>, had_path: bool) {
        T::set_select_course_banner_key(&mut self.state, loaded, had_path);
    }

    fn has_selected(&self) -> bool {
        T::select_course_has_selected(&self.state)
    }

    fn selected_start(&self) -> Option<PreparedCourseStart> {
        T::select_course_start(&self.state)
    }

    fn allows_late_join(&self) -> bool {
        T::select_course_allows_late_join(&self.state)
    }

    fn banner_path(&self) -> Option<PathBuf> {
        T::select_course_banner_path(&self.state)
    }

    fn video_banner_path(&self) -> Option<&Path> {
        T::select_course_video_banner_path(&self.state)
    }

    fn runtime_token(&self) -> SelectCourseRuntimeToken {
        T::select_course_runtime_token(&self.state)
    }

    fn music_wheel_runtime_request(&self) -> MusicWheelRuntimeRequestRuntime<'_> {
        T::select_course_wheel_request(&self.state)
    }

    fn score_runtime_request(&self) -> SelectCourseScoreRequest<'_> {
        T::select_course_score_request(&self.state)
    }

    fn sync_context(&mut self, context: SelectCourseContextRuntime) {
        T::sync_select_course_context(&mut self.state, context);
    }

    fn sync_runtime_view(&mut self, view: SelectCourseRuntime) {
        T::sync_select_course_runtime(&mut self.state, view);
    }

    fn sync_session_elapsed(&mut self, elapsed: f32) {
        T::sync_select_course_session_elapsed(&mut self.state, elapsed);
    }

    fn sync_stage_launch_prompt(&mut self, prompt: StageLaunchPrompt) {
        T::sync_select_course_launch_prompt(&mut self.state, prompt);
    }

    fn trigger_immediate_refresh(&mut self) {
        T::trigger_select_course_immediate_refresh(&mut self.state);
    }

    fn restore_selection_for_course(&mut self, course_path: &Path, difficulty_name: Option<&str>) {
        T::restore_select_course_selection(&mut self.state, course_path, difficulty_name);
    }

    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        T::update_select_course(&mut self.state, delta_time, effects);
    }

    fn handle_input(&mut self, event: &InputEvent, effects: &mut Vec<AppEffect>) {
        T::handle_select_course_input(&mut self.state, event, effects);
    }

    fn select_course_view<'a>(
        &'a self,
        loaded_banner: Option<&'a Arc<str>>,
    ) -> SelectCourseView<'a> {
        T::select_course_view(&self.state, loaded_banner)
    }

    fn push_exit_prompt(&self, actors: &mut Vec<Actor>) {
        T::push_select_course_exit_prompt(actors, &self.state, self.cached_policy);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &(dyn AssetView + 'static)) {
        T::push_select_course_actors(actors, &self.state, assets, self.cached_policy);
    }
}
