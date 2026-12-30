//! Presentation of the completed session and its ranking-name editor.

use crate::color::JudgmentPalette;
use crate::{ThemeEffect, ThemeTransitions};
use deadlib_assets::AssetView;
use deadsync_score::LeaderboardEntry;
pub use deadsync_score::name_entry::{TimedEntryPolicy, TimedNameEntry};
pub use deadsync_score::session_summary::{SessionPlayerSummary, SessionSummary};
use deadsync_score::stage_stats::StageSummary;
use std::collections::HashMap;
use std::sync::Arc;

/// Borrowed post-stage results selected by shell-owned display indices.
#[derive(Clone, Copy, Debug)]
pub struct PostSelectStageView<'a> {
    stages: &'a [StageSummary],
    indices: &'a [usize],
}

impl<'a> PostSelectStageView<'a> {
    #[must_use]
    pub const fn new(stages: &'a [StageSummary], indices: &'a [usize]) -> Self {
        Self { stages, indices }
    }

    #[must_use]
    pub const fn len(self) -> usize {
        self.indices.len()
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.indices.is_empty()
    }

    #[must_use]
    pub fn get(self, index: usize) -> Option<&'a StageSummary> {
        self.indices
            .get(index)
            .and_then(|&stage_index| self.stages.get(stage_index))
    }

    pub fn iter(self) -> impl Iterator<Item = &'a StageSummary> + 'a {
        self.indices
            .iter()
            .filter_map(move |&index| self.stages.get(index))
    }
}

/// Theme-neutral profile and score data shared by the post-song screens.
#[derive(Clone, Debug)]
pub struct PostSongPlayerView {
    pub joined: bool,
    pub guest: bool,
    pub name_entry_eligible: bool,
    pub display_name: String,
    pub player_initials: String,
    pub avatar_texture_key: Option<String>,
    pub calories_burned_today: f32,
    pub ignore_step_count_calories: bool,
    pub total_songs_played: u32,
    pub judgment_palette: JudgmentPalette,
}

impl PostSongPlayerView {
    #[must_use]
    pub fn with_palette(judgment_palette: JudgmentPalette) -> Self {
        Self {
            joined: false,
            guest: false,
            name_entry_eligible: false,
            display_name: String::new(),
            player_initials: String::new(),
            avatar_texture_key: None,
            calories_burned_today: 0.0,
            ignore_step_count_calories: false,
            total_songs_played: 0,
            judgment_palette,
        }
    }
}

/// Theme-neutral host runtime payload for Evaluation Summary, Initials, and Game Over.
#[derive(Clone, Debug)]
pub struct PostSongHostView<Style, Side> {
    pub players: [PostSongPlayerView; 2],
    pub play_style: Style,
    pub player_side: Side,
    pub machine_leaderboards: HashMap<String, Vec<LeaderboardEntry>>,
}

pub trait ThemePostSong: ThemeTransitions {
    type EvaluationSummaryState;
    type InitialsState;
    type GameOverState;
    type PostSongRuntime;
    type PostSongInput;
    type PostSongVisualPolicy;

    fn init_evaluation_summary(runtime: Self::PostSongRuntime) -> Self::EvaluationSummaryState;
    fn init_evaluation_summary_for_return(
        runtime: Self::PostSongRuntime,
        return_to: Self::Screen,
    ) -> Self::EvaluationSummaryState;
    fn evaluation_summary_color_index(state: &Self::EvaluationSummaryState) -> i32;
    fn set_evaluation_summary_color_index(
        state: &mut Self::EvaluationSummaryState,
        color_index: i32,
    );
    fn mark_evaluation_summary_rows_dirty(state: &mut Self::EvaluationSummaryState);
    fn sync_evaluation_summary_rows(
        state: &mut Self::EvaluationSummaryState,
        stages: PostSelectStageView<'_>,
    );
    fn update_evaluation_summary(state: &mut Self::EvaluationSummaryState, delta_time: f32);
    fn handle_evaluation_summary_input(
        state: &mut Self::EvaluationSummaryState,
        num_stages: usize,
        input: &Self::PostSongInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_evaluation_summary_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::EvaluationSummaryState,
        stages: PostSelectStageView<'_>,
        assets: &dyn AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    );

    fn init_initials(runtime: Self::PostSongRuntime) -> Self::InitialsState;
    fn initials_color_index(state: &Self::InitialsState) -> i32;
    fn set_initials_color_index(state: &mut Self::InitialsState, color_index: i32);
    fn set_initials_highscore_lists(state: &mut Self::InitialsState, stages: &[StageSummary]);
    fn mark_initials_texts_dirty(state: &mut Self::InitialsState);
    fn sync_initials_texts(state: &mut Self::InitialsState, stages: PostSelectStageView<'_>);
    fn update_initials(
        state: &mut Self::InitialsState,
        delta_time: f32,
        effects: &mut Vec<ThemeEffect<Self::Screen, Self::RuntimeRequest>>,
    );
    fn handle_initials_input(
        state: &mut Self::InitialsState,
        input: &Self::PostSongInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_initials_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::InitialsState,
        assets: &dyn AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    );

    fn init_gameover(runtime: Self::PostSongRuntime) -> Self::GameOverState;
    fn gameover_color_index(state: &Self::GameOverState) -> i32;
    fn set_gameover_color_index(state: &mut Self::GameOverState, color_index: i32);
    fn sync_gameover_text(state: &mut Self::GameOverState, stages: &[StageSummary]);
    fn update_gameover(
        state: &mut Self::GameOverState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_gameover_input(
        state: &mut Self::GameOverState,
        input: &Self::PostSongInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_gameover_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::GameOverState,
        assets: &dyn AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    );
}

#[derive(Clone, Copy)]
pub struct SessionEndPolicy {
    pub summary_history: usize,
    pub summary_seconds: f32,
    pub summary_input_seconds: f32,
    pub game_over_seconds: f32,
    pub name_entry: TimedEntryPolicy,
}

pub struct SessionSummaryPage<'a> {
    pub session_style: crate::select_music::SessionStyleView,
    pub results: &'a SessionSummary,
    pub banners: &'a [Arc<str>],
    pub elapsed: f32,
    pub departure_elapsed: Option<f32>,
}

pub struct NameEntryPage<'a> {
    pub editor: &'a TimedNameEntry,
    pub diagonal: bool,
    pub wide: bool,
    pub records: [&'a [NameEntryRecord]; 2],
}

pub struct NameEntryRecord {
    pub title: Arc<str>,
    pub difficulty: Arc<str>,
    pub rank: u32,
    pub personal: bool,
}

pub trait SessionEndPresentation<A> {
    fn policy(&self) -> SessionEndPolicy;
    fn push_summary(
        &self,
        actors: &mut Vec<A>,
        assets: &dyn AssetView,
        page: SessionSummaryPage<'_>,
    );
    fn push_name_entry(&self, actors: &mut Vec<A>, page: NameEntryPage<'_>);
    fn push_game_over(&self, actors: &mut Vec<A>, elapsed: f32);
}
