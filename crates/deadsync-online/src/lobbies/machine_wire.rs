//! Typed local lobby state, independent of the transitional dynamic hook.
use super::{PlayerSide, lobby_profile_name};
use deadlib_serialize::{
    json::{self, Encode, Writer},
    json_decode_value_struct, json_field,
};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LobbyJudgments {
    pub fantastic_plus: u32,
    pub fantastics: u32,
    pub excellents: u32,
    pub greats: u32,
    pub decents: u32,
    pub way_offs: u32,
    pub misses: u32,
    pub total_steps: u32,
    pub mines_hit: u32,
    pub total_mines: u32,
    pub holds_held: u32,
    pub total_holds: u32,
    pub rolls_held: u32,
    pub total_rolls: u32,
}

json_decode_value_struct!(impl<'a> LobbyJudgments, "LobbyJudgments", {
    fantastic_plus: default => "fantasticPlus",
    fantastics: default => "fantastics",
    excellents: default => "excellents",
    greats: default => "greats",
    decents: default => "decents",
    way_offs: default => "wayOffs",
    misses: default => "misses",
    total_steps: default => "totalSteps",
    mines_hit: default => "minesHit",
    total_mines: default => "totalMines",
    holds_held: default => "holdsHeld",
    total_holds: default => "totalHolds",
    rolls_held: default => "rollsHeld",
    total_rolls: default => "totalRolls",
});

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MachinePlayerStats {
    pub judgments: Option<LobbyJudgments>,
    pub score: Option<f32>,
    pub ex_score: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LobbyMachinePlayer {
    pub player_id: String,
    pub profile_name: String,
    pub screen_name: String,
    pub ready: bool,
    pub judgments: Option<LobbyJudgments>,
    pub score: Option<f32>,
    pub ex_score: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LobbyMachineState {
    pub player1: Option<LobbyMachinePlayer>,
    pub player2: Option<LobbyMachinePlayer>,
}

#[must_use]
pub fn lobby_machine_player(
    player_id: &str,
    profile_name: &str,
    screen_name: &str,
    ready: bool,
    stats: Option<&MachinePlayerStats>,
) -> LobbyMachinePlayer {
    LobbyMachinePlayer {
        player_id: player_id.to_string(),
        profile_name: lobby_profile_name(profile_name),
        screen_name: screen_name.to_string(),
        ready,
        judgments: stats.and_then(|stats| stats.judgments.clone()),
        score: stats.and_then(|stats| stats.score),
        ex_score: stats.and_then(|stats| stats.ex_score),
    }
}

/// Construct the native machine payload, without allocating a JSON tree.
#[must_use]
pub fn lobby_machine_state_value(
    player1: Option<LobbyMachinePlayer>,
    player2: Option<LobbyMachinePlayer>,
) -> LobbyMachineState {
    LobbyMachineState { player1, player2 }
}

pub struct LocalLobbyPlayer<'a> {
    pub side: PlayerSide,
    pub display_name: &'a str,
    pub joined: bool,
    pub screen_name: &'a str,
    pub ready: bool,
    pub stats: Option<&'a MachinePlayerStats>,
}

#[must_use]
pub fn local_lobby_machine_state_value(
    p1: LocalLobbyPlayer<'_>,
    p2: LocalLobbyPlayer<'_>,
    session_side: PlayerSide,
) -> LobbyMachineState {
    if !(p1.joined || p2.joined) {
        return lobby_machine_state_value(
            (session_side == PlayerSide::P1).then(|| local_lobby_machine_player(p1)),
            (session_side == PlayerSide::P2).then(|| local_lobby_machine_player(p2)),
        );
    }

    lobby_machine_state_value(
        p1.joined.then(|| local_lobby_machine_player(p1)),
        p2.joined.then(|| local_lobby_machine_player(p2)),
    )
}

#[must_use]
pub fn local_lobby_machine_player(player: LocalLobbyPlayer<'_>) -> LobbyMachinePlayer {
    lobby_machine_player(
        lobby_player_id(player.side),
        player.display_name,
        player.screen_name,
        player.ready,
        player.stats,
    )
}

#[inline(always)]
#[must_use]
pub const fn lobby_player_id(side: PlayerSide) -> &'static str {
    match side {
        PlayerSide::P1 => "P1",
        PlayerSide::P2 => "P2",
    }
}

impl Encode for LobbyJudgments {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("fantasticPlus"), &self.fantastic_plus);
            object.field_name(json_field!("fantastics"), &self.fantastics);
            object.field_name(json_field!("excellents"), &self.excellents);
            object.field_name(json_field!("greats"), &self.greats);
            object.field_name(json_field!("decents"), &self.decents);
            object.field_name(json_field!("wayOffs"), &self.way_offs);
            object.field_name(json_field!("misses"), &self.misses);
            object.field_name(json_field!("totalSteps"), &self.total_steps);
            object.field_name(json_field!("minesHit"), &self.mines_hit);
            object.field_name(json_field!("totalMines"), &self.total_mines);
            object.field_name(json_field!("holdsHeld"), &self.holds_held);
            object.field_name(json_field!("totalHolds"), &self.total_holds);
            object.field_name(json_field!("rollsHeld"), &self.rolls_held);
            object.field_name(json_field!("totalRolls"), &self.total_rolls);
        });
    }
}

impl Encode for LobbyMachinePlayer {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("playerId"), &self.player_id);
            object.field_name(json_field!("profileName"), &self.profile_name);
            object.field_name(json_field!("screenName"), &self.screen_name);
            object.field_name(json_field!("ready"), &self.ready);
            object.field_name(json_field!("judgments"), &self.judgments);
            object.field_name(json_field!("score"), &self.score.map(f64::from));
            object.field_name(json_field!("exScore"), &self.ex_score.map(f64::from));
        });
    }
}

impl Encode for LobbyMachineState {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("player1"), &self.player1);
            object.field_name(json_field!("player2"), &self.player2);
        });
    }
}

/// A machine payload that can append one complete compact JSON value.
/// The normal provider uses the typed state; legacy/custom providers can
/// retain their existing insertion-ordered arbitrary Value payloads.
pub trait LobbyMachineWire {
    #[doc(hidden)]
    fn append_machine_json(&self, out: &mut String);
    #[doc(hidden)]
    fn machine_json_capacity(&self) -> usize;
}

impl LobbyMachineWire for LobbyMachineState {
    #[inline]
    fn append_machine_json(&self, out: &mut String) {
        json::append(out, self);
    }
    #[inline]
    fn machine_json_capacity(&self) -> usize {
        128 + (usize::from(self.player1.is_some()) + usize::from(self.player2.is_some())) * 384
    }
}
