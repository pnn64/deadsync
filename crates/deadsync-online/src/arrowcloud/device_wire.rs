//! ArrowCloud device-login wire schemas. Session handling stays in the owner.
use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Encode, FieldName, Reader, Writer},
    json_decode_struct, json_field,
};
use std::borrow::Cow;

pub(super) const DEVICE_LOGIN_SCRATCH_BYTES: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct DeviceLoginStartReq {
    pub machine_label: Option<String>,
    pub client_version: Option<String>,
    pub theme_version: Option<String>,
}

impl Encode for DeviceLoginStartReq {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            if let Some(label) = &self.machine_label {
                object.field_name(json_field!("machineLabel"), label);
            }
            if let Some(version) = &self.client_version {
                object.field_name(json_field!("clientVersion"), version);
            }
            if let Some(version) = &self.theme_version {
                object.field_name(json_field!("themeVersion"), version);
            }
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceLoginStartResp {
    pub session_id: String,
    pub short_code: String,
    pub poll_token: String,
    pub poll_interval_seconds: Option<u64>,
    pub verification_url: String,
}

json_decode_struct!(impl<'de> DeviceLoginStartResp, "DeviceLoginStartResp", {
    session_id: required => "sessionId",
    short_code: required => "shortCode",
    poll_token: required => "pollToken",
    poll_interval_seconds: optional => "pollIntervalSeconds",
    verification_url: required => "verificationUrl",
});

#[derive(Debug, Clone)]
pub struct DeviceLoginPollReq {
    pub session_id: String,
    pub poll_token: String,
}

impl Encode for DeviceLoginPollReq {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("sessionId"), &self.session_id);
            object.field_name(json_field!("pollToken"), &self.poll_token);
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceLoginPollResp {
    pub status: DeviceLoginStatus,
    pub poll_interval_seconds: Option<u64>,
    pub api_key: Option<String>,
}

json_decode_struct!(impl<'de> DeviceLoginPollResp, "DeviceLoginPollResp", {
    status: required => "status",
    poll_interval_seconds: optional => "pollIntervalSeconds",
    api_key: optional => "apiKey",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceLoginStatus {
    Pending,
    Approved,
    Consumed,
    Cancelled,
    Expired,
}

impl<'de> Decode<'de> for DeviceLoginStatus {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        reader.unit_enum(
            &["pending", "approved", "consumed", "cancelled", "expired"],
            |name| match name {
                "pending" => Some(Self::Pending),
                "approved" => Some(Self::Approved),
                "consumed" => Some(Self::Consumed),
                "cancelled" => Some(Self::Cancelled),
                "expired" => Some(Self::Expired),
                _ => None,
            },
        )
    }
}

// Ordinary login requests are short string-only objects. Avoid allocating
// their pre-encoded HTTP body; escaped or larger inputs use the full writer.
fn encode_request<'a, T: Encode>(
    body: &T,
    fields: &[(FieldName, Option<&str>)],
    scratch: &'a mut [u8; DEVICE_LOGIN_SCRATCH_BYTES],
) -> Cow<'a, [u8]> {
    if let Some(bytes) = json::encode_pretty_string_object_into(scratch, fields) {
        return Cow::Borrowed(bytes);
    }
    let capacity = fields
        .iter()
        .filter_map(|(_, value)| *value)
        .fold(128usize, |size, value| size.saturating_add(value.len()));
    let mut text = String::with_capacity(capacity);
    json::append_pretty(&mut text, body);
    Cow::Owned(text.into_bytes())
}

pub(super) fn encode_start_request<'a>(
    body: &DeviceLoginStartReq,
    scratch: &'a mut [u8; DEVICE_LOGIN_SCRATCH_BYTES],
) -> Cow<'a, [u8]> {
    encode_request(
        body,
        &[
            (json_field!("machineLabel"), body.machine_label.as_deref()),
            (json_field!("clientVersion"), body.client_version.as_deref()),
            (json_field!("themeVersion"), body.theme_version.as_deref()),
        ],
        scratch,
    )
}

pub(super) fn encode_poll_request<'a>(
    body: &DeviceLoginPollReq,
    scratch: &'a mut [u8; DEVICE_LOGIN_SCRATCH_BYTES],
) -> Cow<'a, [u8]> {
    encode_request(
        body,
        &[
            (json_field!("sessionId"), Some(body.session_id.as_str())),
            (json_field!("pollToken"), Some(body.poll_token.as_str())),
        ],
        scratch,
    )
}
