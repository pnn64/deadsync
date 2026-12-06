//! GrooveStats submit response DTOs and coercions versus the preceding Serde implementation.
#![cfg(feature = "native")]
#[path = "../../../crates/deadsync-online/src/groovestats/submit_response.rs"]
#[allow(dead_code)]
mod native;
#[path = "../../../crates/deadsync-online/src/groovestats/read_wire.rs"]
#[allow(dead_code)]
mod read_wire;
#[allow(dead_code)]
mod old {
    use serde::{Deserialize, de::Deserializer};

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

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiResponse {
        #[serde(default)]
        pub error: String,
        pub player1: Option<GrooveStatsSubmitApiPlayer>,
        pub player2: Option<GrooveStatsSubmitApiPlayer>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiPlayer {
        #[serde(default)]
        pub chart_hash: String,
        #[serde(default)]
        pub result: String,
        #[serde(rename = "gsLeaderboard", default)]
        pub gs_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "exLeaderboard", default)]
        pub ex_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "rpg")]
        pub srpg: Option<GrooveStatsSubmitApiEvent>,
        pub itl: Option<GrooveStatsSubmitApiEvent>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiEvent {
        #[serde(default)]
        pub name: String,
        #[serde(default, deserialize_with = "de_i32_from_string_or_number")]
        pub score_delta: i32,
        #[serde(default, deserialize_with = "de_i32_from_string_or_number")]
        pub rate_delta: i32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub top_score_points: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub prev_top_score_points: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub total_passes: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub current_ranking_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub previous_ranking_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub current_song_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub previous_song_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub current_ex_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub previous_ex_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub current_point_total: u32,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub previous_point_total: u32,
        #[serde(rename = "itlLeaderboard", default)]
        pub itl_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(rename = "rpgLeaderboard", default)]
        pub srpg_leaderboard: Vec<LeaderboardApiEntry>,
        #[serde(default)]
        pub is_doubles: bool,
        pub progress: Option<GrooveStatsSubmitApiProgress>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiProgress {
        #[serde(rename = "statImprovements", default)]
        pub stat_improvements: Vec<GrooveStatsSubmitApiStatImprovement>,
        #[serde(rename = "skillImprovements", default)]
        pub skill_improvements: Vec<String>,
        #[serde(rename = "questsCompleted", default)]
        pub quests_completed: Vec<GrooveStatsSubmitApiQuest>,
        #[serde(rename = "achievementsCompleted", default)]
        pub achievements_completed: Vec<GrooveStatsSubmitApiAchievement>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiStatImprovement {
        #[serde(default)]
        pub name: String,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub gained: u32,
        #[serde(default, deserialize_with = "de_i32_from_string_or_number")]
        pub current: i32,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiQuest {
        #[serde(default)]
        pub title: String,
        #[serde(default)]
        pub rewards: Vec<GrooveStatsSubmitApiQuestReward>,
        #[serde(default)]
        pub song_download_url: String,
        #[serde(rename = "songDownloadFolders", default)]
        pub song_download_folders: Vec<String>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiQuestReward {
        #[serde(rename = "type", default)]
        pub reward_type: String,
        #[serde(default)]
        pub description: String,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiAchievement {
        #[serde(default)]
        pub title: String,
        #[serde(default)]
        pub rewards: Vec<GrooveStatsSubmitApiAchievementReward>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct GrooveStatsSubmitApiAchievementReward {
        #[serde(default, deserialize_with = "de_string_from_string_or_number")]
        pub tier: String,
        #[serde(default)]
        pub requirements: Vec<String>,
        #[serde(rename = "titleUnlocked", default)]
        pub title_unlocked: String,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum U32OrString {
        U32(u32),
        F64(f64),
        String(String),
    }

    fn de_u32_from_string_or_number<'de, D>(deserializer: D) -> Result<u32, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<U32OrString>::deserialize(deserializer)? {
            Some(U32OrString::U32(v)) => Ok(v),
            Some(U32OrString::F64(v)) => Ok(v as u32),
            Some(U32OrString::String(text)) => Ok(text.trim().parse::<u32>().unwrap_or(0)),
            None => Ok(0),
        }
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum I32OrString {
        I32(i32),
        I64(i64),
        F64(f64),
        String(String),
    }

    fn de_i32_from_string_or_number<'de, D>(deserializer: D) -> Result<i32, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<I32OrString>::deserialize(deserializer)? {
            Some(I32OrString::I32(v)) => Ok(v),
            Some(I32OrString::I64(v)) => {
                Ok(v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
            }
            Some(I32OrString::F64(v)) => {
                Ok(v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)).round() as i32)
            }
            Some(I32OrString::String(text)) => Ok(text.trim().parse::<i32>().unwrap_or(0)),
            None => Ok(0),
        }
    }

    #[derive(Deserialize, Debug)]
    #[serde(untagged)]
    enum StringOrNumber {
        String(String),
        I64(i64),
        U64(u64),
        F64(f64),
    }

    fn de_string_from_string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<StringOrNumber>::deserialize(deserializer)? {
            Some(StringOrNumber::String(text)) => Ok(text),
            Some(StringOrNumber::I64(v)) => Ok(v.to_string()),
            Some(StringOrNumber::U64(v)) => Ok(v.to_string()),
            Some(StringOrNumber::F64(v)) => Ok(compact_f32_text(v as f32)),
            None => Ok(String::new()),
        }
    }

    #[must_use]
    pub fn compact_f32_text(value: f32) -> String {
        let mut text = format!("{value:.2}");
        while text.contains('.') && text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        text
    }
}

use deadlib_serialize::json;

const FIXTURE: &str = r#"{
            "player1": {
                "chartHash": "deadbeef",
                "result": "improved",
                "gsLeaderboard": [
                    { "rank": 1, "name": "ALEX", "score": 9999.0, "isSelf": true }
                ],
                "exLeaderboard": [
                    { "rank": 2, "name": "BLAKE", "score": 9876.0 }
                ],
                "itl": {
                    "name": "ITL",
                    "scoreDelta": "-123",
                    "topScorePoints": "42",
                    "prevTopScorePoints": 40.9,
                    "totalPasses": "3",
                    "currentRankingPointTotal": 100,
                    "previousRankingPointTotal": "80",
                    "currentSongPointTotal": 50,
                    "previousSongPointTotal": "45",
                    "currentExPointTotal": 70,
                    "previousExPointTotal": "65",
                    "currentPointTotal": 120,
                    "previousPointTotal": "110",
                    "itlLeaderboard": [
                        { "rank": 4, "name": "DREW", "score": 7654.0 }
                    ],
                    "isDoubles": true,
                    "progress": {
                        "statImprovements": [
                            { "name": "clearType", "gained": "2", "current": "4" }
                        ],
                        "skillImprovements": [
                            "Gained 150 EXP and reached Level 12"
                        ],
                        "questsCompleted": [
                            {
                                "title": "Unlock One",
                                "songDownloadUrl": "https://example.invalid/song.zip",
                                "songDownloadFolders": ["Pack A"],
                                "rewards": [
                                    { "type": "song", "description": "Song A" }
                                ]
                            }
                        ],
                        "achievementsCompleted": [
                            {
                                "title": "Achievement One",
                                "rewards": [
                                    {
                                        "tier": 2.0,
                                        "requirements": ["Req A"],
                                        "titleUnlocked": "Title A"
                                    }
                                ]
                            }
                        ]
                    }
                }
            },
            "player2": {
                "chartHash": "feedface",
                "result": "score-already-submitted"
            }
        }"#;

macro_rules! normalized {
    ($result:expr) => {
        $result.map(|value| format!("{value:?}")).map_err(|error| {
            (
                error.to_string(),
                error.line(),
                error.column(),
                error.is_data(),
                error.is_eof(),
                error.is_syntax(),
            )
        })
    };
}
macro_rules! compare {
    ($ty:ident, $input:expr) => {{
        match $input {
            bytes => {
                let bytes: &[u8] = bytes;
                let expected = normalized!(serde_json::from_slice::<old::$ty>(bytes));
                assert_eq!(
                    expected,
                    normalized!(json::decode_slice::<native::$ty>(bytes)),
                    "{:?}",
                    String::from_utf8_lossy(bytes)
                );
                if let Ok(text) = std::str::from_utf8(bytes) {
                    assert_eq!(
                        normalized!(serde_json::from_str::<old::$ty>(text)),
                        normalized!(json::decode_str::<native::$ty>(text)),
                        "{text:?}"
                    );
                }
            }
        }
    }};
}
fn mutations(text: &str, compare: impl Fn(&[u8])) {
    let bytes = text.as_bytes();
    for end in 0..=bytes.len() {
        compare(&bytes[..end]);
    }
    for i in 0..bytes.len() {
        for byte in [
            0, b' ', b'\n', b'\r', b'"', b':', b'0', b'\\', b'}', b']', 0xff,
        ] {
            let mut changed = bytes.to_vec();
            changed[i] = byte;
            compare(&changed);
        }
    }
}

#[test]
fn submit_response_matches_realistic_fixture_and_mutations() {
    let compact = serde_json::from_str::<serde_json::Value>(FIXTURE)
        .unwrap()
        .to_string();
    let compare = |bytes: &[u8]| compare!(GrooveStatsSubmitApiResponse, bytes);
    mutations(FIXTURE, compare);
    mutations(&compact, compare);
    for text in [
        "{}",
        "{ }",
        "  {}  ",
        "{}{}",
        "[]",
        "null",
        "false",
        r#"{"error":"bad api key"}"#,
        r#"{"error":null}"#,
        r#"{"player1":{},"player2":null}"#,
        r#"{"player1":{"rpg":{},"itl":{}}}"#,
        r#"{"player1":{"itl":{"progress":{"statImprovements":[{}],"achievementsCompleted":[{"rewards":[{}]}],"questsCompleted":[{"rewards":[{}]}]}}}}"#,
        r#"{"player1":{"gsLeaderboard":[{"rank":4294967295,"score":-0.0},{"score":1.0000000000000002}],"rpg":{"rpgLeaderboard":[{"rank":3,"score":1e300}]}}}"#,
        r#"{"player1":{"itl":{"progress":{"questsCompleted":[{"title":"?","songDownloadFolders":["\uD83D\uDE00"],"rewards":[{"type":"song","description":"\n"}]}]}}}}"#,
        r#"{"player1":null,"player1":{}}"#,
        r#"{"player1":{"rpg":null,"\u0072pg":null}}"#,
        r#"{"player1":{"itl":{"scoreDelta":true,"other":1}}}"#,
        r#"{"player1":{"itl":{"scoreDelta":{},"scoreDelta":0}}}"#,
        r#"{"player1":{"itl":{"future":"\ud800","topScorePoints":4}}}"#,
        r#"["",null,null]"#,
        r#"["",null]"#,
        r#"["",null,null,0]"#,
        r#"["",["hash","improved",[],[],null,null],null]"#,
        r#"["",["hash","improved",[],[]],null]"#,
        r#"["",["hash","improved",[],[],null,["ITL",-2,1,3,4,5,6,7,8,9,10,11,12,13,[],[],false,null]],null]"#,
    ] {
        mutations(text, compare);
    }
    for depth in [123, 124, 125, 126, 127, 128, 200] {
        compare(
            format!(
                r#"{{"player1":{{"itl":{{"scoreDelta":{}0{}}}}}}}"#,
                "[".repeat(depth),
                "]".repeat(depth)
            )
            .as_bytes(),
        );
    }
}

#[test]
fn numeric_unions_preserve_defaults_rounding_saturation_and_diagnostics() {
    for token in [
        "0",
        "-0",
        "0.0",
        "-0.0",
        "1.5",
        "-1.5",
        "1.49",
        "-1.49",
        "1.50e0",
        "9.99",
        "-9.99",
        "2147483647",
        "2147483648",
        "-2147483648",
        "-2147483649",
        "4294967295",
        "4294967296",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775808",
        "-9223372036854775809",
        "18446744073709551615",
        "18446744073709551616",
        "1e308",
        "-1e308",
        "1e9999",
        "1e-9999",
        "01",
        "-01",
        "1.",
        "1e",
        "1e-",
        "-",
        r#""-123""#,
        r#""  +42  ""#,
        r#""\u0031\u0032""#,
        r#"" 1.5 ""#,
        r#""4294967296""#,
        r#""-2147483649""#,
        r#""NaN""#,
        r#""?""#,
        r#""""#,
        "null",
        "true",
        "false",
        "[]",
        "{}",
        r#"{"bad":1e9999}"#,
        r#"["\ud800"]"#,
    ] {
        for key in [
            "scoreDelta",
            "rateDelta",
            "topScorePoints",
            "prevTopScorePoints",
            "totalPasses",
            "currentRankingPointTotal",
            "previousRankingPointTotal",
            "currentSongPointTotal",
            "previousSongPointTotal",
            "currentExPointTotal",
            "previousExPointTotal",
            "currentPointTotal",
            "previousPointTotal",
        ] {
            compare!(
                GrooveStatsSubmitApiEvent,
                format!(r#"{{"{key}":{token},"progress":null}}"#).as_bytes()
            );
        }
        compare!(
            GrooveStatsSubmitApiStatImprovement,
            format!(r#"{{"gained":{token},"current":{token}}}"#).as_bytes()
        );
        compare!(
            GrooveStatsSubmitApiAchievementReward,
            format!(r#"{{"tier":{token}}}"#).as_bytes()
        );
    }
    for text in [
        r#"["stat",1.5,-1.5]"#,
        r#"["stat"]"#,
        r#"["stat",true,1]"#,
        r#"["stat",0,false]"#,
        r#"["stat",0,0,1]"#,
        r#"{"gained":null,"gained":0}"#,
        r#"{"tier":[1],"requirements":[]}"#,
    ] {
        mutations(text, |bytes| {
            compare!(GrooveStatsSubmitApiStatImprovement, bytes)
        });
        mutations(text, |bytes| {
            compare!(GrooveStatsSubmitApiAchievementReward, bytes)
        });
    }
    let mut state = 0x37a9123451234567u64;
    for _ in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let number = f64::from_bits(state);
        if number.is_finite() {
            let text = serde_json::json!({"topScorePoints":number,"rateDelta":number}).to_string();
            compare!(GrooveStatsSubmitApiEvent, text.as_bytes());
            let text = serde_json::json!({"tier":number}).to_string();
            compare!(GrooveStatsSubmitApiAchievementReward, text.as_bytes());
        }
    }
}

#[test]
fn submit_response_runtime_is_native_and_preserves_http_error_boundary() {
    let src = include_str!("../../../crates/deadsync-online/src/groovestats.rs");
    let handler = src
        .split("fn submit_score_request_to_url(")
        .nth(1)
        .unwrap()
        .split("pub fn submit_request(")
        .next()
        .unwrap();
    assert!(handler.contains("deadlib_serialize::json::decode_str(body_text.as_str())"));
    assert!(handler.contains("read_text_body_or_empty(response)"));
    assert!(handler.contains("if !status.is_success()"));
    assert!(handler.contains("response.error.trim()"));
    assert!(handler.contains("log_body_snippet(body_text)"));
    assert!(!handler.contains("serde_json::"));
    let schema = include_str!("../../../crates/deadsync-online/src/groovestats/submit_response.rs");
    assert!(!schema.contains("serde::"));
    assert!(!schema.contains("serde_json::"));
}
