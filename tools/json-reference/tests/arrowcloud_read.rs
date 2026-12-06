//! ArrowCloud's read-side wire formats compared with the original Serde implementation.
#![cfg(feature = "native")]
#![allow(dead_code)]
#[path = "../../../crates/deadsync-online/src/arrowcloud/read_wire.rs"]
mod native;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ArrowCloudLeaderboard {
    Ex = 2,
    Itg = 3,
    HardEx = 4,
}

impl ArrowCloudLeaderboard {
    pub const ALL_GLOBAL: [Self; 3] = [Self::HardEx, Self::Ex, Self::Itg];

    #[inline(always)]
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    #[inline(always)]
    #[must_use]
    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            2 => Some(Self::Ex),
            3 => Some(Self::Itg),
            4 => Some(Self::HardEx),
            _ => None,
        }
    }
}

#[cfg(feature = "native")]
impl deadlib_serialize::json::Encode for ArrowCloudLeaderboard {
    fn encode<const PRETTY: bool>(&self, writer: &mut deadlib_serialize::json::Writer<'_, PRETTY>) {
        deadlib_serialize::json::Encode::encode(&self.id(), writer);
    }
}

mod old {
    use super::ArrowCloudLeaderboard;
    use serde::{Deserialize, Deserializer, Serialize};
    use std::collections::HashMap;

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudRetrieveScoresRequest<'a> {
        pub chart_hashes: &'a [String],
        #[serde(serialize_with = "serialize_leaderboard_ids")]
        pub leaderboard_ids: &'a [ArrowCloudLeaderboard],
        #[serde(skip_serializing_if = "Option::is_none")]
        pub user_id: Option<&'a str>,
    }

    fn serialize_leaderboard_ids<S: serde::Serializer>(
        ids: &&[ArrowCloudLeaderboard],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(ids.iter().map(|id| id.id()))
    }

    #[derive(Deserialize, Debug, Default)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudRetrieveScoresResponse {
        #[serde(default)]
        pub scores: HashMap<String, HashMap<String, ArrowCloudRetrieveScoreEntry>>,
    }

    #[derive(Deserialize, Debug, Default, Clone)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudRetrieveScoreEntry {
        /// Score percent on a 0..100 scale (string in JSON, e.g. `"99.12"`).
        /// `None` means the server returned an entry without a score field.
        #[serde(default, deserialize_with = "de_optional_f64_from_string_or_number")]
        pub score: Option<f64>,
        #[serde(default)]
        pub grade: Option<String>,
        /// ISO-8601 / RFC-3339 timestamp string, e.g. `"2026-05-03T19:10:17.504Z"`.
        #[serde(default)]
        pub date: Option<String>,
        #[serde(default, deserialize_with = "de_optional_i64_from_string_or_number")]
        pub play_id: Option<i64>,
        #[serde(default)]
        pub is_fail: bool,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudLeaderboardsApiResponse {
        #[serde(default)]
        pub leaderboards: Vec<ArrowCloudLeaderboardPane>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudLeaderboardPane {
        #[serde(default)]
        pub r#type: String,
        #[serde(default)]
        pub scores: Vec<ArrowCloudLeaderboardEntry>,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub page: u32,
        #[serde(default)]
        pub has_next: bool,
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub total_pages: u32,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudLeaderboardEntry {
        #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
        pub rank: u32,
        #[serde(default, deserialize_with = "de_f64_from_string_or_number")]
        pub score: f64, // 0..100
        #[serde(default)]
        pub alias: String,
        #[serde(default)]
        pub date: String,
        #[serde(default)]
        pub user_id: String,
        #[serde(default)]
        pub is_rival: bool,
        #[serde(default)]
        pub is_self: bool,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudUserApiResponse {
        pub user: ArrowCloudUserApiUser,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct ArrowCloudUserApiUser {
        #[serde(default)]
        pub id: String,
        #[serde(default)]
        pub rival_user_ids: Vec<String>,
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
    enum F64OrString {
        F64(f64),
        String(String),
    }

    fn de_f64_from_string_or_number<'de, D>(deserializer: D) -> Result<f64, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<F64OrString>::deserialize(deserializer)? {
            Some(F64OrString::F64(v)) => Ok(v),
            Some(F64OrString::String(text)) => Ok(text.trim().parse::<f64>().unwrap_or(0.0)),
            None => Ok(0.0),
        }
    }

    fn de_optional_f64_from_string_or_number<'de, D>(
        deserializer: D,
    ) -> Result<Option<f64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<F64OrString>::deserialize(deserializer)? {
            Some(F64OrString::F64(v)) => Ok(Some(v)),
            Some(F64OrString::String(text)) => Ok(text.trim().parse::<f64>().ok()),
            None => Ok(None),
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

    fn de_optional_i64_from_string_or_number<'de, D>(
        deserializer: D,
    ) -> Result<Option<i64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<StringOrNumber>::deserialize(deserializer)? {
            Some(StringOrNumber::I64(v)) => Ok(Some(v)),
            Some(StringOrNumber::U64(v)) => Ok(i64::try_from(v).ok()),
            Some(StringOrNumber::F64(v)) => {
                if v.is_finite() && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
                    Ok(Some(v as i64))
                } else {
                    Ok(None)
                }
            }
            Some(StringOrNumber::String(text)) => Ok(text.trim().parse::<i64>().ok()),
            None => Ok(None),
        }
    }
}
use deadlib_serialize::json;
use std::collections::BTreeMap;

macro_rules! boards {
    ($result:expr) => {
        $result
            .map(|r| {
                r.leaderboards
                    .into_iter()
                    .map(|p| {
                        (
                            p.r#type,
                            p.page,
                            p.has_next,
                            p.total_pages,
                            p.scores
                                .into_iter()
                                .map(|s| {
                                    (
                                        s.rank,
                                        s.score.to_bits(),
                                        s.alias,
                                        s.date,
                                        s.user_id,
                                        s.is_rival,
                                        s.is_self,
                                    )
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .map_err(|e| e.to_string())
    };
}
macro_rules! bulk {
    ($result:expr) => {
        $result
            .map(|r| {
                r.scores
                    .into_iter()
                    .map(|(k, v)| {
                        (
                            k,
                            v.into_iter()
                                .map(|(b, s)| {
                                    (
                                        b,
                                        (
                                            s.score.map(f64::to_bits),
                                            s.grade,
                                            s.date,
                                            s.play_id,
                                            s.is_fail,
                                        ),
                                    )
                                })
                                .collect::<BTreeMap<_, _>>(),
                        )
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .map_err(|e| e.to_string())
    };
}
macro_rules! user {
    ($result:expr) => {
        $result
            .map(|r| (r.user.id, r.user.rival_user_ids))
            .map_err(|e| e.to_string())
    };
}

fn mutations(text: &str, compare: impl Fn(&[u8])) {
    let bytes = text.as_bytes();
    for end in 0..=bytes.len() {
        compare(&bytes[..end]);
    }
    for i in 0..bytes.len() {
        for b in [
            0, b' ', b'\r', b'\n', b'"', b'}', b']', b':', b'0', b'\\', 0xff,
        ] {
            let mut altered = bytes.to_vec();
            altered[i] = b;
            compare(&altered);
        }
    }
}

#[test]
fn leaderboard_numeric_unions_and_shapes() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            boards!(serde_json::from_slice::<
                old::ArrowCloudLeaderboardsApiResponse,
            >(bytes)),
            boards!(json::decode_slice::<
                native::ArrowCloudLeaderboardsApiResponse,
            >(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    };
    let fixture = r#"{"leaderboards":[{"type":"HardEX","page":"2","totalPages":"4","hasNext":true,"scores":[{"rank":"7","score":"98.31","alias":"YOU","date":"2026-04-18T12:34:56.000Z","userId":"self","isSelf":true}]}]}"#;
    mutations(fixture, compare);
    for token in [
        "null",
        "0",
        "-0",
        "-1",
        "1",
        "1.0",
        "-1.75",
        "1e2",
        "4294967295",
        "4294967296",
        "18446744073709551615",
        "18446744073709551616",
        "1e308",
        "1e9999",
        r#""  +12  ""#,
        r#""1.0""#,
        r#""bad""#,
        r#""NaN""#,
        r#""-inf""#,
        r#""1e9999""#,
        r#""\u0037""#,
        r#""\ud800""#,
        "true",
        "false",
        "[]",
        "[null]",
        "{}",
        "{\"ignored\":1}",
        r#"{"bad":"\ud800"}"#,
        "1.00000000000000011102230246251565404236316680908203125",
    ] {
        for field in ["rank", "score"] {
            let text = format!(r#"{{"leaderboards":[{{"scores":[{{"{field}":{token} }}]}}]}}"#);
            compare(text.as_bytes());
        }
        for field in ["page", "totalPages"] {
            let text = format!(r#"{{"leaderboards":[{{"{field}":{token} }}]}}"#);
            compare(text.as_bytes());
        }
    }
    for text in [
        "{}",
        "[]",
        "null",
        "false",
        r#"{"leaderboards":null}"#,
        r#"{"leaderboards":[{}]}"#,
        r#"{"leaderboards":[{"scores":[{}]}]}"#,
        r#"{"leaderboards":[{"page":true   }]}"#,
        r#"{"leaderboards":[{"scores":[{"score":true    }]}]}"#,
        r#"{"leaderboards":[{"scores":[{"score":true  ,"alias":"later"}]}]}"#,
        r#"{"leaderboards":[{"scores":[{"rank":{}  }] }]}"#,
        r#"{"leaderboards":[{"scores":[{"score":1,"score":2}]}]}"#,
        r#"{"leaderboards":[{"scores":[{"score":1,"score" }]}]}"#,
        r#"{"leaderboards":[{"scores":[{"score":1,"alias":null}]}]}"#,
        r#"{"leaderboards":[{"scores":[{"score":1,"unknown":1e9999,"text":"\ud800"}]}]}"#,
        r#"[[["Golf",[[1,"3.82","A","D","U",false,true]],1,false,1]]]"#,
        r#"[[["Golf",[[1,"3.82"]]]]]"#,
        r#"{"leaderboards":[["Golf",[],1,false,1,0]]}"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
    for depth in [124, 125, 126, 127, 128, 200] {
        let text = format!(
            r#"{{"leaderboards":[{{"scores":[{{"rank":{}0{}}}]}}]}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        );
        compare(text.as_bytes());
    }
}

#[test]
fn bulk_optional_numbers_maps_and_defaults() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            bulk!(serde_json::from_slice::<
                old::ArrowCloudRetrieveScoresResponse,
            >(bytes)),
            bulk!(json::decode_slice::<native::ArrowCloudRetrieveScoresResponse>(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        )
    };
    let fixture = r#"{"scores":{"006fb5c4890e98a2":{"2":{"score":"99.12","grade":"Tristar","date":"2026-05-03T19:10:17.504Z","playId":"123","isFail":false},"3":{"score":99.89}},"0092bb246527b2ec":{"2":{"score":"97.44","grade":"Twostar"}}}}"#;
    mutations(fixture, compare);
    for token in [
        "null",
        "0",
        "-0",
        "-1.5",
        "1.5",
        "-9223372036854775808",
        "-9223372036854775809",
        "9223372036854775807",
        "9223372036854775808",
        "18446744073709551615",
        "18446744073709551616",
        "9.223372036854776e18",
        "-9.223372036854776e18",
        "1e308",
        "1e9999",
        r#""   -21  ""#,
        r#""+3""#,
        r#""0.0""#,
        r#""NaN""#,
        r#""-inf""#,
        r#""bad""#,
        r#""\u0031""#,
        "true",
        "[]",
        "{}",
        "[1]",
        r#"{"x":1}"#,
    ] {
        for field in ["score", "playId"] {
            let text = format!(r#"{{"scores":{{"chart":{{"3":{{"{field}":{token} }}}}}}}}"#);
            compare(text.as_bytes());
        }
    }
    for text in [
        "{}",
        "[]",
        "false",
        "null",
        r#"{"scores":null}"#,
        r#"{"scores":{"chart":{"2":{},"3":{}}}}"#,
        r#"{"scores":{"chart":{"2":{"grade":null,"date":null,"isFail":null}}}}"#,
        r#"{"scores":{"chart":{"2":{"score":1,"playId":123},"2":{"score":2}}}}"#,
        r#"{"scores":{"chart":{"2":{"score":1}},"chart":{"3":{"score":2}}}}"#,
        r#"{"scores":{"chart":{"2":{"playId":1,"playId":2}}}}"#,
        r#"{"scores":{"chart":{"2":{"score":true    }}}}"#,
        r#"{"scores":{"chart":{"2":{"score":true   ,"date":"a"}}}}"#,
        r#"{"scores":{"chart":{"2":{"score":1,"extra":"\ud800","other":1e9999}}}}"#,
        r#"[{"chart":{"2":["99.12","Tristar","date",1,false]}}]"#,
        r#"[{"chart":{"2":["99.12"]}}]"#,
        r#"{"scores":[["chart",{}]]}"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn user_required_fields_and_escaping() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            user!(serde_json::from_slice::<old::ArrowCloudUserApiResponse>(
                bytes
            )),
            user!(json::decode_slice::<native::ArrowCloudUserApiResponse>(
                bytes
            )),
            "{:?}",
            String::from_utf8_lossy(bytes)
        )
    };
    for text in [
        r#"{"user":{"id":"self","rivalUserIds":["rival","\u00e9\uD83D\uDE00"]}}"#,
        "{}",
        "[]",
        "null",
        r#"{"user":{}}"#,
        r#"{"user":{"id":null}}"#,
        r#"{"user":{"rivalUserIds":null}}"#,
        r#"{"user":{"rivalUserIds":[1]}}"#,
        r#"{"user":{"id":"one","id":"two"}}"#,
        r#"{"user":{"id":"one","id" }}"#,
        r#"{"user":{"id":"one","extra":"\ud800","value":1e9999}}"#,
        r#"[["self",["rival"]]]"#,
        r#"[[]]"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn request_bytes_match_actual_pretty_wire_and_compact_schema() {
    let mut hashes = vec![
        "006fb5c4890e98a2".to_owned(),
        "escaped\"\n\u{1f98a}".to_owned(),
    ];
    hashes.extend((0..1000).map(|i| format!("{i:016x}")));
    for count in [0, 1, 2, 100, 1000] {
        for ids in [
            &[][..],
            &ArrowCloudLeaderboard::ALL_GLOBAL[..],
            &[ArrowCloudLeaderboard::Itg][..],
            &[ArrowCloudLeaderboard::Ex, ArrowCloudLeaderboard::Ex][..],
        ] {
            for user_id in [None, Some(""), Some("user-1"), Some("quoted\"\n\u{1f98a}")] {
                let old = old::ArrowCloudRetrieveScoresRequest {
                    chart_hashes: &hashes[..count],
                    leaderboard_ids: ids,
                    user_id,
                };
                let new = native::ArrowCloudRetrieveScoresRequest {
                    chart_hashes: &hashes[..count],
                    leaderboard_ids: ids,
                    user_id,
                };
                assert_eq!(
                    native::encode_retrieve_request(&new),
                    serde_json::to_vec_pretty(&old).unwrap()
                );
                assert_eq!(json::to_vec(&new), serde_json::to_vec(&old).unwrap());
            }
        }
    }
}

#[test]
fn read_endpoints_use_native_codecs() {
    let wire = include_str!("../../../crates/deadsync-online/src/arrowcloud/read_wire.rs");
    assert!(!wire.contains("serde_json::"));
    assert!(!wire.contains("serde::"));
    let runtime = include_str!("../../../crates/deadsync-online/src/arrowcloud.rs");
    let get = runtime
        .split("fn get_arrowcloud_json")
        .nth(1)
        .unwrap()
        .split("pub fn fetch_leaderboards")
        .next()
        .unwrap();
    assert!(get.contains("read_native_json_body"));
    let retrieve = runtime
        .split("pub fn retrieve_scores(")
        .nth(1)
        .unwrap()
        .split("pub fn score_from_retrieve_entry")
        .next()
        .unwrap();
    assert!(retrieve.contains("read_native_json_body"));
    assert!(retrieve.contains("encode_retrieve_request"));
    assert!(!retrieve.contains("send_json"));
}
