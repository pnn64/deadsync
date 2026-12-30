use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::profile_picker::ProfilePickerScreenView;
use crate::select_music::{
    SelectCourseView, SelectMusicView, WHEEL_OUTGOING_BANNERS, WheelBannerFade,
};
use crate::views::PlaySelectionView;
use crate::{ThemeEffect, ThemeTransitions};
use deadlib_assets::AssetView;

/// Theme-neutral player summary shared by the pre-song selection screens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectFlowPlayerView {
    pub joined: bool,
    pub guest: bool,
    pub display_name: String,
    pub avatar_texture_key: Option<String>,
}

/// Theme-neutral session and machine state for Select Color, Style, and Mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectFlowHostView<Game, Style, Mode> {
    pub primary_side: usize,
    pub players: [SelectFlowPlayerView; 2],
    pub game: Game,
    pub play_style: Style,
    pub play_mode: Mode,
    pub premium_free_available: bool,
    pub color_index: i32,
}

pub trait ThemeSelectionFlow: ThemeTransitions {
    type SelectStyleState;
    type SelectModeState;
    type SelectColorState;
    type ProfileLoadState;
    type SelectFlowRuntime;
    type SelectFlowInput;
    type SelectFlowVisualPolicy;

    fn init_select_style(runtime: Self::SelectFlowRuntime) -> Self::SelectStyleState;
    fn select_style_color_index(state: &Self::SelectStyleState) -> i32;
    fn set_select_style_color_index(state: &mut Self::SelectStyleState, color_index: i32);
    fn sync_select_style_runtime(
        state: &mut Self::SelectStyleState,
        runtime: Self::SelectFlowRuntime,
    );
    fn set_select_style_selected_index(state: &mut Self::SelectStyleState, index: usize);
    fn update_select_style(
        state: &mut Self::SelectStyleState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_select_style_input(
        state: &mut Self::SelectStyleState,
        input: &Self::SelectFlowInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn with_select_style_view(
        state: &Self::SelectStyleState,
        draw: impl FnOnce(PlaySelectionView<'_>),
    );
    fn push_select_style_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectStyleState,
        visual_policy: Self::SelectFlowVisualPolicy,
    );

    fn init_select_mode(runtime: Self::SelectFlowRuntime) -> Self::SelectModeState;
    fn select_mode_color_index(state: &Self::SelectModeState) -> i32;
    fn set_select_mode_color_index(state: &mut Self::SelectModeState, color_index: i32);
    fn on_enter_select_mode(state: &mut Self::SelectModeState);
    fn set_select_mode_menu(
        state: &mut Self::SelectModeState,
        menu: &'static PlayModeMenu,
        preferred_difficulty: usize,
    );
    fn sync_select_mode_runtime(
        state: &mut Self::SelectModeState,
        runtime: Self::SelectFlowRuntime,
    );
    fn update_select_mode(
        state: &mut Self::SelectModeState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_select_mode_input(
        state: &mut Self::SelectModeState,
        input: &Self::SelectFlowInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn with_select_mode_view(
        state: &Self::SelectModeState,
        draw: impl FnOnce(PlaySelectionView<'_>),
    );
    fn push_select_mode_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectModeState,
        assets: &dyn AssetView,
        visual_policy: Self::SelectFlowVisualPolicy,
    );

    fn init_select_color(runtime: Self::SelectFlowRuntime) -> Self::SelectColorState;
    fn select_color_index(state: &Self::SelectColorState) -> i32;
    fn on_enter_select_color(state: &mut Self::SelectColorState);
    fn sync_select_color_runtime(
        state: &mut Self::SelectColorState,
        runtime: Self::SelectFlowRuntime,
    );
    fn update_select_color(state: &mut Self::SelectColorState, delta_time: f32);
    fn handle_select_color_input(
        state: &mut Self::SelectColorState,
        input: &Self::SelectFlowInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_select_color_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectColorState,
        alpha_multiplier: f32,
        visual_policy: Self::SelectFlowVisualPolicy,
    );

    fn init_profile_load() -> Self::ProfileLoadState;
    fn profile_load_color_index(state: &Self::ProfileLoadState) -> i32;
    fn set_profile_load_color_index(state: &mut Self::ProfileLoadState, color_index: i32);
    fn profile_load_elapsed_seconds(state: &Self::ProfileLoadState) -> f32;
    fn sync_profile_load_ready(state: &mut Self::ProfileLoadState, next: Self::Screen);
    fn update_profile_load(
        state: &mut Self::ProfileLoadState,
        delta_time: f32,
    ) -> Option<ThemeEffect<Self::Screen, Self::RuntimeRequest>>;
    fn handle_profile_load_input(
        state: &mut Self::ProfileLoadState,
        input: &Self::SelectFlowInput,
    ) -> ThemeEffect<Self::Screen, Self::RuntimeRequest>;
    fn push_profile_load_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::ProfileLoadState,
        visual_policy: Self::SelectFlowVisualPolicy,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaySelectionMode {
    Regular,
    Course,
    Free,
}

/// An authored entry into the shared play flow. An unavailable outcome remains
/// visible so a presentation can retain its layout without offering a false action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayModeMenuChoice {
    pub label: &'static str,
    pub mode: Option<PlaySelectionMode>,
    pub difficulty_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayModeMenu {
    pub choices: &'static [PlayModeMenuChoice],
}

pub type ProfilePickerRenderer<A> = fn(&mut Vec<A>, ProfilePickerScreenView<'_>, bool);

pub struct WheelMediaFrame<'a> {
    pub now: Instant,
    pub outgoing: [Option<WheelBannerFade<'a>>; WHEEL_OUTGOING_BANNERS],
    pub exit_elapsed: f32,
}

pub trait MusicWheelPresentation<A> {
    fn show_random_entries(&self) -> bool;
    fn banner_crossfade(&self) -> Option<Duration>;
    fn player_options_exit_seconds(&self) -> Option<f32>;
    fn enter_wheel(&mut self, now: Instant);
    fn confirm_wheel(&mut self, now: Instant);
    fn cancel_wheel_confirmation(&mut self);
    fn push_music(
        &self,
        actors: &mut Vec<A>,
        view: SelectMusicView<'_>,
        media: WheelMediaFrame<'_>,
    );
}

pub trait SelectionPresentation<A>: MusicWheelPresentation<A> {
    fn play_mode_menu(&self) -> Option<&'static PlayModeMenu> {
        None
    }
    fn enter_play_selection(&mut self);
    fn push_course(
        &self,
        actors: &mut Vec<A>,
        view: SelectCourseView<'_>,
        media: WheelMediaFrame<'_>,
    );
    fn profile_picker(&self) -> ProfilePickerRenderer<A>;
    fn push_play_selection(&mut self, actors: &mut Vec<A>, view: PlaySelectionView<'_>, now: f64);
    fn push_profile_load(&self, actors: &mut Vec<A>, label: &Arc<str>, elapsed: f32);
}
