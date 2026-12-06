//! Actual ordered lobby outbound wire and signature bytes versus preceding Serde.
#![cfg(feature = "lobby-outbound")]
#[path = "../../../crates/deadsync-online/src/lobbies/machine_wire.rs"]
#[allow(dead_code)]
mod machine;
#[path = "../../../crates/deadsync-online/src/lobbies/outbound_wire.rs"]
mod native;
use machine::LobbyMachineWire;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlayerSide {
    P1,
    P2,
}
fn lobby_profile_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "[DS] Player".to_owned()
    } else if name
        .get(..4)
        .is_some_and(|tag| tag.eq_ignore_ascii_case("[DS]"))
    {
        name.to_owned()
    } else {
        format!("[DS] {name}")
    }
}
#[allow(dead_code)]
mod old {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::fmt::Write as _;
    pub const EVENT_SEARCH_LOBBY: &str = "searchLobby";
    pub const EVENT_CREATE_LOBBY: &str = "createLobby";
    pub const EVENT_JOIN_LOBBY: &str = "joinLobby";
    pub const EVENT_LEAVE_LOBBY: &str = "leaveLobby";
    pub const EVENT_UPDATE_MACHINE: &str = "updateMachine";
    pub const EVENT_SELECT_SONG: &str = "selectSong";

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

    #[derive(Debug, Serialize)]
    pub struct OutboundEnvelope<'a> {
        pub event: &'a str,
        pub data: &'a Value,
    }

    #[must_use]
    /// # Panics
    ///
    /// Panics if serialization of the generated value fails.
    pub fn outbound_event_text(event: &str, data: &Value) -> String {
        serde_json::to_string(&OutboundEnvelope { event, data })
            .expect("serialize lobby outbound envelope")
    }

    #[inline]
    #[must_use]
    pub fn search_lobby_text() -> String {
        outbound_event_text(EVENT_SEARCH_LOBBY, &serde_json::json!({}))
    }

    #[must_use]
    pub fn create_lobby_text(machine: &Value, password: &str) -> String {
        #[derive(Serialize)]
        struct Data<'a> {
            machine: &'a Value,
            password: &'a str,
        }
        serialize_outbound_data(EVENT_CREATE_LOBBY, &Data { machine, password })
    }

    #[must_use]
    pub fn join_lobby_text(machine: &Value, code: &str, password: &str) -> String {
        #[derive(Serialize)]
        struct Data<'a> {
            machine: &'a Value,
            code: &'a str,
            password: &'a str,
        }
        serialize_outbound_data(
            EVENT_JOIN_LOBBY,
            &Data {
                machine,
                code,
                password,
            },
        )
    }

    #[inline]
    #[must_use]
    pub fn leave_lobby_text() -> String {
        outbound_event_text(EVENT_LEAVE_LOBBY, &serde_json::json!({}))
    }

    #[must_use]
    pub fn update_machine_text(machine: &Value) -> String {
        #[derive(Serialize)]
        struct Data<'a> {
            machine: &'a Value,
        }
        serialize_outbound_data(EVENT_UPDATE_MACHINE, &Data { machine })
    }

    #[must_use]
    pub fn select_song_text(song_info: &LobbySongInfo) -> String {
        // Keep the old Value object's field order and f32-to-f64 conversion,
        // so direct serialization produces the same bytes on the wire.
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Song<'a> {
            song_path: &'a str,
            title: &'a Option<String>,
            artist: &'a Option<String>,
            song_length: Option<f64>,
            chart_hash: &'a Option<String>,
            chart_type: &'a Option<String>,
            chart_label: &'a Option<String>,
            rate: Option<f64>,
        }
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Data<'a> {
            song_info: Song<'a>,
        }
        serialize_outbound_data(
            EVENT_SELECT_SONG,
            &Data {
                song_info: Song {
                    song_path: &song_info.song_path,
                    title: &song_info.title,
                    artist: &song_info.artist,
                    song_length: song_info.song_length_seconds.map(f64::from),
                    chart_hash: &song_info.chart_hash,
                    chart_type: &song_info.chart_type,
                    chart_label: &song_info.chart_label,
                    rate: song_info.rate.map(f64::from),
                },
            },
        )
    }

    fn serialize_outbound_data(event: &str, data: &impl Serialize) -> String {
        #[derive(Serialize)]
        struct Envelope<'a, T> {
            event: &'a str,
            data: &'a T,
        }
        serde_json::to_string(&Envelope { event, data }).expect("serialize lobby outbound envelope")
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

    #[must_use]
    pub fn machine_state_signature(joined_code: &str, machine_state: &Value) -> String {
        format!("{joined_code}|{machine_state}")
    }

    #[derive(Debug, Default)]
    pub struct MachineStateSignatureCache {
        last: String,
        scratch: String,
        has_last: bool,
    }

    impl MachineStateSignatureCache {
        pub fn prepare(&mut self, joined_code: &str, machine_state: &Value) -> bool {
            self.scratch.clear();
            self.scratch.push_str(joined_code);
            self.scratch.push('|');
            write!(&mut self.scratch, "{machine_state}")
                .expect("writing JSON to a String cannot fail");
            self.has_last && self.last == self.scratch
        }

        pub fn commit_prepared(&mut self) {
            std::mem::swap(&mut self.last, &mut self.scratch);
            self.scratch.clear();
            self.has_last = true;
        }

        pub fn invalidate(&mut self) {
            self.has_last = false;
            self.last.clear();
            self.scratch.clear();
        }
    }
}

#[path = "lobby_support/ordered.rs"]
mod ordered_reference;
use old::LobbySongInfo;
use ordered_reference::native_value;
use serde_json::{Value, json};

fn compare_value(value: &Value, event: &str, code: &str, password: &str) {
    let native = native_value(value);
    assert_eq!(
        old::outbound_event_text(event, value),
        native::outbound_event_text(event, &native)
    );
    assert_eq!(
        serde_json::to_string_pretty(&old::OutboundEnvelope { event, data: value }).unwrap(),
        deadlib_serialize::json::to_string_pretty(&native::OutboundEnvelope {
            event,
            data: &native
        })
    );
    assert_eq!(
        old::create_lobby_text(value, password),
        native::create_lobby_text(&native, password)
    );
    assert_eq!(
        old::join_lobby_text(value, code, password),
        native::join_lobby_text(&native, code, password)
    );
    assert_eq!(
        old::update_machine_text(value),
        native::update_machine_text(&native)
    );
    assert_eq!(
        old::machine_state_signature(code, value),
        native::machine_state_signature(code, &native)
    );
}

#[test]
fn arbitrary_ordered_payloads_and_escapes_match_exact_wire_and_signature() {
    assert_eq!(old::search_lobby_text(), native::search_lobby_text());
    assert_eq!(old::leave_lobby_text(), native::leave_lobby_text());
    assert_eq!(
        native::search_lobby_text(),
        r#"{"event":"searchLobby","data":{}}"#
    );
    assert_eq!(
        native::leave_lobby_text(),
        r#"{"event":"leaveLobby","data":{}}"#
    );
    let data = json!({"z":1,"a":2,"nested":{"z":3,"b":4,"a":5}});
    assert_eq!(
        native::outbound_event_text("custom", &native_value(&data)),
        r#"{"event":"custom","data":{"z":1,"a":2,"nested":{"z":3,"b":4,"a":5}}}"#
    );
    let controls = (0..32).map(|n| char::from(n as u8)).collect::<String>();
    let escaped = format!("{controls}\"\\\u{e9}\u{65e5}\u{1f3b5}");
    let long = escaped.repeat(500);
    let cases = [
        Value::Null,
        json!(false),
        json!(true),
        json!(0),
        json!(-1),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(-0.0),
        json!(f64::MAX),
        json!(f64::INFINITY),
        json!(""),
        json!(&escaped),
        json!(&long),
        json!([]),
        json!({}),
        json!({"z":[true,null,1.25,1u64,"\u{1f3b5}",{"last":null,"first":0}],"a":-0.0, "escaped\"key": &escaped}),
        data,
        serde_json::from_str(r#"{"z":1,"a":2,"z":3}"#).unwrap(),
    ];
    for v in &cases {
        for (event, code, password) in [
            ("custom", "ROOM", "PASS"),
            ("", "", ""),
            (&escaped, &escaped, &escaped),
        ] {
            compare_value(v, event, code, password);
        }
    }
    let mut state = 0xb3a12dca98761234u64;
    for i in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let val = json!({"z":f64::from_bits(state),"a":state,"b":state as i64,"array":[i,null,true,"\u{e9}"]});
        compare_value(&val, "custom", "ROOM", "PASS");
    }
}

fn player(
    slot: u8,
    score: Option<f32>,
    ex_score: Option<f32>,
    stats: bool,
) -> old::LobbyMachinePlayer {
    old::LobbyMachinePlayer {
        player_id: format!("P{slot}"),
        profile_name: format!("[DS] Player {slot} \u{e9}\u{1f3b5}"),
        screen_name: "ScreenGameplay".to_owned(),
        ready: slot == 1,
        judgments: stats.then(|| old::LobbyJudgments {
            fantastic_plus: 1,
            fantastics: 2,
            excellents: 3,
            greats: 4,
            decents: 5,
            way_offs: 6,
            misses: 7,
            total_steps: 8,
            mines_hit: 9,
            total_mines: 10,
            holds_held: 11,
            total_holds: 12,
            rolls_held: 13,
            total_rolls: u32::MAX,
        }),
        score,
        ex_score,
    }
}
#[test]
fn real_machine_payload_shapes_preserve_nulls_order_and_float_widening() {
    for f in [
        0.0,
        -0.0,
        1.0,
        99.15,
        f32::MIN,
        f32::MAX,
        f32::from_bits(1),
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        for stats in [false, true] {
            let p1 = player(1, Some(f), Some(f), stats);
            let p2 = player(2, None, Some(f), stats);
            for mask in 0..4 {
                let value = old::lobby_machine_state_value(
                    (mask & 1 != 0).then(|| p1.clone()),
                    (mask & 2 != 0).then(|| p2.clone()),
                );
                compare_value(&value, "machine", "ROOM", "PASS");
            }
        }
    }
    let machine = old::lobby_machine_state_value(Some(player(1, Some(99.15), None, false)), None);
    let text = native::update_machine_text(&native_value(&machine));
    assert!(text.contains(r#""score":99.1500015258789"#));
    assert!(text.contains(r#""player2":null"#));
}

#[test]
fn select_song_matches_fields_nulls_and_generated_f32_as_f64() {
    let song = LobbySongInfo {
        song_path: "Songs/Pack/Song".to_owned(),
        title: Some("Title \u{65e5}\u{672c}".to_owned()),
        artist: Some("Artist".to_owned()),
        song_length_seconds: Some(123.45),
        chart_hash: Some("deadbeef".to_owned()),
        chart_type: Some("dance-single".to_owned()),
        chart_label: Some("Hard".to_owned()),
        rate: Some(1.15),
    };
    let compare = |info: &LobbySongInfo| {
        assert_eq!(old::select_song_text(info), native::select_song_text(info))
    };
    compare(&LobbySongInfo::default());
    compare(&song);
    for n in [
        0.0,
        -0.0,
        f32::MIN,
        f32::MAX,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.15,
        123.45,
    ] {
        let mut copy = song.clone();
        copy.rate = Some(n);
        copy.song_length_seconds = Some(n);
        compare(&copy);
    }
    let mut state = 0xdefa987612345678u64;
    for i in 0..20000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let info = LobbySongInfo {
            song_path: "Songs/\"\\\u{0}\u{1f3b5}".to_owned(),
            title: (i & 1 != 0).then(|| "\u{e9}".to_owned()),
            artist: (i & 2 != 0).then(|| "Artist".to_owned()),
            song_length_seconds: (i & 4 != 0).then(|| f32::from_bits(state as u32)),
            chart_hash: (i & 8 != 0).then(|| "hash".to_owned()),
            chart_type: (i & 16 != 0).then(|| "dance-double".to_owned()),
            chart_label: (i & 32 != 0).then(|| "Expert".to_owned()),
            rate: (i & 64 != 0).then(|| f32::from_bits((state >> 32) as u32)),
        };
        compare(&info);
    }
}

#[test]
fn signature_cache_retains_prepared_commit_and_invalidation_behavior() {
    let states = [
        json!({}),
        json!({"z":1,"a":2}),
        json!({"a":2,"z":1}),
        json!({"player1":null,"player2":null}),
        old::lobby_machine_state_value(
            Some(player(1, Some(99.15), None, true)),
            Some(player(2, Some(98.25), Some(99.0), true)),
        ),
    ];
    let mut a = old::MachineStateSignatureCache::default();
    let mut b = native::MachineStateSignatureCache::default();
    let mut state = 0xa7125fcd98765432u64;
    for _ in 0..1000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let v = &states[(state >> 32) as usize % states.len()];
        let code = if state & 1 == 0 { "ROOM" } else { "OTHER" };
        assert_eq!(a.prepare(code, v), b.prepare(code, &native_value(v)));
        if state & 2 != 0 {
            a.commit_prepared();
            b.commit_prepared();
        }
        if state & 4 != 0 {
            a.invalidate();
            b.invalidate();
        }
    }
}

#[test]
fn programmatic_ordered_payloads_keep_duplicate_positions_and_widen_f32() {
    use deadlib_serialize::json::{self, OrderedValue};
    let mut expected = serde_json::Map::new();
    let mut fields = Vec::new();
    for i in 0..128 {
        let key = format!("key{i}");
        expected.insert(key.clone(), json!(i));
        fields.push((key, OrderedValue::from(i)));
    }
    for (key, value) in [("key0", 42), ("key99", 99), ("key127", -1)] {
        expected.insert(key.to_owned(), json!(value));
        fields.push((key.to_owned(), value.into()));
    }
    let expected = Value::Object(expected);
    let actual = OrderedValue::object(fields);
    assert_eq!(
        serde_json::to_string(&expected).unwrap(),
        json::to_string(&actual)
    );
    assert_eq!(
        serde_json::to_string_pretty(&expected).unwrap(),
        json::to_string_pretty(&actual)
    );
    assert_eq!(
        old::update_machine_text(&expected),
        native::update_machine_text(&actual)
    );
    assert_eq!(
        old::machine_state_signature("ROOM", &expected),
        native::machine_state_signature("ROOM", &actual)
    );

    let mut bits = 0x9242_624du32;
    for _ in 0..10000 {
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        let value = f32::from_bits(bits);
        let expected = json!({"score":value, "exScore":-value});
        let actual = OrderedValue::object([("score", value.into()), ("exScore", (-value).into())]);
        assert_eq!(
            old::update_machine_text(&expected),
            native::update_machine_text(&actual)
        );
    }

    let owned = {
        let input = String::from(r#"{"z":"borrowed","a":[-0.0,"\u00e9"],"z":"last"}"#);
        json::decode_str::<OrderedValue<'_>>(&input)
            .unwrap()
            .into_owned()
    };
    let expected: Value =
        serde_json::from_str(r#"{"z":"borrowed","a":[-0.0,"\u00e9"],"z":"last"}"#).unwrap();
    assert_eq!(
        old::update_machine_text(&expected),
        native::update_machine_text(&owned)
    );
}

#[test]
fn outbound_runtime_writes_native_without_converting_ordered_payloads() {
    let source = include_str!("../../../crates/deadsync-online/src/lobbies/outbound_wire.rs");
    assert!(source.contains("impl LobbyMachineWire for OrderedValue"));
    assert!(!source.contains("serde_json"));
    assert!(!source.contains("serde_json::to_string"));
    assert!(!source.contains("serde_json::to_value"));
    assert!(!source.contains("serde::Serialize"));
    let parent = include_str!("../../../crates/deadsync-online/src/lobbies.rs");
    assert!(parent.contains("mod outbound_wire;"));
    assert!(!parent.contains("fn serialize_outbound_data"));
    assert!(parent.contains("use outbound_wire::MachineStateSignatureCache"));
}
