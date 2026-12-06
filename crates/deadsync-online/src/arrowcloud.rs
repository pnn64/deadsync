use crate::network::{self, NetworkError};
use crate::OnlineRequestError;
use deadsync_core::input::MAX_PLAYERS;
use deadsync_core::song_time::song_time_ns_to_seconds;
use deadsync_gameplay::GameplayProfileData;
use deadsync_profile as profile_data;
use deadsync_profile::Profile;
use deadsync_rules::{
    judgment,
    note::Note,
    scroll::ScrollSpeedSetting,
    timing::{ScatterPoint, WindowCounts},
};
use deadsync_score::{
    ArrowCloudAutosubmitLog, ArrowCloudAutosubmitLogLevel, ArrowCloudAutosubmitPlayerAction,
    ArrowCloudAutosubmitPlayerInput, ArrowCloudAutosubmitSessionDecision,
    ArrowCloudAutosubmitSessionInput, ArrowCloudBulkChunkResult, ArrowCloudBulkImportRunEvent,
    ArrowCloudLeaderboard, ArrowCloudPaneKind, ArrowCloudScore, ArrowCloudScores,
    ArrowCloudSubmitStats, ArrowCloudSubmitUiStatus, ArrowCloudUserContext, LeaderboardEntry,
    LeaderboardPane, RejectReason, SUBMIT_RETRY_MAX_ATTEMPTS, ScoreBulkImportSummary,
    ScoreImportEndpoint, ScoreImportProgress, SubmitRetryState,
    arrowcloud_autosubmit_after_payload_decision, arrowcloud_autosubmit_player_decision,
    arrowcloud_autosubmit_session_decision, arrowcloud_entry_flags, arrowcloud_leaderboard_entry,
    arrowcloud_golf_leaderboard_entry, arrowcloud_leaderboard_pane, arrowcloud_pane_kind_from_type,
    arrowcloud_score_from_retrieve_fields,
    arrowcloud_submit_stats_from_live_or_results, arrowcloud_submit_ui_status,
    arrowcloud_user_id, gameplay_run_failed,
    log_arrowcloud_bulk_import_event, run_arrowcloud_bulk_import_pack_groups,
    set_arrowcloud_score_for_leaderboard, validate_score_import_credentials,
};
use serde::Deserializer;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::Instant;

const ARROWCLOUD_API_BASE_URL: &str = "https://api.arrowcloud.dance";
const ARROWCLOUD_USER_URL: &str = "https://api.arrowcloud.dance/user";
const DEVICE_LOGIN_BASE: &str = "https://api.arrowcloud.dance/device-login";
const DEVICE_LOGIN_POLL_INTERVAL_MIN_S: f32 = 1.0;
const DEVICE_LOGIN_POLL_INTERVAL_MAX_S: f32 = 10.0;
const DEVICE_LOGIN_POLL_INTERVAL_DEFAULT_S: f32 = 3.0;
pub const ARROWCLOUD_BULK_MAX_HASHES: usize = 1000;
pub const ARROWCLOUD_LIFEBAR_POINTS: usize = 100;
pub const ARROWCLOUD_BODY_VERSION: &str = "1.4";
pub const ARROWCLOUD_ENGINE_NAME: &str = "DeadSync";
const ARROWCLOUD_RETRY_MAX_ATTEMPTS: u8 = SUBMIT_RETRY_MAX_ATTEMPTS;
const ARROWCLOUD_SUBMIT_RETRY_TRACKED_PER_SIDE: usize = 128;
/// The submit response is small JSON; cap it so a malformed endpoint cannot
/// grow the submission worker without bound.
const ARROWCLOUD_SUBMIT_RESPONSE_MAX_BYTES: usize = 64 * 1024;
/// Bound the result-image URLs and downloads carried by a submit response.
const ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES: usize = 4;
const ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES: usize = 2 * 1024;
const ARROWCLOUD_RESULT_DIALOG_MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const ARROWCLOUD_ACCEL_NAMES: [&str; 5] = ["Boost", "Brake", "Wave", "Expand", "Boomerang"];
const ARROWCLOUD_EFFECT_NAMES: [&str; 10] = [
    "Drunk",
    "Dizzy",
    "Confusion",
    "Big",
    "Flip",
    "Invert",
    "Tornado",
    "Tipsy",
    "Bumpy",
    "Beat",
];
const ARROWCLOUD_APPEARANCE_NAMES: [&str; 5] = ["Hidden", "Sudden", "Stealth", "Blink", "R.Vanish"];

#[inline(always)]
pub fn warn_submit_skip(side: profile_data::PlayerSide, chart_hash: &str, reason: &str) {
    log::warn!("Skipping ArrowCloud submit for {side:?} ({chart_hash}): {reason}.");
}

#[inline(always)]
pub fn log_global_submit_skip(log: ArrowCloudAutosubmitLog) {
    match log.level {
        ArrowCloudAutosubmitLogLevel::Debug => {
            log::debug!("Skipping ArrowCloud submit: {}.", log.reason);
        }
        ArrowCloudAutosubmitLogLevel::Warn => {
            log::warn!("Skipping ArrowCloud submit: {}.", log.reason);
        }
    }
}

#[inline(always)]
pub fn log_player_submit_skip(
    side: profile_data::PlayerSide,
    chart_hash: &str,
    log: ArrowCloudAutosubmitLog,
) {
    match log.level {
        ArrowCloudAutosubmitLogLevel::Debug => log::debug!(
            "Skipping ArrowCloud submit for {:?} ({}): {}.",
            side,
            chart_hash,
            log.reason
        ),
        ArrowCloudAutosubmitLogLevel::Warn => warn_submit_skip(side, chart_hash, log.reason),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionError {
    Disabled,
    TimedOut,
    HostBlocked,
    CannotConnect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Pending,
    Connected,
    Error(ConnectionError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProbeError {
    pub connection_error: ConnectionError,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionProbeLog {
    Connected,
    CannotConnect { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProbeTransition {
    pub status: ConnectionStatus,
    pub log: Option<ConnectionProbeLog>,
}

impl std::fmt::Display for ConnectionProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message.as_str())
    }
}

impl std::error::Error for ConnectionProbeError {}

#[must_use]
pub fn classify_connection_error(message: &str) -> ConnectionError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        return ConnectionError::TimedOut;
    }
    if lower.contains("blocked") || lower.contains("forbidden") || lower.contains("403") {
        return ConnectionError::HostBlocked;
    }
    ConnectionError::CannotConnect
}

#[must_use]
pub fn connection_error_from_network_error(error: &NetworkError) -> ConnectionError {
    match error {
        NetworkError::Timeout => ConnectionError::TimedOut,
        NetworkError::HttpStatus(403) => ConnectionError::HostBlocked,
        NetworkError::HttpStatus(_) | NetworkError::Decode(_) => ConnectionError::CannotConnect,
        NetworkError::Request(message) => classify_connection_error(message),
    }
}

#[inline(always)]
#[must_use]
pub const fn api_base_url() -> &'static str {
    ARROWCLOUD_API_BASE_URL
}

#[inline(always)]
#[must_use]
pub const fn user_url() -> &'static str {
    ARROWCLOUD_USER_URL
}

#[must_use]
pub fn submit_url(chart_hash: &str) -> Option<String> {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return None;
    }
    Some(format!(
        "{}/v1/chart/{hash}/play",
        ARROWCLOUD_API_BASE_URL.trim_end_matches('/')
    ))
}

#[must_use]
pub fn leaderboards_url(chart_hash: &str) -> Option<String> {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return None;
    }
    Some(format!(
        "{}/v1/chart/{hash}/leaderboards",
        ARROWCLOUD_API_BASE_URL.trim_end_matches('/')
    ))
}

#[must_use]
pub fn player_leaderboards_url() -> String {
    format!(
        "{}/player-leaderboards.php",
        ARROWCLOUD_API_BASE_URL.trim_end_matches('/')
    )
}

pub fn fetch_player_leaderboards(
    api_key: &str,
    chart_hash: &str,
) -> Result<crate::groovestats::LeaderboardsApiResponse, OnlineRequestError> {
    let api_url = player_leaderboards_url();
    let response = network::get_agent()
        .get(&api_url)
        .header("x-api-key-player-1", api_key)
        .query("chartHashP1", chart_hash)
        .call()
        .map_err(network::error_from_ureq)
        .map_err(OnlineRequestError::from)?;
    if response.status().as_u16() != 200 {
        return Err(OnlineRequestError::HttpStatus(response.status().as_u16()));
    }
    network::read_json_body(response).map_err(OnlineRequestError::from)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrowCloudSubmitRequestSuccess {
    pub status: u16,
    pub body_snippet: String,
    pub result_dialog_urls: Box<[Box<str>]>,
}

#[derive(Debug)]
pub struct ArrowCloudResultDialogRequest {
    pub side: profile_data::PlayerSide,
    pub chart_hash: Box<str>,
    pub token: u64,
    urls: Box<[Box<str>]>,
}

#[derive(Debug, Default, Deserialize)]
struct ArrowCloudSubmitResponse {
    #[serde(default, rename = "resultImages")]
    result_images: Vec<String>,
}

static ARROWCLOUD_RESULT_DIALOG_REQUESTS: LazyLock<Mutex<Vec<ArrowCloudResultDialogRequest>>> =
    LazyLock::new(|| Mutex::new(Vec::with_capacity(MAX_PLAYERS)));
static ARROWCLOUD_RESULT_DIALOG_REQUESTS_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowCloudSubmitRequestError {
    InvalidRequest { message: String },
    Transport { message: String, timed_out: bool },
    Http { status: u16, body_snippet: String },
}

#[derive(Debug, Clone)]
pub struct ArrowCloudSubmitJob {
    pub side: profile_data::PlayerSide,
    pub api_key: String,
    pub token: u64,
    pub payload: ArrowCloudPayload,
    /// Active local profile id whose AC cache should be updated on submit
    /// success. `None` if the submitting side is in Guest mode.
    pub profile_id: Option<String>,
    /// Gameplay-computed score percents (0..=100) captured at job creation
    /// time so the AC cache can be populated without waiting for a server echo.
    pub itg_percent: f64,
    pub ex_percent: f64,
    pub hard_ex_percent: f64,
    pub is_fail: bool,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudSubmitDraft {
    pub side: profile_data::PlayerSide,
    pub api_key: String,
    pub payload: ArrowCloudPayload,
    /// Active local profile id whose AC cache should be updated on submit
    /// success. `None` if the submitting side is in Guest mode.
    pub profile_id: Option<String>,
    /// Gameplay-computed score percents (0..=100) captured at draft creation
    /// time so retries and cache writes preserve the original result.
    pub itg_percent: f64,
    pub ex_percent: f64,
    pub hard_ex_percent: f64,
    pub is_fail: bool,
}

impl ArrowCloudSubmitDraft {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn new(
        side: profile_data::PlayerSide,
        api_key: String,
        payload: ArrowCloudPayload,
        profile_id: Option<String>,
        itg_percent: f64,
        ex_percent: f64,
        hard_ex_percent: f64,
        is_fail: bool,
    ) -> Self {
        Self {
            side,
            api_key,
            payload,
            profile_id,
            itg_percent,
            ex_percent,
            hard_ex_percent,
            is_fail,
        }
    }

    #[must_use]
    pub fn retry_entry(&self) -> ArrowCloudSubmitRetryEntry {
        ArrowCloudSubmitRetryEntry::new(
            self.side,
            self.api_key.clone(),
            self.payload.clone(),
            self.profile_id.clone(),
            self.itg_percent,
            self.ex_percent,
            self.hard_ex_percent,
            self.is_fail,
        )
    }

    #[must_use]
    pub fn submit_job(self, token: u64) -> ArrowCloudSubmitJob {
        ArrowCloudSubmitJob {
            side: self.side,
            api_key: self.api_key,
            token,
            payload: self.payload,
            profile_id: self.profile_id,
            itg_percent: self.itg_percent,
            ex_percent: self.ex_percent,
            hard_ex_percent: self.hard_ex_percent,
            is_fail: self.is_fail,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ArrowCloudGameplaySubmitInput {
    pub enabled: bool,
    pub player_count: usize,
    pub autoplay_used: bool,
    pub is_course_stage: bool,
    pub autosubmit_course_scores_individually: bool,
    pub submit_fails_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudGameplaySubmitPlayer {
    pub side: profile_data::PlayerSide,
    pub chart_hash: String,
    pub api_key: String,
    pub profile_id: Option<String>,
    pub itg_percent: f64,
    pub ex_percent: f64,
    pub hard_ex_percent: f64,
    pub song_has_lua: bool,
    pub lua_submit_allowed: bool,
    pub song_completed_naturally: bool,
    pub is_failing: bool,
    pub life: f32,
    pub has_fail_time: bool,
    pub course_stage_life_submit_eligible: bool,
    pub payload: Option<ArrowCloudPayload>,
}

#[must_use]
pub fn begin_submit_jobs_from_drafts(
    drafts: Vec<ArrowCloudSubmitDraft>,
) -> Vec<ArrowCloudSubmitJob> {
    drafts
        .into_iter()
        .map(|draft| {
            store_submit_retry(draft.retry_entry());
            let side = draft.side;
            let chart_hash = draft.payload.hash.clone();
            let token = next_submit_ui_token();
            set_submit_ui_status(
                side,
                chart_hash.as_str(),
                token,
                ArrowCloudSubmitUiStatus::Submitting,
            );
            draft.submit_job(token)
        })
        .collect()
}

pub fn submit_gameplay_players(
    input: ArrowCloudGameplaySubmitInput,
    players: impl IntoIterator<Item = ArrowCloudGameplaySubmitPlayer>,
    cache_success: fn(&ArrowCloudSubmitJob),
    after_submit: fn(&ArrowCloudSubmitJob),
) -> bool {
    let players: Vec<_> = players.into_iter().collect();
    for player in &players {
        reset_submit_ui_status(player.side, player.chart_hash.as_str());
        reset_submit_retry(player.side, player.chart_hash.as_str());
    }

    match arrowcloud_autosubmit_session_decision(ArrowCloudAutosubmitSessionInput {
        enabled: input.enabled,
        player_count: input.player_count,
        autoplay_used: input.autoplay_used,
        is_course_stage: input.is_course_stage,
        autosubmit_course_scores_individually: input.autosubmit_course_scores_individually,
    }) {
        ArrowCloudAutosubmitSessionDecision::Submit => {}
        ArrowCloudAutosubmitSessionDecision::Skip { log } => {
            if let Some(log) = log {
                log_global_submit_skip(log);
            }
            return false;
        }
    }

    let mut drafts = Vec::with_capacity(players.len());
    for player in players {
        let decision = arrowcloud_autosubmit_player_decision(ArrowCloudAutosubmitPlayerInput {
            song_has_lua: player.song_has_lua,
            lua_submit_allowed: player.lua_submit_allowed,
            song_completed_naturally: player.song_completed_naturally,
            is_failing: player.is_failing,
            life: player.life,
            has_fail_time: player.has_fail_time,
            submit_fails_enabled: input.submit_fails_enabled,
            api_key_present: !player.api_key.trim().is_empty(),
            course_stage_life_submit_eligible: player.course_stage_life_submit_eligible,
        });
        match decision.action {
            ArrowCloudAutosubmitPlayerAction::BuildPayload => {}
            ArrowCloudAutosubmitPlayerAction::Skip { log } => {
                if let Some(log) = log {
                    log_player_submit_skip(player.side, player.chart_hash.as_str(), log);
                }
                continue;
            }
        }

        let Some(payload) = player.payload else {
            warn_submit_skip(
                player.side,
                player.chart_hash.as_str(),
                "failed to build submit payload",
            );
            continue;
        };
        if let Some(log) = arrowcloud_autosubmit_after_payload_decision(
            decision.failed,
            decision.allow_failed_submit,
        ) {
            log_player_submit_skip(player.side, payload.hash.as_str(), log);
            continue;
        }
        drafts.push(ArrowCloudSubmitDraft::new(
            player.side,
            player.api_key.trim().to_string(),
            payload,
            player.profile_id,
            player.itg_percent,
            player.ex_percent,
            player.hard_ex_percent,
            decision.failed,
        ));
    }

    let jobs = begin_submit_jobs_from_drafts(drafts);
    if jobs.is_empty() {
        return false;
    }
    spawn_submit_jobs(jobs, cache_success, after_submit);
    true
}

impl ArrowCloudSubmitJob {
    #[must_use]
    pub const fn new(
        side: profile_data::PlayerSide,
        api_key: String,
        token: u64,
        payload: ArrowCloudPayload,
        profile_id: Option<String>,
        itg_percent: f64,
        ex_percent: f64,
        hard_ex_percent: f64,
        is_fail: bool,
    ) -> Self {
        Self {
            side,
            api_key,
            token,
            payload,
            profile_id,
            itg_percent,
            ex_percent,
            hard_ex_percent,
            is_fail,
        }
    }

    #[must_use]
    pub fn from_retry_entry(entry: ArrowCloudSubmitRetryEntry, token: u64) -> Self {
        Self {
            side: entry.side,
            api_key: entry.api_key,
            token,
            payload: entry.payload,
            profile_id: entry.profile_id,
            itg_percent: entry.itg_percent,
            ex_percent: entry.ex_percent,
            hard_ex_percent: entry.hard_ex_percent,
            is_fail: entry.is_fail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrowCloudSubmitError {
    pub status: ArrowCloudSubmitUiStatus,
    pub message: String,
}

#[must_use]
pub fn submit_error_status_and_message(
    error: &ArrowCloudSubmitRequestError,
) -> (ArrowCloudSubmitUiStatus, String) {
    match error {
        ArrowCloudSubmitRequestError::InvalidRequest { message } => {
            let reason = if message.contains("API key") {
                RejectReason::Unauthorized
            } else {
                RejectReason::InvalidScore
            };
            (
                ArrowCloudSubmitUiStatus::Rejected { reason },
                message.clone(),
            )
        }
        ArrowCloudSubmitRequestError::Transport { message, timed_out } => (
            if *timed_out {
                ArrowCloudSubmitUiStatus::TimedOut
            } else {
                ArrowCloudSubmitUiStatus::NetworkError
            },
            message.clone(),
        ),
        ArrowCloudSubmitRequestError::Http {
            status,
            body_snippet,
        } => {
            let status_kind = ArrowCloudSubmitUiStatus::from_http_status(*status);
            let message = if body_snippet.is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {body_snippet}")
            };
            (status_kind, message)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArrowCloudSubmitRetryEntry {
    pub side: profile_data::PlayerSide,
    pub api_key: String,
    pub payload: ArrowCloudPayload,
    pub profile_id: Option<String>,
    pub itg_percent: f64,
    pub ex_percent: f64,
    pub hard_ex_percent: f64,
    pub is_fail: bool,
    retry_attempt: u8,
    next_retry_at: Option<Instant>,
}

impl ArrowCloudSubmitRetryEntry {
    #[must_use]
    pub const fn new(
        side: profile_data::PlayerSide,
        api_key: String,
        payload: ArrowCloudPayload,
        profile_id: Option<String>,
        itg_percent: f64,
        ex_percent: f64,
        hard_ex_percent: f64,
        is_fail: bool,
    ) -> Self {
        Self {
            side,
            api_key,
            payload,
            profile_id,
            itg_percent,
            ex_percent,
            hard_ex_percent,
            is_fail,
            retry_attempt: 0,
            next_retry_at: None,
        }
    }
}

#[must_use]
pub fn arrowcloud_submit_error_from_request(
    error: ArrowCloudSubmitRequestError,
) -> ArrowCloudSubmitError {
    let (status, message) = submit_error_status_and_message(&error);
    ArrowCloudSubmitError { status, message }
}

pub fn submit_job_request(
    job: &ArrowCloudSubmitJob,
) -> Result<ArrowCloudSubmitRequestSuccess, ArrowCloudSubmitError> {
    match submit_score_request(job.api_key.as_str(), &job.payload) {
        Ok(success) => {
            if success.body_snippet.is_empty() {
                log::debug!(
                    "ArrowCloud submit success for {:?} ({}) status={}",
                    job.side,
                    job.payload.hash,
                    success.status
                );
            } else {
                log::debug!(
                    "ArrowCloud submit success for {:?} ({}) status={} body='{}'",
                    job.side,
                    job.payload.hash,
                    success.status,
                    success.body_snippet.as_str()
                );
            }
            Ok(success)
        }
        Err(error) => Err(arrowcloud_submit_error_from_request(error)),
    }
}

fn result_dialog_urls_from_body(body: &str) -> Box<[Box<str>]> {
    if body.trim().is_empty() {
        return Box::default();
    }
    let Ok(response) = serde_json::from_str::<ArrowCloudSubmitResponse>(body) else {
        return Box::default();
    };
    response
        .result_images
        .into_iter()
        .filter_map(|url| {
            let url = url.trim();
            (url.starts_with("https://") && url.len() <= ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES)
                .then(|| Box::<str>::from(url))
        })
        .take(ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES)
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

impl ArrowCloudResultDialogRequest {
    #[must_use]
    pub fn download_images(&self) -> Box<[Box<[u8]>]> {
        let agent = network::get_agent();
        let mut images = Vec::with_capacity(self.urls.len());
        for (index, url) in self.urls.iter().enumerate() {
            let result = agent
                .get(url.as_ref())
                .call()
                .map_err(network::error_from_ureq)
                .and_then(|response| {
                    let status = response.status().as_u16();
                    if !(200..300).contains(&status) {
                        return Err(NetworkError::HttpStatus(status));
                    }
                    network::read_bytes_body_bounded(
                        response,
                        ARROWCLOUD_RESULT_DIALOG_MAX_IMAGE_BYTES,
                    )
                });
            match result {
                Ok(bytes) if !bytes.is_empty() => images.push(bytes),
                Ok(_) => log::warn!(
                    "ArrowCloud result dialog image {} returned an empty body.",
                    index + 1
                ),
                Err(error) => log::warn!(
                    "ArrowCloud result dialog image {} could not be downloaded: {error}.",
                    index + 1
                ),
            }
        }
        images.into_boxed_slice()
    }
}

fn publish_result_dialog_request(job: &ArrowCloudSubmitJob, urls: Box<[Box<str>]>) {
    if urls.is_empty() {
        return;
    }
    let mut pending = ARROWCLOUD_RESULT_DIALOG_REQUESTS.lock().unwrap();
    let request = ArrowCloudResultDialogRequest {
        side: job.side,
        chart_hash: Box::from(job.payload.hash.as_str()),
        token: job.token,
        urls,
    };
    if let Some(slot) = pending.iter_mut().find(|entry| entry.side == job.side) {
        if slot.token > request.token {
            return;
        }
        *slot = request;
    } else if pending.len() < MAX_PLAYERS {
        pending.push(request);
    } else {
        return;
    }
    ARROWCLOUD_RESULT_DIALOG_REQUESTS_PENDING.store(true, Ordering::Release);
}

/// Takes result-image URLs from accepted score submissions. The atomic gate keeps
/// stable frames from acquiring the queue lock.
#[must_use]
pub fn take_result_dialog_requests() -> Vec<ArrowCloudResultDialogRequest> {
    if !ARROWCLOUD_RESULT_DIALOG_REQUESTS_PENDING.swap(false, Ordering::AcqRel) {
        return Vec::new();
    }
    let mut pending = ARROWCLOUD_RESULT_DIALOG_REQUESTS.lock().unwrap();
    std::mem::replace(&mut *pending, Vec::with_capacity(MAX_PLAYERS))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArrowCloudSubmitRunSummary {
    pub succeeded: usize,
    pub failed: usize,
}

static ARROWCLOUD_SUBMIT_RETRY: LazyLock<Mutex<SubmitRetryState<ArrowCloudSubmitRetryEntry>>> =
    LazyLock::new(|| Mutex::new(SubmitRetryState::default()));
static ARROWCLOUD_SUBMIT_RETRY_SCHEDULED: AtomicBool = AtomicBool::new(false);
static ARROWCLOUD_SUBMIT_RETRY_GENERATION: AtomicU64 = AtomicU64::new(1);

#[inline(always)]
pub fn submit_retry_generation() -> u64 {
    ARROWCLOUD_SUBMIT_RETRY_GENERATION.load(Ordering::Acquire)
}

#[inline(always)]
fn mark_submit_retry_changed() {
    ARROWCLOUD_SUBMIT_RETRY_GENERATION.fetch_add(1, Ordering::Release);
}

fn sync_submit_retry_scheduled(retry: &SubmitRetryState<ArrowCloudSubmitRetryEntry>) {
    ARROWCLOUD_SUBMIT_RETRY_SCHEDULED.store(
        retry.has_scheduled_retry(|entry| entry.next_retry_at),
        Ordering::Release,
    );
}

#[inline(always)]
pub fn reset_submit_ui_status(side: profile_data::PlayerSide, chart_hash: &str) {
    deadsync_score::arrowcloud_reset_submit_ui_status(
        profile_data::player_side_index(side),
        chart_hash,
    );
}

#[inline(always)]
pub fn set_submit_ui_status(
    side: profile_data::PlayerSide,
    chart_hash: &str,
    token: u64,
    status: ArrowCloudSubmitUiStatus,
) {
    deadsync_score::arrowcloud_set_submit_ui_status(
        profile_data::player_side_index(side),
        chart_hash,
        token,
        status,
    );
}

#[inline(always)]
#[must_use]
pub fn update_submit_ui_status_if_token(
    side: profile_data::PlayerSide,
    chart_hash: &str,
    token: u64,
    status: ArrowCloudSubmitUiStatus,
) -> bool {
    deadsync_score::arrowcloud_update_submit_ui_status_if_token(
        profile_data::player_side_index(side),
        chart_hash,
        token,
        status,
    )
}

#[inline(always)]
#[must_use]
pub fn next_submit_ui_token() -> u64 {
    deadsync_score::arrowcloud_next_submit_ui_token()
}

#[inline(always)]
#[must_use]
pub fn submit_ui_status_for_side(
    chart_hash: &str,
    side: profile_data::PlayerSide,
) -> Option<ArrowCloudSubmitUiStatus> {
    arrowcloud_submit_ui_status(profile_data::player_side_index(side), chart_hash)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EvaluationSubmissionSnapshot {
    pub status: Option<ArrowCloudSubmitUiStatus>,
    pub next_retry_secs: Option<u32>,
    pub next_retry_is_auto: bool,
    pub next_refresh_at: Option<Instant>,
    pub next_auto_retry_at: Option<Instant>,
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn evaluation_submission_snapshots<const N: usize>(
    queries: &[Option<(profile_data::PlayerSide, &str)>; N],
) -> [EvaluationSubmissionSnapshot; N] {
    let ui_queries = queries
        .map(|query| query.map(|(side, hash)| (profile_data::player_side_index(side), hash)));
    let statuses = deadsync_score::arrowcloud_submit_ui_statuses(&ui_queries);
    let retry_views = {
        let retry = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
        let now = Instant::now();
        queries.map(|query| {
            query.map_or_else(deadsync_score::SubmitRetryView::default, |(side, hash)| {
                retry.view_by_key(
                    profile_data::player_side_index(side),
                    hash,
                    now,
                    |entry| entry.payload.hash.as_str(),
                    |entry| entry.retry_attempt,
                    |entry| entry.next_retry_at,
                )
            })
        })
    };
    std::array::from_fn(|idx| {
        let retry = retry_views[idx];
        let next_retry_is_auto = retry.attempt.is_some_and(|attempt| {
            attempt < ARROWCLOUD_RETRY_MAX_ATTEMPTS
                && statuses[idx]
                    .is_some_and(deadsync_score::ArrowCloudSubmitUiStatus::is_auto_retryable)
        });
        EvaluationSubmissionSnapshot {
            status: statuses[idx],
            next_retry_secs: retry.remaining_secs,
            next_retry_is_auto,
            next_refresh_at: retry.next_refresh_at,
            next_auto_retry_at: next_retry_is_auto.then_some(retry.retry_at).flatten(),
        }
    })
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn reset_submit_retry(side: profile_data::PlayerSide, chart_hash: &str) {
    let mut retry = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
    retry.reset_by_key(profile_data::player_side_index(side), chart_hash, |entry| {
        entry.payload.hash.as_str()
    });
    sync_submit_retry_scheduled(&retry);
    drop(retry);
    mark_submit_retry_changed();
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn store_submit_retry(entry: ArrowCloudSubmitRetryEntry) {
    let side = entry.side;
    let mut retry = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
    retry.upsert_by_key(
        profile_data::player_side_index(side),
        entry,
        |entry| entry.payload.hash.as_str(),
        ARROWCLOUD_SUBMIT_RETRY_TRACKED_PER_SIDE,
    );
    sync_submit_retry_scheduled(&retry);
    drop(retry);
    mark_submit_retry_changed();
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn take_ready_submit_retry(
    chart_hash: &str,
    side: profile_data::PlayerSide,
    manual: bool,
) -> Option<ArrowCloudSubmitRetryEntry> {
    let mut retry = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
    let ready = retry.take_ready_by_key(
        profile_data::player_side_index(side),
        chart_hash,
        manual,
        Instant::now(),
        |entry| entry.payload.hash.as_str(),
        |entry| &mut entry.next_retry_at,
    );
    sync_submit_retry_scheduled(&retry);
    drop(retry);
    if ready.is_some() {
        mark_submit_retry_changed();
    }
    ready
}

#[must_use]
pub fn take_ready_submit_retry_job(
    chart_hash: &str,
    side: profile_data::PlayerSide,
    manual: bool,
    token: u64,
) -> Option<ArrowCloudSubmitJob> {
    take_ready_submit_retry(chart_hash, side, manual)
        .map(|entry| ArrowCloudSubmitJob::from_retry_entry(entry, token))
}

#[must_use]
pub fn begin_ready_submit_retry_job(
    chart_hash: &str,
    side: profile_data::PlayerSide,
    manual: bool,
) -> Option<ArrowCloudSubmitJob> {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return None;
    }
    if !submit_ui_status_for_side(hash, side)?.can_retry() {
        return None;
    }
    let token = next_submit_ui_token();
    let job = take_ready_submit_retry_job(hash, side, manual, token)?;
    set_submit_ui_status(side, hash, token, ArrowCloudSubmitUiStatus::Submitting);
    log::debug!("Retrying ArrowCloud submit for {side:?} ({hash}).");
    Some(job)
}

pub fn retry_submit_if_enabled(
    enabled: bool,
    chart_hash: &str,
    side: profile_data::PlayerSide,
    manual: bool,
    cache_success: fn(&ArrowCloudSubmitJob),
    after_submit: fn(&ArrowCloudSubmitJob),
) -> bool {
    if !enabled {
        return false;
    }
    let Some(job) = begin_ready_submit_retry_job(chart_hash, side, manual) else {
        return false;
    };
    spawn_submit_jobs(vec![job], cache_success, after_submit);
    true
}

pub fn tick_auto_submit_retries_if_enabled(
    enabled: bool,
    cache_success: fn(&ArrowCloudSubmitJob),
    after_submit: fn(&ArrowCloudSubmitJob),
) -> bool {
    if !enabled || !ARROWCLOUD_SUBMIT_RETRY_SCHEDULED.load(Ordering::Acquire) {
        return false;
    }
    let mut fired = false;
    for (hash, side, _) in due_auto_submit_retries() {
        if retry_submit_if_enabled(
            enabled,
            hash.as_str(),
            side,
            false,
            cache_success,
            after_submit,
        ) {
            fired = true;
        }
    }
    fired
}

#[must_use]
pub fn complete_submit_job_success(job: &ArrowCloudSubmitJob) -> bool {
    let accepted = update_submit_ui_status_if_token(
        job.side,
        job.payload.hash.as_str(),
        job.token,
        ArrowCloudSubmitUiStatus::Submitted,
    );
    if accepted {
        reset_submit_retry(job.side, job.payload.hash.as_str());
    }
    accepted
}

#[must_use]
pub fn complete_submit_job_failure(
    job: &ArrowCloudSubmitJob,
    status: ArrowCloudSubmitUiStatus,
) -> bool {
    let accepted =
        update_submit_ui_status_if_token(job.side, job.payload.hash.as_str(), job.token, status);
    if accepted {
        record_submit_failure(job.side, job.payload.hash.as_str(), status);
    }
    accepted
}

pub fn run_submit_jobs_with<S, C, A>(
    jobs: Vec<ArrowCloudSubmitJob>,
    mut submit_job: S,
    mut cache_success: C,
    mut after_submit: A,
) -> ArrowCloudSubmitRunSummary
where
    S: FnMut(&ArrowCloudSubmitJob) -> Result<ArrowCloudSubmitRequestSuccess, ArrowCloudSubmitError>,
    C: FnMut(&ArrowCloudSubmitJob),
    A: FnMut(&ArrowCloudSubmitJob),
{
    let mut summary = ArrowCloudSubmitRunSummary::default();
    for job in jobs {
        match submit_job(&job) {
            Ok(success) => {
                summary.succeeded += 1;
                if complete_submit_job_success(&job) {
                    publish_result_dialog_request(&job, success.result_dialog_urls);
                    cache_success(&job);
                }
            }
            Err(err) => {
                summary.failed += 1;
                let _ = complete_submit_job_failure(&job, err.status);
                log::warn!(
                    "ArrowCloud submit failed for {:?} ({}) status={:?}: {}",
                    job.side,
                    job.payload.hash,
                    err.status,
                    err.message
                );
            }
        }
        after_submit(&job);
    }
    summary
}

pub fn spawn_submit_jobs(
    jobs: Vec<ArrowCloudSubmitJob>,
    cache_success: fn(&ArrowCloudSubmitJob),
    after_submit: fn(&ArrowCloudSubmitJob),
) {
    thread::spawn(move || {
        run_submit_jobs_with(jobs, submit_job_request, cache_success, after_submit);
    });
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn record_submit_failure(
    side: profile_data::PlayerSide,
    chart_hash: &str,
    status: ArrowCloudSubmitUiStatus,
) {
    let mut retry = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
    let changed = retry.record_failure_by_key(
        profile_data::player_side_index(side),
        chart_hash,
        status.can_retry(),
        ARROWCLOUD_RETRY_MAX_ATTEMPTS,
        Instant::now(),
        |entry| entry.payload.hash.as_str(),
        |entry| &mut entry.retry_attempt,
        |entry| &mut entry.next_retry_at,
    );
    sync_submit_retry_scheduled(&retry);
    drop(retry);
    if changed {
        mark_submit_retry_changed();
    }
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn next_retry_remaining_secs(chart_hash: &str, side: profile_data::PlayerSide) -> Option<u32> {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return None;
    }
    ARROWCLOUD_SUBMIT_RETRY
        .lock()
        .unwrap()
        .remaining_secs_by_key(
            profile_data::player_side_index(side),
            hash,
            Instant::now(),
            |entry| entry.payload.hash.as_str(),
            |entry| entry.next_retry_at,
        )
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn next_retry_is_auto(chart_hash: &str, side: profile_data::PlayerSide) -> bool {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return false;
    }
    let attempt = {
        let lock = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
        let Some(attempt) = lock.retry_attempt_by_key(
            profile_data::player_side_index(side),
            hash,
            |entry| entry.payload.hash.as_str(),
            |entry| entry.retry_attempt,
        ) else {
            return false;
        };
        attempt
    };
    if attempt >= ARROWCLOUD_RETRY_MAX_ATTEMPTS {
        return false;
    }
    matches!(
        arrowcloud_submit_ui_status(profile_data::player_side_index(side), hash),
        Some(s) if s.is_auto_retryable()
    )
}

#[inline(always)]
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn due_auto_submit_retries() -> Vec<(String, profile_data::PlayerSide, u8)> {
    let due = {
        let lock = ARROWCLOUD_SUBMIT_RETRY.lock().unwrap();
        lock.due_retries(
            Instant::now(),
            |entry| entry.payload.hash.as_str(),
            |entry| entry.side,
            |entry| entry.retry_attempt,
            |entry| entry.next_retry_at,
        )
    };
    due.into_iter()
        .filter(|(hash, side, attempt)| {
            *attempt < ARROWCLOUD_RETRY_MAX_ATTEMPTS
                && matches!(
                    arrowcloud_submit_ui_status(profile_data::player_side_index(*side), hash),
                    Some(status) if status.is_auto_retryable()
                )
        })
        .collect()
}

pub fn submit_score_request(
    api_key: &str,
    payload: &ArrowCloudPayload,
) -> Result<ArrowCloudSubmitRequestSuccess, ArrowCloudSubmitRequestError> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err(ArrowCloudSubmitRequestError::InvalidRequest {
            message: "missing ArrowCloud API key".to_string(),
        });
    }
    let Some(url) = submit_url(payload.hash.as_str()) else {
        return Err(ArrowCloudSubmitRequestError::InvalidRequest {
            message: "missing chart hash".to_string(),
        });
    };

    let bearer = format!("Bearer {api_key}");
    let response = network::get_agent()
        .post(&url)
        .header("Content-Type", "application/json")
        .header("Authorization", &bearer)
        .send_json(payload)
        .map_err(|error| {
            let message = format!("network error: {error}");
            ArrowCloudSubmitRequestError::Transport {
                timed_out: network::is_timeout_message(message.as_str()),
                message,
            }
        })?;
    let status = response.status();
    let status_code = status.as_u16();
    let body = match network::read_text_body_bounded(response, ARROWCLOUD_SUBMIT_RESPONSE_MAX_BYTES)
    {
        Ok(body) => body,
        Err(error) => {
            log::warn!("Could not read the bounded ArrowCloud submit response: {error}.");
            String::new()
        }
    };
    if status.is_success() {
        let result_dialog_urls = result_dialog_urls_from_body(body.as_str());
        let body_snippet = network::log_body_snippet(body);
        return Ok(ArrowCloudSubmitRequestSuccess {
            status: status_code,
            body_snippet,
            result_dialog_urls,
        });
    }

    let body_snippet = network::log_body_snippet(body);

    Err(ArrowCloudSubmitRequestError::Http {
        status: status_code,
        body_snippet,
    })
}

#[must_use]
pub fn legacy_leaderboards_url(chart_hash: &str) -> Option<String> {
    let hash = chart_hash.trim();
    if hash.is_empty() {
        return None;
    }
    Some(format!(
        "{}/chart/{hash}/leaderboards",
        ARROWCLOUD_API_BASE_URL.trim_end_matches('/')
    ))
}

#[inline(always)]
#[must_use]
pub fn retrieve_scores_url() -> String {
    format!(
        "{}/v1/retrieve-scores",
        ARROWCLOUD_API_BASE_URL.trim_end_matches('/')
    )
}

pub fn check_connection() -> Result<ConnectionStatus, NetworkError> {
    network::get_agent()
        .get(api_base_url())
        .call()
        .map_err(network::error_from_ureq)?;
    Ok(ConnectionStatus::Connected)
}

pub fn probe_connection() -> Result<ConnectionStatus, ConnectionProbeError> {
    check_connection().map_err(ConnectionProbeError::from)
}

#[must_use]
pub fn connection_transition_from_probe_result(
    result: Result<ConnectionStatus, ConnectionProbeError>,
) -> ConnectionProbeTransition {
    match result {
        Ok(ConnectionStatus::Connected) => ConnectionProbeTransition {
            status: ConnectionStatus::Connected,
            log: Some(ConnectionProbeLog::Connected),
        },
        Ok(status) => ConnectionProbeTransition { status, log: None },
        Err(error) => ConnectionProbeTransition {
            status: ConnectionStatus::Error(error.connection_error),
            log: Some(ConnectionProbeLog::CannotConnect {
                error: error.message,
            }),
        },
    }
}

#[must_use]
pub fn probe_connection_transition() -> ConnectionProbeTransition {
    connection_transition_from_probe_result(probe_connection())
}

static RUNTIME_STATUS: LazyLock<Mutex<ConnectionStatus>> =
    LazyLock::new(|| Mutex::new(ConnectionStatus::Pending));

pub type ConnectionProbeLogFn = fn(Option<ConnectionProbeLog>);

#[inline(always)]
fn runtime_set_status(status: ConnectionStatus) {
    *RUNTIME_STATUS.lock().unwrap() = status;
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_get_status() -> ConnectionStatus {
    RUNTIME_STATUS.lock().unwrap().clone()
}

pub fn runtime_init(enabled: bool, log_probe: ConnectionProbeLogFn) {
    if !enabled {
        runtime_set_status(ConnectionStatus::Error(ConnectionError::Disabled));
        return;
    }

    runtime_set_status(ConnectionStatus::Pending);
    thread::spawn(move || runtime_perform_check(log_probe));
}

pub fn runtime_init_with_default_log(enabled: bool) {
    if enabled {
        log::debug!("Initializing ArrowCloud network check...");
    }
    runtime_init(enabled, log_probe_transition);
}

pub fn log_probe_transition(log: Option<ConnectionProbeLog>) {
    match log {
        Some(ConnectionProbeLog::Connected) => log::info!("Connected to ArrowCloud."),
        Some(ConnectionProbeLog::CannotConnect { error }) => {
            log::warn!("HTTP error to ArrowCloud: {error}");
        }
        None => {}
    }
}

fn runtime_perform_check(log_probe: ConnectionProbeLogFn) {
    let transition = probe_connection_transition();
    log_probe(transition.log);
    runtime_set_status(transition.status);
}

impl From<NetworkError> for ConnectionProbeError {
    fn from(error: NetworkError) -> Self {
        Self {
            connection_error: connection_error_from_network_error(&error),
            message: error.to_string(),
        }
    }
}

fn get_arrowcloud_json<T: DeserializeOwned>(
    api_url: &str,
    api_key: Option<&str>,
    query: Option<(&str, &str)>,
) -> Result<Option<T>, OnlineRequestError> {
    let mut request = network::get_agent().get(api_url);
    if let Some((name, value)) = query {
        request = request.query(name, value);
    }
    if let Some(api_key) = api_key.map(str::trim).filter(|api_key| !api_key.is_empty()) {
        let bearer = format!("Bearer {api_key}");
        request = request.header("Authorization", &bearer);
    }
    let response = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network::error_from_ureq)
        .map_err(OnlineRequestError::from)?;
    match response.status().as_u16() {
        200 => network::read_json_body(response)
            .map(Some)
            .map_err(OnlineRequestError::from),
        404 => Ok(None),
        status => Err(OnlineRequestError::HttpStatus(status)),
    }
}

/// Fetch a chart's boards from the v1 route as the signed-in player. That
/// route applies the player's board preferences, so only the boards they
/// chose come back, and each board is one curated page: the top entries,
/// the player with their neighbours, and their rivals, already flagged with
/// `isSelf` and `isRival`. `limit` asks for that many rows per board; the
/// server clamps it to its own range. The public `/chart/{hash}/leaderboards`
/// route ignores the token and always returns every board.
pub fn fetch_leaderboards(
    chart_hash: &str,
    api_key: &str,
    limit: usize,
) -> Result<Option<ArrowCloudLeaderboardsApiResponse>, OnlineRequestError> {
    let Some(api_url) = leaderboards_url(chart_hash) else {
        return Ok(None);
    };
    let limit = limit.max(1).to_string();
    get_arrowcloud_json(api_url.as_str(), Some(api_key), Some(("limit", limit.as_str())))
}

pub fn fetch_user(api_key: &str) -> Result<Option<ArrowCloudUserApiResponse>, OnlineRequestError> {
    get_arrowcloud_json(user_url(), Some(api_key), None)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudRetrieveScoresRequest<'a> {
    pub chart_hashes: &'a [String],
    #[serde(serialize_with = "serialize_leaderboard_ids")]
    pub leaderboard_ids: &'a [ArrowCloudLeaderboard],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<&'a str>,
}

fn serialize_leaderboard_ids<S: serde::Serializer>(
    ids: &&[ArrowCloudLeaderboard],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(ids.iter().map(|id| id.id()))
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudRetrieveScoresResponse {
    #[serde(default)]
    pub scores: HashMap<String, HashMap<String, ArrowCloudRetrieveScoreEntry>>,
}

#[derive(Deserialize, Debug, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudRetrieveScoreEntry {
    /// Score percent on a 0..100 scale (string in JSON, e.g. `"99.12"`).
    /// `None` means the server returned an entry without a score field.
    #[serde(default, deserialize_with = "de_optional_f64_from_string_or_number")]
    pub score: Option<f64>,
    #[serde(default)]
    pub grade: Option<String>,
    /// ISO-8601 / RFC-3339 timestamp string, e.g. `"2026-05-03T19:10:17.504Z"`.
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default, deserialize_with = "de_optional_i64_from_string_or_number")]
    pub play_id: Option<i64>,
    #[serde(default)]
    pub is_fail: bool,
}

pub fn retrieve_scores(
    api_key: &str,
    user_id: Option<&str>,
    chart_hashes: &[String],
    leaderboards: &[ArrowCloudLeaderboard],
) -> Result<ArrowCloudRetrieveScoresResponse, OnlineRequestError> {
    let body = ArrowCloudRetrieveScoresRequest {
        chart_hashes,
        leaderboard_ids: leaderboards,
        user_id,
    };
    let bearer = format!("Bearer {}", api_key.trim());
    let response = network::get_agent()
        .post(&retrieve_scores_url())
        .header("Content-Type", "application/json")
        .header("Authorization", &bearer)
        .send_json(&body)
        .map_err(network::error_from_ureq)
        .map_err(OnlineRequestError::from)?;
    if response.status().as_u16() != 200 {
        return Err(OnlineRequestError::HttpStatus(response.status().as_u16()));
    }
    network::read_json_body(response).map_err(OnlineRequestError::from)
}

/// Convert one bulk-score entry into the shared `ArrowCloud` score cache type.
///
/// Returns `None` when the response has no usable score field; otherwise it
/// preserves ArrowCloud-native metadata such as server grade, timestamp, and
/// play id.
#[must_use]
pub fn score_from_retrieve_entry(entry: &ArrowCloudRetrieveScoreEntry) -> Option<ArrowCloudScore> {
    arrowcloud_score_from_retrieve_fields(
        entry.score,
        entry.grade.as_deref(),
        entry.date.as_deref(),
        entry.play_id,
        entry.is_fail,
    )
}

#[must_use]
pub fn scores_from_retrieve_entry_map(
    leaderboards: &HashMap<String, ArrowCloudRetrieveScoreEntry>,
) -> ArrowCloudScores {
    let mut out = ArrowCloudScores::default();
    for (leaderboard_id, entry) in leaderboards {
        let Ok(leaderboard_id) = leaderboard_id.parse::<u32>() else {
            continue;
        };
        let Some(score) = score_from_retrieve_entry(entry) else {
            continue;
        };
        set_arrowcloud_score_for_leaderboard(&mut out, leaderboard_id, score);
    }
    out
}

#[must_use]
pub fn score_cache_entries_from_retrieve_response(
    response: ArrowCloudRetrieveScoresResponse,
) -> HashMap<String, ArrowCloudScores> {
    let mut out = HashMap::with_capacity(response.scores.len());
    for (chart_hash, leaderboards) in response.scores {
        let scores = scores_from_retrieve_entry_map(&leaderboards);
        if scores.itg.is_some() || scores.ex.is_some() || scores.hard_ex.is_some() {
            out.insert(chart_hash, scores);
        }
    }
    out
}

pub fn retrieve_score_cache_entries(
    api_key: &str,
    user_id: Option<&str>,
    chart_hashes: &[String],
    leaderboards: &[ArrowCloudLeaderboard],
) -> Result<HashMap<String, ArrowCloudScores>, OnlineRequestError> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err(OnlineRequestError::Request(
            "ArrowCloud API key is missing.".to_string(),
        ));
    }
    if chart_hashes.is_empty() {
        return Ok(HashMap::new());
    }
    if chart_hashes.len() > ARROWCLOUD_BULK_MAX_HASHES {
        return Err(OnlineRequestError::Request(format!(
            "ArrowCloud bulk request exceeds {ARROWCLOUD_BULK_MAX_HASHES} chart hashes."
        )));
    }

    retrieve_scores(api_key, user_id, chart_hashes, leaderboards)
        .map(score_cache_entries_from_retrieve_response)
}

pub fn run_bulk_score_import_pack_groups<F, C, Cache, E>(
    api_key: &str,
    user_id: Option<&str>,
    pack_chart_groups: Vec<(String, Vec<String>)>,
    only_missing_scores: bool,
    mut cache_scores: Cache,
    on_progress: &mut F,
    should_cancel: C,
    on_event: E,
) -> ScoreBulkImportSummary
where
    F: FnMut(ScoreImportProgress),
    C: Fn() -> bool,
    Cache: FnMut(HashMap<String, ArrowCloudScores>),
    E: FnMut(ArrowCloudBulkImportRunEvent),
{
    run_arrowcloud_bulk_import_pack_groups(
        pack_chart_groups,
        ARROWCLOUD_BULK_MAX_HASHES,
        only_missing_scores,
        |chunk| {
            let scores_by_chart = retrieve_score_cache_entries(
                api_key,
                user_id,
                chunk,
                &ArrowCloudLeaderboard::ALL_GLOBAL,
            )
            .map_err(|error| error.to_string())?;
            let hits = scores_by_chart.len();
            let misses = chunk.len().saturating_sub(hits);
            if !scores_by_chart.is_empty() {
                cache_scores(scores_by_chart);
            }
            Ok(ArrowCloudBulkChunkResult { hits, misses })
        },
        on_progress,
        should_cancel,
        on_event,
    )
}

pub fn run_validated_bulk_score_import_pack_groups<F, C, Cache>(
    api_key: &str,
    username: &str,
    pack_chart_groups: Vec<(String, Vec<String>)>,
    only_missing_scores: bool,
    cache_scores: Cache,
    on_progress: F,
    should_cancel: C,
) -> Result<ScoreBulkImportSummary, Box<dyn Error + Send + Sync>>
where
    F: FnMut(ScoreImportProgress),
    C: Fn() -> bool,
    Cache: FnMut(HashMap<String, ArrowCloudScores>),
{
    if let Err(error) =
        validate_score_import_credentials(ScoreImportEndpoint::ArrowCloud, api_key, username)
    {
        return Err(error.import_message().into());
    }

    // Resolve our user id once up front. The bulk endpoint accepts a missing
    // userId (it'll resolve from the bearer token), but sending it explicitly
    // is preferred and matches the documented contract.
    let user_id = match fetch_user_context(api_key) {
        Ok(Some(ctx)) => ctx.self_user_id,
        Ok(None) => None,
        Err(e) => {
            log::warn!("Could not resolve ArrowCloud user id, sending without it: {e}");
            None
        }
    };

    let mut on_progress = on_progress;
    Ok(run_bulk_score_import_pack_groups(
        api_key,
        user_id.as_deref(),
        pack_chart_groups,
        only_missing_scores,
        cache_scores,
        &mut on_progress,
        should_cancel,
        log_arrowcloud_bulk_import_event,
    ))
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudLeaderboardsApiResponse {
    #[serde(default)]
    pub leaderboards: Vec<ArrowCloudLeaderboardPane>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudLeaderboardPane {
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub scores: Vec<ArrowCloudLeaderboardEntry>,
    #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
    pub page: u32,
    #[serde(default)]
    pub has_next: bool,
    #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
    pub total_pages: u32,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudLeaderboardEntry {
    #[serde(default, deserialize_with = "de_u32_from_string_or_number")]
    pub rank: u32,
    #[serde(default, deserialize_with = "de_f64_from_string_or_number")]
    pub score: f64, // 0..100
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub is_rival: bool,
    #[serde(default)]
    pub is_self: bool,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudUserApiResponse {
    pub user: ArrowCloudUserApiUser,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudUserApiUser {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub rival_user_ids: Vec<String>,
}

pub fn user_context_from_api(mut user: ArrowCloudUserApiUser) -> ArrowCloudUserContext {
    let self_user_id = (!user.id.trim().is_empty()).then(|| take_trimmed_user_id(&mut user.id));
    let rival_user_ids = user
        .rival_user_ids
        .into_iter()
        .filter(|user_id| !user_id.trim().is_empty())
        .map(|mut user_id| take_trimmed_user_id(&mut user_id))
        .collect();
    ArrowCloudUserContext {
        self_user_id,
        rival_user_ids,
    }
}

pub fn fetch_user_context(
    api_key: &str,
) -> Result<Option<ArrowCloudUserContext>, OnlineRequestError> {
    fetch_user(api_key)
        .map(|response| response.map(|response| user_context_from_api(response.user)))
}

/// Core boards carry a percent (`"98.31"`); the golf board carries displayed
/// strokes (`"3.82"`), which the scorebox renders without percent scaling.
#[must_use]
pub fn leaderboard_entry_from_api(
    kind: ArrowCloudPaneKind,
    entry: ArrowCloudLeaderboardEntry,
    is_self: bool,
    is_rival: bool,
) -> LeaderboardEntry {
    if kind == ArrowCloudPaneKind::Golf {
        return arrowcloud_golf_leaderboard_entry(
            entry.rank,
            entry.alias,
            entry.score,
            entry.date,
            is_self,
            is_rival,
        );
    }
    arrowcloud_leaderboard_entry(
        entry.rank,
        entry.alias,
        entry.score,
        entry.date,
        is_self,
        is_rival,
    )
}

/// Split one leaderboards response into its known boards in the server's
/// order. The server has already applied the signed-in player's board
/// preferences and appended any event boards for the chart (the golf hole
/// board), so the client shows exactly what comes back. Unknown board types
/// are dropped.
#[must_use]
pub fn panes_from_response(
    decoded: ArrowCloudLeaderboardsApiResponse,
) -> Vec<(ArrowCloudPaneKind, ArrowCloudLeaderboardPane)> {
    decoded
        .leaderboards
        .into_iter()
        .filter_map(|pane| {
            let kind = arrowcloud_pane_kind_from_type(pane.r#type.as_str())?;
            Some((kind, pane))
        })
        .collect()
}

pub fn update_remaining_targets(
    scores: &[ArrowCloudLeaderboardEntry],
    context: Option<&ArrowCloudUserContext>,
    remaining: &mut HashSet<&str>,
) {
    if remaining.is_empty() {
        return;
    }
    for entry in scores {
        let Some(user_id) = arrowcloud_user_id(entry.user_id.as_str()) else {
            continue;
        };
        let (is_self, is_rival) =
            arrowcloud_entry_flags(Some(user_id), entry.is_self, entry.is_rival, context);
        if is_self || is_rival {
            remaining.remove(user_id);
            if remaining.is_empty() {
                break;
            }
        }
    }
}

// Only retained identities need normalization. Keep the existing allocation.
fn take_trimmed_user_id(user_id: &mut String) -> String {
    user_id.truncate(user_id.trim_end().len());
    let leading = user_id.len() - user_id.trim_start().len();
    if leading != 0 {
        user_id.drain(..leading);
    }
    std::mem::take(user_id)
}

pub fn pane_from_pages(
    kind: ArrowCloudPaneKind,
    first_page: ArrowCloudLeaderboardPane,
    extra_pages: Vec<ArrowCloudLeaderboardPane>,
    context: Option<&ArrowCloudUserContext>,
) -> LeaderboardPane {
    let mut entries = Vec::with_capacity(first_page.scores.len());
    let mut appended_user_ids = HashSet::new();

    for mut entry in first_page.scores {
        let user_id = arrowcloud_user_id(entry.user_id.as_str());
        let (is_self, is_rival) =
            arrowcloud_entry_flags(user_id, entry.is_self, entry.is_rival, context);
        if (is_self || is_rival) && user_id.is_some() {
            appended_user_ids.insert(take_trimmed_user_id(&mut entry.user_id));
        }
        entries.push(leaderboard_entry_from_api(kind, entry, is_self, is_rival));
    }

    for page in extra_pages {
        for mut entry in page.scores {
            let user_id = arrowcloud_user_id(entry.user_id.as_str());
            let (is_self, is_rival) =
                arrowcloud_entry_flags(user_id, entry.is_self, entry.is_rival, context);
            if !(is_self || is_rival) {
                continue;
            }
            if let Some(user_id) = user_id {
                if appended_user_ids.contains(user_id) {
                    continue;
                }
                appended_user_ids.insert(take_trimmed_user_id(&mut entry.user_id));
            }
            entries.push(leaderboard_entry_from_api(kind, entry, is_self, is_rival));
        }
    }
    let personalized = entries.iter().any(|entry| entry.is_self || entry.is_rival);

    arrowcloud_leaderboard_pane(kind, entries, personalized)
}

/// The pane shown when `ArrowCloud` knows nothing about a chart, so the
/// leaderboard panel still has an `ArrowCloud` page to land on.
#[inline(always)]
fn empty_fallback_panes() -> Vec<LeaderboardPane> {
    vec![arrowcloud_leaderboard_pane(
        ArrowCloudPaneKind::Itg,
        Vec::new(),
        false,
    )]
}

/// Fetch the boards `ArrowCloud` chose for the signed-in player, in the
/// server's order. The v1 route already picks the rows worth showing on each
/// board (top entries, the player and their neighbours, their rivals) and
/// flags them, and on golf holes it appends the golf event's hole board, so
/// one request per chart is all the scorebox needs.
pub fn fetch_leaderboard_panes(
    chart_hash: &str,
    api_key: &str,
    max_entries: usize,
) -> Result<Vec<LeaderboardPane>, OnlineRequestError> {
    let chart_hash = chart_hash.trim();
    let api_key = api_key.trim();
    if chart_hash.is_empty() || api_key.is_empty() {
        return Ok(Vec::new());
    }

    let Some(decoded) = fetch_leaderboards(chart_hash, api_key, max_entries)? else {
        return Ok(empty_fallback_panes());
    };
    let panes = panes_from_response(decoded);
    if panes.is_empty() {
        return Ok(empty_fallback_panes());
    }

    Ok(panes
        .into_iter()
        .map(|(kind, page)| pane_from_pages(kind, page, Vec::new(), None))
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudSpeed {
    pub value: f64,
    #[serde(rename = "type")]
    pub speed_type: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudModifiers {
    #[serde(rename = "visualDelay")]
    pub visual_delay: i32,
    pub acceleration: Vec<&'static str>,
    pub appearance: Vec<&'static str>,
    pub effect: Vec<&'static str>,
    pub mini: i32,
    pub turn: &'static str,
    #[serde(rename = "disabledWindows")]
    pub disabled_windows: &'static str,
    pub speed: ArrowCloudSpeed,
    pub perspective: &'static str,
    pub noteskin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll: Option<&'static str>,
}

#[inline]
fn mask_labels(mask: u16, names: &'static [&'static str]) -> Vec<&'static str> {
    let mask = mask & ((1 << names.len()) - 1);
    let mut out = Vec::with_capacity(mask.count_ones() as usize);
    for (i, &name) in names.iter().enumerate() {
        if (mask & (1 << i)) != 0 {
            out.push(name);
        }
    }
    out
}

#[inline(always)]
#[must_use]
pub const fn turn_label(turn: profile_data::TurnOption) -> &'static str {
    match turn {
        profile_data::TurnOption::None => "None",
        profile_data::TurnOption::Mirror => "Mirror",
        profile_data::TurnOption::Left => "Left",
        profile_data::TurnOption::Right => "Right",
        profile_data::TurnOption::LRMirror => "LR-Mirror",
        profile_data::TurnOption::UDMirror => "UD-Mirror",
        profile_data::TurnOption::Shuffle
        | profile_data::TurnOption::Blender
        | profile_data::TurnOption::Random => "Shuffle",
    }
}

#[inline(always)]
#[must_use]
pub const fn disabled_windows_label(windows: profile_data::TimingWindowsOption) -> &'static str {
    match windows {
        profile_data::TimingWindowsOption::None => "None",
        profile_data::TimingWindowsOption::WayOffs => "Way Offs",
        profile_data::TimingWindowsOption::DecentsAndWayOffs => "Decents + Way Offs",
        profile_data::TimingWindowsOption::FantasticsAndExcellents => "Fantastics + Excellents",
    }
}

#[inline(always)]
#[must_use]
pub fn scroll_label(scroll: profile_data::ScrollOption) -> Option<&'static str> {
    if scroll.contains(profile_data::ScrollOption::Reverse) {
        Some("Reverse")
    } else if scroll.contains(profile_data::ScrollOption::Split) {
        Some("Split")
    } else if scroll.contains(profile_data::ScrollOption::Alternate) {
        Some("Alternate")
    } else if scroll.contains(profile_data::ScrollOption::Cross) {
        Some("Cross")
    } else if scroll.contains(profile_data::ScrollOption::Centered) {
        Some("Centered")
    } else {
        None
    }
}

#[inline(always)]
#[must_use]
pub fn speed_payload(speed: ScrollSpeedSetting) -> ArrowCloudSpeed {
    match speed {
        ScrollSpeedSetting::CMod(value) => ArrowCloudSpeed {
            value: f64::from(value),
            speed_type: "C",
        },
        ScrollSpeedSetting::MMod(value) => ArrowCloudSpeed {
            value: f64::from(value),
            speed_type: "M",
        },
        ScrollSpeedSetting::XMod(value) => ArrowCloudSpeed {
            value: (f64::from(value) * 100.0).round() / 100.0,
            speed_type: "X",
        },
    }
}

#[must_use]
pub fn modifiers_from_profile(profile: &Profile) -> ArrowCloudModifiers {
    ArrowCloudModifiers {
        visual_delay: profile.visual_delay_ms,
        acceleration: mask_labels(
            u16::from(profile.accel_effects_active_mask.bits()),
            &ARROWCLOUD_ACCEL_NAMES,
        ),
        appearance: mask_labels(
            u16::from(profile.appearance_effects_active_mask.bits()),
            &ARROWCLOUD_APPEARANCE_NAMES,
        ),
        effect: mask_labels(
            profile.visual_effects_active_mask.bits(),
            &ARROWCLOUD_EFFECT_NAMES,
        ),
        mini: profile.mini_percent.clamp(-100, 150),
        turn: turn_label(profile.turn_option),
        disabled_windows: disabled_windows_label(profile.timing_windows),
        speed: speed_payload(profile.scroll_speed),
        perspective: match profile.perspective {
            profile_data::Perspective::Overhead => "Overhead",
            profile_data::Perspective::Hallway => "Hallway",
            profile_data::Perspective::Distant => "Distant",
            profile_data::Perspective::Incoming => "Incoming",
            profile_data::Perspective::Space => "Space",
        },
        noteskin: profile.noteskin.as_str().to_string(),
        scroll: scroll_label(profile.scroll_option),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudRadar {
    #[serde(rename = "Holds")]
    pub holds: [u32; 2],
    #[serde(rename = "Mines")]
    pub mines: [u32; 2],
    #[serde(rename = "Rolls")]
    pub rolls: [u32; 2],
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudLifePoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudNpsPoint {
    pub x: f64,
    pub y: f64,
    pub measure: u32,
    pub nps: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudNpsInfo {
    #[serde(rename = "peakNPS")]
    pub peak_nps: f64,
    pub points: Vec<ArrowCloudNpsPoint>,
}

fn life_lerp_at(records: &[(f32, f32)], start_life: f32, start_time: f32, sample_time: f32) -> f32 {
    let later_ix = records.partition_point(|&(time, _)| time <= sample_time);
    let (earlier_time, earlier_life) = if later_ix == 0 {
        (start_time, start_life)
    } else {
        records[later_ix - 1]
    };
    let Some(&(later_time, later_life)) = records.get(later_ix) else {
        return earlier_life.clamp(0.0, 1.0);
    };
    let dt = later_time - earlier_time;
    if dt.abs() <= f32::EPSILON {
        return earlier_life.clamp(0.0, 1.0);
    }
    let alpha = ((sample_time - earlier_time) / dt).clamp(0.0, 1.0);
    (later_life - earlier_life)
        .mul_add(alpha, earlier_life)
        .clamp(0.0, 1.0)
}

#[must_use]
pub fn lifebar_points(
    life_history: &[(f32, f32)],
    chart_start_second: f32,
    first_second: f32,
    last_second: f32,
    music_rate: f32,
    point_count: usize,
) -> Vec<ArrowCloudLifePoint> {
    if life_history.is_empty() || point_count == 0 {
        return Vec::new();
    }
    let last_second = last_second.max(first_second);
    let duration = (last_second - first_second).max(0.0);
    let x_step = duration / point_count as f32;
    // Arrow Cloud's Simply Love module samples ITGmania's unscaled
    // m_fStepsSeconds record, then projects those values onto song seconds.
    let life_step = last_second.max(0.0) / point_count as f32;
    let music_rate = if music_rate.is_finite() && music_rate > 0.0 {
        music_rate
    } else {
        1.0
    };
    let start_life = life_history[0].1.clamp(0.0, 1.0);
    let mut records = None;
    let mut out = Vec::with_capacity(point_count);
    for i in 0..point_count {
        let sample = i as f32;
        let x = sample.mul_add(x_step, chart_start_second);
        let sample_music_time = (sample * life_step).mul_add(music_rate, chart_start_second);
        let life = if sample_music_time <= chart_start_second {
            start_life
        } else {
            // Every sample shares this lower bound. Delay its search until a
            // sample needs interpolation (a one-point graph usually does not).
            let records = records.get_or_insert_with(|| {
                &life_history
                    [life_history.partition_point(|&(time, _)| time < chart_start_second)..]
            });
            life_lerp_at(records, start_life, chart_start_second, sample_music_time)
        };
        out.push(ArrowCloudLifePoint {
            x: f64::from(x),
            y: f64::from(life),
        });
    }
    out
}

#[must_use]
pub fn nps_info_from_measure_data(
    max_nps: f64,
    measure_nps: &[f64],
    measure_seconds: &[f32],
    first_second: f32,
    last_second: f32,
) -> ArrowCloudNpsInfo {
    let peak_nps = if max_nps.is_finite() && max_nps > 0.0 {
        max_nps
    } else {
        0.0
    };

    let mut points = Vec::with_capacity(measure_nps.len());
    let mut started = false;
    for (measure, nps) in measure_nps.iter().copied().enumerate() {
        if !nps.is_finite() {
            continue;
        }
        if nps > 0.0 {
            started = true;
        }
        if !started {
            continue;
        }
        let Some(&time) = measure_seconds.get(measure) else {
            continue;
        };
        let x = if last_second > first_second {
            ((time - first_second) / (last_second - first_second)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y = if peak_nps > 0.0 {
            (nps / peak_nps).clamp(0.0, 1.0)
        } else {
            0.0
        };
        points.push(ArrowCloudNpsPoint {
            x: f64::from(x),
            y,
            measure: measure as u32,
            nps,
        });
    }

    ArrowCloudNpsInfo { peak_nps, points }
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum ArrowCloudTimingOffset {
    Seconds(f64),
    Miss(&'static str),
}

pub type ArrowCloudTimingDatum = (f64, ArrowCloudTimingOffset);

#[inline(always)]
#[must_use]
pub fn format_length(seconds: f32) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "0:00".to_string();
    }
    let total = seconds.floor() as i64;
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total % 3600) / 60,
            total % 60
        )
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

#[must_use]
pub fn timing_data_from_scatter(
    scatter: &[ScatterPoint],
    fail_time_s: Option<f32>,
) -> Vec<ArrowCloudTimingDatum> {
    let mut out = Vec::with_capacity(scatter.len());
    for point in scatter {
        if let Some(datum) = timing_datum(point, fail_time_s) {
            out.push(datum);
        }
    }
    out
}

#[must_use]
fn timing_data_from_notes(
    notes: &[Note],
    note_times: &[i64],
    col_offset: usize,
    cols_per_player: usize,
    fail_time_s: Option<f32>,
    row_capacity: usize,
) -> Vec<ArrowCloudTimingDatum> {
    let mut out = Vec::new();
    deadsync_rules::timing::visit_scatter_points(
        notes,
        note_times,
        col_offset,
        cols_per_player,
        None,
        |point| {
            if let Some(datum) = timing_datum(&point, fail_time_s) {
                if out.capacity() == 0 {
                    // Scoring already counted judged rows. Use that capacity
                    // hint without rescanning the chart; Vec can still grow if
                    // callers supply incomplete counts. Empty results allocate
                    // nothing, and oversized hints cannot exceed note count.
                    out.reserve_exact(row_capacity.clamp(1, notes.len()));
                }
                out.push(datum);
            }
        },
    );
    out
}

#[inline]
fn timing_datum(point: &ScatterPoint, fail_time_s: Option<f32>) -> Option<ArrowCloudTimingDatum> {
    if !point.time_sec.is_finite()
        || fail_time_s.is_some_and(|fail_time| point.time_sec > fail_time)
    {
        return None;
    }
    let value = if let Some(offset_ms) = point.offset_ms {
        if !offset_ms.is_finite() {
            return None;
        }
        ArrowCloudTimingOffset::Seconds(f64::from(offset_ms / 1000.0))
    } else {
        ArrowCloudTimingOffset::Miss("Miss")
    };
    Some((f64::from(point.time_sec), value))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrowCloudJudgmentCounts {
    pub fantastic_plus: u32,
    pub fantastic: u32,
    pub excellent: u32,
    pub great: u32,
    pub decent: u32,
    pub way_off: u32,
    pub miss: u32,
    pub total_steps: u32,
    pub holds_held: u32,
    pub total_holds: u32,
    pub mines_hit: u32,
    pub total_mines: u32,
    pub rolls_held: u32,
    pub total_rolls: u32,
}

#[must_use]
pub fn judgment_counts_from_stats(
    counts: judgment::JudgeCounts,
    windows: WindowCounts,
    holds_held: u32,
    total_holds: u32,
    mines_hit: u32,
    total_mines: u32,
    rolls_held: u32,
    total_rolls: u32,
) -> ArrowCloudJudgmentCounts {
    let fantastic_total = counts[judgment::judge_grade_ix(judgment::JudgeGrade::Fantastic)];
    let fantastic_plus = windows.w0;
    let fantastic = fantastic_total.saturating_sub(fantastic_plus);
    let excellent = counts[judgment::judge_grade_ix(judgment::JudgeGrade::Excellent)];
    let great = counts[judgment::judge_grade_ix(judgment::JudgeGrade::Great)];
    let decent = counts[judgment::judge_grade_ix(judgment::JudgeGrade::Decent)];
    let way_off = counts[judgment::judge_grade_ix(judgment::JudgeGrade::WayOff)];
    let miss = counts[judgment::judge_grade_ix(judgment::JudgeGrade::Miss)];
    let mut total_steps = 0u32;
    for count in counts {
        total_steps = total_steps.saturating_add(count);
    }

    ArrowCloudJudgmentCounts {
        fantastic_plus,
        fantastic,
        excellent,
        great,
        decent,
        way_off,
        miss,
        total_steps,
        holds_held,
        total_holds,
        mines_hit,
        total_mines,
        rolls_held,
        total_rolls,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ArrowCloudPayload {
    #[serde(rename = "songName")]
    pub song_name: String,
    pub artist: String,
    pub pack: String,
    pub length: String,
    pub hash: String,
    #[serde(rename = "timingData")]
    pub timing_data: Vec<ArrowCloudTimingDatum>,
    pub difficulty: u32,
    pub stepartist: String,
    pub radar: ArrowCloudRadar,
    #[serde(rename = "judgmentCounts")]
    pub judgment_counts: ArrowCloudJudgmentCounts,
    #[serde(rename = "npsInfo")]
    pub nps_info: ArrowCloudNpsInfo,
    #[serde(rename = "lifebarInfo")]
    pub lifebar_info: Vec<ArrowCloudLifePoint>,
    pub modifiers: ArrowCloudModifiers,
    #[serde(rename = "musicRate")]
    pub music_rate: f64,
    #[serde(rename = "usedAutoplay")]
    pub used_autoplay: bool,
    pub passed: bool,
    #[serde(rename = "bodyVersion")]
    pub body_version: &'static str,
    #[serde(rename = "_arrowCloudBodyVersion")]
    pub arrow_cloud_body_version: &'static str,
    #[serde(rename = "_engineName")]
    pub engine_name: &'static str,
    #[serde(rename = "_engineVersion")]
    pub engine_version: &'static str,
}

#[derive(Debug, Clone)]
pub struct ArrowCloudPayloadParts {
    pub song_name: String,
    pub artist: String,
    pub pack: String,
    pub music_length_seconds: f32,
    pub hash: String,
    pub timing_data: Vec<ArrowCloudTimingDatum>,
    pub difficulty: u32,
    pub stepartist: String,
    pub submit_stats: ArrowCloudSubmitStats,
    pub total_holds: u32,
    pub total_mines: u32,
    pub total_rolls: u32,
    pub nps_info: ArrowCloudNpsInfo,
    pub lifebar_info: Vec<ArrowCloudLifePoint>,
    pub modifiers: ArrowCloudModifiers,
    pub music_rate: f32,
    pub used_autoplay: bool,
    pub passed: bool,
}

pub struct ArrowCloudGameplayPayloadInput<'a> {
    pub song_name: String,
    pub artist: String,
    pub pack_group: &'a str,
    pub music_length_seconds: f32,
    pub chart_hash: String,
    pub difficulty: u32,
    pub stepartist: String,
    pub notes: &'a [Note],
    pub note_times: &'a [i64],
    pub col_offset: usize,
    pub cols_per_player: usize,
    pub fail_time_ns: Option<i64>,
    pub submit_stats: ArrowCloudSubmitStats,
    pub total_holds: u32,
    pub total_mines: u32,
    pub total_rolls: u32,
    pub max_nps: f64,
    pub measure_nps: &'a [f64],
    pub measure_seconds: &'a [f32],
    pub density_first_second: f32,
    pub density_last_second: f32,
    pub song_first_second: f32,
    pub life_history: &'a [(f32, f32)],
    pub profile: &'a Profile,
    pub music_rate: f32,
    pub used_autoplay: bool,
    pub is_failing: bool,
    pub has_fail_time: bool,
}

impl ArrowCloudPayload {
    pub const fn fill_metadata(&mut self) {
        self.body_version = ARROWCLOUD_BODY_VERSION;
        self.arrow_cloud_body_version = ARROWCLOUD_BODY_VERSION;
        self.engine_name = ARROWCLOUD_ENGINE_NAME;
        self.engine_version = deadsync_version::current_static();
    }
}

#[inline(always)]
#[must_use]
pub fn submit_music_rate(music_rate: f32) -> f64 {
    if music_rate.is_finite() && music_rate > 0.0 {
        f64::from(music_rate)
    } else {
        1.0
    }
}

#[must_use]
pub fn payload_from_parts(input: ArrowCloudPayloadParts) -> ArrowCloudPayload {
    let mut payload = ArrowCloudPayload {
        song_name: input.song_name,
        artist: input.artist,
        pack: input.pack.trim().to_string(),
        length: format_length(input.music_length_seconds),
        hash: input.hash,
        timing_data: input.timing_data,
        difficulty: input.difficulty,
        stepartist: input.stepartist,
        radar: ArrowCloudRadar {
            holds: [input.submit_stats.holds_held, input.total_holds],
            mines: [input.submit_stats.mines_avoided, input.total_mines],
            rolls: [input.submit_stats.rolls_held, input.total_rolls],
        },
        judgment_counts: judgment_counts_from_stats(
            input.submit_stats.judgment_counts,
            input.submit_stats.window_counts,
            input.submit_stats.holds_held,
            input.total_holds,
            input.submit_stats.mines_hit,
            input.total_mines,
            input.submit_stats.rolls_held,
            input.total_rolls,
        ),
        nps_info: input.nps_info,
        lifebar_info: input.lifebar_info,
        modifiers: input.modifiers,
        music_rate: submit_music_rate(input.music_rate),
        used_autoplay: input.used_autoplay,
        passed: input.passed,
        body_version: "",
        arrow_cloud_body_version: "",
        engine_name: "",
        engine_version: "",
    };
    payload.fill_metadata();
    payload
}

pub fn payload_from_gameplay_input(input: ArrowCloudGameplayPayloadInput<'_>) -> ArrowCloudPayload {
    let first_second = input.density_first_second.min(0.0);
    let last_second = input.density_last_second.max(first_second);
    let chart_start_second = input.song_first_second;
    let fail_time_s = input.fail_time_ns.map(song_time_ns_to_seconds);

    payload_from_parts(ArrowCloudPayloadParts {
        song_name: input.song_name,
        artist: input.artist,
        pack: input.pack_group.to_string(),
        music_length_seconds: input.music_length_seconds,
        hash: input.chart_hash,
        timing_data: timing_data_from_notes(
            input.notes,
            input.note_times,
            input.col_offset,
            input.cols_per_player,
            fail_time_s,
            input
                .submit_stats
                .judgment_counts
                .iter()
                .fold(0usize, |sum, &count| sum.saturating_add(count as usize)),
        ),
        difficulty: input.difficulty,
        stepartist: input.stepartist,
        submit_stats: input.submit_stats,
        total_holds: input.total_holds,
        total_mines: input.total_mines,
        total_rolls: input.total_rolls,
        nps_info: nps_info_from_measure_data(
            input.max_nps,
            input.measure_nps,
            input.measure_seconds,
            first_second,
            last_second,
        ),
        lifebar_info: lifebar_points(
            input.life_history,
            chart_start_second,
            first_second,
            last_second,
            input.music_rate,
            ARROWCLOUD_LIFEBAR_POINTS,
        ),
        modifiers: modifiers_from_profile(input.profile),
        music_rate: input.music_rate,
        used_autoplay: input.used_autoplay,
        passed: !gameplay_run_failed(input.is_failing, input.has_fail_time),
    })
}

#[inline(always)]
pub fn live_submit_stats_from_runtime<RuntimeProfile, OverlayActor, CapturedActor, StateDelta>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    player_idx: usize,
) -> ArrowCloudSubmitStats
where
    RuntimeProfile: GameplayProfileData,
{
    let player = &gs.players()[player_idx];
    ArrowCloudSubmitStats {
        judgment_counts: player.judgment_counts,
        window_counts: gs.live_window_counts(player_idx),
        holds_held: player.holds_held,
        mines_hit: player.mines_hit,
        mines_avoided: player.mines_avoided,
        rolls_held: player.rolls_held,
    }
}

pub fn submit_stats_from_runtime<RuntimeProfile, OverlayActor, CapturedActor, StateDelta>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    player_idx: usize,
    fail_time_ns: Option<i64>,
) -> ArrowCloudSubmitStats
where
    RuntimeProfile: GameplayProfileData,
{
    let (start, end) = gs.note_range_for_player(player_idx);
    arrowcloud_submit_stats_from_live_or_results(
        live_submit_stats_from_runtime(gs, player_idx),
        fail_time_ns,
        &gs.notes()[start..end],
        &gs.note_time_cache_ns()[start..end],
        &gs.hold_end_time_cache_ns()[start..end],
    )
}

pub fn payload_from_runtime<RuntimeProfile, OverlayActor, CapturedActor, StateDelta>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    player_idx: usize,
    pack_group: &str,
) -> Option<ArrowCloudPayload>
where
    RuntimeProfile: Deref<Target = profile_data::Profile> + GameplayProfileData,
{
    if player_idx >= gs.num_players() {
        return None;
    }
    let chart = gs.charts()[player_idx].as_ref();
    let profile = gs.profiles()[player_idx].deref();
    let player = &gs.players()[player_idx];
    let outcome = gs.individual_song_outcome(player_idx);
    let fail_time_ns = outcome
        .fail_time
        .map(deadsync_core::song_time::song_time_ns_from_seconds);
    let submit_stats = submit_stats_from_runtime(gs, player_idx, fail_time_ns);
    let song = gs.song();
    let totals = gs.stage_totals_for_player(player_idx);
    let (start, end) = gs.note_range_for_player(player_idx);
    let graph = gs.density_graph_view();
    Some(payload_from_gameplay_input(
        ArrowCloudGameplayPayloadInput {
            song_name: song.display_full_title(true),
            artist: song.artist.clone(),
            pack_group,
            music_length_seconds: song.music_length_seconds,
            chart_hash: chart.short_hash.clone(),
            difficulty: chart.meter,
            stepartist: chart.step_artist.clone(),
            notes: &gs.notes()[start..end],
            note_times: &gs.note_time_cache_ns()[start..end],
            col_offset: player_idx.saturating_mul(gs.cols_per_player()),
            cols_per_player: gs.cols_per_player(),
            fail_time_ns,
            submit_stats,
            total_holds: totals.holds_total,
            total_mines: totals.mines_total,
            total_rolls: totals.rolls_total,
            max_nps: chart.max_nps,
            measure_nps: chart.measure_nps_vec.as_slice(),
            measure_seconds: chart.measure_seconds_vec.as_slice(),
            density_first_second: graph.first_second,
            density_last_second: graph.last_second,
            song_first_second: song.precise_first_second(),
            life_history: player.life_history.as_slice(),
            profile,
            music_rate: gs.music_rate(),
            used_autoplay: gs.autoplay_used(),
            is_failing: outcome.is_failing,
            has_fail_time: outcome.fail_time.is_some(),
        },
    ))
}

pub fn gameplay_submit_player_from_runtime<
    RuntimeProfile,
    OverlayActor,
    CapturedActor,
    StateDelta,
>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    player_idx: usize,
    side: profile_data::PlayerSide,
    profile_id: Option<String>,
    lua_submit_allowed: impl Fn(&str) -> bool,
    pack_group: &str,
) -> ArrowCloudGameplaySubmitPlayer
where
    RuntimeProfile: Deref<Target = profile_data::Profile> + GameplayProfileData,
{
    let chart_hash = gs.charts()[player_idx].short_hash.clone();
    let outcome = gs.individual_song_outcome(player_idx);
    ArrowCloudGameplaySubmitPlayer {
        side,
        chart_hash: chart_hash.clone(),
        api_key: gs.profiles()[player_idx].arrowcloud_api_key.clone(),
        profile_id,
        itg_percent: (gs.stage_itg_score_percent(player_idx) * 100.0).clamp(0.0, 100.0),
        ex_percent: gs.stage_ex_score_percent(player_idx).clamp(0.0, 100.0),
        hard_ex_percent: gs.stage_hard_ex_score_percent(player_idx).clamp(0.0, 100.0),
        song_has_lua: gs.song().has_lua,
        lua_submit_allowed: gs.mods.song_lua_compile_succeeded
            || lua_submit_allowed(chart_hash.as_str()),
        song_completed_naturally: outcome.song_completed_naturally,
        is_failing: outcome.is_failing,
        life: outcome.life,
        has_fail_time: outcome.fail_time.is_some(),
        course_stage_life_submit_eligible: gs.course_stage_life_submit_eligible(player_idx),
        payload: payload_from_runtime(gs, player_idx, pack_group),
    }
}

pub fn submit_gameplay_from_runtime<RuntimeProfile, OverlayActor, CapturedActor, StateDelta, A, L>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    input: ArrowCloudGameplaySubmitInput,
    pack_group: &str,
    mut active_profile_id_for_side: A,
    lua_submit_allowed: L,
    cache_success: fn(&ArrowCloudSubmitJob),
    after_submit: fn(&ArrowCloudSubmitJob),
) -> bool
where
    RuntimeProfile: Deref<Target = profile_data::Profile> + GameplayProfileData,
    A: FnMut(profile_data::PlayerSide) -> Option<String>,
    L: Fn(&str) -> bool,
{
    let players = (0..gs.num_players().min(MAX_PLAYERS)).map(|player_idx| {
        let side =
            profile_data::app_runtime::gameplay_side_for_player(gs.num_players(), player_idx);
        gameplay_submit_player_from_runtime(
            gs,
            player_idx,
            side,
            active_profile_id_for_side(side),
            &lua_submit_allowed,
            pack_group,
        )
    });

    submit_gameplay_players(input, players, cache_success, after_submit)
}

fn cache_submit_success_from_app_runtime(job: &ArrowCloudSubmitJob) {
    if let Some(profile_id) = job.profile_id.as_deref() {
        deadsync_profile::app_runtime::write_ac_submit_scores_for_id(
            profile_id,
            job.payload.hash.as_str(),
            job.itg_percent,
            job.ex_percent,
            job.hard_ex_percent,
            job.is_fail,
            chrono::Utc::now(),
        );
    }
}

fn refresh_submit_leaderboards_from_app_runtime(job: &ArrowCloudSubmitJob) {
    let runtime = crate::player_leaderboards::PlayerLeaderboardRuntime::from_app_runtime();
    runtime.invalidate_for_side(job.payload.hash.as_str(), job.side);
    let _ = runtime.get_or_fetch_for_side(
        job.payload.hash.as_str(),
        job.side,
        crate::groovestats::GROOVESTATS_SUBMIT_MAX_ENTRIES,
    );
}

pub fn submit_gameplay_from_app_runtime<RuntimeProfile, OverlayActor, CapturedActor, StateDelta>(
    gs: &deadsync_gameplay::GameplayRuntimeState<
        RuntimeProfile,
        OverlayActor,
        CapturedActor,
        StateDelta,
    >,
    pack_group: &str,
) -> bool
where
    RuntimeProfile: Deref<Target = profile_data::Profile> + GameplayProfileData,
{
    let cfg = deadsync_config::runtime::get();
    submit_gameplay_from_runtime(
        gs,
        ArrowCloudGameplaySubmitInput {
            enabled: cfg.enable_arrowcloud,
            player_count: gs.num_players(),
            autoplay_used: gs.autoplay_used(),
            is_course_stage: gs.course_display_is_course_stage(),
            autosubmit_course_scores_individually: cfg.autosubmit_course_scores_individually,
            submit_fails_enabled: cfg.submit_arrowcloud_fails,
        },
        pack_group,
        deadsync_profile::runtime_active_local_profile_id_for_side,
        deadsync_score::lua_chart_submit_allowed,
        cache_submit_success_from_app_runtime,
        refresh_submit_leaderboards_from_app_runtime,
    )
}

pub fn retry_submit_from_app_runtime(
    chart_hash: &str,
    side: profile_data::PlayerSide,
    manual: bool,
) -> bool {
    retry_submit_if_enabled(
        deadsync_config::runtime::get().enable_arrowcloud,
        chart_hash,
        side,
        manual,
        cache_submit_success_from_app_runtime,
        refresh_submit_leaderboards_from_app_runtime,
    )
}

#[must_use]
pub fn retry_manual_submit_from_app_runtime(
    chart_hash: &str,
    side: profile_data::PlayerSide,
) -> bool {
    retry_submit_from_app_runtime(chart_hash, side, true)
}

pub(crate) fn tick_auto_submit_retries_from_app_frame(enabled: bool) -> bool {
    tick_auto_submit_retries_if_enabled(
        enabled,
        cache_submit_success_from_app_runtime,
        refresh_submit_leaderboards_from_app_runtime,
    )
}

#[derive(Deserialize)]
#[serde(untagged)]
enum U32OrString {
    U32(u32),
    F64(f64),
    String(String),
}

fn de_u32_from_string_or_number<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<U32OrString>::deserialize(deserializer)? {
        Some(U32OrString::U32(v)) => Ok(v),
        Some(U32OrString::F64(v)) => Ok(v as u32),
        Some(U32OrString::String(text)) => Ok(text.trim().parse::<u32>().unwrap_or(0)),
        None => Ok(0),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum F64OrString {
    F64(f64),
    String(String),
}

fn de_f64_from_string_or_number<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<F64OrString>::deserialize(deserializer)? {
        Some(F64OrString::F64(v)) => Ok(v),
        Some(F64OrString::String(text)) => Ok(text.trim().parse::<f64>().unwrap_or(0.0)),
        None => Ok(0.0),
    }
}

fn de_optional_f64_from_string_or_number<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<F64OrString>::deserialize(deserializer)? {
        Some(F64OrString::F64(v)) => Ok(Some(v)),
        Some(F64OrString::String(text)) => Ok(text.trim().parse::<f64>().ok()),
        None => Ok(None),
    }
}

#[derive(Deserialize, Debug)]
#[serde(untagged)]
enum StringOrNumber {
    String(String),
    I64(i64),
    U64(u64),
    F64(f64),
}

fn de_optional_i64_from_string_or_number<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<StringOrNumber>::deserialize(deserializer)? {
        Some(StringOrNumber::I64(v)) => Ok(Some(v)),
        Some(StringOrNumber::U64(v)) => Ok(i64::try_from(v).ok()),
        Some(StringOrNumber::F64(v)) => {
            if v.is_finite() && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
                Ok(Some(v as i64))
            } else {
                Ok(None)
            }
        }
        Some(StringOrNumber::String(text)) => Ok(text.trim().parse::<i64>().ok()),
        None => Ok(None),
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceLoginEvent {
    Started {
        short_code: String,
        verification_url: String,
    },
    StatusUpdate,
    Consumed {
        api_key: String,
    },
    Failed {
        reason: String,
    },
}

/// `POST /device-login/start`. Asks `ArrowCloud` to mint a fresh
/// device-login session and returns the short code plus poll token.
pub fn device_login_start(
    body: &DeviceLoginStartReq,
) -> Result<DeviceLoginStartResp, NetworkError> {
    network::post_json_with(
        &network::get_agent(),
        &format!("{DEVICE_LOGIN_BASE}/start"),
        body,
    )
}

/// `POST /device-login/poll`. Asks `ArrowCloud` for the current status of
/// a device-login session. When `status == "consumed"`, the response
/// carries the new API key.
pub fn device_login_poll(body: &DeviceLoginPollReq) -> Result<DeviceLoginPollResp, NetworkError> {
    network::post_json_with(
        &network::get_agent(),
        &format!("{DEVICE_LOGIN_BASE}/poll"),
        body,
    )
}

pub fn run_device_login_session<F>(cancel: Arc<AtomicBool>, dispatch: F)
where
    F: FnMut(DeviceLoginEvent) -> bool,
{
    run_device_login_session_with(
        cancel,
        device_login_start,
        device_login_poll,
        dispatch,
        sleep_device_login_with_cancel,
    );
}

fn run_device_login_session_with<S, P, F, W>(
    cancel: Arc<AtomicBool>,
    start_fn: S,
    poll_fn: P,
    mut dispatch: F,
    mut wait: W,
) where
    S: Fn(&DeviceLoginStartReq) -> Result<DeviceLoginStartResp, NetworkError>,
    P: Fn(&DeviceLoginPollReq) -> Result<DeviceLoginPollResp, NetworkError>,
    F: FnMut(DeviceLoginEvent) -> bool,
    W: FnMut(f32, &Arc<AtomicBool>) -> bool,
{
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    let req = DeviceLoginStartReq {
        machine_label: None,
        client_version: Some(format!("deadsync {}", deadsync_version::current())),
        theme_version: None,
    };
    let start = match start_fn(&req) {
        Ok(resp) => resp,
        Err(err) => {
            dispatch(DeviceLoginEvent::Failed {
                reason: format!("{err}"),
            });
            return;
        }
    };

    let mut interval_s = clamp_device_login_poll_interval(start.poll_interval_seconds);
    let poll_req = DeviceLoginPollReq {
        session_id: start.session_id,
        poll_token: start.poll_token,
    };

    if !dispatch(DeviceLoginEvent::Started {
        short_code: start.short_code,
        verification_url: start.verification_url,
    }) {
        return;
    }

    loop {
        if !wait(interval_s, &cancel) {
            return;
        }
        match poll_fn(&poll_req) {
            Ok(resp) => {
                interval_s = clamp_device_login_poll_interval(resp.poll_interval_seconds);
                match resp.status {
                    DeviceLoginStatus::Consumed => {
                        let api_key = resp.api_key.unwrap_or_default();
                        let event = if api_key.trim().is_empty() {
                            DeviceLoginEvent::Failed {
                                reason: "server returned empty api key".to_string(),
                            }
                        } else {
                            DeviceLoginEvent::Consumed { api_key }
                        };
                        dispatch(event);
                        return;
                    }
                    DeviceLoginStatus::Cancelled | DeviceLoginStatus::Expired => {
                        dispatch(DeviceLoginEvent::Failed {
                            reason: format!("{:?}", resp.status).to_lowercase(),
                        });
                        return;
                    }
                    DeviceLoginStatus::Pending | DeviceLoginStatus::Approved => {
                        if !dispatch(DeviceLoginEvent::StatusUpdate) {
                            return;
                        }
                    }
                }
            }
            Err(err) => {
                dispatch(DeviceLoginEvent::Failed {
                    reason: format!("{err}"),
                });
                return;
            }
        }
    }
}

fn clamp_device_login_poll_interval(seconds: Option<u64>) -> f32 {
    let raw = seconds
        .map(|seconds| seconds as f32)
        .unwrap_or(DEVICE_LOGIN_POLL_INTERVAL_DEFAULT_S);
    raw.clamp(
        DEVICE_LOGIN_POLL_INTERVAL_MIN_S,
        DEVICE_LOGIN_POLL_INTERVAL_MAX_S,
    )
}

fn sleep_device_login_with_cancel(seconds: f32, cancel: &Arc<AtomicBool>) -> bool {
    let total = std::time::Duration::from_millis((seconds * 1000.0).max(50.0) as u64);
    let mut elapsed = std::time::Duration::ZERO;
    let tick = std::time::Duration::from_millis(100);
    while elapsed < total {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let chunk = tick.min(total - elapsed);
        std::thread::sleep(chunk);
        elapsed += chunk;
    }
    !cancel.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_profile::{
        AccelEffectsMask, AppearanceEffectsMask, Perspective, ScrollOption, TurnOption,
        VisualEffectsMask,
    };
    use deadsync_rules::timing::ScatterFoot;
    use deadsync_rules::{judgment, scroll::ScrollSpeedSetting, timing::WindowCounts};
    use deadsync_score::{
        ArrowCloudPaneKind, ArrowCloudServerGrade, ArrowCloudSubmitUiStatus, ArrowCloudUserContext,
        RejectReason,
    };
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[test]
    fn leaderboards_url_uses_v1_chart_route() {
        assert_eq!(
            leaderboards_url("deadbeef").as_deref(),
            Some("https://api.arrowcloud.dance/v1/chart/deadbeef/leaderboards")
        );
    }

    #[test]
    fn leaderboards_url_rejects_empty_hash() {
        assert_eq!(leaderboards_url("   "), None);
    }

    #[test]
    fn legacy_leaderboards_url_uses_chart_route() {
        assert_eq!(
            legacy_leaderboards_url("deadbeef").as_deref(),
            Some("https://api.arrowcloud.dance/chart/deadbeef/leaderboards")
        );
    }

    #[test]
    fn user_url_uses_user_route() {
        assert_eq!(user_url(), "https://api.arrowcloud.dance/user");
    }

    #[test]
    fn modifiers_from_profile_reports_disabled_timing_windows() {
        let cases = [
            (profile_data::TimingWindowsOption::None, "None"),
            (profile_data::TimingWindowsOption::WayOffs, "Way Offs"),
            (
                profile_data::TimingWindowsOption::DecentsAndWayOffs,
                "Decents + Way Offs",
            ),
            (
                profile_data::TimingWindowsOption::FantasticsAndExcellents,
                "Fantastics + Excellents",
            ),
        ];
        for (timing_windows, expected) in cases {
            let mut profile = Profile::default();
            profile.timing_windows = timing_windows;

            let modifiers = modifiers_from_profile(&profile);
            assert_eq!(modifiers.disabled_windows, expected);
            let json = serde_json::to_value(&modifiers).unwrap();
            assert_eq!(json["disabledWindows"], expected);
        }
    }

    #[test]
    fn modifiers_from_profile_maps_arrowcloud_labels() {
        let mut profile = Profile::default();
        profile.visual_delay_ms = -12;
        profile.accel_effects_active_mask = AccelEffectsMask::BOOST | AccelEffectsMask::WAVE;
        profile.appearance_effects_active_mask =
            AppearanceEffectsMask::HIDDEN | AppearanceEffectsMask::RANDOM_VANISH;
        profile.visual_effects_active_mask = VisualEffectsMask::DRUNK | VisualEffectsMask::BUMPY;
        profile.mini_percent = 200;
        profile.turn_option = TurnOption::Random;
        profile.scroll_speed = ScrollSpeedSetting::XMod(2.345);
        profile.perspective = Perspective::Space;
        profile.scroll_option = ScrollOption::Alternate;

        let modifiers = modifiers_from_profile(&profile);
        assert_eq!(modifiers.visual_delay, -12);
        assert_eq!(modifiers.acceleration, ["Boost", "Wave"]);
        assert_eq!(modifiers.appearance, ["Hidden", "R.Vanish"]);
        assert_eq!(modifiers.effect, ["Drunk", "Bumpy"]);
        assert_eq!(modifiers.mini, 150);
        assert_eq!(modifiers.turn, "Shuffle");
        assert_eq!(modifiers.disabled_windows, "None");
        assert_eq!(modifiers.speed.value, 2.35);
        assert_eq!(modifiers.speed.speed_type, "X");
        assert_eq!(modifiers.perspective, "Space");
        assert_eq!(modifiers.noteskin, profile.noteskin.as_str());
        assert_eq!(modifiers.scroll.as_deref(), Some("Alternate"));
    }

    #[test]
    fn format_length_matches_arrowcloud_payload_shape() {
        assert_eq!(format_length(f32::NAN), "0:00");
        assert_eq!(format_length(-1.0), "0:00");
        assert_eq!(format_length(83.9), "1:23");
        assert_eq!(format_length(3_661.0), "1:01:01");
    }

    #[test]
    fn timing_data_from_scatter_keeps_misses_and_fail_cutoff() {
        let scatter = [
            ScatterPoint {
                time_sec: 1.0,
                offset_ms: Some(8.0),
                direction_code: 1,
                miss_because_held: false,
                row_index: 0,
                quantization_idx: 0,
                parity_foot: ScatterFoot::Unknown,
            },
            ScatterPoint {
                time_sec: 1.5,
                offset_ms: None,
                direction_code: 2,
                miss_because_held: false,
                row_index: 1,
                quantization_idx: 0,
                parity_foot: ScatterFoot::Unknown,
            },
            ScatterPoint {
                time_sec: 3.0,
                offset_ms: Some(1.0),
                direction_code: 3,
                miss_because_held: false,
                row_index: 2,
                quantization_idx: 0,
                parity_foot: ScatterFoot::Unknown,
            },
        ];

        let timing_data = timing_data_from_scatter(&scatter, Some(2.0));
        let value = serde_json::to_value(&timing_data).expect("serialize timing data");
        assert_eq!(value[0][0], 1.0);
        let first_offset = value[0][1].as_f64().expect("numeric timing offset");
        assert!((first_offset - 0.008).abs() < 1e-6);
        assert_eq!(value[1][0], 1.5);
        assert_eq!(value[1][1], "Miss");
        assert_eq!(timing_data.len(), 2);
    }

    #[test]
    fn lifebar_points_interpolate_life_history() {
        let life_history = [(0.0, 0.0), (10.0, 1.0)];
        let points = lifebar_points(&life_history, 0.0, 0.0, 10.0, 1.0, 5);

        assert_eq!(points.len(), 5);
        assert!((points[0].x - 0.0).abs() < 1e-6);
        assert!((points[0].y - 0.0).abs() < 1e-6);
        assert!((points[1].x - 2.0).abs() < 1e-6);
        assert!((points[1].y - 0.2).abs() < 1e-6);
        assert!((points[4].x - 8.0).abs() < 1e-6);
        assert!((points[4].y - 0.8).abs() < 1e-6);
    }

    #[test]
    fn lifebar_points_match_itg_steps_clock() {
        let life_history = [(-1.0, 0.5), (4.0, 1.0)];
        let points = lifebar_points(&life_history, 2.0, 0.0, 8.0, 0.5, 4);

        assert_eq!(points.len(), 4);
        assert!((points[0].x - 2.0).abs() < 1e-6);
        assert!((points[0].y - 0.5).abs() < 1e-6);
        assert!((points[1].x - 4.0).abs() < 1e-6);
        assert!((points[1].y - 0.75).abs() < 1e-6);
        assert!((points[2].x - 6.0).abs() < 1e-6);
        assert!((points[2].y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn nps_info_from_measure_data_skips_leading_zeroes() {
        let info =
            nps_info_from_measure_data(20.0, &[0.0, 10.0, 20.0], &[0.0, 5.0, 10.0], 0.0, 10.0);

        assert_eq!(info.peak_nps, 20.0);
        assert_eq!(info.points.len(), 2);
        assert_eq!(info.points[0].measure, 1);
        assert!((info.points[0].x - 0.5).abs() < 1e-6);
        assert!((info.points[0].y - 0.5).abs() < 1e-6);
        assert_eq!(info.points[0].nps, 10.0);
        assert_eq!(info.points[1].measure, 2);
        assert!((info.points[1].x - 1.0).abs() < 1e-6);
        assert!((info.points[1].y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn judgment_counts_from_stats_splits_fa_plus() {
        let mut counts = [0u32; judgment::JUDGE_GRADE_COUNT];
        counts[judgment::judge_grade_ix(judgment::JudgeGrade::Fantastic)] = 7;
        counts[judgment::judge_grade_ix(judgment::JudgeGrade::Excellent)] = 3;
        counts[judgment::judge_grade_ix(judgment::JudgeGrade::Miss)] = 2;

        let out = judgment_counts_from_stats(
            counts,
            WindowCounts {
                w0: 2,
                ..WindowCounts::default()
            },
            4,
            5,
            1,
            6,
            2,
            3,
        );

        assert_eq!(out.fantastic_plus, 2);
        assert_eq!(out.fantastic, 5);
        assert_eq!(out.excellent, 3);
        assert_eq!(out.miss, 2);
        assert_eq!(out.total_steps, 12);
        assert_eq!(out.holds_held, 4);
        assert_eq!(out.total_holds, 5);
        assert_eq!(out.mines_hit, 1);
        assert_eq!(out.total_mines, 6);
        assert_eq!(out.rolls_held, 2);
        assert_eq!(out.total_rolls, 3);
    }

    #[test]
    fn retrieve_request_serializes_leaderboard_ids() {
        let hashes = vec!["006fb5c4890e98a2".to_string()];
        let body = ArrowCloudRetrieveScoresRequest {
            chart_hashes: hashes.as_slice(),
            leaderboard_ids: &ArrowCloudLeaderboard::ALL_GLOBAL,
            user_id: Some("user-1"),
        };
        let raw = serde_json::to_string(&body).expect("serialize");
        assert_eq!(
            raw,
            r#"{"chartHashes":["006fb5c4890e98a2"],"leaderboardIds":[4,2,3],"userId":"user-1"}"#
        );
        let body = ArrowCloudRetrieveScoresRequest {
            user_id: None,
            ..body
        };
        assert_eq!(
            serde_json::to_string(&body).unwrap(),
            r#"{"chartHashes":["006fb5c4890e98a2"],"leaderboardIds":[4,2,3]}"#
        );
    }

    #[test]
    fn retrieve_score_cache_entries_validates_request_before_network() {
        let hashes = vec!["006fb5c4890e98a2".to_string()];
        let missing_key = retrieve_score_cache_entries(
            "   ",
            None,
            hashes.as_slice(),
            &ArrowCloudLeaderboard::ALL_GLOBAL,
        );
        assert!(matches!(missing_key, Err(OnlineRequestError::Request(_))));

        let empty_hashes =
            retrieve_score_cache_entries("key", None, &[], &ArrowCloudLeaderboard::ALL_GLOBAL)
                .expect("empty request");
        assert!(empty_hashes.is_empty());

        let too_many = vec!["deadbeef".to_string(); ARROWCLOUD_BULK_MAX_HASHES + 1];
        let overflow = retrieve_score_cache_entries(
            "key",
            None,
            too_many.as_slice(),
            &ArrowCloudLeaderboard::ALL_GLOBAL,
        );
        assert!(matches!(overflow, Err(OnlineRequestError::Request(_))));
    }

    #[test]
    fn run_bulk_score_import_pack_groups_handles_empty_queue_without_network() {
        let mut progress = Vec::new();
        let mut cached = Vec::new();
        let mut events = Vec::new();
        let mut on_progress = |entry| progress.push(entry);

        let summary = run_bulk_score_import_pack_groups(
            "key",
            Some("user"),
            Vec::new(),
            false,
            |scores| cached.push(scores.len()),
            &mut on_progress,
            || false,
            |event| events.push(event),
        );

        assert_eq!(summary.requested_charts, 0);
        assert_eq!(summary.imported_scores, 0);
        assert_eq!(summary.missing_scores, 0);
        assert_eq!(summary.failed_requests, 0);
        assert!(cached.is_empty());
        assert!(events.is_empty());
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].total_charts, 0);
    }

    #[test]
    fn leaderboards_response_deserializes_numeric_strings() {
        let raw = r#"{
            "leaderboards": [{
                "type": "HardEX",
                "page": "2",
                "totalPages": "4",
                "hasNext": true,
                "scores": [{
                    "rank": "7",
                    "score": "98.31",
                    "alias": "YOU",
                    "date": "2026-04-18T12:34:56.000Z",
                    "userId": "self",
                    "isSelf": true
                }]
            }]
        }"#;
        let decoded: ArrowCloudLeaderboardsApiResponse =
            serde_json::from_str(raw).expect("deserialize");
        let pane = &decoded.leaderboards[0];
        assert_eq!(pane.r#type, "HardEX");
        assert_eq!(pane.page, 2);
        assert_eq!(pane.total_pages, 4);
        assert!(pane.has_next);
        assert_eq!(pane.scores[0].rank, 7);
        assert_eq!(pane.scores[0].score, 98.31);
    }

    #[test]
    fn user_response_deserializes_rival_ids() {
        let raw = r#"{"user":{"id":"self","rivalUserIds":["rival"]}}"#;
        let decoded: ArrowCloudUserApiResponse = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(decoded.user.id, "self");
        assert_eq!(decoded.user.rival_user_ids, vec!["rival"]);
    }

    #[test]
    fn panes_from_response_keep_server_order_and_drop_unknown_boards() {
        let panes = panes_from_response(ArrowCloudLeaderboardsApiResponse {
            leaderboards: vec![
                ArrowCloudLeaderboardPane {
                    r#type: "EX".to_string(),
                    scores: Vec::new(),
                    page: 1,
                    has_next: false,
                    total_pages: 1,
                },
                ArrowCloudLeaderboardPane {
                    r#type: "event".to_string(),
                    scores: Vec::new(),
                    page: 1,
                    has_next: false,
                    total_pages: 1,
                },
                ArrowCloudLeaderboardPane {
                    r#type: "HardEX".to_string(),
                    scores: vec![ArrowCloudLeaderboardEntry {
                        rank: 7,
                        score: 98.31,
                        alias: "YOU".to_string(),
                        date: "2026-04-18T12:34:56.000Z".to_string(),
                        user_id: "self".to_string(),
                        is_rival: false,
                        is_self: false,
                    }],
                    page: 1,
                    has_next: true,
                    total_pages: 4,
                },
                ArrowCloudLeaderboardPane {
                    r#type: "ITG".to_string(),
                    scores: Vec::new(),
                    page: 1,
                    has_next: false,
                    total_pages: 1,
                },
                ArrowCloudLeaderboardPane {
                    r#type: "Golf".to_string(),
                    scores: Vec::new(),
                    page: 1,
                    has_next: false,
                    total_pages: 1,
                },
            ],
        });

        let kinds: Vec<_> = panes.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            vec![
                ArrowCloudPaneKind::Ex,
                ArrowCloudPaneKind::HardEx,
                ArrowCloudPaneKind::Itg,
                ArrowCloudPaneKind::Golf,
            ],
            "the server's preference order is kept, the event's golf board stays, unknown boards vanish"
        );
        let hard_ex = &panes[1].1;
        assert_eq!(hard_ex.r#type, "HardEX");
        assert!(hard_ex.has_next);
        assert_eq!(hard_ex.total_pages, 4);
        assert_eq!(hard_ex.scores[0].user_id, "self");
    }

    #[test]
    fn pane_from_pages_marks_each_board_kind() {
        for (kind, name, is_ex, is_hard_ex) in [
            (ArrowCloudPaneKind::Itg, "ArrowCloud", false, false),
            (ArrowCloudPaneKind::Ex, "ArrowCloud", true, false),
            (ArrowCloudPaneKind::HardEx, "ArrowCloud", false, true),
            (ArrowCloudPaneKind::Golf, "Golf (ArrowCloud)", false, false),
        ] {
            let pane = pane_from_pages(
                kind,
                ArrowCloudLeaderboardPane {
                    r#type: String::new(),
                    scores: Vec::new(),
                    page: 1,
                    has_next: false,
                    total_pages: 1,
                },
                Vec::new(),
                None,
            );
            assert_eq!(pane.name, name);
            assert_eq!(pane.arrowcloud_kind, Some(kind));
            assert_eq!(pane.is_ex, is_ex);
            assert_eq!(pane.is_hard_ex(), is_hard_ex);
            assert!(!pane.personalized);
        }
    }

    #[test]
    fn pane_from_pages_keeps_golf_strokes_and_server_flags() {
        let raw = r#"{"hash":"abc","leaderboards":[{"type":"Golf","scores":[
            {"rank":"1","score":"3.82","alias":"ACE","userId":"self","date":"2026-10-27T00:00:00.000Z","playId":12,"isSelf":true,"isRival":false},
            {"rank":"2","score":"4.10","alias":"RIVAL","userId":"rival","date":"2026-10-26T00:00:00.000Z","isSelf":false,"isRival":true}
        ],"page":1,"perPage":7,"hasNext":false,"total":2,"totalPages":1}]}"#;
        let decoded: ArrowCloudLeaderboardsApiResponse =
            serde_json::from_str(raw).expect("deserialize");
        let mut panes = panes_from_response(decoded);
        assert_eq!(panes.len(), 1);
        let (kind, page) = panes.remove(0);
        assert_eq!(kind, ArrowCloudPaneKind::Golf);
        let pane = pane_from_pages(kind, page, Vec::new(), None);
        assert_eq!(pane.name, "Golf (ArrowCloud)");
        assert!(pane.personalized, "the server already flagged the player's own row");
        assert_eq!(pane.entries[0].score, 3820.0, "strokes stay strokes, never a clamped percent");
        assert!(pane.entries[0].is_self);
        assert_eq!(pane.entries[1].score, 4100.0);
        assert!(pane.entries[1].is_rival);
    }

    #[test]
    fn pane_from_pages_marks_self_and_rival_from_user_ids() {
        let context = ArrowCloudUserContext {
            self_user_id: Some("self".to_string()),
            rival_user_ids: HashSet::from([String::from("rival")]),
        };
        let pane = pane_from_pages(
            ArrowCloudPaneKind::HardEx,
            ArrowCloudLeaderboardPane {
                r#type: "HardEX".to_string(),
                scores: vec![ArrowCloudLeaderboardEntry {
                    rank: 1,
                    score: 99.12,
                    alias: "AAA".to_string(),
                    date: String::new(),
                    user_id: "top".to_string(),
                    is_rival: false,
                    is_self: false,
                }],
                page: 1,
                has_next: true,
                total_pages: 4,
            },
            vec![ArrowCloudLeaderboardPane {
                r#type: "HardEX".to_string(),
                scores: vec![
                    ArrowCloudLeaderboardEntry {
                        rank: 81,
                        score: 88.99,
                        alias: "YOU".to_string(),
                        date: String::new(),
                        user_id: "self".to_string(),
                        is_rival: false,
                        is_self: false,
                    },
                    ArrowCloudLeaderboardEntry {
                        rank: 91,
                        score: 87.65,
                        alias: "RIVAL".to_string(),
                        date: String::new(),
                        user_id: "rival".to_string(),
                        is_rival: false,
                        is_self: false,
                    },
                ],
                page: 4,
                has_next: false,
                total_pages: 4,
            }],
            Some(&context),
        );

        assert_eq!(pane.arrowcloud_kind, Some(ArrowCloudPaneKind::HardEx));
        assert!(pane.personalized);
        assert_eq!(pane.entries.len(), 3);
        assert_eq!(pane.entries[1].rank, 81);
        assert!(pane.entries[1].is_self);
        assert_eq!(pane.entries[2].rank, 91);
        assert!(pane.entries[2].is_rival);
    }

    #[test]
    fn fetch_leaderboard_panes_skips_empty_inputs() {
        assert!(
            fetch_leaderboard_panes("", "key", 5)
                .expect("empty chart hash")
                .is_empty()
        );
        assert!(
            fetch_leaderboard_panes("deadbeef", "", 5)
                .expect("empty api key")
                .is_empty()
        );
    }

    #[test]
    fn pane_from_pages_trusts_server_self_and_rival_flags_without_user_context() {
        let page = ArrowCloudLeaderboardPane {
            r#type: "ITG".to_string(),
            scores: vec![
                ArrowCloudLeaderboardEntry {
                    rank: 1,
                    score: 99.5,
                    alias: "rival".to_string(),
                    date: String::new(),
                    user_id: "rival-id".to_string(),
                    is_rival: true,
                    is_self: false,
                },
                ArrowCloudLeaderboardEntry {
                    rank: 7,
                    score: 97.0,
                    alias: "me".to_string(),
                    date: String::new(),
                    user_id: "self-id".to_string(),
                    is_rival: false,
                    is_self: true,
                },
            ],
            page: 1,
            has_next: true,
            total_pages: 3,
        };

        let pane = pane_from_pages(ArrowCloudPaneKind::Itg, page, Vec::new(), None);

        assert!(pane.personalized);
        assert_eq!(pane.entries.len(), 2);
        assert!(pane.entries[0].is_rival && !pane.entries[0].is_self);
        assert!(pane.entries[1].is_self && !pane.entries[1].is_rival);
    }

    #[test]
    fn retrieve_response_decodes_full_shape() {
        let raw = r#"{
            "scores": {
                "006fb5c4890e98a2": {
                    "2": { "score": "99.12", "grade": "Tristar", "date": "2026-05-03T19:10:17.504Z" },
                    "3": { "score": "99.89", "grade": "Tristar", "date": "2026-05-03T19:10:17.504Z" }
                },
                "0092bb246527b2ec": {
                    "2": { "score": "97.44", "grade": "Twostar", "date": "2026-05-02T11:03:42.000Z" }
                }
            }
        }"#;
        let decoded: ArrowCloudRetrieveScoresResponse =
            serde_json::from_str(raw).expect("deserialize");
        assert_eq!(decoded.scores.len(), 2);
        assert!(decoded.scores["006fb5c4890e98a2"].contains_key("2"));
        assert!(decoded.scores["006fb5c4890e98a2"].contains_key("3"));
        assert_eq!(decoded.scores["0092bb246527b2ec"]["2"].score, Some(97.44));
    }

    #[test]
    fn retrieve_response_ignores_unknown_top_level_fields() {
        let raw = r#"{ "scores": {}, "extra": 42, "meta": { "x": 1 } }"#;
        let decoded: ArrowCloudRetrieveScoresResponse =
            serde_json::from_str(raw).expect("deserialize");
        assert!(decoded.scores.is_empty());
    }

    #[test]
    fn retrieve_response_treats_missing_score_field_as_none() {
        let raw = r#"{
            "scores": {
                "abc": { "3": { "grade": "n/a" } }
            }
        }"#;
        let decoded: ArrowCloudRetrieveScoresResponse =
            serde_json::from_str(raw).expect("deserialize");
        assert_eq!(decoded.scores["abc"]["3"].score, None);
    }

    fn retrieve_entry(score: f64, is_fail: bool) -> ArrowCloudRetrieveScoreEntry {
        ArrowCloudRetrieveScoreEntry {
            score: Some(score),
            grade: None,
            date: None,
            play_id: None,
            is_fail,
        }
    }

    fn retrieve_entry_full(
        score: f64,
        grade: Option<&str>,
        date: Option<&str>,
        play_id: Option<i64>,
        is_fail: bool,
    ) -> ArrowCloudRetrieveScoreEntry {
        ArrowCloudRetrieveScoreEntry {
            score: Some(score),
            grade: grade.map(str::to_string),
            date: date.map(str::to_string),
            play_id,
            is_fail,
        }
    }

    #[test]
    fn scores_from_retrieve_entry_map_assigns_global_leaderboards() {
        let mut map = HashMap::new();
        map.insert("4".to_string(), retrieve_entry(99.51, false));
        map.insert("2".to_string(), retrieve_entry(98.10, false));
        map.insert("3".to_string(), retrieve_entry(99.89, false));
        let scores = scores_from_retrieve_entry_map(&map);
        assert!(scores.itg.is_some());
        assert!(scores.ex.is_some());
        assert!(scores.hard_ex.is_some());
        assert!((scores.itg.unwrap().score_percent - 0.9989).abs() < 1e-6);
        assert!((scores.ex.unwrap().score_percent - 0.9810).abs() < 1e-6);
        assert!((scores.hard_ex.unwrap().score_percent - 0.9951).abs() < 1e-6);
    }

    #[test]
    fn scores_from_retrieve_entry_map_ignores_invalid_leaderboards() {
        let mut map = HashMap::new();
        map.insert("3".to_string(), retrieve_entry(99.0, false));
        map.insert("9".to_string(), retrieve_entry(95.0, false));
        map.insert("itg".to_string(), retrieve_entry(97.0, false));
        let scores = scores_from_retrieve_entry_map(&map);
        assert!(scores.itg.is_some());
        assert!(scores.ex.is_none());
        assert!(scores.hard_ex.is_none());
    }

    #[test]
    fn scores_from_retrieve_entry_map_drops_entries_without_score() {
        let mut map = HashMap::new();
        map.insert(
            "3".to_string(),
            ArrowCloudRetrieveScoreEntry {
                score: None,
                grade: None,
                date: None,
                play_id: None,
                is_fail: false,
            },
        );
        let scores = scores_from_retrieve_entry_map(&map);
        assert!(scores.itg.is_none(), "missing score must not cache as 0%");
    }

    #[test]
    fn score_from_retrieve_entry_preserves_native_metadata() {
        let score = score_from_retrieve_entry(&retrieve_entry_full(
            99.89,
            Some("Tristar"),
            Some("2026-05-03T19:10:17.504Z"),
            Some(12345),
            false,
        ))
        .expect("score");

        assert_eq!(score.server_grade, Some(ArrowCloudServerGrade::Tristar));
        assert_eq!(score.play_id, Some(12345));
        let played_at = score.played_at.expect("played_at parsed");
        assert_eq!(played_at.timestamp_millis(), 1_777_835_417_504);
    }

    #[test]
    fn score_from_retrieve_entry_drops_bad_metadata() {
        let unknown_grade = score_from_retrieve_entry(&retrieve_entry_full(
            98.0,
            Some("Mythic"),
            None,
            None,
            false,
        ))
        .expect("score");
        assert_eq!(unknown_grade.server_grade, None);

        let bad_date = score_from_retrieve_entry(&retrieve_entry_full(
            98.0,
            None,
            Some("not-a-date"),
            None,
            false,
        ))
        .expect("score");
        assert_eq!(bad_date.played_at, None);
    }

    #[test]
    fn score_cache_entries_from_retrieve_response_drops_empty_charts() {
        let response = ArrowCloudRetrieveScoresResponse {
            scores: HashMap::from([
                (
                    "has-score".to_string(),
                    HashMap::from([("3".to_string(), retrieve_entry(99.0, false))]),
                ),
                (
                    "empty".to_string(),
                    HashMap::from([(
                        "3".to_string(),
                        ArrowCloudRetrieveScoreEntry {
                            score: None,
                            grade: None,
                            date: None,
                            play_id: None,
                            is_fail: false,
                        },
                    )]),
                ),
            ]),
        };
        let entries = score_cache_entries_from_retrieve_response(response);
        assert!(entries.contains_key("has-score"));
        assert!(!entries.contains_key("empty"));
    }

    #[test]
    fn retrieved_perfect_ex_score_displays_as_a_quint() {
        let response: ArrowCloudRetrieveScoresResponse = serde_json::from_str(
            r#"{
                "scores": {
                    "quint": {
                        "3": {"score": "100.00", "grade": "Quad", "playId": 1},
                        "2": {"score": "100.00", "grade": "Quint", "playId": 2}
                    },
                    "quad": {
                        "3": {"score": "100.00", "grade": "Quad"},
                        "2": {"score": "99.99", "grade": "Quad"}
                    }
                }
            }"#,
        )
        .unwrap();
        let entries = score_cache_entries_from_retrieve_response(response);
        let quint = entries["quint"].to_cached_itg_score().unwrap();
        assert_eq!(quint.grade, deadsync_score::Grade::Quint);
        assert_eq!(quint.lamp_index, Some(0));
        let quad = entries["quad"].to_cached_itg_score().unwrap();
        assert_eq!(quad.grade, deadsync_score::Grade::Tier01);
        assert_eq!(quad.lamp_index, Some(1));
    }

    #[test]
    fn submit_payload_serializes_miss_and_counts() {
        let mut payload = ArrowCloudPayload {
            song_name: "Test Song".to_string(),
            artist: "Test Artist".to_string(),
            pack: "Test Pack".to_string(),
            length: "1:23".to_string(),
            hash: "deadbeefcafebabe".to_string(),
            timing_data: vec![(24.488_208_770_752, ArrowCloudTimingOffset::Miss("Miss"))],
            difficulty: 12,
            stepartist: "Tester".to_string(),
            radar: ArrowCloudRadar {
                holds: [1, 2],
                mines: [3, 4],
                rolls: [5, 6],
            },
            judgment_counts: ArrowCloudJudgmentCounts {
                fantastic_plus: 10,
                fantastic: 20,
                excellent: 30,
                great: 40,
                decent: 50,
                way_off: 60,
                miss: 3,
                total_steps: 213,
                holds_held: 1,
                total_holds: 2,
                mines_hit: 3,
                total_mines: 4,
                rolls_held: 5,
                total_rolls: 6,
            },
            nps_info: ArrowCloudNpsInfo {
                peak_nps: 0.0,
                points: Vec::new(),
            },
            lifebar_info: Vec::new(),
            modifiers: ArrowCloudModifiers {
                visual_delay: 0,
                acceleration: Vec::new(),
                appearance: Vec::new(),
                effect: Vec::new(),
                mini: 0,
                turn: "None",
                disabled_windows: "None",
                speed: ArrowCloudSpeed {
                    value: 600.0,
                    speed_type: "C",
                },
                perspective: "Overhead",
                noteskin: "cel".to_string(),
                scroll: None,
            },
            music_rate: 1.0,
            used_autoplay: false,
            passed: true,
            body_version: "",
            arrow_cloud_body_version: "",
            engine_name: "",
            engine_version: "",
        };
        payload.fill_metadata();

        let value = serde_json::to_value(&payload).expect("serialize");
        assert_eq!(value["timingData"][0][1], serde_json::json!("Miss"));
        assert_eq!(value["judgmentCounts"]["miss"], serde_json::json!(3));
        assert_eq!(value["judgmentCounts"]["wayOff"], serde_json::json!(60));
        assert_eq!(value["radar"]["Holds"], serde_json::json!([1, 2]));
        assert_eq!(value["modifiers"]["speed"]["type"], serde_json::json!("C"));
        assert_eq!(value["bodyVersion"], serde_json::json!("1.4"));
        assert_eq!(value["_arrowCloudBodyVersion"], serde_json::json!("1.4"));
        assert_eq!(value["_engineName"], serde_json::json!("DeadSync"));
        assert_eq!(
            value["_engineVersion"],
            serde_json::json!(deadsync_version::current_static())
        );
    }

    #[test]
    fn payload_from_parts_builds_submit_shape() {
        let payload = payload_from_parts(ArrowCloudPayloadParts {
            song_name: "Test Song".to_string(),
            artist: "Test Artist".to_string(),
            pack: " Test Pack ".to_string(),
            music_length_seconds: 83.5,
            hash: "deadbeefcafebabe".to_string(),
            timing_data: vec![(24.0, ArrowCloudTimingOffset::Miss("Miss"))],
            difficulty: 12,
            stepartist: "Tester".to_string(),
            submit_stats: ArrowCloudSubmitStats {
                judgment_counts: [10, 20, 30, 40, 50, 60],
                window_counts: WindowCounts {
                    w0: 4,
                    ..WindowCounts::default()
                },
                holds_held: 1,
                mines_hit: 2,
                mines_avoided: 3,
                rolls_held: 5,
            },
            total_holds: 2,
            total_mines: 4,
            total_rolls: 6,
            nps_info: ArrowCloudNpsInfo {
                peak_nps: 0.0,
                points: Vec::new(),
            },
            lifebar_info: Vec::new(),
            modifiers: ArrowCloudModifiers {
                visual_delay: 0,
                acceleration: Vec::new(),
                appearance: Vec::new(),
                effect: Vec::new(),
                mini: 0,
                turn: "None",
                disabled_windows: "None",
                speed: ArrowCloudSpeed {
                    value: 600.0,
                    speed_type: "C",
                },
                perspective: "Overhead",
                noteskin: "cel".to_string(),
                scroll: None,
            },
            music_rate: f32::NAN,
            used_autoplay: false,
            passed: true,
        });

        assert_eq!(payload.pack, "Test Pack");
        assert_eq!(payload.length, "1:23");
        assert_eq!(payload.music_rate, 1.0);
        assert_eq!(payload.radar.holds, [1, 2]);
        assert_eq!(payload.radar.mines, [3, 4]);
        assert_eq!(payload.radar.rolls, [5, 6]);
        assert_eq!(payload.judgment_counts.fantastic_plus, 4);
        assert_eq!(payload.judgment_counts.fantastic, 6);
        assert_eq!(payload.judgment_counts.mines_hit, 2);
        assert_eq!(payload.body_version, ARROWCLOUD_BODY_VERSION);
        assert_eq!(payload.engine_name, ARROWCLOUD_ENGINE_NAME);
    }

    #[test]
    fn payload_from_gameplay_input_builds_runtime_fields() {
        let notes: [deadsync_rules::note::Note; 0] = [];
        let note_times: [i64; 0] = [];
        let life_history = [(0.0, 0.5), (10.0, 1.0)];
        let profile = Profile::default();

        let payload = payload_from_gameplay_input(ArrowCloudGameplayPayloadInput {
            song_name: "Test Song".to_string(),
            artist: "Test Artist".to_string(),
            pack_group: " Test Pack ",
            music_length_seconds: 83.5,
            chart_hash: "deadbeefcafebabe".to_string(),
            difficulty: 12,
            stepartist: "Tester".to_string(),
            notes: &notes,
            note_times: &note_times,
            col_offset: 0,
            cols_per_player: 4,
            fail_time_ns: None,
            submit_stats: ArrowCloudSubmitStats {
                judgment_counts: [10, 20, 30, 40, 50, 60],
                window_counts: WindowCounts {
                    w0: 4,
                    ..WindowCounts::default()
                },
                holds_held: 1,
                mines_hit: 2,
                mines_avoided: 3,
                rolls_held: 5,
            },
            total_holds: 2,
            total_mines: 4,
            total_rolls: 6,
            max_nps: 20.0,
            measure_nps: &[0.0, 10.0, 20.0],
            measure_seconds: &[0.0, 5.0, 10.0],
            density_first_second: 0.0,
            density_last_second: 10.0,
            song_first_second: 2.0,
            life_history: &life_history,
            profile: &profile,
            music_rate: 1.0,
            used_autoplay: false,
            is_failing: true,
            has_fail_time: true,
        });

        assert_eq!(payload.pack, "Test Pack");
        assert_eq!(payload.hash, "deadbeefcafebabe");
        assert_eq!(payload.timing_data.len(), 0);
        assert_eq!(payload.nps_info.peak_nps, 20.0);
        assert_eq!(payload.nps_info.points.len(), 2);
        assert_eq!(payload.lifebar_info.len(), ARROWCLOUD_LIFEBAR_POINTS);
        assert_eq!(payload.lifebar_info[0].x, 2.0);
        assert_eq!(payload.lifebar_info[0].y, 0.5);
        assert!(!payload.passed);
        assert_eq!(payload.judgment_counts.fantastic_plus, 4);
    }

    #[test]
    fn submit_error_maps_transport_errors_to_status() {
        let (status, message) =
            submit_error_status_and_message(&ArrowCloudSubmitRequestError::Transport {
                message: "network error: timed out".to_string(),
                timed_out: true,
            });
        assert_eq!(status, ArrowCloudSubmitUiStatus::TimedOut);
        assert_eq!(message, "network error: timed out");

        let (status, _) =
            submit_error_status_and_message(&ArrowCloudSubmitRequestError::Transport {
                message: "network error: refused".to_string(),
                timed_out: false,
            });
        assert_eq!(status, ArrowCloudSubmitUiStatus::NetworkError);
    }

    #[test]
    fn submit_error_maps_protocol_errors_to_status() {
        let (status, _) =
            submit_error_status_and_message(&ArrowCloudSubmitRequestError::InvalidRequest {
                message: "missing ArrowCloud API key".to_string(),
            });
        assert_eq!(
            status,
            ArrowCloudSubmitUiStatus::Rejected {
                reason: RejectReason::Unauthorized,
            }
        );

        let (status, _) =
            submit_error_status_and_message(&ArrowCloudSubmitRequestError::InvalidRequest {
                message: "missing chart hash".to_string(),
            });
        assert_eq!(
            status,
            ArrowCloudSubmitUiStatus::Rejected {
                reason: RejectReason::InvalidScore,
            }
        );

        let (status, message) =
            submit_error_status_and_message(&ArrowCloudSubmitRequestError::Http {
                status: 403,
                body_snippet: "bad key".to_string(),
            });
        assert_eq!(
            status,
            ArrowCloudSubmitUiStatus::Rejected {
                reason: RejectReason::Unauthorized,
            }
        );
        assert_eq!(message, "HTTP 403: bad key");
    }

    #[test]
    fn classify_connection_error_detects_timeout() {
        assert_eq!(
            classify_connection_error("request timed out"),
            ConnectionError::TimedOut
        );
        assert_eq!(
            classify_connection_error("Timeout reading body"),
            ConnectionError::TimedOut
        );
    }

    #[test]
    fn classify_connection_error_detects_host_blocked() {
        assert_eq!(
            classify_connection_error("403 forbidden"),
            ConnectionError::HostBlocked
        );
        assert_eq!(
            classify_connection_error("connection blocked by firewall"),
            ConnectionError::HostBlocked
        );
    }

    #[test]
    fn classify_connection_error_falls_back_to_cannot_connect() {
        assert_eq!(
            classify_connection_error("connection refused"),
            ConnectionError::CannotConnect
        );
    }

    #[test]
    fn network_errors_map_to_connection_errors() {
        assert_eq!(
            connection_error_from_network_error(&NetworkError::Timeout),
            ConnectionError::TimedOut
        );
        assert_eq!(
            connection_error_from_network_error(&NetworkError::HttpStatus(403)),
            ConnectionError::HostBlocked
        );
        assert_eq!(
            connection_error_from_network_error(&NetworkError::HttpStatus(500)),
            ConnectionError::CannotConnect
        );
        assert_eq!(
            connection_error_from_network_error(&NetworkError::Request(
                "connection blocked by firewall".to_string()
            )),
            ConnectionError::HostBlocked
        );
    }

    #[test]
    fn network_errors_map_to_probe_errors() {
        let timeout = ConnectionProbeError::from(NetworkError::Timeout);
        assert_eq!(timeout.connection_error, ConnectionError::TimedOut);
        assert_eq!(timeout.to_string(), "request timed out");

        let blocked = ConnectionProbeError::from(NetworkError::HttpStatus(403));
        assert_eq!(blocked.connection_error, ConnectionError::HostBlocked);
        assert_eq!(blocked.to_string(), "http status 403");
    }

    #[test]
    fn probe_result_transition_selects_status_and_log_intent() {
        assert_eq!(
            connection_transition_from_probe_result(Ok(ConnectionStatus::Connected)),
            ConnectionProbeTransition {
                status: ConnectionStatus::Connected,
                log: Some(ConnectionProbeLog::Connected),
            }
        );

        assert_eq!(
            connection_transition_from_probe_result(Ok(ConnectionStatus::Pending)),
            ConnectionProbeTransition {
                status: ConnectionStatus::Pending,
                log: None,
            }
        );

        assert_eq!(
            connection_transition_from_probe_result(Ok(ConnectionStatus::Error(
                ConnectionError::Disabled
            ))),
            ConnectionProbeTransition {
                status: ConnectionStatus::Error(ConnectionError::Disabled),
                log: None,
            }
        );
    }

    #[test]
    fn probe_result_transition_maps_errors_to_log_intent() {
        assert_eq!(
            connection_transition_from_probe_result(Err(ConnectionProbeError {
                connection_error: ConnectionError::HostBlocked,
                message: "http status 403".to_string(),
            })),
            ConnectionProbeTransition {
                status: ConnectionStatus::Error(ConnectionError::HostBlocked),
                log: Some(ConnectionProbeLog::CannotConnect {
                    error: "http status 403".to_string()
                }),
            }
        );
    }

    #[test]
    fn submit_ui_tracks_multiple_hashes_per_side() {
        let side = profile_data::PlayerSide::P1;
        let first = "ac-course-status-first";
        let second = "ac-course-status-second";
        reset_submit_ui_status(side, first);
        reset_submit_ui_status(side, second);

        set_submit_ui_status(side, first, 11, ArrowCloudSubmitUiStatus::Submitting);
        set_submit_ui_status(side, second, 12, ArrowCloudSubmitUiStatus::Submitted);

        assert_eq!(
            submit_ui_status_for_side(first, side),
            Some(ArrowCloudSubmitUiStatus::Submitting)
        );
        assert_eq!(
            submit_ui_status_for_side(second, side),
            Some(ArrowCloudSubmitUiStatus::Submitted)
        );
        let snapshots =
            evaluation_submission_snapshots(&[Some((side, first)), Some((side, second)), None]);
        assert_eq!(
            snapshots[0].status,
            Some(ArrowCloudSubmitUiStatus::Submitting)
        );
        assert_eq!(
            snapshots[1].status,
            Some(ArrowCloudSubmitUiStatus::Submitted)
        );
        assert_eq!(snapshots[2].next_retry_secs, None);
        assert!(!snapshots[2].next_retry_is_auto);
        assert!(update_submit_ui_status_if_token(
            side,
            first,
            11,
            ArrowCloudSubmitUiStatus::TimedOut,
        ));
        assert!(!update_submit_ui_status_if_token(
            side,
            first,
            12,
            ArrowCloudSubmitUiStatus::Submitted,
        ));
        assert_eq!(
            submit_ui_status_for_side(first, side),
            Some(ArrowCloudSubmitUiStatus::TimedOut)
        );
        assert_eq!(
            submit_ui_status_for_side(second, side),
            Some(ArrowCloudSubmitUiStatus::Submitted)
        );

        reset_submit_ui_status(side, first);
        reset_submit_ui_status(side, second);
    }

    #[test]
    fn submit_gameplay_players_resets_state_before_disabled_skip() {
        fn ignore_success(_: &ArrowCloudSubmitJob) {}
        fn ignore_after(_: &ArrowCloudSubmitJob) {}

        let side = profile_data::PlayerSide::P1;
        let hash = "ac-gameplay-disabled";
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
        set_submit_ui_status(side, hash, 77, ArrowCloudSubmitUiStatus::Submitted);
        store_submit_retry(sample_submit_draft(hash, side).retry_entry());

        let fired = submit_gameplay_players(
            ArrowCloudGameplaySubmitInput {
                enabled: false,
                player_count: 1,
                autoplay_used: false,
                is_course_stage: false,
                autosubmit_course_scores_individually: false,
                submit_fails_enabled: true,
            },
            vec![ArrowCloudGameplaySubmitPlayer {
                side,
                chart_hash: hash.to_string(),
                api_key: "test-api-key".to_string(),
                profile_id: None,
                itg_percent: 99.0,
                ex_percent: 98.0,
                hard_ex_percent: 97.0,
                song_has_lua: false,
                lua_submit_allowed: true,
                song_completed_naturally: true,
                is_failing: false,
                life: 1.0,
                has_fail_time: false,
                course_stage_life_submit_eligible: true,
                payload: Some(sample_payload(hash)),
            }],
            ignore_success,
            ignore_after,
        );

        assert!(!fired);
        assert_eq!(submit_ui_status_for_side(hash, side), None);
        assert!(take_ready_submit_retry(hash, side, true).is_none());
    }

    #[test]
    fn submit_retry_tracks_multiple_hashes_per_side() {
        let side = profile_data::PlayerSide::P1;
        let first = "ac-course-retry-first";
        let second = "ac-course-retry-second";
        reset_submit_ui_status(side, first);
        reset_submit_ui_status(side, second);
        reset_submit_retry(side, first);
        reset_submit_retry(side, second);

        store_submit_retry(sample_submit_draft(first, side).retry_entry());
        store_submit_retry(sample_submit_draft(second, side).retry_entry());
        set_submit_ui_status(side, first, 21, ArrowCloudSubmitUiStatus::TimedOut);
        set_submit_ui_status(side, second, 22, ArrowCloudSubmitUiStatus::NetworkError);

        record_submit_failure(side, first, ArrowCloudSubmitUiStatus::TimedOut);
        record_submit_failure(side, second, ArrowCloudSubmitUiStatus::NetworkError);

        assert!(next_retry_remaining_secs(first, side).is_some());
        assert!(next_retry_is_auto(first, side));
        assert!(next_retry_remaining_secs(second, side).is_some());
        assert!(!next_retry_is_auto(second, side));

        reset_submit_retry(side, first);
        assert_eq!(next_retry_remaining_secs(first, side), None);
        assert!(next_retry_remaining_secs(second, side).is_some());

        reset_submit_ui_status(side, first);
        reset_submit_ui_status(side, second);
        reset_submit_retry(side, first);
        reset_submit_retry(side, second);
    }

    #[test]
    fn begin_ready_submit_retry_job_arms_ui_and_consumes_retry() {
        let side = profile_data::PlayerSide::P1;
        let hash = "ac-begin-ready-retry";
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);

        store_submit_retry(sample_submit_draft(hash, side).retry_entry());
        set_submit_ui_status(side, hash, 31, ArrowCloudSubmitUiStatus::TimedOut);

        let job = begin_ready_submit_retry_job(hash, side, true).expect("ready retry job");
        assert_eq!(job.payload.hash, hash);
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::Submitting)
        );
        assert!(begin_ready_submit_retry_job(hash, side, true).is_none());

        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
    }

    #[test]
    fn begin_submit_jobs_from_drafts_stores_retry_and_sets_ui() {
        let side = profile_data::PlayerSide::P1;
        let hash = "ac-begin-submit-draft";
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);

        let jobs = begin_submit_jobs_from_drafts(vec![sample_submit_draft(hash, side)]);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].payload.hash, hash);
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::Submitting)
        );

        assert!(complete_submit_job_failure(
            &jobs[0],
            ArrowCloudSubmitUiStatus::TimedOut
        ));
        assert!(next_retry_remaining_secs(hash, side).is_some());

        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
    }

    #[test]
    fn complete_submit_job_success_updates_ui_and_resets_retry() {
        let side = profile_data::PlayerSide::P1;
        let hash = "ac-complete-success";
        let job = sample_submit_draft(hash, side).submit_job(41);
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);

        store_submit_retry(sample_submit_draft(hash, side).retry_entry());
        set_submit_ui_status(side, hash, 9, ArrowCloudSubmitUiStatus::TimedOut);
        record_submit_failure(side, hash, ArrowCloudSubmitUiStatus::TimedOut);
        assert!(next_retry_remaining_secs(hash, side).is_some());
        set_submit_ui_status(side, hash, job.token, ArrowCloudSubmitUiStatus::Submitting);

        assert!(complete_submit_job_success(&job));
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::Submitted)
        );
        assert_eq!(next_retry_remaining_secs(hash, side), None);

        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
    }

    #[test]
    fn complete_submit_job_failure_records_retry() {
        let side = profile_data::PlayerSide::P1;
        let hash = "ac-complete-failure";
        let job = sample_submit_draft(hash, side).submit_job(42);
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);

        store_submit_retry(sample_submit_draft(hash, side).retry_entry());
        set_submit_ui_status(side, hash, job.token, ArrowCloudSubmitUiStatus::Submitting);

        assert!(complete_submit_job_failure(
            &job,
            ArrowCloudSubmitUiStatus::TimedOut
        ));
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::TimedOut)
        );
        assert!(next_retry_remaining_secs(hash, side).is_some());

        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
    }

    #[test]
    fn run_submit_jobs_with_publishes_only_current_success_and_runs_after_hook() {
        let side = profile_data::PlayerSide::P1;
        let stale_side = profile_data::PlayerSide::P2;
        let hash = "ac-run-submit-success";
        let job = sample_submit_draft(hash, side).submit_job(51);
        let stale_job = sample_submit_draft(hash, stale_side).submit_job(50);
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
        set_submit_ui_status(side, hash, job.token, ArrowCloudSubmitUiStatus::Submitting);
        set_submit_ui_status(stale_side, hash, 52, ArrowCloudSubmitUiStatus::Submitting);

        let mut cached = 0;
        let mut after = 0;
        let summary = run_submit_jobs_with(
            vec![job, stale_job],
            |_| {
                Ok(ArrowCloudSubmitRequestSuccess {
                    status: 200,
                    body_snippet: String::new(),
                    result_dialog_urls: Box::new([Box::from("https://cdn.example/result.png")]),
                })
            },
            |_| cached += 1,
            |_| after += 1,
        );

        assert_eq!(
            summary,
            ArrowCloudSubmitRunSummary {
                succeeded: 2,
                failed: 0
            }
        );
        assert_eq!(cached, 1);
        assert_eq!(after, 2);
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::Submitted)
        );
        assert_eq!(
            submit_ui_status_for_side(hash, stale_side),
            Some(ArrowCloudSubmitUiStatus::Submitting)
        );
        let requests = take_result_dialog_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].side, side);
        assert_eq!(requests[0].chart_hash.as_ref(), hash);
        assert_eq!(requests[0].token, 51);
        assert_eq!(requests[0].urls[0].as_ref(), "https://cdn.example/result.png");

        reset_submit_ui_status(side, hash);
        reset_submit_ui_status(stale_side, hash);
        reset_submit_retry(side, hash);
    }

    #[test]
    fn run_submit_jobs_with_records_failure_and_runs_after_hook() {
        let side = profile_data::PlayerSide::P1;
        let hash = "ac-run-submit-failure";
        let job = sample_submit_draft(hash, side).submit_job(52);
        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
        store_submit_retry(sample_submit_draft(hash, side).retry_entry());
        set_submit_ui_status(side, hash, job.token, ArrowCloudSubmitUiStatus::Submitting);

        let mut cached = 0;
        let mut after = 0;
        let summary = run_submit_jobs_with(
            vec![job],
            |_| {
                Err(ArrowCloudSubmitError {
                    status: ArrowCloudSubmitUiStatus::TimedOut,
                    message: "timed out".to_string(),
                })
            },
            |_| cached += 1,
            |_| after += 1,
        );

        assert_eq!(
            summary,
            ArrowCloudSubmitRunSummary {
                succeeded: 0,
                failed: 1
            }
        );
        assert_eq!(cached, 0);
        assert_eq!(after, 1);
        assert_eq!(
            submit_ui_status_for_side(hash, side),
            Some(ArrowCloudSubmitUiStatus::TimedOut)
        );
        assert!(next_retry_remaining_secs(hash, side).is_some());

        reset_submit_ui_status(side, hash);
        reset_submit_retry(side, hash);
    }

    fn make_start_ok() -> DeviceLoginStartResp {
        DeviceLoginStartResp {
            session_id: "sess-1".into(),
            short_code: "ABCD2345".into(),
            poll_token: "tok-1".into(),
            poll_interval_seconds: Some(0),
            verification_url: "https://arrowcloud.dance/device-login/sess-1".into(),
        }
    }

    fn run_test_device_login<S, P>(start_fn: S, poll_fn: P) -> Vec<DeviceLoginEvent>
    where
        S: Fn(&DeviceLoginStartReq) -> Result<DeviceLoginStartResp, NetworkError>,
        P: Fn(&DeviceLoginPollReq) -> Result<DeviceLoginPollResp, NetworkError>,
    {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut events = Vec::new();
        run_device_login_session_with(
            cancel,
            start_fn,
            poll_fn,
            |event| {
                events.push(event);
                true
            },
            |_, _| true,
        );
        events
    }

    fn sample_payload(hash: &str) -> ArrowCloudPayload {
        let mut payload = ArrowCloudPayload {
            song_name: "Test Song".to_string(),
            artist: "Test Artist".to_string(),
            pack: "Test Pack".to_string(),
            length: "1:23".to_string(),
            hash: hash.to_string(),
            timing_data: vec![(24.488_208_770_752, ArrowCloudTimingOffset::Miss("Miss"))],
            difficulty: 12,
            stepartist: "Tester".to_string(),
            radar: ArrowCloudRadar {
                holds: [1, 2],
                mines: [3, 4],
                rolls: [5, 6],
            },
            judgment_counts: ArrowCloudJudgmentCounts {
                fantastic_plus: 10,
                fantastic: 20,
                excellent: 30,
                great: 40,
                decent: 50,
                way_off: 60,
                miss: 3,
                total_steps: 213,
                holds_held: 1,
                total_holds: 2,
                mines_hit: 3,
                total_mines: 4,
                rolls_held: 5,
                total_rolls: 6,
            },
            nps_info: ArrowCloudNpsInfo {
                peak_nps: 0.0,
                points: Vec::new(),
            },
            lifebar_info: Vec::new(),
            modifiers: ArrowCloudModifiers {
                visual_delay: 0,
                acceleration: Vec::new(),
                appearance: Vec::new(),
                effect: Vec::new(),
                mini: 0,
                turn: "None",
                disabled_windows: "None",
                speed: ArrowCloudSpeed {
                    value: 600.0,
                    speed_type: "C",
                },
                perspective: "Overhead",
                noteskin: "cel".to_string(),
                scroll: None,
            },
            music_rate: 1.0,
            used_autoplay: false,
            passed: true,
            body_version: "",
            arrow_cloud_body_version: "",
            engine_name: "",
            engine_version: "",
        };
        payload.fill_metadata();
        payload
    }

    fn sample_submit_draft(hash: &str, side: profile_data::PlayerSide) -> ArrowCloudSubmitDraft {
        ArrowCloudSubmitDraft::new(
            side,
            "test-api-key".to_string(),
            sample_payload(hash),
            None,
            99.0,
            98.0,
            97.0,
            false,
        )
    }

    #[test]
    fn clamp_device_login_poll_interval_uses_default_when_missing() {
        assert!(
            (clamp_device_login_poll_interval(None) - DEVICE_LOGIN_POLL_INTERVAL_DEFAULT_S).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn clamp_device_login_poll_interval_clamps_to_min() {
        assert!(
            (clamp_device_login_poll_interval(Some(0)) - DEVICE_LOGIN_POLL_INTERVAL_MIN_S).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn clamp_device_login_poll_interval_clamps_to_max() {
        assert!(
            (clamp_device_login_poll_interval(Some(9999)) - DEVICE_LOGIN_POLL_INTERVAL_MAX_S).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn device_login_worker_emits_started_then_consumed() {
        let polls = Arc::new(Mutex::new(0u32));
        let polls_clone = Arc::clone(&polls);
        let start = make_start_ok();
        let start_fn =
            move |_req: &DeviceLoginStartReq| -> Result<_, NetworkError> { Ok(start.clone()) };
        let poll_fn = move |_req: &DeviceLoginPollReq| -> Result<_, NetworkError> {
            let mut n = polls_clone.lock().unwrap();
            *n += 1;
            if *n == 1 {
                Ok(DeviceLoginPollResp {
                    status: DeviceLoginStatus::Pending,
                    poll_interval_seconds: Some(0),
                    api_key: None,
                })
            } else {
                Ok(DeviceLoginPollResp {
                    status: DeviceLoginStatus::Consumed,
                    poll_interval_seconds: None,
                    api_key: Some("AC-KEY-7".into()),
                })
            }
        };

        let events = run_test_device_login(start_fn, poll_fn);

        assert!(matches!(
            events.first(),
            Some(DeviceLoginEvent::Started { .. })
        ));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, DeviceLoginEvent::StatusUpdate))
        );
        assert!(matches!(
            events.last(),
            Some(DeviceLoginEvent::Consumed { api_key }) if api_key == "AC-KEY-7"
        ));
        assert_eq!(*polls.lock().unwrap(), 2);
    }

    #[test]
    fn device_login_worker_reports_failure_on_expired() {
        let start = make_start_ok();
        let start_fn =
            move |_req: &DeviceLoginStartReq| -> Result<_, NetworkError> { Ok(start.clone()) };
        let poll_fn = move |_req: &DeviceLoginPollReq| -> Result<_, NetworkError> {
            Ok(DeviceLoginPollResp {
                status: DeviceLoginStatus::Expired,
                poll_interval_seconds: None,
                api_key: None,
            })
        };

        let events = run_test_device_login(start_fn, poll_fn);

        assert!(matches!(
            events.last(),
            Some(DeviceLoginEvent::Failed { reason }) if reason == "expired"
        ));
    }

    #[test]
    fn device_login_worker_reports_failure_when_start_errors() {
        let start_fn = |_req: &DeviceLoginStartReq| -> Result<_, NetworkError> {
            Err(NetworkError::Request("boom".into()))
        };
        let poll_fn = |_req: &DeviceLoginPollReq| -> Result<_, NetworkError> {
            unreachable!("poll should not be called when start fails")
        };

        let events = run_test_device_login(start_fn, poll_fn);

        assert!(matches!(
            events.first(),
            Some(DeviceLoginEvent::Failed { .. })
        ));
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn device_login_worker_consumed_with_empty_key_is_failure() {
        let start = make_start_ok();
        let start_fn =
            move |_req: &DeviceLoginStartReq| -> Result<_, NetworkError> { Ok(start.clone()) };
        let poll_fn = move |_req: &DeviceLoginPollReq| -> Result<_, NetworkError> {
            Ok(DeviceLoginPollResp {
                status: DeviceLoginStatus::Consumed,
                poll_interval_seconds: None,
                api_key: Some("   ".into()),
            })
        };

        let events = run_test_device_login(start_fn, poll_fn);

        assert!(matches!(
            events.last(),
            Some(DeviceLoginEvent::Failed { .. })
        ));
    }

    #[test]
    fn sleep_device_login_with_cancel_returns_false_when_cancelled_mid_wait() {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_thread = Arc::clone(&cancel);
        let handle =
            std::thread::spawn(move || sleep_device_login_with_cancel(5.0, &cancel_for_thread));
        std::thread::sleep(std::time::Duration::from_millis(150));
        cancel.store(true, Ordering::Relaxed);
        assert!(!handle.join().unwrap());
    }

    #[test]
    fn start_resp_deserializes_camel_case() {
        let json = r#"{
            "sessionId": "11111111-2222-3333-4444-555555555555",
            "shortCode": "ABCD2345",
            "pollToken": "tok-xyz",
            "pollIntervalSeconds": 3,
            "verificationUrl": "https://arrowcloud.dance/device-login/11111111-2222-3333-4444-555555555555",
            "expiresAt": "2030-01-01T00:00:00.000Z"
        }"#;
        let resp: DeviceLoginStartResp = serde_json::from_str(json).expect("deserialize");
        assert_eq!(resp.short_code, "ABCD2345");
        assert_eq!(resp.poll_token, "tok-xyz");
        assert_eq!(resp.poll_interval_seconds, Some(3));
        assert!(
            resp.verification_url
                .starts_with("https://arrowcloud.dance/device-login/")
        );
    }

    #[test]
    fn poll_resp_pending_omits_api_key() {
        let json = r#"{"status":"pending","pollIntervalSeconds":3}"#;
        let resp: DeviceLoginPollResp = serde_json::from_str(json).expect("deserialize");
        assert_eq!(resp.status, DeviceLoginStatus::Pending);
        assert_eq!(resp.poll_interval_seconds, Some(3));
        assert!(resp.api_key.is_none());
    }

    #[test]
    fn poll_resp_consumed_carries_api_key() {
        let json = r#"{"status":"consumed","apiKey":"AC-KEY-123"}"#;
        let resp: DeviceLoginPollResp = serde_json::from_str(json).expect("deserialize");
        assert_eq!(resp.status, DeviceLoginStatus::Consumed);
        assert_eq!(resp.api_key.as_deref(), Some("AC-KEY-123"));
    }

    #[test]
    fn poll_resp_terminal_states_parse() {
        for (raw, expected) in [
            (r#"{"status":"approved"}"#, DeviceLoginStatus::Approved),
            (r#"{"status":"cancelled"}"#, DeviceLoginStatus::Cancelled),
            (r#"{"status":"expired"}"#, DeviceLoginStatus::Expired),
        ] {
            let resp: DeviceLoginPollResp = serde_json::from_str(raw).expect("deserialize");
            assert_eq!(resp.status, expected);
        }
    }

    #[test]
    fn start_req_skips_none_optional_fields() {
        let body = DeviceLoginStartReq::default();
        let s = serde_json::to_string(&body).unwrap();
        assert_eq!(s, "{}");
    }

    #[test]
    fn start_req_serializes_camel_case_when_present() {
        let body = DeviceLoginStartReq {
            machine_label: Some("cab-1".into()),
            client_version: Some("deadsync 0.1".into()),
            theme_version: None,
        };
        let s = serde_json::to_string(&body).unwrap();
        assert!(s.contains("\"machineLabel\":\"cab-1\""));
        assert!(s.contains("\"clientVersion\":\"deadsync 0.1\""));
        assert!(!s.contains("themeVersion"));
    }

    #[test]
    fn result_dialog_urls_parse_protocol_name_filter_and_bound_results() {
        let body = r#"{
            "resultImages": [
                "https://cdn.example/one.png",
                "http://cdn.example/not-secure.png",
                "https://cdn.example/two.png",
                "https://cdn.example/three.png",
                "https://cdn.example/four.png",
                "https://cdn.example/five.png"
            ]
        }"#;

        let urls = result_dialog_urls_from_body(body);

        assert_eq!(urls.len(), ARROWCLOUD_RESULT_DIALOG_MAX_IMAGES);
        assert_eq!(urls[0].as_ref(), "https://cdn.example/one.png");
        assert_eq!(urls[1].as_ref(), "https://cdn.example/two.png");
        assert_eq!(urls[3].as_ref(), "https://cdn.example/four.png");
    }

    #[test]
    fn result_dialog_urls_ignore_empty_malformed_and_oversized_values() {
        assert!(result_dialog_urls_from_body("").is_empty());
        assert!(result_dialog_urls_from_body("not json").is_empty());
        let oversized = format!(
            r#"{{"resultImages":["https://cdn.example/{}"]}}"#,
            "a".repeat(ARROWCLOUD_RESULT_DIALOG_MAX_URL_BYTES)
        );
        assert!(result_dialog_urls_from_body(&oversized).is_empty());
    }
}

#[cfg(test)]
#[path = "user_context_perf.rs"]
mod user_context_perf;
