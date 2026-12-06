//! GrooveStats QR-login WebSocket wire format; transport is owned by the caller.
use deadlib_serialize::{json, json_decode_struct};
use std::borrow::Cow;

#[must_use]
pub fn qr_login_uuid_message(uuid: &str) -> String {
    // The application's preceding Serde graph enables preserve_order.
    // Preserve its insertion order and exact compact wire spelling.
    const PREFIX: &str = "{\"event\":\"uuid\",\"data\":{\"uuid\":";
    const SUFFIX: &str = "}}";
    let mut out = String::with_capacity(PREFIX.len() + uuid.len() + 2 + SUFFIX.len());
    out.push_str(PREFIX);
    json::append_string(&mut out, uuid);
    out.push_str(SUFFIX);
    out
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

#[derive(Debug)]
struct GrooveStatsWsEnvelope<'de> {
    event: Cow<'de, str>,
    data: Option<GrooveStatsApiKeyPayload<'de>>,
}

#[derive(Debug, Default)]
struct GrooveStatsApiKeyPayload<'de> {
    uuid: Option<Cow<'de, str>>,
    api_key: Option<Cow<'de, str>>,
    username: Option<Cow<'de, str>>,
    side: Option<u8>,
}

json_decode_struct!(impl<'de> GrooveStatsWsEnvelope<'de>, "GrooveStatsWsEnvelope", {
    event: required => "event",
    data: default => "data",
});
json_decode_struct!(empty_object impl<'de> GrooveStatsApiKeyPayload<'de>, "GrooveStatsApiKeyPayload", {
    uuid: default => "uuid",
    api_key: default => "apiKey",
    username: default => "username",
    side: default => "side",
});

#[must_use]
pub fn classify_qr_login_ws_message(text: &str, expected_uuid: &str) -> GrooveStatsQrLoginWsEffect {
    // Only object and positional-array envelopes can produce a delivery.
    // The caller ignores all other values, including malformed text, so
    // avoid allocating a decode diagnostic for a clearly inapplicable frame.
    let first = text
        .bytes()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
    if !matches!(first, Some(b'{' | b'[')) {
        return GrooveStatsQrLoginWsEffect::Ignore;
    }
    let Ok(env) = json::decode_str::<GrooveStatsWsEnvelope<'_>>(text) else {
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
        api_key: api_key.into_owned(),
        username: data.username.unwrap_or_default().into_owned(),
    }
}
