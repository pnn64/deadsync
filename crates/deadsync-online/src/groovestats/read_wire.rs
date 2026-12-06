//! Shared GrooveStats/BoogieStats read response schemas.

use deadlib_serialize::{
    json::{DecodeResult, Reader},
    json_decode_struct,
};
// The shared entry is still read by the preceding Serde submit response.
// Its derive is removed when that remaining endpoint migrates.
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct NewSessionServices {
    pub player_scores: bool,
    pub player_leaderboards: bool,
    pub score_submit: bool,
}

#[derive(Debug, Clone)]
pub struct NewSessionResponse {
    pub services_allowed: NewSessionServices,
    pub services_result: String,
}

#[derive(Debug, Default)]
pub struct LeaderboardsApiResponse {
    pub player1: Option<LeaderboardApiPlayer>,
}

#[derive(Debug, Default)]
pub struct LeaderboardApiPlayer {
    pub is_ranked: bool,
    pub gs_leaderboard: Vec<LeaderboardApiEntry>,
    pub ex_leaderboard: Vec<LeaderboardApiEntry>,
    pub srpg: Option<LeaderboardEventData>,
    pub itl: Option<LeaderboardEventData>,
}

#[derive(Debug)]
pub struct LeaderboardEventData {
    pub name: String,
    pub srpg_leaderboard: Vec<LeaderboardApiEntry>,
    pub itl_leaderboard: Vec<LeaderboardApiEntry>,
}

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

json_decode_struct!(impl<'de> NewSessionServices, "NewSessionServices", {
    player_scores: required => "playerScores",
    player_leaderboards: required => "playerLeaderboards",
    score_submit: required => "scoreSubmit",
});

json_decode_struct!(impl<'de> NewSessionResponse, "NewSessionResponse", {
    services_allowed: required => "servicesAllowed",
    services_result: required => "servicesResult",
});

json_decode_struct!(empty_object impl<'de> LeaderboardsApiResponse, "LeaderboardsApiResponse", {
    player1: optional => "player1",
});

json_decode_struct!(empty_object impl<'de> LeaderboardApiPlayer, "LeaderboardApiPlayer", {
    is_ranked: default => "isRanked",
    gs_leaderboard: default => "gsLeaderboard",
    ex_leaderboard: default => "exLeaderboard",
    srpg: optional => "rpg",
    itl: optional => "itl",
});

json_decode_struct!(impl<'de> LeaderboardEventData, "LeaderboardEventData", {
    name: default => "name",
    srpg_leaderboard: default => "rpgLeaderboard",
    itl_leaderboard: default => "itlLeaderboard",
});

json_decode_struct!(impl<'de> LeaderboardApiEntry, "LeaderboardApiEntry", {
    rank: default => "rank" with read_rank,
    name: default => "name",
    machine_tag: default => "machineTag",
    score: default => "score",
    date: default => "date",
    is_rival: default => "isRival",
    is_self: default => "isSelf",
    is_fail: default => "isFail",
    comments: default => "comments",
});

#[inline]
fn read_rank<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<u32> {
    reader.read_u32()
}
