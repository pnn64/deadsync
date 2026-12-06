//! Native GrooveStats and BoogieStats score-submit response schema.
use super::read_wire::LeaderboardApiEntry;
use deadlib_serialize::{
    json::{DecodeResult, Reader, Value},
    json_decode_struct,
};

#[derive(Debug, Default)]
pub struct GrooveStatsSubmitApiResponse {
    pub error: String,
    pub player1: Option<GrooveStatsSubmitApiPlayer>,
    pub player2: Option<GrooveStatsSubmitApiPlayer>,
}

#[derive(Debug, Default)]
pub struct GrooveStatsSubmitApiPlayer {
    pub chart_hash: String,
    pub result: String,
    pub gs_leaderboard: Vec<LeaderboardApiEntry>,
    pub ex_leaderboard: Vec<LeaderboardApiEntry>,
    pub srpg: Option<GrooveStatsSubmitApiEvent>,
    pub itl: Option<GrooveStatsSubmitApiEvent>,
}

#[derive(Debug, Default)]
pub struct GrooveStatsSubmitApiEvent {
    pub name: String,
    pub score_delta: i32,
    pub rate_delta: i32,
    pub top_score_points: u32,
    pub prev_top_score_points: u32,
    pub total_passes: u32,
    pub current_ranking_point_total: u32,
    pub previous_ranking_point_total: u32,
    pub current_song_point_total: u32,
    pub previous_song_point_total: u32,
    pub current_ex_point_total: u32,
    pub previous_ex_point_total: u32,
    pub current_point_total: u32,
    pub previous_point_total: u32,
    pub itl_leaderboard: Vec<LeaderboardApiEntry>,
    pub srpg_leaderboard: Vec<LeaderboardApiEntry>,
    pub is_doubles: bool,
    pub progress: Option<GrooveStatsSubmitApiProgress>,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiProgress {
    pub stat_improvements: Vec<GrooveStatsSubmitApiStatImprovement>,
    pub skill_improvements: Vec<String>,
    pub quests_completed: Vec<GrooveStatsSubmitApiQuest>,
    pub achievements_completed: Vec<GrooveStatsSubmitApiAchievement>,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiStatImprovement {
    pub name: String,
    pub gained: u32,
    pub current: i32,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiQuest {
    pub title: String,
    pub rewards: Vec<GrooveStatsSubmitApiQuestReward>,
    pub song_download_url: String,
    pub song_download_folders: Vec<String>,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiQuestReward {
    pub reward_type: String,
    pub description: String,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiAchievement {
    pub title: String,
    pub rewards: Vec<GrooveStatsSubmitApiAchievementReward>,
}

#[derive(Debug)]
pub struct GrooveStatsSubmitApiAchievementReward {
    pub tier: String,
    pub requirements: Vec<String>,
    pub title_unlocked: String,
}

json_decode_struct!(in_place impl<'de> GrooveStatsSubmitApiResponse, "GrooveStatsSubmitApiResponse", {
    error: default => "error",
    player1: optional => "player1",
    player2: optional => "player2",
});

json_decode_struct!(in_place impl<'de> GrooveStatsSubmitApiPlayer, "GrooveStatsSubmitApiPlayer", {
    chart_hash: default => "chartHash",
    result: default => "result",
    gs_leaderboard: default => "gsLeaderboard",
    ex_leaderboard: default => "exLeaderboard",
    srpg: optional => "rpg",
    itl: optional => "itl",
});

json_decode_struct!(in_place impl<'de> GrooveStatsSubmitApiEvent, "GrooveStatsSubmitApiEvent", {
    name: default => "name",
    score_delta: default => "scoreDelta" with read_i32_or_string,
    rate_delta: default => "rateDelta" with read_i32_or_string,
    top_score_points: default => "topScorePoints" with read_u32_or_string,
    prev_top_score_points: default => "prevTopScorePoints" with read_u32_or_string,
    total_passes: default => "totalPasses" with read_u32_or_string,
    current_ranking_point_total: default => "currentRankingPointTotal" with read_u32_or_string,
    previous_ranking_point_total: default => "previousRankingPointTotal" with read_u32_or_string,
    current_song_point_total: default => "currentSongPointTotal" with read_u32_or_string,
    previous_song_point_total: default => "previousSongPointTotal" with read_u32_or_string,
    current_ex_point_total: default => "currentExPointTotal" with read_u32_or_string,
    previous_ex_point_total: default => "previousExPointTotal" with read_u32_or_string,
    current_point_total: default => "currentPointTotal" with read_u32_or_string,
    previous_point_total: default => "previousPointTotal" with read_u32_or_string,
    itl_leaderboard: default => "itlLeaderboard",
    srpg_leaderboard: default => "rpgLeaderboard",
    is_doubles: default => "isDoubles",
    progress: optional => "progress",
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiProgress, "GrooveStatsSubmitApiProgress", {
    stat_improvements: default => "statImprovements",
    skill_improvements: default => "skillImprovements",
    quests_completed: default => "questsCompleted",
    achievements_completed: default => "achievementsCompleted",
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiStatImprovement, "GrooveStatsSubmitApiStatImprovement", {
    name: default => "name",
    gained: default => "gained" with read_u32_or_string,
    current: default => "current" with read_i32_or_string,
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiQuest, "GrooveStatsSubmitApiQuest", {
    title: default => "title",
    rewards: default => "rewards",
    song_download_url: default => "songDownloadUrl",
    song_download_folders: default => "songDownloadFolders",
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiQuestReward, "GrooveStatsSubmitApiQuestReward", {
    reward_type: default => "type",
    description: default => "description",
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiAchievement, "GrooveStatsSubmitApiAchievement", {
    title: default => "title",
    rewards: default => "rewards",
});

json_decode_struct!(impl<'de> GrooveStatsSubmitApiAchievementReward, "GrooveStatsSubmitApiAchievementReward", {
    tier: default => "tier" with read_string_or_number,
    requirements: default => "requirements",
    title_unlocked: default => "titleUnlocked",
});

fn read_u32_or_string<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<u32> {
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

fn read_i32_or_string<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<i32> {
    if reader.is_string() {
        return Ok(reader.string()?.trim().parse::<i32>().unwrap_or(0));
    }
    match reader.read::<Value>()? {
        Value::Null => Ok(0),
        Value::Number(number) => Ok(if let Some(n) = number.as_i64() {
            n.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        } else {
            number
                .as_f64()
                .unwrap()
                .clamp(f64::from(i32::MIN), f64::from(i32::MAX))
                .round() as i32
        }),
        _ => Err(reader.unpositioned_data_error(
            "data did not match any variant of untagged enum I32OrString",
        )),
    }
}

fn read_string_or_number<const UTF8: bool>(reader: &mut Reader<'_, UTF8>) -> DecodeResult<String> {
    if reader.is_string() {
        return Ok(reader.string()?.into_owned());
    }
    match reader.read::<Value>()? {
        Value::Null => Ok(String::new()),
        Value::Number(number) => Ok(if let Some(n) = number.as_i64() {
            n.to_string()
        } else if let Some(n) = number.as_u64() {
            n.to_string()
        } else {
            compact_f32_text(number.as_f64().unwrap() as f32)
        }),
        _ => Err(reader.unpositioned_data_error(
            "data did not match any variant of untagged enum StringOrNumber",
        )),
    }
}

#[must_use]
pub fn compact_f32_text(value: f32) -> String {
    let mut text = format!("{value:.2}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}
