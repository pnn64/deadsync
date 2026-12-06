#![cfg(feature = "lobby-outbound")]
#![allow(dead_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerSide {
    P1,
    P2,
}
fn lobby_profile_name(name: &str) -> String {
    name.to_owned()
}

#[path = "../../../crates/deadsync-online/src/lobbies/machine_wire.rs"]
mod machine_wire;
use machine_wire::LobbyJudgments;
#[path = "../../../crates/deadsync-online/src/lobbies/inbound_wire.rs"]
mod native;
use old::{
    EVENT_CLIENT_DISCONNECTED, EVENT_LOBBY_LEFT, EVENT_LOBBY_SEARCHED, EVENT_LOBBY_STATE,
    EVENT_RESPONSE_STATUS,
};

// Snapshot from 135dd035c: the production two-stage Serde parser.
mod old {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    pub const EVENT_SEARCH_LOBBY: &str = "searchLobby";
    pub const EVENT_CREATE_LOBBY: &str = "createLobby";
    pub const EVENT_JOIN_LOBBY: &str = "joinLobby";
    pub const EVENT_LEAVE_LOBBY: &str = "leaveLobby";
    pub const EVENT_UPDATE_MACHINE: &str = "updateMachine";
    pub const EVENT_SELECT_SONG: &str = "selectSong";
    pub const EVENT_LOBBY_SEARCHED: &str = "lobbySearched";
    pub const EVENT_LOBBY_STATE: &str = "lobbyState";
    pub const EVENT_LOBBY_LEFT: &str = "lobbyLeft";
    pub const EVENT_CLIENT_DISCONNECTED: &str = "clientDisconnected";
    pub const EVENT_RESPONSE_STATUS: &str = "responseStatus";
    #[derive(Debug, Clone, PartialEq, Deserialize, Default)]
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
    #[derive(Debug, Deserialize)]
    pub struct InboundEnvelope {
        pub event: String,
        #[serde(default)]
        pub data: Value,
    }
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PublicLobbyData {
        pub code: String,
        pub player_count: usize,
        #[serde(default)]
        pub is_password_protected: bool,
    }
    #[derive(Debug, Default, Deserialize)]
    pub struct LobbySearchedData {
        #[serde(default)]
        pub lobbies: Vec<PublicLobbyData>,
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
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LobbyStatePlayerData {
        pub profile_name: Option<String>,
        pub name: Option<String>,
        pub player_id: Option<String>,
        pub screen_name: Option<String>,
        #[serde(default)]
        pub ready: bool,
        #[serde(default)]
        pub judgments: Option<LobbyJudgments>,
        #[serde(default)]
        pub score: Option<f32>,
        #[serde(rename = "exScore", default)]
        pub ex_score: Option<f32>,
    }
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LobbyStateData {
        #[serde(default)]
        pub code: String,
        #[serde(default)]
        pub players: Vec<LobbyStatePlayerData>,
        #[serde(default)]
        pub song_info: Option<LobbySongInfo>,
    }
    #[derive(Debug, Default, Deserialize)]
    pub struct LobbyLeftData {
        pub left: Option<bool>,
    }
    #[derive(Debug, Deserialize)]
    pub struct ResponseStatusData {
        pub event: String,
        pub success: bool,
        pub message: Option<String>,
    }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct LobbyInboundParseError {
        pub event: Option<String>,
        pub error: String,
    }
    #[derive(Debug)]
    pub enum LobbyInboundEffect {
        Ignore,
        LobbySearched(LobbySearchedData),
        LobbyState(LobbyStateData),
        LobbyLeft(LobbyLeftData),
        ClientDisconnected,
        ResponseStatus(ResponseStatusData),
    }
    pub fn parse_inbound_text(text: &str) -> Result<LobbyInboundEffect, LobbyInboundParseError> {
        let envelope: InboundEnvelope =
            serde_json::from_str(text).map_err(|error| LobbyInboundParseError {
                event: None,
                error: error.to_string(),
            })?;

        match envelope.event.as_str() {
            EVENT_LOBBY_SEARCHED => parse_inbound_data(&envelope.event, envelope.data)
                .map(LobbyInboundEffect::LobbySearched),
            EVENT_LOBBY_STATE => parse_inbound_data(&envelope.event, envelope.data)
                .map(LobbyInboundEffect::LobbyState),
            EVENT_LOBBY_LEFT => parse_inbound_data(&envelope.event, envelope.data)
                .map(LobbyInboundEffect::LobbyLeft),
            EVENT_CLIENT_DISCONNECTED => Ok(LobbyInboundEffect::ClientDisconnected),
            EVENT_RESPONSE_STATUS => parse_inbound_data(&envelope.event, envelope.data)
                .map(LobbyInboundEffect::ResponseStatus),
            _ => Ok(LobbyInboundEffect::Ignore),
        }
    }

    fn parse_inbound_data<T>(event: &str, data: Value) -> Result<T, LobbyInboundParseError>
    where
        T: for<'de> Deserialize<'de>,
    {
        serde_json::from_value(data).map_err(|error| LobbyInboundParseError {
            event: Some(event.to_string()),
            error: error.to_string(),
        })
    }
}

fn compare(input: &str) {
    let expected = old::parse_inbound_text(input);
    let actual = native::parse_inbound_text(input);
    assert_eq!(
        format!("{actual:?}"),
        format!("{expected:?}"),
        "input: {input:?}"
    );
    if let (
        Ok(native::LobbyInboundEffect::LobbyState(a)),
        Ok(old::LobbyInboundEffect::LobbyState(b)),
    ) = (actual, expected)
    {
        for (a, b) in a.players.iter().zip(&b.players) {
            assert_eq!(a.score.map(f32::to_bits), b.score.map(f32::to_bits));
            assert_eq!(a.ex_score.map(f32::to_bits), b.ex_score.map(f32::to_bits));
        }
        if let (Some(a), Some(b)) = (a.song_info, b.song_info) {
            assert_eq!(
                a.song_length_seconds.map(f32::to_bits),
                b.song_length_seconds.map(f32::to_bits)
            );
            assert_eq!(a.rate.map(f32::to_bits), b.rate.map(f32::to_bits));
        }
    }
}

fn fixtures() -> Vec<&'static str> {
    vec![
        r#"{"event":"lobbySearched","data":{"lobbies":[{"code":"ROOM","playerCount":2,"isPasswordProtected":true},{"code":"\u00e9","playerCount":1}]}}"#,
        r#"{"event":"lobbyState","data":{"code":"RO\u004fM","players":[{"profileName":"A\uD83D\uDE00","name":"B","playerId":"P1","screenName":"ScreenGameplay","ready":true,"judgments":{"fantasticPlus":2,"fantastics":80,"excellents":1,"greats":5,"decents":2,"wayOffs":0,"misses":1,"totalSteps":89,"minesHit":0,"totalMines":1,"holdsHeld":4,"totalHolds":4,"rollsHeld":2,"totalRolls":2},"score":99.12,"exScore":98.44}],"songInfo":{"songPath":"Songs/Pack/Track","title":"Title","artist":"Artist","songLength":123.4,"chartHash":"HASH","chartType":"dance-single","chartLabel":"Expert","rate":1.25}}}"#,
        r#"{"data":{"code":false,"players":[{"ready":4,"ready":true,"name":"first","na\u006de":"last"}],"code":"ROOM"},"event":"lobbyState"}"#,
        r#"{"event":"lobbyLeft","data":{"left":false}}"#,
        r#"{"event":"responseStatus","data":{"event":"joinLobby","success":false,"message":"Unavailable"}}"#,
        r#"{"event":"clientDisconnected","data":[1,{"a":"b"}]}"#,
        r#"{"event":"unknown","data":[{"z":[false,true,null],"a":123}]}"#,
        r#"["lobbySearched",[[["ROOM",2]]]]"#,
        r#"["lobbyState",["ROOM",[[null,"Bob","P2",null,true,[1,2],-0.0,1e30]],["path",null,null,12.5]]]"#,
        r#"["lobbyLeft",[true]]"#,
        r#"["responseStatus",["joinLobby",true,null]]"#,
    ]
}

#[test]
fn lobby_routes_and_mutations_preserve_effects_and_diagnostics() {
    let replacements = [
        b' ', b'0', b'"', b',', b':', b'{', b'}', b'[', b']', b'\\', b'x',
    ];
    for text in fixtures() {
        compare(text);
        for i in 0..=text.len() {
            if text.is_char_boundary(i) {
                compare(&text[..i]);
            }
        }
        for i in 0..text.len() {
            for byte in replacements {
                let mut mutated = text.as_bytes().to_vec();
                mutated[i] = byte;
                if let Ok(input) = std::str::from_utf8(&mutated) {
                    compare(input);
                }
            }
        }
    }
}

#[test]
fn lobby_schema_error_precedence_duplicates_and_positional_forms() {
    let values = [
        "null",
        "false",
        "42",
        "-1",
        "1.0",
        "-0.0",
        "1e100",
        "1e-100",
        "18446744073709551615",
        "18446744073709551616",
        "4294967296",
        r#""abc""#,
        "[]",
        "[0]",
        "[true,false]",
        "{}",
        r#"{"unknown":null}"#,
        r#"{"code":false,"players":false}"#,
        r#"{"players":false,"code":false}"#,
        r#"{"code":false,"players":false,"code":"ROOM"}"#,
        r#"{"code":"ROOM","code":false,"players":false}"#,
        "[null,null,null,null,null,null,null,null,null,null,null,null,null,null,null]",
    ];
    for event in [
        "lobbySearched",
        "lobbyState",
        "lobbyLeft",
        "responseStatus",
        "clientDisconnected",
        "other",
    ] {
        compare(&format!(r#"{{"event":"{event}"}}"#));
        for data in values {
            compare(&format!(r#"{{"event":"{event}","data":{data}}}"#));
            compare(&format!(r#"["{event}",{data}]"#));
        }
    }
    for field in [
        "profileName",
        "name",
        "playerId",
        "screenName",
        "ready",
        "judgments",
        "score",
        "exScore",
    ] {
        for value in values {
            compare(&format!(
                r#"{{"event":"lobbyState","data":{{"players":[{{"{field}":{value}}}]}}}}"#
            ));
        }
    }
    for field in ["code", "playerCount", "isPasswordProtected"] {
        for value in values {
            compare(&format!(
                r#"{{"event":"lobbySearched","data":{{"lobbies":[{{"{field}":{value}}}]}}}}"#
            ));
        }
    }
    for value in values {
        compare(&format!(
            r#"{{"event":"lobbyState","data":{{"players":[{{"judgments":{{"fantastics":{value}}}}}]}}}}"#
        ));
    }
    for seq in [
        "[]",
        "[null]",
        "[true]",
        "[true,false]",
        "[true,false,null]",
    ] {
        compare(&format!(r#"{{"event":"lobbyLeft","data":{seq}}}"#));
    }
    for input in [
        r#"{"event":"other","event":"lobbyState"}"#,
        r#"{"event":"other","data":null,"data":{}}"#,
        r#"{"event":"other","data":{"x":"\uD800"}}"#,
        r#"{"event":"other","unknown":{"x":"\uD800"}}"#,
        r#"{"event":"other","data":{"x":1e999}}"#,
        r#"{"event":"other","unknown":{"x":1e999}}"#,
        r#"{"event":"other","data":{"x":1e999,"x":0}}"#,
        r#"{"event":1e100}"#,
        r#"{"event":-0.0}"#,
        r#"{"event":null}"#,
        r#"{"event":"other"} trailing"#,
        "[]",
        "[null]",
        r#"["other",null,0]"#,
        "null",
        "{}",
        "true",
        " ",
    ] {
        compare(input);
    }
    let wide = (0..80)
        .map(|i| format!(r#""field{i}":{i}"#))
        .collect::<Vec<_>>()
        .join(",");
    compare(&format!(
        r#"{{"event":"lobbyState","data":{{"code":"ROOM",{wide},"code":false}}}}"#
    ));
    for depth in [124, 125, 126, 127, 128, 130, 200] {
        let nested = format!("{}null{}", "[".repeat(depth), "]".repeat(depth));
        compare(&format!(r#"{{"event":"other","data":{nested}}}"#));
        compare(&format!(r#"{{"event":"other","unknown":{nested}}}"#));
    }
}

#[test]
fn lobby_two_stage_f32_conversion() {
    for value in [
        "-0",
        "-0.0",
        "0.0",
        "1e-100",
        "-1e-100",
        "3.4028236e38",
        "-3.4028236e38",
        "18446742974197923841",
        "-9223371761976868863",
        "1.0000000596046448",
        "1.000000059604644775390625",
        "1e308",
    ] {
        compare(&format!(
            r#"{{"event":"lobbyState","data":{{"players":[{{"score":{value},"exScore":{value}}}],"songInfo":{{"songLength":{value},"rate":{value}}}}}}}"#
        ));
    }
    let mut state = 0x243f6a8885a308d3u64;
    for _ in 0..10000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let f = f64::from_bits(state);
        if f.is_finite() {
            compare(&format!(
                r#"{{"event":"lobbyState","data":{{"players":[{{"score":{f:e}}}],"songInfo":{{"rate":{f:e}}}}}}}"#
            ));
        }
    }
}
