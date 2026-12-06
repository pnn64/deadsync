//! Device-login wire compatibility against the preceding Serde request/response schemas.
//! All fixtures are synthetic and no service requests are made.
#![cfg(feature = "native")]
#[path = "../../../crates/deadsync-online/src/arrowcloud/device_wire.rs"]
mod native;
mod old {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct DeviceLoginStartReq {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub machine_label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub client_version: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub theme_version: Option<String>,
    }

    #[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub struct DeviceLoginStartResp {
        pub session_id: String,
        pub short_code: String,
        pub poll_token: String,
        pub poll_interval_seconds: Option<u64>,
        pub verification_url: String,
    }

    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct DeviceLoginPollReq {
        pub session_id: String,
        pub poll_token: String,
    }

    #[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub struct DeviceLoginPollResp {
        pub status: DeviceLoginStatus,
        pub poll_interval_seconds: Option<u64>,
        pub api_key: Option<String>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum DeviceLoginStatus {
        Pending,
        Approved,
        Consumed,
        Cancelled,
        Expired,
    }
}
use deadlib_serialize::json;

macro_rules! start_result {
    ($v:expr) => {
        $v.map(|v| {
            (
                v.session_id,
                v.short_code,
                v.poll_token,
                v.poll_interval_seconds,
                v.verification_url,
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
macro_rules! poll_result {
    ($v:expr) => {
        $v.map(|v| {
            (
                format!("{:?}", v.status),
                v.poll_interval_seconds,
                v.api_key,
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
fn mutations(input: &str, compare: impl Fn(&[u8])) {
    let bytes = input.as_bytes();
    for end in 0..=bytes.len() {
        compare(&bytes[..end]);
    }
    for i in 0..bytes.len() {
        for replacement in [
            0, b' ', b'\r', b'\n', b'"', b'}', b']', b':', b'0', b'\\', 0xff,
        ] {
            let mut changed = bytes.to_vec();
            changed[i] = replacement;
            compare(&changed);
        }
    }
}

#[test]
fn omitted_optionals_and_actual_pretty_request_bytes_match() {
    for mask in 0u8..8 {
        for values in [
            ["cab-1", "deadsync 0.6.177", "Simply Love 5.4"],
            ["", "", ""],
            [
                "\u{00e9}\u{1f98a} \"machine\"",
                "client\t\r\n",
                "theme\u{0}\\name",
            ],
        ] {
            let fields = values.map(str::to_owned);
            let m = (mask & 1 != 0).then(|| fields[0].clone());
            let c = (mask & 2 != 0).then(|| fields[1].clone());
            let t = (mask & 4 != 0).then(|| fields[2].clone());
            let old = old::DeviceLoginStartReq {
                machine_label: m.clone(),
                client_version: c.clone(),
                theme_version: t.clone(),
            };
            let new = native::DeviceLoginStartReq {
                machine_label: m,
                client_version: c,
                theme_version: t,
            };
            assert_eq!(json::to_vec(&new), serde_json::to_vec(&old).unwrap());
            assert_eq!(
                json::to_vec_pretty(&new),
                serde_json::to_vec_pretty(&old).unwrap()
            );
            let mut scratch = [0; native::DEVICE_LOGIN_SCRATCH_BYTES];
            let encoded = native::encode_start_request(&new, &mut scratch);
            assert_eq!(
                encoded.as_ref(),
                serde_json::to_vec_pretty(&old).unwrap().as_slice()
            );
        }
    }
    for (session, token) in [
        (
            "11111111-2222-3333-4444-555555555555",
            "fixture-token-not-real",
        ),
        ("", ""),
        ("fixture\n\"\u{1f98a}", "dummy\\token\u{0}"),
    ] {
        let old = old::DeviceLoginPollReq {
            session_id: session.into(),
            poll_token: token.into(),
        };
        let new = native::DeviceLoginPollReq {
            session_id: session.into(),
            poll_token: token.into(),
        };
        assert_eq!(json::to_vec(&new), serde_json::to_vec(&old).unwrap());
        assert_eq!(
            json::to_vec_pretty(&new),
            serde_json::to_vec_pretty(&old).unwrap()
        );
        let mut scratch = [0; native::DEVICE_LOGIN_SCRATCH_BYTES];
        let encoded = native::encode_poll_request(&new, &mut scratch);
        assert_eq!(
            encoded.as_ref(),
            serde_json::to_vec_pretty(&old).unwrap().as_slice()
        );
    }
}

#[test]
fn inline_requests_and_general_fallback_both_preserve_wire_bytes() {
    use std::borrow::Cow;
    for (value, borrowed) in [
        ("short".to_owned(), true),
        ("\u{00e9}\u{1f98a}".to_owned(), true),
        ("quote \"".to_owned(), false),
        ("line\n".to_owned(), false),
        ("a".repeat(512), false),
        ("\u{1f98a}".repeat(128), false),
    ] {
        let a = old::DeviceLoginStartReq {
            machine_label: Some(value.clone()),
            client_version: None,
            theme_version: None,
        };
        let b = native::DeviceLoginStartReq {
            machine_label: Some(value.clone()),
            client_version: None,
            theme_version: None,
        };
        let mut scratch = [0; native::DEVICE_LOGIN_SCRATCH_BYTES];
        let result = native::encode_start_request(&b, &mut scratch);
        assert_eq!(matches!(result, Cow::Borrowed(_)), borrowed);
        assert_eq!(
            result.as_ref(),
            serde_json::to_vec_pretty(&a).unwrap().as_slice()
        );
        let a = old::DeviceLoginPollReq {
            session_id: value.clone(),
            poll_token: "fixture".to_owned(),
        };
        let b = native::DeviceLoginPollReq {
            session_id: value,
            poll_token: "fixture".to_owned(),
        };
        let result = native::encode_poll_request(&b, &mut scratch);
        assert_eq!(matches!(result, Cow::Borrowed(_)), borrowed);
        assert_eq!(
            result.as_ref(),
            serde_json::to_vec_pretty(&a).unwrap().as_slice()
        );
    }
    let mut scratch = [0; native::DEVICE_LOGIN_SCRATCH_BYTES];
    assert!(matches!(
        native::encode_start_request(&native::DeviceLoginStartReq::default(), &mut scratch),
        Cow::Borrowed(b"{}")
    ));
}

#[test]
fn start_reply_required_optional_and_positional_fields() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            start_result!(serde_json::from_slice::<old::DeviceLoginStartResp>(bytes)),
            start_result!(json::decode_slice::<native::DeviceLoginStartResp>(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    };
    let fixture = r#"{"sessionId":"11111111-2222-3333-4444-555555555555","shortCode":"ABCD2345","pollToken":"fixture-token-not-real","pollIntervalSeconds":3,"verificationUrl":"https://example.invalid/device-login/fixture","expiresAt":"2030-01-01T00:00:00.000Z"}"#;
    mutations(fixture, compare);
    for token in [
        "null",
        "0",
        "3",
        "18446744073709551615",
        "18446744073709551616",
        "-1",
        "-0",
        "1.0",
        "1e2",
        r#""3""#,
        "true",
        "[]",
        "{}",
    ] {
        let text = format!(
            r#"{{"sessionId":"fixture","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":"https://example.invalid","pollIntervalSeconds":{token}}}"#
        );
        compare(text.as_bytes());
    }
    for text in [
        "{}",
        "[]",
        "null",
        "false",
        r#"{"sessionId":"fixture","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":"https://example.invalid"}"#,
        r#"{"sessionId":"fixture","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":"https://example.invalid","extra":"\ud800","number":1e9999}"#,
        r#"{"sessionId":"fixture","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":"https://example.invalid","pollIntervalSeconds":null}"#,
        r#"{"sessionId":"fixture","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":null}"#,
        r#"{"sessionId":"fixture","\u0073essionId":"duplicate","shortCode":"ABCD","pollToken":"fixture-token","verificationUrl":"https://example.invalid"}"#,
        r#"{"sessionId":"fixture","sessionId" }"#,
        r#"["fixture","ABCD","fixture-token",3,"https://example.invalid"]"#,
        r#"["fixture","ABCD","fixture-token",null,"https://example.invalid"]"#,
        r#"["fixture","ABCD","fixture-token",3]"#,
        r#"["fixture","ABCD","fixture-token","https://example.invalid"]"#,
        r#"["fixture","ABCD","fixture-token",3,"https://example.invalid",0]"#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn poll_status_spellings_map_and_positional_forms() {
    let compare = |bytes: &[u8]| {
        assert_eq!(
            poll_result!(serde_json::from_slice::<old::DeviceLoginPollResp>(bytes)),
            poll_result!(json::decode_slice::<native::DeviceLoginPollResp>(bytes)),
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    };
    for text in [
        r#"{"status":"pending","pollIntervalSeconds":3}"#,
        r#"{"status":"approved"}"#,
        r#"{"status":"consumed","apiKey":"fixture-key-not-real"}"#,
        r#"{"status":"cancelled"}"#,
        r#"{"status":"expired"}"#,
        r#"{"status":"consumed","apiKey":null}"#,
        r#"{"status":"consumed","apiKey":""}"#,
        r#"{"status":"consumed","apiKey":1}"#,
        r#"{"status":"pending","pollIntervalSeconds":18446744073709551615}"#,
        r#"{"status":"pending","pollIntervalSeconds":-1}"#,
        r#"{"status":"pending","pollIntervalSeconds":"3"}"#,
        r#"{"status":"Pending"}"#,
        r#"{"status":"unknown"}"#,
        r#"{"status":"\u0070ending"}"#,
        r#"{"status":{"pending":null}}"#,
        r#"{"status":{"pending":{}}}"#,
        r#"{"status":{"pending":null,"expired":null}}"#,
        r#"{"status":{"unknown":null}}"#,
        r#"{"status":{"unknown" }}"#,
        r#"{"status":null}"#,
        r#"{"status":false}"#,
        r#"{"status":[]}"#,
        r#"{"status":{}}"#,
        r#"{"status":"pending","status":"consumed"}"#,
        r#"{"status":"pending","\u0073tatus" }"#,
        r#"{"status":"pending","extra":"\ud800","number":1e9999}"#,
        r#"["pending",null,null]"#,
        r#"["consumed",3,"fixture-key-not-real"]"#,
        r#"["pending"]"#,
        r#"["pending",3]"#,
        "{}",
        "[]",
        "false",
        "null",
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
    for depth in [125, 126, 127, 128, 200] {
        let text = format!(
            r#"{{"status":"pending","extra":{}0{}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        );
        compare(text.as_bytes());
    }
}

#[test]
fn status_enum_directly_matches_reference() {
    let compare = |bytes: &[u8]| {
        let old = serde_json::from_slice::<old::DeviceLoginStatus>(bytes)
            .map(|v| format!("{v:?}"))
            .map_err(|e| (e.to_string(), e.line(), e.column()));
        let new = json::decode_slice::<native::DeviceLoginStatus>(bytes)
            .map(|v| format!("{v:?}"))
            .map_err(|e| (e.to_string(), e.line(), e.column()));
        assert_eq!(old, new, "{:?}", String::from_utf8_lossy(bytes));
    };
    for text in [
        r#""pending""#,
        r#""approved""#,
        r#""consumed""#,
        r#""cancelled""#,
        r#""expired""#,
        r#""unknown""#,
        r#"{"pending":null}"#,
        r#"{"pending":null,"expired":null}"#,
        r#"{"unknown":null}"#,
        r#"{"pending":false}"#,
        r#"{"pending":{}}"#,
        r#"{"pending":null }"#,
        "{}",
        "[]",
        "null",
        "false",
        "1",
        r#""\ud800""#,
    ] {
        compare(text.as_bytes());
        mutations(text, compare);
    }
}

#[test]
fn arrowcloud_device_and_shared_post_use_only_native_wire_codecs() {
    let wire = include_str!("../../../crates/deadsync-online/src/arrowcloud/device_wire.rs");
    assert!(!wire.contains("serde::"));
    assert!(!wire.contains("serde_json::"));
    let runtime = include_str!("../../../crates/deadsync-online/src/arrowcloud.rs");
    for line in runtime.lines().take_while(|line| *line != "mod tests {") {
        assert!(!line.contains("serde::"));
        assert!(!line.contains("serde_json::"));
        assert!(!line.contains(".send_json("));
    }
    assert!(runtime.contains("encode_start_request(body, &mut scratch)"));
    assert!(runtime.contains("encode_poll_request(body, &mut scratch)"));
    assert!(runtime.contains("network::post_json_bytes_with("));
    let net = include_str!("../../../crates/deadlib-net/src/lib.rs");
    let post = net
        .split("pub fn post_json_with")
        .nth(1)
        .unwrap()
        .split("#[cfg(test)]")
        .next()
        .unwrap();
    assert!(post.contains("to_vec_pretty(body)"));
    assert!(post.contains("read_native_json_body(response)"));
    assert!(!post.contains(".send_json("));
}
