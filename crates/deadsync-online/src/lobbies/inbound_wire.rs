//! Inbound lobby protocol: strict envelope validation, then ordered value decoding.
use super::{
    ClockSyncReply, EVENT_CLIENT_DISCONNECTED, EVENT_CLOCK_SYNC, EVENT_LOBBY_LEFT,
    EVENT_LOBBY_SEARCHED, EVENT_LOBBY_STATE, EVENT_RESPONSE_STATUS, LobbyJudgments,
};
use deadlib_serialize::{
    json::{self, OrderedValue, ValueDecode},
    json_decode_struct, json_decode_value_struct,
};
use std::borrow::Cow;

#[derive(Debug)]
pub struct InboundEnvelope<'a> {
    pub event: Cow<'a, str>,
    pub data: OrderedValue<'a>,
}

#[derive(Debug)]
pub struct PublicLobbyData {
    pub code: String,
    pub player_count: usize,
    pub is_password_protected: bool,
}

#[derive(Debug, Default)]
pub struct LobbySearchedData {
    pub lobbies: Vec<PublicLobbyData>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LobbySongInfo {
    pub song_path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub song_length_seconds: Option<f32>,
    pub chart_hash: Option<String>,
    pub chart_type: Option<String>,
    pub chart_label: Option<String>,
    pub rate: Option<f32>,
}

#[derive(Debug, Default)]
pub struct LobbyStatePlayerData {
    pub profile_name: Option<String>,
    pub name: Option<String>,
    pub player_id: Option<String>,
    pub screen_name: Option<String>,
    pub ready: bool,
    pub judgments: Option<LobbyJudgments>,
    pub score: Option<f32>,
    pub ex_score: Option<f32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LobbySyncStart {
    pub id: u64,
    pub song_zero_at_us: i64,
}

#[derive(Debug, Default)]
pub struct LobbyStateData {
    pub code: String,
    pub players: Vec<LobbyStatePlayerData>,
    pub song_info: Option<LobbySongInfo>,
    pub sync_start: Option<LobbySyncStart>,
}

#[derive(Debug, Default)]
pub struct LobbyLeftData {
    pub left: Option<bool>,
}

#[derive(Debug)]
pub struct ResponseStatusData {
    pub event: String,
    pub success: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LobbyInboundParseError {
    pub event: Option<String>,
    pub error: String,
}

#[derive(Debug)]
pub enum LobbyInboundEffect {
    Ignore,
    LobbySearched(LobbySearchedData),
    LobbyState(LobbyStateData),
    LobbyLeft(LobbyLeftData),
    ClientDisconnected,
    ResponseStatus(ResponseStatusData),
    ClockSync(ClockSyncReply),
}

pub fn parse_inbound_text(text: &str) -> Result<LobbyInboundEffect, LobbyInboundParseError> {
    let envelope: InboundEnvelope<'_> =
        json::decode_str(text).map_err(|error| LobbyInboundParseError {
            event: None,
            error: error.to_string(),
        })?;

    match envelope.event.as_ref() {
        EVENT_LOBBY_SEARCHED => parse_inbound_data(&envelope.event, envelope.data)
            .map(LobbyInboundEffect::LobbySearched),
        EVENT_LOBBY_STATE => {
            parse_inbound_data(&envelope.event, envelope.data).map(LobbyInboundEffect::LobbyState)
        }
        EVENT_LOBBY_LEFT => {
            parse_inbound_data(&envelope.event, envelope.data).map(LobbyInboundEffect::LobbyLeft)
        }
        EVENT_CLIENT_DISCONNECTED => Ok(LobbyInboundEffect::ClientDisconnected),
        EVENT_RESPONSE_STATUS => parse_inbound_data(&envelope.event, envelope.data)
            .map(LobbyInboundEffect::ResponseStatus),
        EVENT_CLOCK_SYNC => {
            parse_inbound_data(&envelope.event, envelope.data).map(LobbyInboundEffect::ClockSync)
        }
        _ => Ok(LobbyInboundEffect::Ignore),
    }
}

fn parse_inbound_data<T>(event: &str, data: OrderedValue<'_>) -> Result<T, LobbyInboundParseError>
where
    T: ValueDecode,
{
    T::decode_value(data).map_err(|error| LobbyInboundParseError {
        event: Some(event.to_string()),
        error: error.to_string(),
    })
}

json_decode_struct!(impl<'a> InboundEnvelope<'a>, "InboundEnvelope", {
    event: required => "event",
    data: default => "data",
});

json_decode_value_struct!(impl<'a> PublicLobbyData, "PublicLobbyData", {
    code: required => "code",
    player_count: required => "playerCount",
    is_password_protected: default => "isPasswordProtected",
});

json_decode_value_struct!(impl<'a> LobbySearchedData, "LobbySearchedData", {
    lobbies: default => "lobbies",
});

json_decode_value_struct!(impl<'a> LobbySongInfo, "LobbySongInfo", {
    song_path: default => "songPath",
    title: default => "title",
    artist: default => "artist",
    song_length_seconds: default => "songLength",
    chart_hash: default => "chartHash",
    chart_type: default => "chartType",
    chart_label: default => "chartLabel",
    rate: default => "rate",
});

json_decode_value_struct!(impl<'a> LobbyStatePlayerData, "LobbyStatePlayerData", {
    profile_name: optional => "profileName",
    name: optional => "name",
    player_id: optional => "playerId",
    screen_name: optional => "screenName",
    ready: default => "ready",
    judgments: default => "judgments",
    score: default => "score",
    ex_score: default => "exScore",
});

json_decode_value_struct!(impl<'a> LobbyStateData, "LobbyStateData", {
    code: default => "code",
    players: default => "players",
    song_info: default => "songInfo",
    sync_start: default => "syncStart",
});

json_decode_value_struct!(impl<'a> LobbySyncStart, "LobbySyncStart", {
    id: required => "id",
    song_zero_at_us: required => "songZeroAtUs",
});

json_decode_value_struct!(impl<'a> ClockSyncReply, "ClockSyncReply", {
    seq: required => "seq",
    t0: required => "t0",
    t1: required => "t1",
    t2: required => "t2",
});

json_decode_value_struct!(impl<'a> LobbyLeftData, "LobbyLeftData", {
    left: optional => "left",
});

json_decode_value_struct!(impl<'a> ResponseStatusData, "ResponseStatusData", {
    event: required => "event",
    success: required => "success",
    message: optional => "message",
});
