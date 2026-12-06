//! Typed lobby machine state and signatures versus the preceding ordered Value construction.
#![cfg(feature = "lobby-outbound")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerSide {
    P1,
    P2,
}
#[path = "../../../crates/deadsync-online/src/lobbies/machine_wire.rs"]
mod native;
#[path = "../../../crates/deadsync-online/src/lobbies/outbound_wire.rs"]
#[allow(dead_code)]
mod wire;
#[allow(dead_code)]
mod old {
    use super::PlayerSide;
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    const LOBBY_PROFILE_PREFIX: &str = "[DS] ";
    #[must_use]
    pub fn lobby_profile_name(name: &str) -> String {
        let parts = lobby_profile_name_parts(name);
        let mut out = String::with_capacity(parts.prefix.len() + parts.body.len());
        out.push_str(parts.prefix);
        out.push_str(parts.body);
        out
    }

    struct LobbyProfileNameParts<'a> {
        prefix: &'static str,
        body: &'a str,
    }

    fn lobby_profile_name_parts(name: &str) -> LobbyProfileNameParts<'_> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return LobbyProfileNameParts {
                prefix: LOBBY_PROFILE_PREFIX,
                body: "Player",
            };
        }
        if trimmed
            .get(..4)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("[DS]"))
        {
            LobbyProfileNameParts {
                prefix: "",
                body: trimmed,
            }
        } else {
            LobbyProfileNameParts {
                prefix: LOBBY_PROFILE_PREFIX,
                body: trimmed,
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
    #[serde(rename_all = "camelCase")]
    pub struct LobbyJudgments {
        #[serde(default)]
        pub fantastic_plus: u32,
        #[serde(default)]
        pub fantastics: u32,
        #[serde(default)]
        pub excellents: u32,
        #[serde(default)]
        pub greats: u32,
        #[serde(default)]
        pub decents: u32,
        #[serde(default)]
        pub way_offs: u32,
        #[serde(default)]
        pub misses: u32,
        #[serde(default)]
        pub total_steps: u32,
        #[serde(default)]
        pub mines_hit: u32,
        #[serde(default)]
        pub total_mines: u32,
        #[serde(default)]
        pub holds_held: u32,
        #[serde(default)]
        pub total_holds: u32,
        #[serde(default)]
        pub rolls_held: u32,
        #[serde(default)]
        pub total_rolls: u32,
    }

    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct MachinePlayerStats {
        pub judgments: Option<LobbyJudgments>,
        pub score: Option<f32>,
        pub ex_score: Option<f32>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LobbyMachinePlayer {
        pub player_id: String,
        pub profile_name: String,
        pub screen_name: String,
        pub ready: bool,
        pub judgments: Option<LobbyJudgments>,
        pub score: Option<f32>,
        #[serde(rename = "exScore")]
        pub ex_score: Option<f32>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize)]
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

    #[must_use]
    /// # Panics
    ///
    /// Panics if serialization of the generated value fails.
    pub fn lobby_machine_state_value(
        player1: Option<LobbyMachinePlayer>,
        player2: Option<LobbyMachinePlayer>,
    ) -> Value {
        // These players are owned: move their strings into the JSON object instead
        // of serializing through borrowed strings and copying each one.
        let mut object = serde_json::Map::with_capacity(2);
        object.insert(
            "player1".into(),
            player1.map_or(Value::Null, machine_player_value),
        );
        object.insert(
            "player2".into(),
            player2.map_or(Value::Null, machine_player_value),
        );
        Value::Object(object)
    }

    fn machine_player_value(player: LobbyMachinePlayer) -> Value {
        let mut object = serde_json::Map::with_capacity(7);
        for (key, value) in [
            ("playerId", Value::String(player.player_id)),
            ("profileName", Value::String(player.profile_name)),
            ("screenName", Value::String(player.screen_name)),
            ("ready", Value::Bool(player.ready)),
            (
                "judgments",
                serde_json::to_value(player.judgments).expect("serialize lobby judgments"),
            ),
            (
                "score",
                serde_json::to_value(player.score).expect("serialize lobby score"),
            ),
            (
                "exScore",
                serde_json::to_value(player.ex_score).expect("serialize lobby score"),
            ),
        ] {
            object.insert(key.into(), value);
        }
        Value::Object(object)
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
    ) -> Value {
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

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
    #[serde(rename_all = "camelCase")]
    pub struct LobbySongInfo {
        #[serde(default)]
        pub song_path: String,
        #[serde(default)]
        pub title: Option<String>,
        #[serde(default)]
        pub artist: Option<String>,
        #[serde(rename = "songLength", default)]
        pub song_length_seconds: Option<f32>,
        #[serde(default)]
        pub chart_hash: Option<String>,
        #[serde(default)]
        pub chart_type: Option<String>,
        #[serde(default)]
        pub chart_label: Option<String>,
        #[serde(default)]
        pub rate: Option<f32>,
    }
}

#[path = "lobby_support/ordered.rs"]
mod ordered_reference;
use native::LobbyMachineWire;
use old::{LobbySongInfo, lobby_profile_name};
use ordered_reference::native_value;
use serde_json::{Value, json};

macro_rules! stats {
    ($m:ident, $seed:expr, $score:expr, $ex:expr, $judgments:expr) => {{
        let n: u32 = $seed;
        $m::MachinePlayerStats {
            judgments: $judgments.then(|| $m::LobbyJudgments {
                fantastic_plus: n,
                fantastics: n.wrapping_mul(2),
                excellents: n.rotate_left(4),
                greats: n % 7,
                decents: n % 4,
                way_offs: n % 19,
                misses: n % 3,
                total_steps: n.wrapping_add(1000),
                mines_hit: n % 9,
                total_mines: n % 17,
                holds_held: n % 50,
                total_holds: n % 53,
                rolls_held: n % 28,
                total_rolls: n % 31,
            }),
            score: $score,
            ex_score: $ex,
        }
    }};
}
macro_rules! local {
    ($m:ident,$name1:expr,$name2:expr,$joined:expr,$active:expr,$screen:expr,$ready:expr,$stats1:expr,$stats2:expr) => {{
        $m::local_lobby_machine_state_value(
            $m::LocalLobbyPlayer {
                side: PlayerSide::P1,
                display_name: $name1,
                joined: $joined[0],
                screen_name: $screen,
                ready: $ready[0],
                stats: $stats1,
            },
            $m::LocalLobbyPlayer {
                side: PlayerSide::P2,
                display_name: $name2,
                joined: $joined[1],
                screen_name: $screen,
                ready: $ready[1],
                stats: $stats2,
            },
            $active,
        )
    }};
}
fn compare(expected: &Value, actual: &native::LobbyMachineState) {
    let expected_native = native_value(expected);
    assert_eq!(
        serde_json::to_string(expected).unwrap(),
        deadlib_serialize::json::to_string(actual)
    );
    assert_eq!(
        serde_json::to_string_pretty(expected).unwrap(),
        deadlib_serialize::json::to_string_pretty(actual)
    );
    assert_eq!(
        wire::update_machine_text(&expected_native),
        wire::update_machine_text(actual)
    );
    assert_eq!(
        wire::create_lobby_text(&expected_native, "P\"\\\u{0}\u{e9}"),
        wire::create_lobby_text(actual, "P\"\\\u{0}\u{e9}")
    );
    assert_eq!(
        wire::join_lobby_text(&expected_native, "R\u{1f3b5}", "PASS"),
        wire::join_lobby_text(actual, "R\u{1f3b5}", "PASS")
    );
    assert_eq!(
        wire::machine_state_signature("ROOM", &expected_native),
        wire::machine_state_signature("ROOM", actual)
    );
    assert_eq!(
        wire::machine_state_signature("R|\u{1f3b5}", &expected_native),
        wire::machine_state_signature("R|\u{1f3b5}", actual)
    );
}
#[test]
fn direct_machine_writer_matches_all_joined_and_active_side_combinations() {
    let names = [
        "Alice",
        "  [ds] Bob  ",
        "",
        " \u{2003}\t  ",
        "\u{e9}\u{1f3b5}",
        "[DS] already",
        "\"\\\u{0}\n",
        "[D\u{1f3b5}]",
        "[DS]",
        "[dS]   name",
    ];
    let a = stats!(old, 123, Some(99.15), Some(f32::NAN), true);
    let b = stats!(native, 123, Some(99.15), Some(f32::NAN), true);
    let a2 = stats!(old, u32::MAX, Some(-0.0), Some(f32::INFINITY), true);
    let b2 = stats!(native, u32::MAX, Some(-0.0), Some(f32::INFINITY), true);
    for joined in [[false, false], [true, false], [false, true], [true, true]] {
        for active in [PlayerSide::P1, PlayerSide::P2] {
            for ready in [[false, false], [true, false], [false, true], [true, true]] {
                for (i, name) in names.iter().enumerate() {
                    let name2 = names[names.len() - 1 - i];
                    for present in 0..4 {
                        let old = local!(
                            old,
                            name,
                            name2,
                            joined,
                            active,
                            "ScreenGameplay",
                            ready,
                            (present & 1 != 0).then_some(&a),
                            (present & 2 != 0).then_some(&a2)
                        );
                        let new = local!(
                            native,
                            name,
                            name2,
                            joined,
                            active,
                            "ScreenGameplay",
                            ready,
                            (present & 1 != 0).then_some(&b),
                            (present & 2 != 0).then_some(&b2)
                        );
                        compare(&old, &new);
                    }
                }
            }
        }
    }
    compare(
        &old::lobby_machine_state_value(None, None),
        &native::lobby_machine_state_value(None, None),
    );
    let long = "\"\\\u{e9}\u{1f3b5}\u{0}\n".repeat(300);
    let old = local!(
        old,
        &long,
        &long,
        [true, true],
        PlayerSide::P1,
        &long,
        [true, false],
        Some(&a),
        Some(&a2)
    );
    let new = local!(
        native,
        &long,
        &long,
        [true, true],
        PlayerSide::P1,
        &long,
        [true, false],
        Some(&b),
        Some(&b2)
    );
    compare(&old, &new);
}
#[test]
fn numeric_fields_preserve_exact_widening_and_null_semantics() {
    let mut state = 0x4fa17b2c76543210u64;
    for i in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let score = (i & 1 != 0).then(|| f32::from_bits(state as u32));
        let ex = (i & 2 != 0).then(|| f32::from_bits((state >> 32) as u32));
        let a = stats!(old, state as u32, score, ex, i & 4 != 0);
        let b = stats!(native, state as u32, score, ex, i & 4 != 0);
        let expected = old::lobby_machine_state_value(
            Some(old::lobby_machine_player(
                "P1",
                "Alice",
                "ScreenGameplay",
                true,
                Some(&a),
            )),
            None,
        );
        let actual = native::lobby_machine_state_value(
            Some(native::lobby_machine_player(
                "P1",
                "Alice",
                "ScreenGameplay",
                true,
                Some(&b),
            )),
            None,
        );
        compare(&expected, &actual);
    }
}
#[test]
fn typed_and_legacy_custom_signatures_interoperate_without_order_loss() {
    let typed = native::lobby_machine_state_value(
        Some(native::lobby_machine_player(
            "P1",
            "Alice",
            "ScreenGameplay",
            true,
            None,
        )),
        None,
    );
    let legacy = old::lobby_machine_state_value(
        Some(old::lobby_machine_player(
            "P1",
            "Alice",
            "ScreenGameplay",
            true,
            None,
        )),
        None,
    );
    let mut cache = wire::MachineStateSignatureCache::default();
    assert!(!cache.prepare("ROOM", &typed));
    cache.commit_prepared();
    assert!(cache.prepare("ROOM", &native_value(&legacy)));
    let mut reordered = serde_json::Map::new();
    reordered.insert("player2".into(), Value::Null);
    reordered.insert("player1".into(), legacy["player1"].clone());
    let reordered = Value::Object(reordered);
    assert!(!cache.prepare("ROOM", &native_value(&reordered)));
    cache.commit_prepared();
    assert!(!cache.prepare("ROOM", &typed));
    cache.commit_prepared();
    assert!(cache.prepare("ROOM", &native_value(&legacy)));
    cache.invalidate();
    assert!(!cache.prepare("ROOM", &typed));
    let arbitrary = json!({"z":["\u{e9}",1,true,null],"a":{"second":2,"first":1}});
    assert_eq!(
        wire::update_machine_text(&native_value(&arbitrary)),
        serde_json::to_string(&json!({"event":"updateMachine","data":{"machine":arbitrary}}))
            .unwrap()
    );
    assert_eq!(
        wire::machine_state_signature("ROOM", &native_value(&arbitrary)),
        format!("ROOM|{arbitrary}")
    );
}
#[test]
fn default_runtime_machine_construction_has_no_value_tree() {
    let parent = include_str!("../../../crates/deadsync-online/src/lobbies.rs");
    let production = parent.split("#[cfg(test)]").next().unwrap();
    let machine = include_str!("../../../crates/deadsync-online/src/lobbies/machine_wire.rs");
    assert!(machine.contains("impl Encode for LobbyMachineState"));
    assert!(!machine.contains("serde_json::"));
    assert!(!production.contains("fn machine_player_value"));
    assert!(!production.contains("serde_json::to_value"));
    assert!(production.contains("fn machine_state_value(&self) -> LobbyMachineState"));
    assert!(production.contains("local_machine_state: None"));
    assert!(production.contains("runtime_local_lobby_machine_state_value"));
    assert!(production.contains("local_machine_state: Some(local_machine_state)"));
}
