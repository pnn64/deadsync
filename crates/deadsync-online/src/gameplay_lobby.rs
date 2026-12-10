//! Game-owned lobby readiness, input gating and stage start coordination.
//!
//! The host only exposes the game state and converts typed lobby actions to
//! application effects. Readiness and stage timing never depend on those effects.

use crate::lobbies::{self, GameplayLobbyWaitStatus, MachinePlayerStats, SyncedStart};
use deadsync_gameplay::{GameplayProfileData, GameplayRuntimeState};
use deadsync_input::{InputEvent, MenuLrChord, VirtualAction};
use deadsync_profile::{PlayerSide, player_side_index};
use std::sync::Arc;
use std::time::Instant;

pub const GAMEPLAY_SCREEN_NAME: &str = "ScreenGameplay";

/// A retained online snapshot shared by game logic and its presentation.
#[derive(Clone, Debug, PartialEq)]
pub struct LobbyRuntimeView {
    pub snapshot: Arc<lobbies::Snapshot>,
    pub reconnect_status_text: Option<String>,
    pub disconnect_hold_seconds: f32,
}

impl Default for LobbyRuntimeView {
    fn default() -> Self {
        Self {
            snapshot: Arc::default(),
            reconnect_status_text: None,
            disconnect_hold_seconds: lobbies::LOBBY_DISCONNECT_HOLD_SECONDS,
        }
    }
}

/// Network work emitted in the same order as the gameplay start decisions.
#[derive(Clone, Debug)]
pub enum GameplayLobbyAction {
    Disconnect,
    /// Report the stage's real-time lead-in for a synced start.
    SyncReady {
        preroll_us: i64,
    },
    UpdateMachineStats {
        p1_ready: bool,
        p2_ready: bool,
        p1_stats: Option<MachinePlayerStats>,
        p2_stats: Option<MachinePlayerStats>,
    },
}

/// The game decides which inputs reach the stage. A HUD toggle is also a
/// display notification for any presenter with a lobby HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameplayLobbyInput {
    PassThrough,
    Consumed,
    ToggleHud,
}

/// Statically bound state access and application-effect conversion.
pub trait GameplayLobbyHost: Sized {
    type Profile: GameplayProfileData;
    type OverlayActor;
    type CapturedActor;
    type StateDelta;
    type Effect;

    fn lobby_parts(&mut self) -> (&mut HostGame<Self>, &mut GameplayLobbySession);
    fn lobby_session(&self) -> &GameplayLobbySession;
    fn lobby_effect(action: GameplayLobbyAction) -> Self::Effect;
}

type HostGame<H> = GameplayRuntimeState<
    <H as GameplayLobbyHost>::Profile,
    <H as GameplayLobbyHost>::OverlayActor,
    <H as GameplayLobbyHost>::CapturedActor,
    <H as GameplayLobbyHost>::StateDelta,
>;

/// Per-stage lobby policy with one authoritative retained online snapshot.
///
/// Local sides are captured when the stage is constructed. Live snapshot
/// refreshes never turn an offline stage into a lobby stage, and never pause a
/// stage after its music has started.
#[derive(Debug)]
pub struct GameplayLobbySession {
    runtime_view: LobbyRuntimeView,
    live_runtime: bool,
    joined_sides: [bool; 2],
    player_side: PlayerSide,
    music_started: bool,
    sync_ready_sent: bool,
    synced_start: Option<SyncedStart>,
    start_logged: bool,
    ready: [bool; 2],
    disconnect_holds: [Option<Instant>; 2],
    hud_chords: [MenuLrChord; 2],
}

impl GameplayLobbySession {
    pub fn new(
        runtime_view: LobbyRuntimeView,
        joined_sides: [bool; 2],
        player_side: PlayerSide,
    ) -> Self {
        Self {
            live_runtime: runtime_view.snapshot.joined_lobby.is_some(),
            runtime_view,
            joined_sides,
            player_side,
            music_started: false,
            sync_ready_sent: false,
            synced_start: None,
            start_logged: false,
            ready: [false; 2],
            disconnect_holds: [None; 2],
            hud_chords: [MenuLrChord::default(); 2],
        }
    }

    #[inline]
    pub const fn runtime_view(&self) -> &LobbyRuntimeView {
        &self.runtime_view
    }

    /// Replace the retained online view while preserving the stage's local sides.
    pub fn sync_runtime_view(&mut self, view: LobbyRuntimeView) {
        self.runtime_view = view;
    }

    #[inline]
    pub const fn uses_live_runtime(&self) -> bool {
        self.live_runtime
    }

    #[inline]
    pub const fn music_started(&self) -> bool {
        self.music_started
    }

    /// The schedule used for this stage's music, if it started in sync.
    #[inline]
    pub const fn synced_start(&self) -> Option<SyncedStart> {
        self.synced_start
    }

    /// Log, once, when a synced stage actually started. `start_nanos` is the
    /// local device time of the music stream's first frame.
    pub fn log_synced_start(&mut self, start_nanos: u64, skipped_frames: u64) {
        let Some(plan) = self.synced_start else {
            return;
        };
        if std::mem::replace(&mut self.start_logged, true) {
            return;
        }
        let start_us = (start_nanos / 1000) as i64;
        deadlib_log::info!(
            "SYNC started id={} actual_server_us={} error_us={} skipped_frames={}",
            plan.id,
            plan.heard_server_us(start_us + plan.preroll_us, plan.clock_offset_us),
            start_us - plan.target_local_us,
            skipped_frames
        );
    }

    pub fn ready_sides(&self) -> [bool; 2] {
        [
            self.local_side_is_active(PlayerSide::P1) && self.ready[0],
            self.local_side_is_active(PlayerSide::P2) && self.ready[1],
        ]
    }

    pub fn local_players_ready(&self) -> bool {
        let ready = self.ready_sides();
        let mut any_active = false;
        let mut all_ready = true;
        for (index, side) in [PlayerSide::P1, PlayerSide::P2].into_iter().enumerate() {
            if self.local_side_is_active(side) {
                any_active = true;
                all_ready &= ready[index];
            }
        }
        any_active && all_ready
    }

    pub fn waiting(&self) -> bool {
        if self.music_started {
            return false;
        }
        let Some(joined) = self.runtime_view.snapshot.joined_lobby.as_ref() else {
            return false;
        };
        self.runtime_view.reconnect_status_text.is_some()
            || lobbies::gameplay_lobby_wait_status(joined, GAMEPLAY_SCREEN_NAME)
                != GameplayLobbyWaitStatus::Ready
    }

    /// The longest active hold, retaining the native real-time clock behavior.
    pub fn disconnect_hold_elapsed(&self) -> Option<f32> {
        self.disconnect_hold_elapsed_with(|started_at| started_at.elapsed().as_secs_f32())
    }

    /// Deterministic counterpart for callers with a captured monotonic time.
    pub fn disconnect_hold_elapsed_at(&self, now: Instant) -> Option<f32> {
        self.disconnect_hold_elapsed_with(|started_at| {
            now.saturating_duration_since(started_at).as_secs_f32()
        })
    }

    fn disconnect_hold_elapsed_with(&self, elapsed: impl FnMut(Instant) -> f32) -> Option<f32> {
        self.disconnect_holds
            .into_iter()
            .flatten()
            .map(elapsed)
            .max_by(f32::total_cmp)
    }

    fn local_side_is_active(&self, side: PlayerSide) -> bool {
        side_is_active(self.joined_sides, self.player_side, side)
    }

    fn set_all_local_players_ready(&mut self, ready: bool) {
        self.ready = [
            self.local_side_is_active(PlayerSide::P1) && ready,
            self.local_side_is_active(PlayerSide::P2) && ready,
        ];
    }

    fn update_waiting_input(&mut self, event: &InputEvent) {
        let side = match event.action {
            VirtualAction::p1_start => Some(PlayerSide::P1),
            VirtualAction::p2_start => Some(PlayerSide::P2),
            _ => None,
        };
        if let Some(side) = side
            && self.local_side_is_active(side)
        {
            let index = player_side_index(side);
            if event.pressed {
                self.ready[index] = true;
                self.disconnect_holds[index] = Some(event.timestamp);
            } else {
                self.disconnect_holds[index] = None;
            }
        }
    }

    fn player_stats<P: GameplayProfileData, O, C, D>(
        &self,
        game: &GameplayRuntimeState<P, O, C, D>,
        side: PlayerSide,
    ) -> Option<MachinePlayerStats> {
        let player = if game.num_players() >= 2 {
            deadsync_profile::player_side_index(side)
        } else if game.num_players() == 0 || self.player_side != side {
            return None;
        } else {
            0
        };
        let blue_window_ms = game.player_blue_window_ms(player);
        let ex_data = game.display_ex_score_data(player, blue_window_ms);
        Some(MachinePlayerStats {
            judgments: Some(lobbies::LobbyJudgments {
                fantastic_plus: ex_data.counts.w0,
                fantastics: ex_data.counts.w1,
                excellents: ex_data.counts.w2,
                greats: ex_data.counts.w3,
                decents: ex_data.counts.w4,
                way_offs: ex_data.counts.w5,
                misses: ex_data.counts.miss,
                total_steps: ex_data.total_steps,
                mines_hit: ex_data.mines_hit,
                total_mines: ex_data.mines_total,
                holds_held: ex_data.holds_held,
                total_holds: ex_data.holds_total,
                rolls_held: ex_data.rolls_held,
                total_rolls: ex_data.rolls_total,
            }),
            // Each participant retains its own score, judgments and EX score.
            score: Some((game.participant_display_itg_score_percent(player) * 100.0) as f32),
            ex_score: Some(game.display_ex_score_percent(player, blue_window_ms) as f32),
        })
    }

    fn machine_state_action<P: GameplayProfileData, O, C, D>(
        &self,
        game: &GameplayRuntimeState<P, O, C, D>,
    ) -> Option<GameplayLobbyAction> {
        if !lobbies::can_update_machine_state(&self.runtime_view.snapshot) {
            return None;
        }
        let [p1_ready, p2_ready] = self.ready_sides();
        Some(GameplayLobbyAction::UpdateMachineStats {
            p1_ready,
            p2_ready,
            p1_stats: self.player_stats(game, PlayerSide::P1),
            p2_stats: self.player_stats(game, PlayerSide::P2),
        })
    }
}

fn side_is_active(joined: [bool; 2], fallback_side: PlayerSide, side: PlayerSide) -> bool {
    if joined == [false, false] {
        fallback_side == side
    } else {
        joined[player_side_index(side)]
    }
}

/// Reset readiness on entry and start immediately only for an offline stage.
pub fn on_enter<H: GameplayLobbyHost>(host: &mut H) {
    let (game, lobby) = host.lobby_parts();
    lobby.on_enter(game);
}

impl GameplayLobbySession {
    /// Start a game stage using only its simulation and retained lobby state.
    pub fn on_enter<P: GameplayProfileData, O, C, D>(
        &mut self,
        game: &mut GameplayRuntimeState<P, O, C, D>,
    ) {
        self.music_started = false;
        self.sync_ready_sent = false;
        self.synced_start = None;
        self.start_logged = false;
        self.set_all_local_players_ready(false);
        self.disconnect_holds = [None; 2];
        if lobbies::gameplay_lobby_wait_required(self.runtime_view.snapshot.joined_lobby.as_ref()) {
            lobbies::set_gameplay_waiting(true);
            return;
        }
        self.set_all_local_players_ready(true);
        game.start_stage_music();
        self.music_started = true;
    }

    /// Emit lobby work and report whether the stage can advance.
    pub fn prepare_update<P: GameplayProfileData, O, C, D>(
        &mut self,
        game: &mut GameplayRuntimeState<P, O, C, D>,
        emit: impl FnMut(GameplayLobbyAction),
    ) -> bool {
        prepare_update_with_elapsed(game, self, emit, |started_at| {
            started_at.elapsed().as_secs_f32()
        })
    }

    /// Consume input while waiting for readiness.
    pub fn handle_input(&mut self, event: &InputEvent) -> bool {
        if !self.waiting() {
            return false;
        }
        self.update_waiting_input(event);
        true
    }

    pub fn route_input(&mut self, event: &InputEvent) -> GameplayLobbyInput {
        self.route_input_with_sides(event, self.joined_sides, self.player_side)
    }

    /// Allow hosts that refresh their full screen view to supply its current
    /// HUD sides. Lobby readiness still uses the stage's original participants.
    pub fn route_input_with_sides(
        &mut self,
        event: &InputEvent,
        joined_sides: [bool; 2],
        fallback_side: PlayerSide,
    ) -> GameplayLobbyInput {
        if self.handle_input(event) {
            self.hud_chords = [MenuLrChord::default(); 2];
            return GameplayLobbyInput::Consumed;
        }
        if self.runtime_view.snapshot.joined_lobby.is_none() {
            self.hud_chords = [MenuLrChord::default(); 2];
            return GameplayLobbyInput::PassThrough;
        }
        // Only dedicated menu buttons participate. Dance arrows go to the chart.
        let side = match event.action {
            VirtualAction::p1_menu_left | VirtualAction::p1_menu_right => PlayerSide::P1,
            VirtualAction::p2_menu_left | VirtualAction::p2_menu_right => PlayerSide::P2,
            _ => return GameplayLobbyInput::PassThrough,
        };
        if side_is_active(joined_sides, fallback_side, side)
            && self.hud_chords[player_side_index(side)].update(event)
        {
            GameplayLobbyInput::ToggleHud
        } else {
            GameplayLobbyInput::PassThrough
        }
    }
}

/// Prepare a gameplay frame, using real elapsed time only for retained holds.
///
/// Starting music queues an audio command. The shell must drain it before
/// sampling the stream clock for the deterministic gameplay update.
pub fn prepare_update<H: GameplayLobbyHost>(host: &mut H, effects: &mut Vec<H::Effect>) -> bool {
    prepare_update_with_actions(host, |action| effects.push(H::lobby_effect(action)))
}

/// Prepare the frame and emit game-owned lobby actions in source order.
pub fn prepare_update_with_actions<H: GameplayLobbyHost>(
    host: &mut H,
    emit: impl FnMut(GameplayLobbyAction),
) -> bool {
    let (game, lobby) = host.lobby_parts();
    lobby.prepare_update(game, emit)
}

/// The same frame boundary with an explicit monotonic time for deterministic use.
pub fn prepare_update_at<H: GameplayLobbyHost>(
    host: &mut H,
    effects: &mut Vec<H::Effect>,
    now: Instant,
) -> bool {
    let (game, lobby) = host.lobby_parts();
    prepare_update_with_elapsed(
        game,
        lobby,
        |action| effects.push(H::lobby_effect(action)),
        |started_at| now.saturating_duration_since(started_at).as_secs_f32(),
    )
}

fn prepare_update_with_elapsed<P: GameplayProfileData, O, C, D>(
    game: &mut GameplayRuntimeState<P, O, C, D>,
    lobby: &mut GameplayLobbySession,
    mut emit: impl FnMut(GameplayLobbyAction),
    elapsed: impl FnMut(Instant) -> f32,
) -> bool {
    if !lobby.music_started {
        if lobby
            .disconnect_hold_elapsed_with(elapsed)
            .is_some_and(|elapsed| elapsed >= lobby.runtime_view.disconnect_hold_seconds)
        {
            lobby.disconnect_holds = [None; 2];
            emit(GameplayLobbyAction::Disconnect);
            lobbies::apply_local_lobby_disconnect(Arc::make_mut(&mut lobby.runtime_view.snapshot));
            lobby.runtime_view.reconnect_status_text = None;
        }

        // The server must have the preroll before it sees us ready. Send it
        // again after a reconnect.
        if !lobbies::can_update_machine_state(&lobby.runtime_view.snapshot) {
            lobby.sync_ready_sent = false;
        } else if !lobby.sync_ready_sent {
            emit(GameplayLobbyAction::SyncReady {
                preroll_us: stage_preroll_us(game),
            });
            lobby.sync_ready_sent = true;
        }
        if let Some(action) = lobby.machine_state_action(game) {
            emit(action);
        }
        if lobby.waiting() {
            return false;
        }

        lobby.disconnect_holds = [None; 2];
        lobby.set_all_local_players_ready(true);
        lobby.synced_start = lobby
            .runtime_view
            .snapshot
            .joined_lobby
            .as_ref()
            .and_then(|joined| joined.sync_start)
            .and_then(|start| {
                lobbies::take_synced_start(
                    start,
                    game.global_offset_seconds(),
                    stage_preroll_us(game),
                )
            });
        if lobby.synced_start.is_none() {
            deadlib_log::info!(
                "SYNC unsynced start: {}",
                if lobbies::clock_estimate().is_none() {
                    "no clock estimate"
                } else if lobby
                    .runtime_view
                    .snapshot
                    .joined_lobby
                    .as_ref()
                    .is_none_or(|joined| joined.sync_start.is_none())
                {
                    "server sent no syncStart"
                } else {
                    "syncStart stale, too far ahead or already used"
                }
            );
        }
        if let Some(plan) = lobby.synced_start {
            deadlib_log::info!(
                "SYNC scheduled id={} song_zero_server_us={} target_local_us={} global_offset_ms={:.3} preroll_ms={:.3}",
                plan.id,
                plan.song_zero_server_us,
                plan.target_local_us,
                plan.global_offset_us as f64 / 1000.0,
                plan.preroll_us as f64 / 1000.0
            );
        }
        game.start_stage_music_at(
            lobby
                .synced_start
                .and_then(|plan| u64::try_from(plan.target_local_us).ok())
                .map(|us| us.saturating_mul(1000)),
        );
        lobby.music_started = true;
        lobbies::set_gameplay_waiting(false);
    }

    if let Some(action) = lobby.machine_state_action(game) {
        emit(action);
    }
    true
}

fn stage_preroll_us<P: GameplayProfileData, O, C, D>(
    game: &GameplayRuntimeState<P, O, C, D>,
) -> i64 {
    (f64::from(game.stage_music_preroll_seconds()) * 1e6).round() as i64
}

/// Consume all input while waiting, applying Start edges only to active sides.
pub fn handle_input<H: GameplayLobbyHost>(host: &mut H, event: &InputEvent) -> bool {
    host.lobby_parts().1.handle_input(event)
}

/// Replace the single retained online view without changing the stage's sides.
pub fn sync_runtime_view<H: GameplayLobbyHost>(host: &mut H, view: LobbyRuntimeView) {
    host.lobby_parts().1.sync_runtime_view(view);
}

/// Offline stages skip snapshot/reconnect polling for their entire lifetime.
pub fn uses_live_runtime<H: GameplayLobbyHost>(host: &H) -> bool {
    host.lobby_session().uses_live_runtime()
}

#[cfg(test)]
#[path = "gameplay_lobby_tests.rs"]
mod tests;
