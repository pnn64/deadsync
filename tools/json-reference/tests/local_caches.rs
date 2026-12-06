//! The actual native local cache formats versus the preceding Serde codecs.
#![cfg(feature = "native")]
#![allow(dead_code)]
#[path = "../../../crates/deadsync-online/src/cache_json.rs"]
mod native;
mod old {
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    pub type UnlockCache = HashMap<String, HashMap<String, bool>>;
    #[derive(Serialize, Deserialize)]
    pub struct UnlockCacheFile(pub UnlockCache);
    pub fn decode_verdicts(text: &str) -> HashMap<u64, bool> {
        serde_json::from_str::<HashMap<String, bool>>(text)
            .map(|raw| {
                raw.into_iter()
                    .filter_map(|(id, verdict)| id.parse().ok().map(|id| (id, verdict)))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn encode_verdicts(verdicts: &HashMap<u64, bool>) -> String {
        serde_json::to_string(verdicts).unwrap()
    }
    pub fn decode_unlocks(text: &str) -> Result<UnlockCache, String> {
        serde_json::from_str::<UnlockCacheFile>(text)
            .map(|file| file.0)
            .map_err(|e| e.to_string())
    }
    pub fn encode_unlocks(cache: &UnlockCache) -> String {
        serde_json::to_string(cache).unwrap()
    }
}
use std::collections::HashMap;

#[test]
fn numeric_verdict_keys_preserve_legacy_behavior() {
    let compare = |text: &str| {
        assert_eq!(
            old::decode_verdicts(text),
            native::decode_verdicts(text),
            "{text:?}"
        );
    };
    for text in [
        "{}",
        "[]",
        "null",
        "false",
        "",
        "bad",
        r#"{"0":true,"18446744073709551615":false}"#,
        r#"{"18446744073709551616":false,"-1":true," 1":true,"1 ":false, "":true}"#,
        r#"{"1":false,"1":true,"\u0031":false}"#,
        r#"{"001":true,"+02":false,"invalid":true,"\u0033":true,"0":false}"#,
        r#"{"19":true,"invalid":false,"+2":true,"19":false,"+2":false}"#,
        r#"{"invalid":null,"1":true}"#,
        r#"{"1":true,"2":"false"}"#,
        r#"{"1":true,"\ud800":false}"#,
        r#"{"1":true,"2":false,}"#,
        r#"{"1":true} trailing"#,
    ] {
        compare(text);
        for i in 0..=text.len() {
            if text.is_char_boundary(i) {
                compare(&text[..i]);
            }
        }
    }
    // The original intentionally has no deterministic winner for different
    // raw spellings of the same number, but duplicate raw keys are last-wins.
    let text = r#"{"1":false,"01":true,"+1":false,"01":false,"+1":false,"4":true}"#;
    compare(text);
    let text = r#"{"1":true,"01":false,"+1":true,"4":false}"#;
    for decode in [old::decode_verdicts, native::decode_verdicts] {
        let decoded = decode(text);
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded.get(&4), Some(&false));
        assert!(decoded.contains_key(&1));
    }
    let text = r#"{"1":true,"01":false,"01":true,"+1":true,"+1":true}"#;
    compare(text);
}

fn native_verdict_text(verdicts: &HashMap<u64, bool>) -> String {
    let mut scratch = [0; native::VERDICT_SCRATCH_BYTES];
    native::encode_verdicts(verdicts, &mut scratch).into_owned()
}

#[test]
fn verdict_writer_matches_exact_decimal_bytes() {
    let mut verdicts = HashMap::new();
    let mut seed = 0x9876_4321_abcdef01_u64;
    for number in [
        0,
        1,
        9,
        10,
        99,
        100,
        9999,
        10000,
        1_000_000,
        u32::MAX as u64,
        u64::MAX,
    ] {
        verdicts.insert(number, number % 2 == 0);
    }
    // Cover every spelling in the specialized four/five-digit range.
    for number in 0..=100_000 {
        verdicts.insert(number, number % 2 == 0);
    }
    for _ in 0..10000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        verdicts.insert(seed, seed & 4 == 0);
    }
    assert_eq!(
        old::encode_verdicts(&verdicts),
        native_verdict_text(&verdicts)
    );
    assert_eq!(
        native::decode_verdicts(&native_verdict_text(&verdicts)),
        verdicts
    );
    assert_eq!(
        old::encode_verdicts(&HashMap::new()),
        native_verdict_text(&HashMap::new())
    );
}

#[test]
fn unlock_cache_bytes_and_errors_match() {
    let compare = |text: &str| {
        assert_eq!(
            old::decode_unlocks(text),
            native::decode_unlocks(text),
            "{text:?}"
        )
    };
    let fixture = r#"{"https://example.invalid/unlock.zip":{"Stamina RPG 10 - Shops":true,"Other pack":false},"a\\b\t\"":{"é\u96ea\uD83D\uDE00":true,"x\u0000y":false}}"#;
    for text in [
        fixture,
        "{}",
        "[]",
        "null",
        "false",
        "",
        r#"{"a":{}}"#,
        r#"{"a":{"b":true,"b":false},"a":{"c":true}}"#,
        r#"{"a":{"b":true,"\u0062":false}}"#,
        r#"{"a":null}"#,
        r#"{"a":[]}"#,
        r#"{"a":{"b":null}}"#,
        r#"{"a":{"b":true,"c":0}}"#,
        r#"{"a":{"b":{"c":true}}}"#,
        r#"{"a":{"b":"true"}}"#,
        r#"{"a":{"\ud800":true}}"#,
        r#"{"a":{"b":true,}}"#,
        r#"{"a":{"b":true},}"#,
        r#"{"a":{"b":true}} trailing"#,
        r#"{1:{"b":true}}"#,
    ] {
        compare(text);
        for i in 0..=text.len() {
            if text.is_char_boundary(i) {
                compare(&text[..i]);
            }
        }
        for (i, ch) in text.char_indices() {
            for b in [' ', '\\', ',', ':', '"', ']', '0', '\n'] {
                let mut mutated = text.to_owned();
                mutated.replace_range(i..i + ch.len_utf8(), &b.to_string());
                compare(&mutated);
            }
        }
    }
    let mut cache = old::decode_unlocks(fixture).unwrap();
    for i in 0..100 {
        cache.insert(
            format!("https://example.invalid/packs/{i}.zip"),
            HashMap::from([
                (format!("Pack {i} \u{1f98a}"), true),
                ("Second pack".to_owned(), false),
            ]),
        );
    }
    let expected = old::encode_unlocks(&cache);
    assert_eq!(native::encode_unlocks(&cache), expected);
    assert_eq!(native::decode_unlocks(&expected).unwrap(), cache);
    use deadlib_serialize::json;
    let wrapped = native::UnlockCacheFile(cache.clone());
    assert_eq!(json::to_string(&wrapped), expected);
    assert_eq!(
        json::decode_str::<native::UnlockCacheFile>(&expected)
            .unwrap()
            .0,
        cache
    );
}

#[test]
fn unsigned_object_fields_pretty_and_compact() {
    use deadlib_serialize::json::{self, Encode, Writer};
    struct Keys<'a>(&'a [(u64, bool)]);
    impl Encode for Keys<'_> {
        fn encode<const PRETTY: bool>(&self, w: &mut Writer<'_, PRETTY>) {
            w.object(|object| {
                for &(key, value) in self.0 {
                    object.field_u64(key, &value);
                }
            });
        }
    }
    let values = [(0, true), (1, false), (18446744073709551615, true)];
    let value = Keys(&values);
    let reference: std::collections::BTreeMap<_, _> = values.into_iter().collect();
    assert_eq!(
        json::to_string(&value),
        serde_json::to_string(&reference).unwrap()
    );
    assert_eq!(
        json::to_string_pretty(&value),
        serde_json::to_string_pretty(&reference).unwrap()
    );
}

#[test]
fn runtime_caches_use_native_json() {
    let beginner = include_str!("../../../crates/deadsync-online/src/beginner.rs");
    let downloads = include_str!("../../../crates/deadsync-online/src/downloads.rs");
    let wire = include_str!("../../../crates/deadsync-online/src/cache_json.rs");
    for source in [beginner, downloads] {
        for line in source.lines().take_while(|line| *line != "mod tests {") {
            assert!(!line.contains("serde_json::"));
            assert!(!line.contains("serde::"));
        }
    }
    assert!(!wire.contains("serde_json::"));
    assert!(!wire.contains("serde::"));
}
