//! ArrowCloud read-side API schemas, without the HTTP transport.

use super::ArrowCloudLeaderboard;
use deadlib_serialize::{
    json::{self, DecodeResult, Encode, Reader, Value, Writer},
    json_decode_struct, json_field,
};
use std::collections::HashMap;

#[derive(Debug)]
pub struct ArrowCloudRetrieveScoresRequest<'a> {
    pub chart_hashes: &'a [String],
    pub leaderboard_ids: &'a [ArrowCloudLeaderboard],
    pub user_id: Option<&'a str>,
}

#[derive(Debug, Default)]
pub struct ArrowCloudRetrieveScoresResponse {
    pub scores: HashMap<String, HashMap<String, ArrowCloudRetrieveScoreEntry>>,
}

#[derive(Debug, Default, Clone)]

pub struct ArrowCloudRetrieveScoreEntry {
    /// Score percent on a 0..100 scale (string in JSON, e.g. `"99.12"`).
    /// `None` means the server returned an entry without a score field.
    pub score: Option<f64>,

    pub grade: Option<String>,
    /// ISO-8601 / RFC-3339 timestamp string, e.g. `"2026-05-03T19:10:17.504Z"`.
    pub date: Option<String>,
    pub play_id: Option<i64>,

    pub is_fail: bool,
}

#[derive(Debug)]
pub struct ArrowCloudLeaderboardsApiResponse {
    pub leaderboards: Vec<ArrowCloudLeaderboardPane>,
}

#[derive(Debug)]
pub struct ArrowCloudLeaderboardPane {
    pub r#type: String,
    pub scores: Vec<ArrowCloudLeaderboardEntry>,

    pub page: u32,

    pub has_next: bool,

    pub total_pages: u32,
}

#[derive(Debug)]
pub struct ArrowCloudLeaderboardEntry {
    pub rank: u32,

    pub score: f64, // 0..100

    pub alias: String,

    pub date: String,

    pub user_id: String,

    pub is_rival: bool,

    pub is_self: bool,
}

#[derive(Debug)]
pub struct ArrowCloudUserApiResponse {
    pub user: ArrowCloudUserApiUser,
}

#[derive(Debug)]
pub struct ArrowCloudUserApiUser {
    pub id: String,

    pub rival_user_ids: Vec<String>,
}

impl Encode for ArrowCloudRetrieveScoresRequest<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("chartHashes"), self.chart_hashes);
            object.field_name(json_field!("leaderboardIds"), self.leaderboard_ids);
            if let Some(user_id) = self.user_id {
                object.field_name(json_field!("userId"), user_id);
            }
        });
    }
}

/// ureq's previous send_json uses pretty JSON, not the compact test spelling.
pub(super) fn encode_retrieve_request(body: &ArrowCloudRetrieveScoresRequest<'_>) -> Vec<u8> {
    json::to_vec_pretty(body)
}

json_decode_struct!(impl<'de> ArrowCloudRetrieveScoresResponse, "ArrowCloudRetrieveScoresResponse", {
    scores: default => "scores",
});

json_decode_struct!(impl<'de> ArrowCloudRetrieveScoreEntry, "ArrowCloudRetrieveScoreEntry", {
    score: default => "score" with read_optional_f64,
    grade: default => "grade",
    date: default => "date",
    play_id: default => "playId" with read_optional_i64,
    is_fail: default => "isFail",
});

json_decode_struct!(impl<'de> ArrowCloudLeaderboardsApiResponse, "ArrowCloudLeaderboardsApiResponse", {
    leaderboards: default => "leaderboards",
});

json_decode_struct!(impl<'de> ArrowCloudLeaderboardPane, "ArrowCloudLeaderboardPane", {
    r#type: default => "type",
    scores: default => "scores",
    page: default => "page" with read_u32,
    has_next: default => "hasNext",
    total_pages: default => "totalPages" with read_u32,
});

json_decode_struct!(impl<'de> ArrowCloudLeaderboardEntry, "ArrowCloudLeaderboardEntry", {
    rank: default => "rank" with read_u32,
    score: default => "score" with read_f64,
    alias: default => "alias",
    date: default => "date",
    user_id: default => "userId",
    is_rival: default => "isRival",
    is_self: default => "isSelf",
});

json_decode_struct!(impl<'de> ArrowCloudUserApiResponse, "ArrowCloudUserApiResponse", {
    user: required => "user",
});

json_decode_struct!(impl<'de> ArrowCloudUserApiUser, "ArrowCloudUserApiUser", {
    id: default => "id",
    rival_user_ids: default => "rivalUserIds",
});

fn read_u32<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<u32> {
    if reader.is_string() {
        return Ok(reader.string()?.trim().parse::<u32>().unwrap_or(0));
    }
    match reader.read::<Value>()? {
        Value::Null => Ok(0),
        Value::Number(number) => Ok(number
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_else(|| number.as_f64().unwrap() as u32)),
        _ => Err(reader.unpositioned_data_error(
            "data did not match any variant of untagged enum U32OrString",
        )),
    }
}

fn read_f64<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<f64> {
    Ok(read_optional_f64(reader)?.unwrap_or(0.0))
}

fn read_optional_f64<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<Option<f64>> {
    if reader.is_string() {
        return Ok(reader.string()?.trim().parse::<f64>().ok());
    }
    match reader.read::<Value>()? {
        Value::Null => Ok(None),
        Value::Number(number) => Ok(number.as_f64()),
        _ => Err(reader.unpositioned_data_error(
            "data did not match any variant of untagged enum F64OrString",
        )),
    }
}

fn read_optional_i64<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<Option<i64>> {
    if reader.is_string() {
        return Ok(reader.string()?.trim().parse::<i64>().ok());
    }
    match reader.read::<Value>()? {
        Value::Null => Ok(None),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                return Ok(Some(value));
            }
            if let Some(value) = number.as_u64() {
                return Ok(i64::try_from(value).ok());
            }
            let value = number.as_f64().unwrap();
            Ok(
                (value.is_finite() && value >= i64::MIN as f64 && value <= i64::MAX as f64)
                    .then_some(value as i64),
            )
        }
        _ => Err(reader.unpositioned_data_error(
            "data did not match any variant of untagged enum StringOrNumber",
        )),
    }
}
