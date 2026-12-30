//! Connects the installed post-song screens (Summary, Initials, Game Over) to the shell.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_present::actors::Actor;
use deadsync_config::app_config::Config;
use deadsync_input::InputEvent;
use deadsync_profile::{PlayStyle, PlayerSide};
use deadsync_score::stage_stats::StageSummary;
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::post_game::{PostSelectStageView, PostSongHostView, ThemePostSong};

pub type PostSongHostRuntime = PostSongHostView<PlayStyle, PlayerSide>;

#[derive(Clone, Copy)]
pub struct PostSongMount {
    pub init_summary: fn(Option<PostSongHostRuntime>, &Config) -> InstalledEvaluationSummary,
    pub init_summary_for_return:
        fn(PostSongHostRuntime, Screen, &Config) -> InstalledEvaluationSummary,
    pub init_initials: fn(Option<PostSongHostRuntime>, &Config) -> InstalledInitials,
    pub init_gameover: fn(Option<PostSongHostRuntime>, &Config) -> InstalledGameOver,
}

pub struct InstalledEvaluationSummary {
    inner: Box<dyn EvaluationSummaryRuntime>,
}

impl InstalledEvaluationSummary {
    pub fn mount<T>(
        runtime: T::PostSongRuntime,
        return_to: Option<Screen>,
        config: &Config,
        policy: fn(&Config) -> T::PostSongVisualPolicy,
    ) -> Self
    where
        T: ThemePostSong<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                PostSongInput = InputEvent,
            > + 'static,
        T::EvaluationSummaryState: 'static,
        T::PostSongVisualPolicy: Copy + 'static,
    {
        let state = match return_to {
            Some(screen) => T::init_evaluation_summary_for_return(runtime, screen),
            None => T::init_evaluation_summary(runtime),
        };
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedEvaluationSummary::<T> {
                state,
                policy,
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

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn mark_stage_rows_dirty(&mut self) {
        self.inner.mark_stage_rows_dirty();
    }

    pub(crate) fn sync_stage_rows(&mut self, stages: PostSelectStageView<'_>) {
        self.inner.sync_stage_rows(stages);
    }

    pub(crate) fn update(&mut self, delta_time: f32) {
        self.inner.update(delta_time);
    }

    pub(crate) fn handle_input(&mut self, num_stages: usize, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(num_stages, input)
    }

    pub(crate) fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        stages: PostSelectStageView<'_>,
        assets: &dyn AssetView,
    ) {
        self.inner.push_actors(actors, stages, assets);
    }
}

trait EvaluationSummaryRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn mark_stage_rows_dirty(&mut self);
    fn sync_stage_rows(&mut self, stages: PostSelectStageView<'_>);
    fn update(&mut self, delta_time: f32);
    fn handle_input(&mut self, num_stages: usize, input: &InputEvent) -> AppEffect;
    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        stages: PostSelectStageView<'_>,
        assets: &dyn AssetView,
    );
}

struct MountedEvaluationSummary<T: ThemePostSong> {
    state: T::EvaluationSummaryState,
    policy: fn(&Config) -> T::PostSongVisualPolicy,
    cached_policy: T::PostSongVisualPolicy,
}

impl<T> EvaluationSummaryRuntime for MountedEvaluationSummary<T>
where
    T: ThemePostSong<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PostSongInput = InputEvent,
        >,
    T::PostSongVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::evaluation_summary_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_evaluation_summary_color_index(&mut self.state, color_index);
    }

    fn mark_stage_rows_dirty(&mut self) {
        T::mark_evaluation_summary_rows_dirty(&mut self.state);
    }

    fn sync_stage_rows(&mut self, stages: PostSelectStageView<'_>) {
        T::sync_evaluation_summary_rows(&mut self.state, stages);
    }

    fn update(&mut self, delta_time: f32) {
        T::update_evaluation_summary(&mut self.state, delta_time);
    }

    fn handle_input(&mut self, num_stages: usize, input: &InputEvent) -> AppEffect {
        T::handle_evaluation_summary_input(&mut self.state, num_stages, input)
    }

    fn push_actors(
        &self,
        actors: &mut Vec<Actor>,
        stages: PostSelectStageView<'_>,
        assets: &dyn AssetView,
    ) {
        T::push_evaluation_summary_actors(actors, &self.state, stages, assets, self.cached_policy);
    }
}

pub struct InstalledInitials {
    inner: Box<dyn InitialsRuntime>,
}

impl InstalledInitials {
    pub fn mount<T>(
        runtime: T::PostSongRuntime,
        config: &Config,
        policy: fn(&Config) -> T::PostSongVisualPolicy,
    ) -> Self
    where
        T: ThemePostSong<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                PostSongInput = InputEvent,
            > + 'static,
        T::InitialsState: 'static,
        T::PostSongVisualPolicy: Copy + 'static,
    {
        let state = T::init_initials(runtime);
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedInitials::<T> {
                state,
                policy,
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

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn set_highscore_lists(&mut self, stages: &[StageSummary]) {
        self.inner.set_highscore_lists(stages);
    }

    pub(crate) fn mark_stage_texts_dirty(&mut self) {
        self.inner.mark_stage_texts_dirty();
    }

    pub(crate) fn sync_stage_texts(&mut self, stages: PostSelectStageView<'_>) {
        self.inner.sync_stage_texts(stages);
    }

    pub(crate) fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        self.inner.update(delta_time, effects);
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        self.inner.push_actors(actors, assets);
    }
}

trait InitialsRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn set_highscore_lists(&mut self, stages: &[StageSummary]);
    fn mark_stage_texts_dirty(&mut self);
    fn sync_stage_texts(&mut self, stages: PostSelectStageView<'_>);
    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>);
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
}

struct MountedInitials<T: ThemePostSong> {
    state: T::InitialsState,
    policy: fn(&Config) -> T::PostSongVisualPolicy,
    cached_policy: T::PostSongVisualPolicy,
}

impl<T> InitialsRuntime for MountedInitials<T>
where
    T: ThemePostSong<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PostSongInput = InputEvent,
        >,
    T::PostSongVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::initials_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_initials_color_index(&mut self.state, color_index);
    }

    fn set_highscore_lists(&mut self, stages: &[StageSummary]) {
        T::set_initials_highscore_lists(&mut self.state, stages);
    }

    fn mark_stage_texts_dirty(&mut self) {
        T::mark_initials_texts_dirty(&mut self.state);
    }

    fn sync_stage_texts(&mut self, stages: PostSelectStageView<'_>) {
        T::sync_initials_texts(&mut self.state, stages);
    }

    fn update(&mut self, delta_time: f32, effects: &mut Vec<AppEffect>) {
        T::update_initials(&mut self.state, delta_time, effects);
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_initials_input(&mut self.state, input)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_initials_actors(actors, &self.state, assets, self.cached_policy);
    }
}

pub struct InstalledGameOver {
    inner: Box<dyn GameOverRuntime>,
}

impl InstalledGameOver {
    pub fn mount<T>(
        runtime: T::PostSongRuntime,
        config: &Config,
        policy: fn(&Config) -> T::PostSongVisualPolicy,
    ) -> Self
    where
        T: ThemePostSong<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                PostSongInput = InputEvent,
            > + 'static,
        T::GameOverState: 'static,
        T::PostSongVisualPolicy: Copy + 'static,
    {
        let state = T::init_gameover(runtime);
        let cached_policy = policy(config);
        Self {
            inner: Box::new(MountedGameOver::<T> {
                state,
                policy,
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

    pub(crate) fn set_color_index(&mut self, color_index: i32) {
        self.inner.set_color_index(color_index);
    }

    pub(crate) fn sync_text(&mut self, stages: &[StageSummary]) {
        self.inner.sync_text(stages);
    }

    pub(crate) fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        self.inner.update(delta_time)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.inner.handle_input(input)
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        self.inner.push_actors(actors, assets);
    }
}

trait GameOverRuntime {
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn set_color_index(&mut self, color_index: i32);
    fn sync_text(&mut self, stages: &[StageSummary]);
    fn update(&mut self, delta_time: f32) -> Option<AppEffect>;
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
}

struct MountedGameOver<T: ThemePostSong> {
    state: T::GameOverState,
    policy: fn(&Config) -> T::PostSongVisualPolicy,
    cached_policy: T::PostSongVisualPolicy,
}

impl<T> GameOverRuntime for MountedGameOver<T>
where
    T: ThemePostSong<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            PostSongInput = InputEvent,
        >,
    T::PostSongVisualPolicy: Copy,
{
    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::gameover_color_index(&self.state)
    }

    fn set_color_index(&mut self, color_index: i32) {
        T::set_gameover_color_index(&mut self.state, color_index);
    }

    fn sync_text(&mut self, stages: &[StageSummary]) {
        T::sync_gameover_text(&mut self.state, stages);
    }

    fn update(&mut self, delta_time: f32) -> Option<AppEffect> {
        T::update_gameover(&mut self.state, delta_time)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_gameover_input(&mut self.state, input)
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_gameover_actors(actors, &self.state, assets, self.cached_policy);
    }
}
