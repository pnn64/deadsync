//! GrooveStats read schemas and shared leaderboard entries versus the preceding Serde definitions.
#![cfg(feature = "native")]
#[path = "../../../crates/deadsync-online/src/groovestats/read_wire.rs"]
mod native;
mod old {
    use serde::Deserialize;

    #[derive(Deserialize, Debug, Clone)]
    #[serde(rename_all = "camelCase")]
    pub struct NewSessionServices {
        pub player_scores: bool,
        pub player_leaderboards: bool,
        pub score_submit: bool,
    }

    #[derive(Deserialize, Debug, Clone)]
    #[serde(rename_all = "camelCase")]
    pub struct NewSessionResponse {
        pub services_allowed: NewSessionServices,
        pub services_result: String,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct LeaderboardsApiResponse {
        pub player1: Option<LeaderboardApiPlayer>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct LeaderboardApiPlayer {
        #[serde(default)]
        pub is_ranked: bool,
        #[serde(rename = "gsLeaderboard", default)]
        pub gs_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "exLeaderboard", default)]
        pub ex_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "rpg")]
        pub srpg: Option<LeaderboardEventData>,
        pub itl: Option<LeaderboardEventData>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct LeaderboardEventData {
        #[serde(default)]
        pub name: String,
        #[serde(rename = "rpgLeaderboard", default)]
        pub srpg_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "itlLeaderboard", default)]
        pub itl_leaderboard: Vec<LeaderboardApiEntry>,
    }

    #[derive(Deserialize, Debug, Clone)]
    #[serde(rename_all = "camelCase")]
    pub struct LeaderboardApiEntry {
        #[serde(default)]
        pub rank: u32,
        #[serde(default)]
        pub name: String,
        #[serde(default)]
        pub machine_tag: Option<String>,
        #[serde(default)]
        pub score: f64,
        #[serde(default)]
        pub date: String,
        #[serde(default)]
        pub is_rival: bool,
        #[serde(default)]
        pub is_self: bool,
        #[serde(default)]
        pub is_fail: bool,
        #[serde(default)]
        pub comments: Option<String>,
    }
}
use deadlib_serialize::json;

macro_rules! session {
    ($v:expr) => {
        $v.map(|r| {
            (
                r.services_allowed.player_scores,
                r.services_allowed.player_leaderboards,
                r.services_allowed.score_submit,
                r.services_result,
            )
        })
        .map_err(|e| {
            (
                e.to_string(),
                e.line(),
                e.column(),
                e.is_data(),
                e.is_eof(),
                e.is_syntax(),
            )
        })
    };
}
macro_rules! entry {
    ($e:expr) => {{
        let e = $e;
        (
            e.rank,
            e.name,
            e.machine_tag,
            e.score.to_bits(),
            e.date,
            e.is_rival,
            e.is_self,
            e.is_fail,
            e.comments,
        )
    }};
}
macro_rules! entries {
    ($v:expr) => {
        $v.into_iter().map(|e| entry!(e)).collect::<Vec<_>>()
    };
}
macro_rules! event {
    ($v:expr) => {
        $v.map(|e| {
            (
                e.name,
                entries!(e.srpg_leaderboard),
                entries!(e.itl_leaderboard),
            )
        })
    };
}
macro_rules! board {
    ($v:expr) => {
        $v.map(|r| {
            r.player1.map(|p| {
                (
                    p.is_ranked,
                    entries!(p.gs_leaderboard),
                    entries!(p.ex_leaderboard),
                    event!(p.srpg),
                    event!(p.itl),
                )
            })
        })
        .map_err(|e| {
            (
                e.to_string(),
                e.line(),
                e.column(),
                e.is_data(),
                e.is_eof(),
                e.is_syntax(),
            )
        })
    };
}
fn mutations(text: &str, compare: impl Fn(&[u8])) {
    let bytes = text.as_bytes();
    for end in 0..=bytes.len() {
        compare(&bytes[..end]);
    }
    for i in 0..bytes.len() {
        for b in [
            0, b' ', b'\n', b'\r', b'"', b':', b'0', b'\\', b'}', b']', 0xff,
        ] {
            let mut changed = bytes.to_vec();
            changed[i] = b;
            compare(&changed);
        }
    }
}

#[test]
fn new_session_required_fields_and_exact_diagnostics() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            session!(serde_json::from_slice::<old::NewSessionResponse>(bytes)),
            session!(json::decode_slice::<native::NewSessionResponse>(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        )
    };
    for text in [
        r#"{"servicesAllowed":{"playerScores":true,"playerLeaderboards":false,"scoreSubmit":true},"servicesResult":"OK"}"#,
        r#"{"servicesAllowed":{"playerScores":false,"playerLeaderboards":false,"scoreSubmit":false},"servicesResult":"OFFLINE"}"#,
        "{}",
        "[]",
        "null",
        "false",
        r#"{"servicesAllowed":{},"servicesResult":"OK"}"#,
        r#"{"servicesAllowed":{"playerScores":true,"playerLeaderboards":true},"servicesResult":"OK"}"#,
        r#"{"servicesAllowed":{"playerScores":"true","playerLeaderboards":false,"scoreSubmit":true},"servicesResult":"OK"}"#,
        r#"{"servicesAllowed":{"playerScores":true,"playerScores":false,"playerLeaderboards":false,"scoreSubmit":true},"servicesResult":"OK"}"#,
        r#"{"servicesAllowed":{"playerScores":true,"playerLeaderboards":false,"scoreSubmit":true,"ignored":1e9999},"servicesResult":"OK","unknown":"\ud800"}"#,
        r#"[[true,false,true],"OK"]"#,
        r#"[[true,false],"OK"]"#,
        r#"[[true,false,true]]"#,
        r#"[[true,false,true,0],"OK"]"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn leaderboard_panes_events_default_and_positional_forms() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            board!(serde_json::from_slice::<old::LeaderboardsApiResponse>(
                bytes
            )),
            board!(json::decode_slice::<native::LeaderboardsApiResponse>(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        )
    };
    let fixture = r#"{"player1":{"isRanked":true,"gsLeaderboard":[{"rank":1,"name":"ALEX","machineTag":"CAB","score":9876.5,"date":"2026-05-01","isRival":true,"isSelf":false,"isFail":false,"comments":"solid"}],"exLeaderboard":[{"rank":2,"name":"BLAKE","score":1234.0,"isSelf":true}],"rpg":{"name":"RPG","rpgLeaderboard":[{"rank":3,"name":"CASEY","score":8765.0}]},"itl":{"name":"ITL","itlLeaderboard":[{"rank":4,"name":"DREW","score":7654.0,"isFail":true}]}}}"#;
    mutations(fixture, compare);
    for text in [
        "{}",
        "[]",
        "null",
        "false",
        r#"{"player1":null}"#,
        r#"{"player1":{}}"#,
        r#"{"player1":{"gsLeaderboard":[{},{"machineTag":null,"comments":null}],"exLeaderboard":[],"rpg":{},"itl":null}}"#,
        r#"{"player1":{"rpg":{"name":"\u00e9","rpgLeaderboard":[{"rank":7,"score":-0.0,"name":"\uD83D\uDE00"}]}}}"#,
        r#"{"player1":{"gsLeaderboard":[{"rank":0,"name":"x","score":1.0}],"gsLeaderboard":[]}}"#,
        r#"{"player1":{"isRanked":true,"\u0069sRanked":false}}"#,
        r#"{"player1":{"gsLeaderboard":[{"rank":1,"rank" }]}}"#,
        r#"{"player1":{"gsLeaderboard":[{"rank":1,"extra":"\ud800","value":1e9999}],"unknown":{"a":true}}}"#,
        r#"{"player1":{"gsLeaderboard":null}}"#,
        r#"{"player1":{"rpg":{"name":null}}}"#,
        r#"[null]"#,
        r#"[[true,[],[],null,null]]"#,
        r#"[[true,[[1,"A",null,99.5,"date",true,false,false,null]],[],null,null]]"#,
        r#"[[true,[[1]],[],null,null]]"#,
        r#"[[true,[],[]]]"#,
        r#"[[true,[],[],["RPG",[],[]],null]]"#,
        r#"[[true,[],[],["RPG"],null]]"#,
        r#"[[true,[],[],null,null,0]]"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
    for depth in [125, 126, 127, 128, 200] {
        compare(
            format!(
                r#"{{"player1":{{"other":{}0{}}}}}"#,
                "[".repeat(depth),
                "]".repeat(depth)
            )
            .as_bytes(),
        );
    }
}

#[test]
fn shared_entry_serde_submit_compatibility_and_strict_numbers() {
    let compare = |bytes: &[u8]| {
        let expected = serde_json::from_slice::<old::LeaderboardApiEntry>(bytes)
            .map(|e| entry!(e))
            .map_err(|e| e.to_string());
        let native_result = json::decode_slice::<native::LeaderboardApiEntry>(bytes)
            .map(|e| entry!(e))
            .map_err(|e| e.to_string());
        let legacy_submit = serde_json::from_slice::<native::LeaderboardApiEntry>(bytes)
            .map(|e| entry!(e))
            .map_err(|e| e.to_string());
        assert_eq!(
            expected,
            native_result,
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
        assert_eq!(expected, legacy_submit);
    };
    for token in [
        "0",
        "1",
        "-0",
        "-1",
        "12345678",
        "123456789",
        "4294967295",
        "4294967296",
        "18446744073709551615",
        "18446744073709551616",
        "1.0",
        "1e2",
        "-1.5",
        "1e308",
        "1e9999",
        "1.00000000000000011102230246251565404236316680908203125",
        r#""12""#,
        r#""NaN""#,
        "true",
        "null",
        "[]",
        "{}",
        "01",
    ] {
        for key in ["rank", "score"] {
            compare(format!(r#"{{"{key}":{token}}}"#).as_bytes());
        }
    }
    let mut state = 0x1257_a2b3_b4c5_d6e7_u64;
    for _ in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let score = f64::from_bits(state);
        if score.is_finite() {
            let text = serde_json::json!({"rank":u32::MAX,"score":score}).to_string();
            compare(text.as_bytes());
        }
    }
    for text in [
        "{}",
        "[]",
        r#"[1]"#,
        r#"{"machineTag":1}"#,
        r#"{"comments":false}"#,
        r#"{"date":null}"#,
        r#"{"isSelf":null}"#,
        r#"{"score":1.25,"score":2.5}"#,
        r#"{"name":"fixture","name" }"#,
        r#"{"rank":1,"name":"\u00e9","score":-0.0,"extra":"\ud800"}"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn read_endpoints_and_net_runtime_use_native_json() {
    let runtime = include_str!("../../../crates/deadsync-online/src/groovestats.rs");
    let get = runtime
        .split("pub fn fetch_player_leaderboards(")
        .nth(1)
        .unwrap()
        .split("pub fn leaderboard_entries_from_api(")
        .next()
        .unwrap();
    assert!(get.contains("read_native_json_body"));
    let legacy = include_str!("../../../crates/deadsync-online/src/arrowcloud.rs");
    let get = legacy
        .split("pub fn fetch_player_leaderboards(")
        .nth(1)
        .unwrap()
        .split("pub struct ArrowCloudSubmitRequestSuccess")
        .next()
        .unwrap();
    assert!(get.contains("read_native_json_body"));
    let net = include_str!("../../../crates/deadlib-net/src/lib.rs");
    let get = net
        .split("pub fn get_json_with")
        .nth(1)
        .unwrap()
        .split("pub fn post_json_with")
        .next()
        .unwrap();
    assert!(get.contains("read_native_json_body"));
    assert!(!get.contains("DeserializeOwned"));
    assert!(
        net.contains("#[cfg(test)]\nfn read_json_body")
            || net.contains("#[cfg(test)]\r\nfn read_json_body")
    );
    let manifest = include_str!("../../../crates/deadlib-net/Cargo.toml");
    let deps = manifest
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("[dev-dependencies]")
        .next()
        .unwrap();
    assert!(!deps.contains("serde ="));
    assert!(!deps.contains("\"json\""));
    let wire = include_str!("../../../crates/deadsync-online/src/groovestats/read_wire.rs");
    assert!(!wire.contains("serde_json::"));
    assert_eq!(
        wire.matches("#[derive(Deserialize").count(),
        1,
        "only shared submit entry may retain a Serde derive"
    );
}
