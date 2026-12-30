//! Connects the installed Evaluation presentation to the shared session flow.

use crate::ThemeScreen as Screen;
use deadlib_assets::AssetView;
use deadlib_platform::input::{PadEvent, RawKeyboardEvent};
use deadlib_present::actors::Actor;
use deadsync_assets::noteskin::Noteskin;
use deadsync_config::app_config::Config;
use deadsync_core::input::MAX_PLAYERS;
use deadsync_core::session_flow::EvaluationOrigin;
use deadsync_input::InputEvent;
use deadsync_online::gameplay_lobby::LobbyRuntimeView;
use deadsync_profile::{PlayStyle, PlayerSide};
use deadsync_theme::UiCue;
use deadsync_theme::app_requests::{AppEffect, RuntimeRequest};
use deadsync_theme::evaluation::{EvaluationCaptureView, ThemeEvaluation};
use deadsync_theme::views::{EvaluationScores, EvaluationStageView, HeartRateView};
use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

pub type EvaluationHostContext =
    deadsync_theme::evaluation::EvaluationHostContext<PlayStyle, PlayerSide>;
pub type EvaluationHostRuntime =
    deadsync_theme::evaluation::EvaluationHostRuntime<PlayStyle, PlayerSide, LobbyRuntimeView>;

#[derive(Clone, Copy)]
pub struct EvaluationMount {
    pub init: fn(
        EvaluationStageView<Arc<Noteskin>, PlayerSide>,
        Option<EvaluationHostContext>,
        &Config,
        i32,
    ) -> InstalledEvaluation,
    pub init_course: fn(
        EvaluationScores<Arc<Noteskin>, PlayerSide>,
        Option<f64>,
        f32,
        EvaluationHostContext,
        &Config,
        i32,
    ) -> InstalledEvaluation,
    pub departure_cue: fn(EvaluationOrigin) -> Option<UiCue>,
}

pub struct InstalledEvaluation {
    eval: Box<dyn EvaluationRuntime>,
}

impl Clone for InstalledEvaluation {
    fn clone(&self) -> Self {
        Self {
            eval: self.eval.clone_box(),
        }
    }
}

impl InstalledEvaluation {
    pub fn mount<T>(
        stage: EvaluationStageView<Arc<Noteskin>, PlayerSide>,
        context: T::EvaluationContext,
        config: &Config,
        color_index: i32,
        policy: fn(&Config) -> T::EvaluationVisualPolicy,
        runtime_adapter: fn(EvaluationHostRuntime, &Config) -> T::EvaluationRuntime,
    ) -> Self
    where
        T: ThemeEvaluation<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                EvaluationNoteskin = Arc<Noteskin>,
                EvaluationInput = InputEvent,
                EvaluationRawKey = RawKeyboardEvent,
                EvaluationRawPad = PadEvent,
                EvaluationSide = PlayerSide,
            > + 'static,
        T::EvaluationState: Clone + 'static,
        T::EvaluationVisualPolicy: Copy + 'static,
    {
        let state = T::init_evaluation(stage, context, color_index);
        let cached_policy = policy(config);
        Self {
            eval: Box::new(MountedEvaluation::<T> {
                state,
                policy,
                runtime_adapter,
                cached_policy,
            }),
        }
    }

    pub fn mount_course<T>(
        scores: EvaluationScores<Arc<Noteskin>, PlayerSide>,
        routine_shared_score_percent: Option<f64>,
        duration_seconds: f32,
        context: T::EvaluationContext,
        config: &Config,
        color_index: i32,
        policy: fn(&Config) -> T::EvaluationVisualPolicy,
        runtime_adapter: fn(EvaluationHostRuntime, &Config) -> T::EvaluationRuntime,
    ) -> Self
    where
        T: ThemeEvaluation<
                Screen = Screen,
                RuntimeRequest = RuntimeRequest,
                Actor = Actor,
                EvaluationNoteskin = Arc<Noteskin>,
                EvaluationInput = InputEvent,
                EvaluationRawKey = RawKeyboardEvent,
                EvaluationRawPad = PadEvent,
                EvaluationSide = PlayerSide,
            > + 'static,
        T::EvaluationState: Clone + 'static,
        T::EvaluationVisualPolicy: Copy + 'static,
    {
        let state = T::init_course_evaluation(
            scores,
            routine_shared_score_percent,
            duration_seconds,
            context,
            color_index,
        );
        let cached_policy = policy(config);
        Self {
            eval: Box::new(MountedEvaluation::<T> {
                state,
                policy,
                runtime_adapter,
                cached_policy,
            }),
        }
    }

    pub(crate) fn refresh_visual_policy(&mut self, config: &Config) {
        self.eval.refresh_visual_policy(config);
    }

    pub(crate) fn color_index(&self) -> i32 {
        self.eval.color_index()
    }

    pub(crate) fn elapsed_times(&self) -> (f32, f32) {
        self.eval.elapsed_times()
    }

    pub(crate) fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32) {
        self.eval.sync_elapsed(session_elapsed, gameplay_elapsed);
    }

    pub(crate) fn update(&mut self, dt: f32) -> AppEffect {
        self.eval.update(dt)
    }

    pub(crate) fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        self.eval.handle_input(input)
    }

    pub(crate) fn handle_raw_key(&mut self, key: &RawKeyboardEvent) {
        self.eval.handle_raw_key(key);
    }

    pub(crate) fn handle_raw_pad(&mut self, pad: &PadEvent) {
        self.eval.handle_raw_pad(pad);
    }

    pub(crate) fn test_input_pane_active(&self) -> bool {
        self.eval.test_input_pane_active()
    }

    pub(crate) fn sync_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; MAX_PLAYERS],
        revision: u64,
    ) {
        self.eval
            .sync_snek_sensors(connected, read_error, sensors, revision);
    }

    pub(crate) fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        self.eval.push_actors(actors, assets);
    }

    pub(crate) fn push_overlays(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        self.eval.push_overlays(actors, assets);
    }

    pub(crate) fn sync_runtime(&mut self, view: EvaluationHostRuntime, config: &Config) {
        self.eval.sync_runtime(view, config);
    }

    pub(crate) fn heart_rate_generation(&self) -> Option<(bool, u64, u64)> {
        self.eval.heart_rate_generation()
    }

    pub(crate) fn sync_heart_rate(&mut self, generation: (bool, u64, u64), view: HeartRateView) {
        self.eval.sync_heart_rate(generation, view);
    }

    pub(crate) fn sync_result_dialog(&mut self, side: PlayerSide, texture_keys: Box<[Arc<str>]>) {
        self.eval.sync_result_dialog(side, texture_keys);
    }

    pub(crate) fn capture_view(&self) -> EvaluationCaptureView {
        self.eval.capture_view()
    }

    pub(crate) fn capture_ready(&self) -> bool {
        self.eval.capture_ready()
    }

    pub(crate) fn leaderboard_requests(&self) -> ([bool; MAX_PLAYERS], bool) {
        self.eval.leaderboard_requests()
    }

    pub(crate) fn prepare_audio(
        &mut self,
        failed: bool,
        config: &Config,
    ) -> (Vec<PathBuf>, Option<PathBuf>) {
        self.eval.prepare_audio(failed, config)
    }

    pub(crate) fn prepare_course_pages(
        &self,
        summary: &mut Self,
        songs: &mut [&mut Self],
        gameplay_elapsed: f32,
    ) {
        let mut song_refs: Vec<&mut (dyn EvaluationRuntime + 'static)> =
            songs.iter_mut().map(|song| &mut *song.eval).collect();
        self.eval
            .prepare_course_pages(&mut *summary.eval, &mut song_refs, gameplay_elapsed);
    }

    pub(crate) fn resume_page(&self, page: &mut Self) {
        self.eval.resume_page(&mut *page.eval);
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn downcast_ref<S: 'static>(&self) -> &S {
        self.eval
            .state_any()
            .downcast_ref::<S>()
            .expect("evaluation state type mismatch")
    }

    #[cfg(all(test, feature = "reference-tests"))]
    pub(crate) fn downcast_mut<S: 'static>(&mut self) -> &mut S {
        self.eval
            .state_any_mut()
            .downcast_mut::<S>()
            .expect("evaluation state type mismatch")
    }
}

trait EvaluationRuntime {
    fn clone_box(&self) -> Box<dyn EvaluationRuntime>;
    #[cfg(all(test, feature = "reference-tests"))]
    fn state_any(&self) -> &dyn Any;
    fn state_any_mut(&mut self) -> &mut dyn Any;
    fn refresh_visual_policy(&mut self, config: &Config);
    fn color_index(&self) -> i32;
    fn elapsed_times(&self) -> (f32, f32);
    fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32);
    fn update(&mut self, dt: f32) -> AppEffect;
    fn handle_input(&mut self, input: &InputEvent) -> AppEffect;
    fn handle_raw_key(&mut self, key: &RawKeyboardEvent);
    fn handle_raw_pad(&mut self, pad: &PadEvent);
    fn test_input_pane_active(&self) -> bool;
    fn sync_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; MAX_PLAYERS],
        revision: u64,
    );
    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
    fn push_overlays(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView);
    fn sync_runtime(&mut self, view: EvaluationHostRuntime, config: &Config);
    fn heart_rate_generation(&self) -> Option<(bool, u64, u64)>;
    fn sync_heart_rate(&mut self, generation: (bool, u64, u64), view: HeartRateView);
    fn sync_result_dialog(&mut self, side: PlayerSide, texture_keys: Box<[Arc<str>]>);
    fn capture_view(&self) -> EvaluationCaptureView;
    fn capture_ready(&self) -> bool;
    fn leaderboard_requests(&self) -> ([bool; MAX_PLAYERS], bool);
    fn prepare_audio(&mut self, failed: bool, config: &Config) -> (Vec<PathBuf>, Option<PathBuf>);
    fn prepare_course_pages(
        &self,
        summary: &mut (dyn EvaluationRuntime + 'static),
        songs: &mut [&mut (dyn EvaluationRuntime + 'static)],
        gameplay_elapsed: f32,
    );
    fn resume_page(&self, page: &mut (dyn EvaluationRuntime + 'static));
}

struct MountedEvaluation<T: ThemeEvaluation> {
    state: T::EvaluationState,
    policy: fn(&Config) -> T::EvaluationVisualPolicy,
    runtime_adapter: fn(EvaluationHostRuntime, &Config) -> T::EvaluationRuntime,
    cached_policy: T::EvaluationVisualPolicy,
}

impl<T> EvaluationRuntime for MountedEvaluation<T>
where
    T: ThemeEvaluation<
            Screen = Screen,
            RuntimeRequest = RuntimeRequest,
            Actor = Actor,
            EvaluationNoteskin = Arc<Noteskin>,
            EvaluationInput = InputEvent,
            EvaluationRawKey = RawKeyboardEvent,
            EvaluationRawPad = PadEvent,
            EvaluationSide = PlayerSide,
        > + 'static,
    T::EvaluationState: Clone + 'static,
    T::EvaluationVisualPolicy: Copy + 'static,
{
    fn clone_box(&self) -> Box<dyn EvaluationRuntime> {
        Box::new(Self {
            state: self.state.clone(),
            policy: self.policy,
            runtime_adapter: self.runtime_adapter,
            cached_policy: self.cached_policy,
        })
    }

    #[cfg(all(test, feature = "reference-tests"))]
    fn state_any(&self) -> &dyn Any {
        &self.state
    }

    fn state_any_mut(&mut self) -> &mut dyn Any {
        &mut self.state
    }

    fn refresh_visual_policy(&mut self, config: &Config) {
        self.cached_policy = (self.policy)(config);
    }

    fn color_index(&self) -> i32 {
        T::evaluation_color_index(&self.state)
    }

    fn elapsed_times(&self) -> (f32, f32) {
        T::evaluation_elapsed_times(&self.state)
    }

    fn sync_elapsed(&mut self, session_elapsed: f32, gameplay_elapsed: f32) {
        T::sync_evaluation_elapsed(&mut self.state, session_elapsed, gameplay_elapsed);
    }

    fn update(&mut self, dt: f32) -> AppEffect {
        T::update_evaluation(&mut self.state, dt)
    }

    fn handle_input(&mut self, input: &InputEvent) -> AppEffect {
        T::handle_evaluation_input(&mut self.state, input)
    }

    fn handle_raw_key(&mut self, key: &RawKeyboardEvent) {
        T::handle_evaluation_raw_key(&mut self.state, key);
    }

    fn handle_raw_pad(&mut self, pad: &PadEvent) {
        T::handle_evaluation_raw_pad(&mut self.state, pad);
    }

    fn test_input_pane_active(&self) -> bool {
        T::evaluation_test_input_pane_active(&self.state)
    }

    fn sync_snek_sensors(
        &mut self,
        connected: bool,
        read_error: bool,
        sensors: [[[bool; 4]; 4]; MAX_PLAYERS],
        revision: u64,
    ) {
        T::sync_evaluation_snek_sensors(&mut self.state, connected, read_error, sensors, revision);
    }

    fn push_actors(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_evaluation_actors(actors, &self.state, assets, self.cached_policy);
    }

    fn push_overlays(&self, actors: &mut Vec<Actor>, assets: &dyn AssetView) {
        T::push_evaluation_overlays(actors, &self.state, assets);
    }

    fn sync_runtime(&mut self, view: EvaluationHostRuntime, config: &Config) {
        let adapted = (self.runtime_adapter)(view, config);
        T::sync_evaluation_runtime(&mut self.state, adapted);
    }

    fn heart_rate_generation(&self) -> Option<(bool, u64, u64)> {
        T::evaluation_heart_rate_generation(&self.state)
    }

    fn sync_heart_rate(&mut self, generation: (bool, u64, u64), view: HeartRateView) {
        T::sync_evaluation_heart_rate(&mut self.state, generation, view);
    }

    fn sync_result_dialog(&mut self, side: PlayerSide, texture_keys: Box<[Arc<str>]>) {
        T::sync_evaluation_result_dialog(&mut self.state, side, texture_keys);
    }

    fn capture_view(&self) -> EvaluationCaptureView {
        T::evaluation_capture_view(&self.state)
    }

    fn capture_ready(&self) -> bool {
        T::evaluation_capture_ready(&self.state)
    }

    fn leaderboard_requests(&self) -> ([bool; MAX_PLAYERS], bool) {
        T::evaluation_leaderboard_requests(&self.state)
    }

    fn prepare_audio(&mut self, failed: bool, config: &Config) -> (Vec<PathBuf>, Option<PathBuf>) {
        let visual_policy = (self.policy)(config);
        self.cached_policy = visual_policy;
        let (deferred, entry) = T::prepare_evaluation_audio(
            &mut self.state,
            failed,
            visual_policy,
            config.custom_sounds_enabled,
        );
        (deferred.map(PathBuf::from).collect(), entry)
    }

    fn prepare_course_pages(
        &self,
        summary: &mut (dyn EvaluationRuntime + 'static),
        songs: &mut [&mut (dyn EvaluationRuntime + 'static)],
        gameplay_elapsed: f32,
    ) {
        let summary_state = summary
            .state_any_mut()
            .downcast_mut::<T::EvaluationState>()
            .expect("course summary evaluation state type mismatch");
        let song_states = songs.iter_mut().map(|song| {
            song.state_any_mut()
                .downcast_mut::<T::EvaluationState>()
                .expect("course stage evaluation state type mismatch")
        });
        T::prepare_course_evaluation(&self.state, summary_state, song_states, gameplay_elapsed);
    }

    fn resume_page(&self, page: &mut (dyn EvaluationRuntime + 'static)) {
        let page_state = page
            .state_any_mut()
            .downcast_mut::<T::EvaluationState>()
            .expect("course evaluation page state type mismatch");
        T::resume_evaluation_page(&self.state, page_state);
    }
}
