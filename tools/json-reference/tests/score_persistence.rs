//! Native local score persistence vs the exact preceding Serde schemas.
#![cfg(feature = "score-schemas")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-score/src/ghost.rs"]
mod native_ghost;
#[path = "../../../crates/deadsync-score/src/itl/wire.rs"]
mod native_itl;
mod old_ghost {
    use serde::{Deserialize, Serialize};
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct GhostData {
        #[serde(default)]
        pub itg: Vec<f64>,
        #[serde(default)]
        pub ex: Vec<f64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub hard_ex: Vec<f64>,
    }
}
mod old_itl {
    use hashbrown::HashMap as FastHashMap;
    use serde::de::Deserializer;
    use serde::{Deserialize, Serialize};
    #[derive(Debug, Default, Clone, Serialize, Deserialize)]
    pub struct ItlFileData {
        #[serde(rename = "pathMap", default)]
        pub path_map: FastHashMap<String, String>,
        #[serde(rename = "hashMap", default)]
        pub hash_map: FastHashMap<String, ItlHashEntry>,
        #[serde(default)]
        pub points: Vec<u32>,
        #[serde(rename = "pointsSingle", default)]
        pub points_single: Vec<u32>,
        #[serde(rename = "pointsDouble", default)]
        pub points_double: Vec<u32>,
        #[serde(rename = "unlockFolders", default)]
        pub unlock_folders: FastHashMap<String, bool>,
    }
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    pub struct ItlHashEntry {
        #[serde(default)]
        pub judgments: ItlJudgments,
        #[serde(default, deserialize_with = "deserialize_itl_ex")]
        pub ex: u32,
        #[serde(rename = "clearType", default)]
        pub clear_type: u8,
        #[serde(default)]
        pub points: u32,
        #[serde(rename = "usedCmod", default)]
        pub used_cmod: bool,
        #[serde(default)]
        pub date: String,
        #[serde(rename = "noCmod", default)]
        pub no_cmod: bool,
        #[serde(rename = "passingPoints", default)]
        pub passing_points: u32,
        #[serde(rename = "maxScoringPoints", default)]
        pub max_scoring_points: u32,
        #[serde(rename = "maxPoints", default)]
        pub max_points: u32,
        #[serde(default)]
        pub rank: Option<u32>,
        #[serde(rename = "stepsType", default)]
        pub steps_type: String,
        #[serde(default)]
        pub passes: u32,
    }
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    pub struct ItlJudgments {
        #[serde(rename = "W0", default)]
        pub w0: u32,
        #[serde(rename = "W1", default)]
        pub w1: u32,
        #[serde(rename = "W2", default)]
        pub w2: u32,
        #[serde(rename = "W3", default)]
        pub w3: u32,
        #[serde(rename = "W4", default)]
        pub w4: u32,
        #[serde(rename = "W5", default)]
        pub w5: u32,
        #[serde(rename = "Miss", default)]
        pub miss: u32,
        #[serde(rename = "totalSteps", default)]
        pub total_steps: u32,
        #[serde(rename = "Holds", default)]
        pub holds: u32,
        #[serde(rename = "totalHolds", default)]
        pub total_holds: u32,
        #[serde(rename = "Mines", default)]
        pub mines: u32,
        #[serde(rename = "totalMines", default)]
        pub total_mines: u32,
        #[serde(rename = "Rolls", default)]
        pub rolls: u32,
        #[serde(rename = "totalRolls", default)]
        pub total_rolls: u32,
    }
    fn deserialize_itl_ex<'de, D>(deserializer: D) -> Result<u32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0);
        if !raw.is_finite() || raw <= 0.0 {
            return Ok(0);
        }
        let scaled = if raw <= 100.0001 { raw * 100.0 } else { raw };
        Ok(scaled.round().clamp(0.0, 10_000.0) as u32)
    }
}
use deadlib_serialize::json;

fn same_error(a: serde_json::Error, b: json::DecodeError, input: &[u8]) {
    assert_eq!(
        a.to_string(),
        b.to_string(),
        "{:?}",
        String::from_utf8_lossy(input)
    );
    assert_eq!(
        (a.line(), a.column(), a.is_data(), a.is_eof(), a.is_syntax()),
        (b.line(), b.column(), b.is_data(), b.is_eof(), b.is_syntax())
    );
}
fn ghost_same(input: &[u8]) {
    match (
        serde_json::from_slice::<old_ghost::GhostData>(input),
        json::decode_slice::<native_ghost::GhostData>(input),
    ) {
        (Ok(a), Ok(b)) => {
            for (left, right) in [(&a.itg, &b.itg), (&a.ex, &b.ex), (&a.hard_ex, &b.hard_ex)] {
                assert_eq!(left.len(), right.len());
                assert!(
                    left.iter()
                        .zip(right)
                        .all(|(x, y)| x.to_bits() == y.to_bits())
                );
            }
            assert_eq!(serde_json::to_vec(&a).unwrap(), json::to_vec(&b));
            assert_eq!(
                serde_json::to_vec_pretty(&a).unwrap(),
                json::to_vec_pretty(&b)
            );
        }
        (Err(a), Err(b)) => same_error(a, b, input),
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}

#[test]
fn ghost_histories_and_legacy_defaults() {
    for input in [
        "{}",
        "[]",
        "[[]]",
        r#"{"itg":[5,10,10],"ex":[3.5,6.5,6.5]}"#,
        r#"{"itg":[-0,-0.0,0,1.5,-5.5],"ex":[1e-300,1e300,1.2345678901234567],"hard_ex":[3.0]}"#,
        r#"{"itg":[],"itg":[]}"#,
        r#"{"itg":[null]}"#,
        r#"{"itg":[true]}"#,
        r#"{"itg":[1e309]}"#,
        r#"{"itg":[1,]}"#,
        r#"{"itg":[1 2]}"#,
        r#"{"itg":null}"#,
        r#"{"unknown":{"a":["\ud800",1e999]}}"#,
        r#"{"\u0069tg":[1.0],"hard_ex":[]}"#,
        "[[1.0],[2.0],[3.0]]",
        "null",
        "true",
    ] {
        for end in 0..=input.len() {
            ghost_same(&input.as_bytes()[..end]);
        }
    }
}

#[test]
fn dense_float_arrays_match_exact_reference_bytes_and_bits() {
    // Mix the fast-path score values, threshold edges, zero signs and
    // arbitrary finite bit patterns in one dense typed array.
    let mut values = vec![
        0.0,
        -0.0,
        1.0,
        0.5,
        -0.5,
        999999999.5,
        1_000_000_000.0,
        -1_000_000_000.0,
    ];
    let mut seed = 0x93a7_1f4b_8191_2345u64;
    for i in 0..100_000u32 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let n = f64::from_bits(seed);
        if n.is_finite() {
            values.push(n);
        }
        values.push(f64::from((i as i32) - 50000) * 0.5);
    }
    let old = old_ghost::GhostData {
        itg: values.clone(),
        ex: values.into_iter().rev().collect(),
        hard_ex: vec![],
    };
    ghost_same(&serde_json::to_vec(&old).unwrap());
    let nonfinite = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0];
    assert_eq!(
        serde_json::to_vec(&nonfinite).unwrap(),
        json::to_vec(&nonfinite)
    );
}

fn itl_same(input: &[u8]) {
    match (
        serde_json::from_slice::<old_itl::ItlFileData>(input),
        json::decode_slice::<native_itl::ItlFileData>(input),
    ) {
        (Ok(a), Ok(b)) => {
            assert_eq!(
                serde_json::to_value(&a).unwrap(),
                serde_json::from_slice::<serde_json::Value>(&json::to_vec(&b)).unwrap()
            );
            assert_eq!(
                serde_json::to_value(&a).unwrap(),
                serde_json::from_slice::<serde_json::Value>(&json::to_vec_pretty(&b)).unwrap()
            );
        }
        (Err(a), Err(b)) => same_error(a, b, input),
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}

#[test]
fn itl_maps_defaults_and_custom_ex_values() {
    for input in [
        "{}",
        "[]",
        "[{}]",
        r#"[{},{"key":[{},94.37]}]"#,
        r#"{"pathMap":{"/Songs/ITL Online 2026/Example":"deadbeefcafebabe"},"hashMap":{"deadbeefcafebabe":{"ex":94.37,"points":4200,"clearType":5,"judgments":{"W0":90,"W1":10}}},"unlockFolders":{"/Songs/ITL Online 2026/Example":true}}"#,
        r#"{"pathMap":{"a":"b","\u0061":"c"},"hashMap":{"a":{"ex":100},"a":{"ex":9437}}}"#,
        r#"{"hashMap":{"a":{"judgments":[1,2,3],"date":"date","rank":null,"unknown":[1e999]}}}"#,
        r#"{"hashMap":{"x":{"ex":null}}}"#,
        r#"{"hashMap":{"x":{"ex":"94.37"}}}"#,
        r#"{"hashMap":{"x":{"ex":true}}}"#,
        r#"{"hashMap":{"x":{"ex":1,"ex":2}}}"#,
        r#"{"hashMap":null}"#,
        r#"{"pathMap":[]}"#,
        r#"{"pathMap":{"a":null}}"#,
        r#"{"points":[1,2,3],"pointsSingle":[4,5],"pointsDouble":[6],"unlockFolders":{"a":false}}"#,
        r#"{"hashMap":{"x":{"clearType":256}}}"#,
        r#"{"hashMap":{"x":{"judgments":{"W0":-1}}}}"#,
        r#"{"hashMap":{"x":{"rank":null}},"hashMap":{}}"#,
        "null",
        "true",
    ] {
        for end in 0..=input.len() {
            itl_same(&input.as_bytes()[..end]);
        }
    }
    for value in [
        "-1",
        "-0",
        "0",
        "0.001",
        "0.005",
        "0.015",
        "1.005",
        "94.37",
        "9437",
        "99.999999",
        "100.0001",
        "100.00010000000001",
        "100.0002",
        "100",
        "100.01",
        "9999.5",
        "10001",
        "1e308",
        "1e309",
        "null",
        "\"94.3\"",
    ] {
        let text = format!(r#"{{"hashMap":{{"x":{{"ex":{value}}}}}}}"#);
        itl_same(text.as_bytes());
    }
    let native = json::decode_str::<native_itl::ItlFileData>(
        r#"{"pathMap":{"key-a":"a","key-b":"b","key-c":"c"},"hashMap":{},"unlockFolders":{}}"#,
    )
    .unwrap();
    let output = json::to_string(&native);
    let offsets = native
        .path_map
        .keys()
        .map(|key| output.find(&format!("\"{key}\"")).unwrap())
        .collect::<Vec<_>>();
    assert!(offsets.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(
        json::to_string(&native_itl::ItlFileData::default()),
        r#"{"pathMap":{},"hashMap":{},"points":[],"pointsSingle":[],"pointsDouble":[],"unlockFolders":{}}"#
    );
}
