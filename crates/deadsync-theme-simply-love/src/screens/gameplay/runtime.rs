use super::*;

pub fn on_enter(state: &mut State) {
    gameplay_lobby::on_enter(&mut GameplayEffects(state));
}

pub const fn on_exit(state: &mut State) {
    state.presentation.smx_sensor_views = [None, None];
}

#[inline(always)]
pub fn sync_runtime_view(state: &mut State, view: GameplayRuntimeView) {
    if state.presentation.runtime_view.policy.scorebox_pane_filter != view.policy.scorebox_pane_filter {
        state.presentation.scorebox_plans = std::array::from_fn(|side| {
            gs_scorebox::GameplayScoreboxPlan::new_with_palette(
                state.presentation.scorebox_side_snapshot[side].as_ref(),
                state.presentation.scorebox_visible[side],
                view.policy.scorebox_pane_filter,
                state.presentation.judgment_palettes[side],
            )
        });
    }
    state.presentation.runtime_view = view;
}

/// Whether this stage entered Gameplay from a joined lobby and therefore needs
/// live lobby/reconnect snapshots until the stage ends.
#[inline(always)]
pub fn uses_live_lobby_runtime(state: &impl GameplayScreenView) -> bool {
    state.lobby().uses_live_runtime()
}

/// Refresh only the stage's live lobby state. Gameplay policy, play style,
/// joined sides, and player side are fixed at stage construction.
#[inline(always)]
pub fn sync_lobby_runtime_view(state: &mut State, lobby: crate::views::SimplyLoveLobbyRuntimeView) {
    gameplay_lobby::sync_runtime_view(&mut GameplayEffects(state), lobby);
}

impl GameplayPresentation {
    /// Replace completed boards by side and rebuild their cached text plans.
    pub fn sync_scoreboxes(
        &mut self,
        updates: [Option<score_data::CachedPlayerLeaderboardData>; MAX_PLAYERS],
    ) {
        for (side, update) in updates.into_iter().enumerate() {
            if let Some(snapshot) = update {
                self.scorebox_side_snapshot[side] = Some(snapshot);
                self.scorebox_plans[side] = gs_scorebox::GameplayScoreboxPlan::new_with_palette(
                    self.scorebox_side_snapshot[side].as_ref(),
                    self.scorebox_visible[side],
                    self.runtime_view.policy.scorebox_pane_filter,
                    self.judgment_palettes[side],
                );
            }
        }
    }
}

/// Compatibility wrapper for the game-owned lobby frame boundary.
pub fn prepare_update(state: &mut State, effects: &mut Vec<ThemeEffect>) -> bool {
    gameplay_lobby::prepare_update(&mut GameplayEffects(state), effects)
}

pub(crate) fn song_lua_transition_screen(
    name: Option<&str>,
) -> Result<crate::screens::Screen, String> {
    use crate::screens::Screen;
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return Ok(Screen::Evaluation);
    };
    Screen::from_song_lua_name(name).ok_or_else(|| format!("unsupported song Lua next screen {name}"))
}

/// Advances deterministic gameplay using the shell-prepared audio snapshot.
/// Runtime audio commands remain queued until the shell executes them.
pub fn update(
    state: &mut State, delta_time: f32, audio_snapshot: GameplayAudioSnapshot,
    uptime_seconds: f64, fallback_host_nanos: impl FnOnce() -> u64, effects: &mut Vec<ThemeEffect>,
) {
    update_with_input(state, delta_time, audio_snapshot, uptime_seconds, fallback_host_nanos, effects, |_| {});
}

/// Deliver frame-owned input after Update and before authored Draw, matching
/// native GameLoop. Device owners and deterministic replays share this phase.
pub fn update_with_input(
    state: &mut State,
    delta_time: f32,
    audio_snapshot: GameplayAudioSnapshot,
    uptime_seconds: f64,
    fallback_host_nanos: impl FnOnce() -> u64,
    effects: &mut Vec<ThemeEffect>,
    after_update_input: impl FnOnce(&mut State),
) {
    gameplay_session::update(
        &mut GameplayEffects(state),
        delta_time,
        audio_snapshot,
        uptime_seconds,
        fallback_host_nanos,
        effects,
        |host| after_update_input(host.0),
    );
}

pub(super) fn update_life_meter_visuals(
    game: &GameplayCoreState,
    visuals: &mut [LifeMeterVisual; MAX_PLAYERS],
    mut warning: Option<(f32, &mut [f32; MAX_PLAYERS])>,
    delta_time: f32,
) {
    for (index, (runtime, visual)) in game
        .players()
        .iter()
        .zip(visuals)
        .take(game.num_players())
        .enumerate()
    {
        let life = runtime.life;
        let dead = runtime.is_failing || life <= 0.0;
        visual.update(life, dead, delta_time);
        if let Some((threshold, seconds)) = warning.as_mut()
            && shows_life_warning(&game.profiles()[index], life, dead, *threshold)
        {
            seconds[index] += delta_time.max(0.0);
        }
    }
}

pub(super) fn shows_life_warning(profile: &GameplayProfile, life: f32, dead: bool, threshold: f32) -> bool {
    !dead && life < threshold && !profile.hide_lifebar && !profile.hide_danger
}

pub fn smx_sensor_pad_view(state: &impl GameplayScreenView, store_idx: usize) -> Option<SmxSensorPadView> {
    state.presentation().smx_sensor_views.get(store_idx).copied().flatten()
}

pub fn set_smx_sensor_pad_view(
    state: &mut State,
    store_idx: usize,
    view: Option<SmxSensorPadView>,
) {
    if let Some(slot) = state.presentation.smx_sensor_views.get_mut(store_idx) {
        *slot = view;
    }
}

pub fn heart_rate_generation(state: &impl GameplayScreenView) -> (u64, u64) {
    state.presentation().heart_rate_generation
}

pub fn set_heart_rate_view(state: &mut State, generation: (u64, u64), view: HeartRateView) {
    deadsync_theme::views::GameplayLivePresentation::sync_heart_rate(
        &mut state.presentation, generation, view,
    );
}

/// Refresh song-rate-derived presentation only on an explicit Practice rate
/// change. Ordinary gameplay never calls this from the frame loop.
pub fn sync_music_rate_text(stage: &ActiveGameplayStage, presentation: &mut GameplayPresentation) {
    let rate = stage.music_rate();
    let max_nps = std::array::from_fn(|player| stage.charts()[player].max_nps as f32);
    presentation.rate_text = cached_rate_text(rate);
    presentation.gameplay_stats_text.sync_music_rate(max_nps, rate);
}

pub fn runtime_profile_side(state: &impl GameplayScreenView, player_idx: usize) -> profile_data::PlayerSide {
    profile_side_from_gameplay(state.runtime_player_side(player_idx))
}

pub fn handle_input(state: &mut State, ev: &InputEvent, effects: &mut Vec<ThemeEffect>) {
    handle_input_with_device(state, ev, None, effects);
}

pub fn handle_input_with_device(
    state: &mut State,
    ev: &InputEvent,
    physical: Option<deadsync_input::PhysicalInput>,
    effects: &mut Vec<ThemeEffect>,
) {
    match state.lobby_session.route_input_with_sides(
        ev,
        state.presentation.runtime_view.joined,
        state.presentation.runtime_view.player_side,
    ) {
        GameplayLobbyInput::PassThrough => {
            gameplay_session::handle_input(&mut GameplayEffects(state), ev, physical, effects);
        }
        GameplayLobbyInput::ToggleHud => toggle_lobby_hud(state),
        GameplayLobbyInput::Consumed => {}
    }
}

pub const fn toggle_lobby_hud(state: &mut State) {
    state.presentation.lobby_hud_visibility.toggle();
}

/// Compatibility callback route for hardware and recorded native input owners.
pub fn handle_song_lua_input(state: &mut State, input: &deadsync_song_lua::SongLuaInputEvent<'_>) {
    state.stage.song_lua.input(&mut state.stage.gameplay, input);
}

