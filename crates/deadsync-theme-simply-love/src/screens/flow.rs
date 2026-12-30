use deadsync_input::VirtualAction;
use deadsync_profile::{
    PLAYER_SLOTS, PlayStyle, PlayerSide, joined_player_mask, late_join_play_style,
    player_side_index,
};
pub use deadsync_profile_gameplay::stage_charts::{
    SelectMusicJoinContext, SelectMusicJoinPlan, select_music_join_plan,
};
use deadsync_theme::Screen;

pub(crate) const fn screen_id(screen: Screen) -> deadsync_theme::ThemeScreenId {
    deadsync_theme::ThemeScreenId::new(match screen {
        Screen::Menu => "simply-love/menu",
        Screen::Gameplay => "simply-love/gameplay",
        Screen::Practice => "simply-love/practice",
        Screen::Options => "simply-love/options",
        Screen::Credits => "simply-love/credits",
        Screen::ContentBrowser => "simply-love/content-browser",
        Screen::ManageLocalProfiles => "simply-love/manage-local-profiles",
        Screen::Init => "simply-love/init",
        Screen::Initials => "simply-love/initials",
        Screen::GameOver => "simply-love/game-over",
        Screen::Mappings => "simply-love/mappings",
        Screen::Input => "simply-love/input",
        Screen::SelectProfile => "simply-love/select-profile",
        Screen::GrooveStatsLogin => "simply-love/groovestats-login",
        Screen::ArrowCloudLogin => "simply-love/arrowcloud-login",
        Screen::SelectColor => "simply-love/select-color",
        Screen::SelectStyle => "simply-love/select-style",
        Screen::SelectPlayMode => "simply-love/select-play-mode",
        Screen::ProfileLoad => "simply-love/profile-load",
        Screen::SelectMusic => "simply-love/select-music",
        Screen::SelectCourse => "simply-love/select-course",
        Screen::Sandbox => "simply-love/sandbox",
        Screen::Evaluation => "simply-love/evaluation",
        Screen::EvaluationSummary => "simply-love/evaluation-summary",
        Screen::PlayerOptions => "simply-love/player-options",
        Screen::TestLights => "simply-love/test-lights",
        Screen::OverscanAdjustment => "simply-love/overscan-adjustment",
        Screen::ConfigurePads => "simply-love/configure-pads",
        Screen::SmxAssignPads => "simply-love/smx-assign-pads",
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileSelectionContext {
    pub preferred_difficulties: [usize; PLAYER_SLOTS],
    pub active_side: PlayerSide,
    pub fast_switch: bool,
    pub current_screen: Screen,
    pub show_groovestats_login: bool,
    pub show_arrowcloud_login: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileSelectionPlan {
    pub preferred_active: usize,
    pub preferred_p2: usize,
    pub refresh_select_music: bool,
    pub navigation_target: Option<Screen>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LateJoinContext {
    pub screen: Screen,
    pub screen_allows_join: bool,
    pub play_style: PlayStyle,
    pub joined: [bool; PLAYER_SLOTS],
}

#[must_use]
pub fn late_join_side(
    pressed: bool,
    action: VirtualAction,
    context: LateJoinContext,
) -> Option<PlayerSide> {
    if !pressed || !context.screen_allows_join {
        return None;
    }
    if !matches!(
        context.screen,
        Screen::SelectColor
            | Screen::SelectStyle
            | Screen::SelectPlayMode
            | Screen::SelectMusic
            | Screen::SelectCourse
    ) {
        return None;
    }
    let side = match action {
        VirtualAction::p1_start => PlayerSide::P1,
        VirtualAction::p2_start => PlayerSide::P2,
        _ => return None,
    };
    let joined_mask = joined_player_mask(context.joined[0], context.joined[1]);
    late_join_play_style(context.play_style, joined_mask, side).map(|_| side)
}

#[must_use]
pub fn profile_selection_plan(context: ProfileSelectionContext) -> ProfileSelectionPlan {
    ProfileSelectionPlan {
        preferred_active: context.preferred_difficulties[player_side_index(context.active_side)],
        preferred_p2: context.preferred_difficulties[player_side_index(PlayerSide::P2)],
        refresh_select_music: context.fast_switch,
        navigation_target: profile_selection_target(
            context.current_screen,
            context.fast_switch,
            context.show_groovestats_login,
            context.show_arrowcloud_login,
        ),
    }
}

#[must_use]
pub fn profile_selection_target(
    current_screen: Screen,
    fast_switch: bool,
    show_groovestats_login: bool,
    show_arrowcloud_login: bool,
) -> Option<Screen> {
    deadsync_core::session_flow::profile_selection_target(
        Screen::SESSION_SCREENS,
        Screen::PROFILE_LOGIN_SCREENS,
        current_screen,
        fast_switch,
        show_groovestats_login,
        show_arrowcloud_login,
    )
}

pub type SimplyLoveNavigationPlan =
    deadsync_core::session_flow::SessionNavigationPlan<Screen>;
pub use deadsync_core::session_flow::SessionNavigationPolicy as SimplyLoveNavigationPolicy;

/// Resolve Simply Love's optional startup and post-play screens.
#[must_use]
pub fn resolve_navigation(
    policy: SimplyLoveNavigationPolicy,
    from: Screen,
    requested: Screen,
    has_played_stages: bool,
) -> SimplyLoveNavigationPlan {
    deadsync_core::session_flow::resolve_navigation(
        Screen::SESSION_SCREENS,
        policy,
        from,
        requested,
        has_played_stages,
    )
}

#[inline(always)]
#[must_use]
pub const fn evaluation_summary_return_to(
    previous: Screen,
    pending_post_select_summary_exit: bool,
) -> Screen {
    if pending_post_select_summary_exit {
        return Screen::Initials;
    }
    match previous {
        Screen::SelectMusic => Screen::SelectMusic,
        Screen::SelectCourse => Screen::SelectCourse,
        _ => Screen::Initials,
    }
}

/// Whether Simply Love renders this screen's transition with actor tweens.
#[must_use]
pub const fn uses_actor_fade(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Menu
            | Screen::Options
            | Screen::ManageLocalProfiles
            | Screen::Mappings
            | Screen::Input
            | Screen::TestLights
            | Screen::OverscanAdjustment
            | Screen::SmxAssignPads
            | Screen::SelectColor
    )
}

/// Simply Love's exact actor-only transition pairs.
#[must_use]
pub const fn uses_actor_only_transition(from: Screen, to: Screen) -> bool {
    if matches!(from, Screen::Menu) {
        return !matches!(to, Screen::Menu | Screen::Init);
    }
    matches!(
        (from, to),
        (
            Screen::Options
                | Screen::SelectProfile
                | Screen::SelectColor,
            Screen::Menu
        ) | (
            Screen::SelectProfile,
            Screen::SelectColor | Screen::SelectStyle
        ) | (
            Screen::SelectStyle,
            Screen::SelectProfile | Screen::SelectColor
        ) | (Screen::SelectColor, Screen::SelectStyle)
            | (
                Screen::Options,
                Screen::Mappings
                    | Screen::TestLights
                    | Screen::OverscanAdjustment
                    | Screen::SmxAssignPads
                    | Screen::ManageLocalProfiles
            )
            | (
                Screen::Mappings
                    | Screen::TestLights
                    | Screen::OverscanAdjustment
                    | Screen::SmxAssignPads
                    | Screen::ManageLocalProfiles,
                Screen::Options
            )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_theme_scoped_and_unique() {
        let screens = [
            Screen::Menu,
            Screen::Gameplay,
            Screen::Practice,
            Screen::Options,
            Screen::Credits,
            Screen::ContentBrowser,
            Screen::ManageLocalProfiles,
            Screen::Init,
            Screen::Initials,
            Screen::GameOver,
            Screen::Mappings,
            Screen::Input,
            Screen::SelectProfile,
            Screen::GrooveStatsLogin,
            Screen::ArrowCloudLogin,
            Screen::SelectColor,
            Screen::SelectStyle,
            Screen::SelectPlayMode,
            Screen::ProfileLoad,
            Screen::SelectMusic,
            Screen::SelectCourse,
            Screen::Sandbox,
            Screen::Evaluation,
            Screen::EvaluationSummary,
            Screen::PlayerOptions,
            Screen::TestLights,
            Screen::OverscanAdjustment,
            Screen::ConfigurePads,
            Screen::SmxAssignPads,
        ];
        let mut ids = screens.map(|screen| screen_id(screen).as_str());
        ids.sort_unstable();
        assert!(ids.windows(2).all(|pair| pair[0] != pair[1]));
        assert!(ids.iter().all(|id| id.starts_with("simply-love/")));
    }

    #[test]
    fn compatibility_file_names_match_external_names() {
        assert_eq!(
            Screen::Menu.current_screen_file_name(),
            "ScreenTitleMenu"
        );
        assert_eq!(
            Screen::Evaluation.current_screen_file_name(),
            "ScreenEvaluationStage"
        );
        assert_eq!(
            Screen::ManageLocalProfiles.current_screen_file_name(),
            "ScreenOptionsManageProfiles"
        );
    }

    #[test]
    fn startup_flow_skips_disabled_screens() {
        let policy = SimplyLoveNavigationPolicy {
            show_select_profile: false,
            show_select_color: false,
            show_select_style: true,
            ..Default::default()
        };
        let plan = resolve_navigation(
            policy,
            Screen::Menu,
            Screen::SelectProfile,
            false,
        );
        assert_eq!(plan.target, Screen::SelectStyle);
        assert!(plan.initialize_session_side);
    }

    #[test]
    fn profile_selection_uses_prepared_player_values() {
        let plan = profile_selection_plan(ProfileSelectionContext {
            preferred_difficulties: [2, 5],
            active_side: PlayerSide::P2,
            fast_switch: true,
            current_screen: Screen::SelectProfile,
            show_groovestats_login: false,
            show_arrowcloud_login: false,
        });
        assert_eq!(plan.preferred_active, 5);
        assert_eq!(plan.preferred_p2, 5);
        assert_eq!(plan.navigation_target, Some(Screen::SelectMusic));
    }

    #[test]
    fn actor_transition_policy_is_theme_owned() {
        assert!(uses_actor_fade(Screen::Menu));
        assert!(!uses_actor_fade(Screen::SelectProfile));
        for target in [
            Screen::SelectProfile,
            Screen::SelectColor,
            Screen::SelectStyle,
            Screen::ProfileLoad,
            Screen::SelectMusic,
        ] {
            assert!(uses_actor_only_transition(Screen::Menu, target));
        }
        assert!(!uses_actor_only_transition(
            Screen::Gameplay,
            Screen::Evaluation,
        ));
        assert!(!uses_actor_only_transition(
            Screen::Menu,
            Screen::Init,
        ));
    }
}

impl deadsync_theme::selection::ThemeSelectionFlow for crate::SimplyLoveTheme {
    type SelectStyleState = crate::screens::select_style::State;
    type SelectModeState = crate::screens::select_mode::State;
    type SelectColorState = crate::screens::select_color::State;
    type ProfileLoadState = crate::screens::profile_load::State;
    type SelectFlowRuntime = crate::views::SelectFlowRuntimeView;
    type SelectFlowInput = deadsync_input::InputEvent;
    type SelectFlowVisualPolicy = crate::views::SimplyLoveVisualPolicyView;

    fn init_select_style(runtime: Self::SelectFlowRuntime) -> Self::SelectStyleState {
        crate::screens::select_style::init(runtime)
    }

    fn select_style_color_index(state: &Self::SelectStyleState) -> i32 {
        state.active_color_index
    }

    fn set_select_style_color_index(state: &mut Self::SelectStyleState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn sync_select_style_runtime(
        state: &mut Self::SelectStyleState,
        runtime: Self::SelectFlowRuntime,
    ) {
        crate::screens::select_style::sync_runtime_view(state, runtime);
    }

    fn set_select_style_selected_index(state: &mut Self::SelectStyleState, index: usize) {
        crate::screens::select_style::set_selected_index(state, index);
    }

    fn update_select_style(
        state: &mut Self::SelectStyleState,
        delta_time: f32,
    ) -> Option<crate::SimplyLoveEffect> {
        crate::screens::select_style::update(state, delta_time)
    }

    fn handle_select_style_input(
        state: &mut Self::SelectStyleState,
        input: &Self::SelectFlowInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::select_style::handle_input(state, input)
    }

    fn with_select_style_view(
        state: &Self::SelectStyleState,
        draw: impl FnOnce(deadsync_theme::views::PlaySelectionView<'_>),
    ) {
        crate::screens::select_style::with_play_selection_view(state, draw);
    }

    fn push_select_style_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectStyleState,
        visual_policy: Self::SelectFlowVisualPolicy,
    ) {
        crate::screens::select_style::push_actors(actors, state, visual_policy);
    }

    fn init_select_mode(runtime: Self::SelectFlowRuntime) -> Self::SelectModeState {
        crate::screens::select_mode::init(runtime)
    }

    fn select_mode_color_index(state: &Self::SelectModeState) -> i32 {
        state.active_color_index
    }

    fn set_select_mode_color_index(state: &mut Self::SelectModeState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn on_enter_select_mode(state: &mut Self::SelectModeState) {
        crate::screens::select_mode::on_enter(state);
    }

    fn set_select_mode_menu(
        state: &mut Self::SelectModeState,
        menu: &'static deadsync_theme::selection::PlayModeMenu,
        preferred_difficulty: usize,
    ) {
        crate::screens::select_mode::set_menu(state, menu, preferred_difficulty);
    }

    fn sync_select_mode_runtime(
        state: &mut Self::SelectModeState,
        runtime: Self::SelectFlowRuntime,
    ) {
        crate::screens::select_mode::sync_runtime_view(state, runtime);
    }

    fn update_select_mode(
        state: &mut Self::SelectModeState,
        delta_time: f32,
    ) -> Option<crate::SimplyLoveEffect> {
        crate::screens::select_mode::update(state, delta_time)
    }

    fn handle_select_mode_input(
        state: &mut Self::SelectModeState,
        input: &Self::SelectFlowInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::select_mode::handle_input(state, input)
    }

    fn with_select_mode_view(
        state: &Self::SelectModeState,
        draw: impl FnOnce(deadsync_theme::views::PlaySelectionView<'_>),
    ) {
        crate::screens::select_mode::with_play_selection_view(state, draw);
    }

    fn push_select_mode_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectModeState,
        assets: &dyn deadlib_assets::AssetView,
        visual_policy: Self::SelectFlowVisualPolicy,
    ) {
        crate::screens::select_mode::push_actors(actors, state, assets, visual_policy);
    }

    fn init_select_color(runtime: Self::SelectFlowRuntime) -> Self::SelectColorState {
        crate::screens::select_color::init(runtime)
    }

    fn select_color_index(state: &Self::SelectColorState) -> i32 {
        state.active_color_index
    }

    fn on_enter_select_color(state: &mut Self::SelectColorState) {
        crate::screens::select_color::on_enter(state);
    }

    fn sync_select_color_runtime(
        state: &mut Self::SelectColorState,
        runtime: Self::SelectFlowRuntime,
    ) {
        crate::screens::select_color::sync_runtime_view(state, runtime);
    }

    fn update_select_color(state: &mut Self::SelectColorState, delta_time: f32) {
        crate::screens::select_color::update(state, delta_time);
    }

    fn handle_select_color_input(
        state: &mut Self::SelectColorState,
        input: &Self::SelectFlowInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::select_color::handle_input(state, input)
    }

    fn push_select_color_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::SelectColorState,
        alpha_multiplier: f32,
        visual_policy: Self::SelectFlowVisualPolicy,
    ) {
        crate::screens::select_color::push_actors(actors, state, alpha_multiplier, visual_policy);
    }

    fn init_profile_load() -> Self::ProfileLoadState {
        crate::screens::profile_load::init()
    }

    fn profile_load_color_index(state: &Self::ProfileLoadState) -> i32 {
        state.active_color_index
    }

    fn set_profile_load_color_index(state: &mut Self::ProfileLoadState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn profile_load_elapsed_seconds(state: &Self::ProfileLoadState) -> f32 {
        crate::screens::profile_load::elapsed_seconds(state)
    }

    fn sync_profile_load_ready(state: &mut Self::ProfileLoadState, next: Self::Screen) {
        crate::screens::profile_load::sync_ready(state, next);
    }

    fn update_profile_load(
        state: &mut Self::ProfileLoadState,
        delta_time: f32,
    ) -> Option<crate::SimplyLoveEffect> {
        crate::screens::profile_load::update(state, delta_time)
    }

    fn handle_profile_load_input(
        state: &mut Self::ProfileLoadState,
        input: &Self::SelectFlowInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::profile_load::handle_input(state, input)
    }

    fn push_profile_load_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::ProfileLoadState,
        visual_policy: Self::SelectFlowVisualPolicy,
    ) {
        crate::screens::profile_load::push_actors(actors, state, visual_policy);
    }
}

impl deadsync_theme::post_game::ThemePostSong for crate::SimplyLoveTheme {
    type EvaluationSummaryState = crate::screens::evaluation_summary::State;
    type InitialsState = crate::screens::initials::State;
    type GameOverState = crate::screens::gameover::State;
    type PostSongRuntime = crate::views::PostSongRuntimeView;
    type PostSongInput = deadsync_input::InputEvent;
    type PostSongVisualPolicy = crate::views::SimplyLoveVisualPolicyView;

    fn init_evaluation_summary(runtime: Self::PostSongRuntime) -> Self::EvaluationSummaryState {
        crate::screens::evaluation_summary::init(runtime)
    }

    fn init_evaluation_summary_for_return(
        runtime: Self::PostSongRuntime,
        return_to: Self::Screen,
    ) -> Self::EvaluationSummaryState {
        crate::screens::evaluation_summary::init_for_return(runtime, return_to)
    }

    fn evaluation_summary_color_index(state: &Self::EvaluationSummaryState) -> i32 {
        state.active_color_index
    }

    fn set_evaluation_summary_color_index(
        state: &mut Self::EvaluationSummaryState,
        color_index: i32,
    ) {
        state.active_color_index = color_index;
    }

    fn mark_evaluation_summary_rows_dirty(state: &mut Self::EvaluationSummaryState) {
        crate::screens::evaluation_summary::mark_stage_rows_dirty(state);
    }

    fn sync_evaluation_summary_rows(
        state: &mut Self::EvaluationSummaryState,
        stages: deadsync_theme::post_game::PostSelectStageView<'_>,
    ) {
        crate::screens::evaluation_summary::sync_stage_rows(state, stages);
    }

    fn update_evaluation_summary(state: &mut Self::EvaluationSummaryState, delta_time: f32) {
        crate::screens::evaluation_summary::update(state, delta_time);
    }

    fn handle_evaluation_summary_input(
        state: &mut Self::EvaluationSummaryState,
        num_stages: usize,
        input: &Self::PostSongInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::evaluation_summary::handle_input(state, num_stages, input)
    }

    fn push_evaluation_summary_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::EvaluationSummaryState,
        stages: deadsync_theme::post_game::PostSelectStageView<'_>,
        assets: &dyn deadlib_assets::AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    ) {
        crate::screens::evaluation_summary::push_actors(
            actors,
            state,
            stages,
            assets,
            visual_policy,
        );
    }

    fn init_initials(runtime: Self::PostSongRuntime) -> Self::InitialsState {
        crate::screens::initials::init(runtime)
    }

    fn initials_color_index(state: &Self::InitialsState) -> i32 {
        state.active_color_index
    }

    fn set_initials_color_index(state: &mut Self::InitialsState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn set_initials_highscore_lists(
        state: &mut Self::InitialsState,
        stages: &[deadsync_score::stage_stats::StageSummary],
    ) {
        crate::screens::initials::set_highscore_lists(state, stages);
    }

    fn mark_initials_texts_dirty(state: &mut Self::InitialsState) {
        crate::screens::initials::mark_stage_texts_dirty(state);
    }

    fn sync_initials_texts(
        state: &mut Self::InitialsState,
        stages: deadsync_theme::post_game::PostSelectStageView<'_>,
    ) {
        crate::screens::initials::sync_stage_texts(state, stages);
    }

    fn update_initials(
        state: &mut Self::InitialsState,
        delta_time: f32,
        effects: &mut Vec<crate::SimplyLoveEffect>,
    ) {
        crate::screens::initials::update(state, delta_time, effects);
    }

    fn handle_initials_input(
        state: &mut Self::InitialsState,
        input: &Self::PostSongInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::initials::handle_input(state, input)
    }

    fn push_initials_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::InitialsState,
        assets: &dyn deadlib_assets::AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    ) {
        crate::screens::initials::push_actors(actors, state, assets, visual_policy);
    }

    fn init_gameover(runtime: Self::PostSongRuntime) -> Self::GameOverState {
        crate::screens::gameover::init(runtime)
    }

    fn gameover_color_index(state: &Self::GameOverState) -> i32 {
        state.active_color_index
    }

    fn set_gameover_color_index(state: &mut Self::GameOverState, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn sync_gameover_text(
        state: &mut Self::GameOverState,
        stages: &[deadsync_score::stage_stats::StageSummary],
    ) {
        crate::screens::gameover::sync_text(state, stages);
    }

    fn update_gameover(
        state: &mut Self::GameOverState,
        delta_time: f32,
    ) -> Option<crate::SimplyLoveEffect> {
        crate::screens::gameover::update(state, delta_time)
    }

    fn handle_gameover_input(
        state: &mut Self::GameOverState,
        input: &Self::PostSongInput,
    ) -> crate::SimplyLoveEffect {
        crate::screens::gameover::handle_input(state, input)
    }

    fn push_gameover_actors(
        actors: &mut Vec<Self::Actor>,
        state: &Self::GameOverState,
        assets: &dyn deadlib_assets::AssetView,
        visual_policy: Self::PostSongVisualPolicy,
    ) {
        crate::screens::gameover::push_actors(actors, state, assets, visual_policy);
    }
}
