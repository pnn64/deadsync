//! GrooveStats QR-login wire bytes and classification versus the actual Serde feature graph.
#![cfg(feature = "groovestats-qr")]
#[path = "../../../crates/deadsync-online/src/groovestats/qr_wire.rs"]
mod native;
mod old {
    use serde::Deserialize;

    #[must_use]
    pub fn qr_login_uuid_message(uuid: &str) -> String {
        serde_json::json!({ "event": "uuid", "data": { "uuid": uuid } }).to_string()
    }

    /// Effect to dispatch when a raw `GrooveStats` QR-login WebSocket text
    /// frame arrives.  The caller owns transport and channel routing.
    #[derive(Debug, PartialEq, Eq)]
    pub enum GrooveStatsQrLoginWsEffect {
        Ignore,
        DeliverApiKey {
            side: u8,
            api_key: String,
            username: String,
        },
    }

    #[derive(Deserialize, Debug)]
    struct GrooveStatsWsEnvelope {
        event: String,
        #[serde(default)]
        data: Option<GrooveStatsApiKeyPayload>,
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase")]
    struct GrooveStatsApiKeyPayload {
        #[serde(default)]
        uuid: Option<String>,
        #[serde(default)]
        api_key: Option<String>,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        side: Option<u8>,
    }

    #[must_use]
    pub fn classify_qr_login_ws_message(
        text: &str,
        expected_uuid: &str,
    ) -> GrooveStatsQrLoginWsEffect {
        let Ok(env) = serde_json::from_str::<GrooveStatsWsEnvelope>(text) else {
            return GrooveStatsQrLoginWsEffect::Ignore;
        };
        if env.event != "apiKey" {
            return GrooveStatsQrLoginWsEffect::Ignore;
        }
        let Some(data) = env.data else {
            return GrooveStatsQrLoginWsEffect::Ignore;
        };
        if data.uuid.as_deref() != Some(expected_uuid) {
            return GrooveStatsQrLoginWsEffect::Ignore;
        }
        let api_key = data.api_key.unwrap_or_default();
        if api_key.trim().is_empty() {
            return GrooveStatsQrLoginWsEffect::Ignore;
        }
        let Some(side @ (1 | 2)) = data.side else {
            return GrooveStatsQrLoginWsEffect::Ignore;
        };
        GrooveStatsQrLoginWsEffect::DeliverApiKey {
            side,
            api_key,
            username: data.username.unwrap_or_default(),
        }
    }
}

macro_rules! normalize {
    ($module:ident, $value:expr) => {
        match $value {
            $module::GrooveStatsQrLoginWsEffect::Ignore => None,
            $module::GrooveStatsQrLoginWsEffect::DeliverApiKey {
                side,
                api_key,
                username,
            } => Some((side, api_key, username)),
        }
    };
}
fn compare(text: &str, uuid: &str) {
    let expected = normalize!(old, old::classify_qr_login_ws_message(text, uuid));
    let actual = normalize!(native, native::classify_qr_login_ws_message(text, uuid));
    assert_eq!(expected, actual, "{text:?} expected UUID {uuid:?}");
}
fn mutations(text: &str, uuid: &str) {
    let bytes = text.as_bytes();
    for end in 0..=bytes.len() {
        if let Ok(prefix) = std::str::from_utf8(&bytes[..end]) {
            compare(prefix, uuid);
        }
    }
    for i in 0..bytes.len() {
        for b in [
            0, b' ', b'\n', b'\r', b'"', b':', b'0', b'\\', b'}', b']', 0xff,
        ] {
            let mut changed = bytes.to_vec();
            changed[i] = b;
            if let Ok(changed) = std::str::from_utf8(&changed) {
                compare(changed, uuid);
            }
        }
    }
}

#[test]
fn announces_uuid_with_exact_insertion_order_and_escaping() {
    assert_eq!(
        old::qr_login_uuid_message("ABC"),
        r#"{"event":"uuid","data":{"uuid":"ABC"}}"#
    );
    let controls: String = (0..32).map(|n| char::from(n as u8)).collect();
    let long = format!("{controls}\"\\\u{e9}\u{65e5}\u{1f3b5}").repeat(700);
    for uuid in [
        "",
        "ABC",
        "0123456789ABCDEF0123456789ABCDEF",
        "\"\\\u{0}\n\u{e9}\u{1f3b5}",
        &controls,
        &long,
    ] {
        assert_eq!(
            old::qr_login_uuid_message(uuid),
            native::qr_login_uuid_message(uuid)
        );
    }
    let mut state = 0x126afbdc98765432u64;
    for i in 0..3000 {
        let uuid: String = (0..i % 110)
            .filter_map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let n = (state >> 32) as u32;
                char::from_u32(if n % 5 == 0 {
                    n % 32
                } else if n % 2 == 0 {
                    n % 128
                } else {
                    n % 0x110000
                })
            })
            .collect();
        assert_eq!(
            old::qr_login_uuid_message(&uuid),
            native::qr_login_uuid_message(&uuid)
        );
    }
}

#[test]
fn classification_matches_missing_fields_escaped_values_and_positional_forms() {
    let fixture = r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy-key","username":"Alice","side":1}}"#;
    mutations(fixture, "ABC");
    for text in [
        "",
        "{}",
        "[]",
        "null",
        "true",
        "not json",
        r#"{"event":"apiKey"}"#,
        r#"{"event":"apiKey","data":null}"#,
        r#"{"event":"apiKey","data":{}}"#,
        r#"{"data":{"uuid":"ABC","apiKey":"dummy","side":2},"event":"apiKey"}"#,
        r#"{"event":"hello","data":{"uuid":"ABC","apiKey":"dummy","side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"OTHER","apiKey":"dummy","side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"\u2003\t","side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"  dummy  ","side":1,"username":"  Alice  "}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":null,"side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","side":2,"username":null}}"#,
        r#"{"event":"api\u004bey","data":{"uuid":"\u0041BC","apiKey":"dummy\u002dkey","username":"A\u00e9\uD83C\uDFB5","side":2}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","side":1},"event":"apiKey"}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","side":1},"data":null}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","\u0061piKey":"other","side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","side":1,"future":{"a":1e9999,"b":"\ud800"}},"another":true}"#,
        r#"{"event":"apiKey","data":{"uuid":"ABC","apiKey":"dummy","side":1}} trailing"#,
        r#"["apiKey"]"#,
        r#"["apiKey",null]"#,
        r#"["apiKey",["ABC","dummy"]]"#,
        r#"["apiKey",["ABC","dummy",null,1]]"#,
        r#"["apiKey",["ABC","dummy","Alice",2]]"#,
        r#"["apiKey",["ABC","dummy","Alice",2,0]]"#,
        r#"["apiKey",["ABC","dummy","Alice",2],0]"#,
        r#"{"event":"apiKey","data":{"uuid":"","apiKey":"dummy","side":1}}"#,
        r#"{"event":"apiKey","data":{"uuid":"\u00e9\uD83C\uDFB5","apiKey":"dummy","side":1}}"#,
    ] {
        for uuid in ["ABC", "OTHER", "", "\u{e9}\u{1f3b5}"] {
            compare(text, uuid);
        }
        mutations(text, "ABC");
    }
    for side in [
        "0", "1", "2", "3", "255", "256", "-1", "-0", "1.0", "1e0", "null", "true", "[]", "{}",
        r#""1""#, "01", "1e9999",
    ] {
        compare(
            &format!(
                r#"{{"event":"apiKey","data":{{"uuid":"ABC","apiKey":"dummy","side":{side}}}}}"#
            ),
            "ABC",
        );
    }
    for depth in [124, 125, 126, 127, 128, 200] {
        compare(
            &format!(
                r#"{{"event":"apiKey","data":{{"uuid":"ABC","apiKey":"dummy","side":1,"future":{}0{}}}}}"#,
                "[".repeat(depth),
                "]".repeat(depth)
            ),
            "ABC",
        );
    }
}

#[test]
fn randomized_synthetic_fields_preserve_routing_effect() {
    use serde_json::{Value, json};
    let fields = [
        Value::Null,
        json!("ABC"),
        json!("OTHER"),
        json!(""),
        json!("dummy-key"),
        json!("apiKey"),
        json!("hello"),
        json!("\u{2003}\t"),
        json!("\u{e9}\u{1f3b5}"),
        json!(1),
        json!(2),
        json!(7),
        json!(-1),
        json!(1.0),
        json!(true),
        json!([]),
        json!({}),
    ];
    let keys = ["uuid", "apiKey", "username", "side"];
    let mut state = 0x639bdca812345678u64;
    for _ in 0..10000 {
        let mut data = serde_json::Map::new();
        for key in keys {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            if state >> 60 != 0 {
                data.insert(
                    key.into(),
                    fields[(state >> 32) as usize % fields.len()].clone(),
                );
            }
        }
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let event = if state & 3 == 0 {
            fields[(state >> 32) as usize % fields.len()].clone()
        } else {
            json!("apiKey")
        };
        let raw = if state & 4 == 0 {
            json!({"event":event,"data":data})
        } else {
            json!({"data":data,"event":event})
        }
        .to_string();
        compare(&raw, "ABC");
    }
}

#[test]
fn groovestats_runtime_json_is_native() {
    let runtime = include_str!("../../../crates/deadsync-online/src/groovestats.rs");
    let production = runtime.split("#[cfg(test)]").next().unwrap();
    assert!(!production.contains("serde_json::"));
    assert!(!production.contains("serde::"));
    assert!(production.contains("qr_login_uuid_message(&uuid)"));
    assert!(production.contains("classify_qr_login_ws_message(&text, &uuid)"));
    let wire = include_str!("../../../crates/deadsync-online/src/groovestats/qr_wire.rs");
    assert!(!wire.contains("serde_json::"));
    assert!(!wire.contains("serde::"));
    assert!(wire.contains("Cow<'de, str>"));
}
