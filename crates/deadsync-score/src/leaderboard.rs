use chrono::{Local, TimeZone};
use deadsync_core::input::InputSource;
use deadsync_core::song_time::{SongTimeNs, song_time_ns_invalid};
use deadlib_collection::SmallVec;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::{LocalReplayEdge, ScoreImportEndpoint};

pub const PLAYER_LEADERBOARD_ERROR_RETRY_INTERVAL: Duration = Duration::from_secs(10);

pub struct CabinetSongRecord {
    pub title: Arc<str>,
    pub chart_type: Arc<str>,
    pub difficulty: Arc<str>,
    pub initials: String,
    pub percent: f64,
    pub leaderboard: Vec<LeaderboardEntry>,
}

pub struct CabinetCourseRecord {
    pub title: Arc<str>,
    /// Cabinet initials and percentage on the 0–100 scale.
    pub best: Option<(String, f64)>,
}

#[derive(Default)]
pub struct CabinetRecords {
    pub songs: Vec<CabinetSongRecord>,
    pub marathon: Vec<CabinetCourseRecord>,
    pub survival: Vec<CabinetCourseRecord>,
}

#[derive(Debug, Clone)]
pub struct LeaderboardEntry {
    pub rank: u32,
    pub name: String,
    pub machine_tag: Option<String>,
    /// Hundredths of a percent, or raw strokes for a Golf pane.
    pub score: f64,
    pub date: String,
    pub is_rival: bool,
    pub is_self: bool,
    pub is_fail: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ReplayEdge {
    pub event_music_time_ns: SongTimeNs,
    pub lane_index: u8,
    pub pressed: bool,
    pub source: InputSource,
}

#[derive(Debug, Clone)]
pub struct MachineReplayEntry {
    pub rank: u32,
    pub name: String,
    pub score: f64,
    pub date: String,
    pub is_fail: bool,
    pub replay_beat0_time_ns: SongTimeNs,
    pub replay: Vec<ReplayEdge>,
}

/// The recorded score and input needed to request replay playback.
#[derive(Clone, Debug)]
pub struct StageReplayRequest {
    pub replay: Vec<ReplayEdge>,
    pub name: String,
    pub score: f64,
    pub replay_beat0_time_ns: SongTimeNs,
}

impl From<MachineReplayEntry> for StageReplayRequest {
    fn from(entry: MachineReplayEntry) -> Self {
        Self {
            replay: entry.replay,
            name: entry.name,
            score: entry.score,
            replay_beat0_time_ns: entry.replay_beat0_time_ns,
        }
    }
}

#[derive(Debug)]
pub struct MachineLeaderboardPlay {
    pub name: String,
    pub machine_tag: Option<String>,
    pub score_percent: f64,
    pub played_at_ms: i64,
    pub is_fail: bool,
}

#[derive(Debug)]
pub struct MachineReplayPlay {
    pub initials: String,
    pub score_percent: f64,
    pub played_at_ms: i64,
    pub is_fail: bool,
    pub replay_beat0_time_ns: SongTimeNs,
    pub replay: Vec<LocalReplayEdge>,
}

pub(crate) fn local_score_date_string(played_at_ms: i64) -> String {
    let Some(dt) = Local.timestamp_millis_opt(played_at_ms).single() else {
        return String::new();
    };
    format_local_score_datetime(dt.fixed_offset())
}

fn format_local_score_datetime(dt: chrono::DateTime<chrono::FixedOffset>) -> String {
    use chrono::format::{Item, Numeric, Pad};
    const ITEMS: [Item<'static>; 11] = [
        Item::Numeric(Numeric::Year, Pad::Zero),
        Item::Literal("-"),
        Item::Numeric(Numeric::Month, Pad::Zero),
        Item::Literal("-"),
        Item::Numeric(Numeric::Day, Pad::Zero),
        Item::Literal(" "),
        Item::Numeric(Numeric::Hour, Pad::Zero),
        Item::Literal(":"),
        Item::Numeric(Numeric::Minute, Pad::Zero),
        Item::Literal(":"),
        Item::Numeric(Numeric::Second, Pad::Zero),
    ];
    let Some(local) = dt.naive_utc().checked_add_offset(*dt.offset()) else {
        // DateTime formatting also supports local dates just outside NaiveDate's
        // range. Preserve that behavior at the representable UTC boundaries.
        return dt.format("%Y-%m-%d %H:%M:%S").to_string();
    };
    // Include room for Chrono's signed, six-digit years.
    let mut out = String::with_capacity(22);
    local
        .format_with_items(ITEMS.iter())
        .write_to(&mut out)
        .expect("write local score date to String");
    out
}

const LEADERBOARD_MONTH_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn format_leaderboard_date_with_empty(date: &str, empty_text: &str) -> String {
    let trimmed = date.trim();
    if trimmed.is_empty() {
        return empty_text.to_string();
    }

    let ymd = trimmed.split_once(' ').map_or(trimmed, |(value, _)| value);
    let ymd = ymd.split_once('T').map_or(ymd, |(value, _)| value);
    let mut parts = ymd.split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return trimmed.to_string();
    };

    let Some(month_idx) = month
        .parse::<usize>()
        .ok()
        .and_then(|m| m.checked_sub(1))
        .filter(|m| *m < LEADERBOARD_MONTH_ABBR.len())
    else {
        return trimmed.to_string();
    };
    let Some(day_num) = day.parse::<u32>().ok().filter(|d| *d > 0) else {
        return trimmed.to_string();
    };

    use std::fmt::Write;
    // Month, spaces/comma, year and at most ten decimal day digits. The
    // input digit count also bounds the output when it has a leading zero/+.
    let mut out = String::with_capacity(6 + year.len() + day.len().min(10));
    out.push_str(LEADERBOARD_MONTH_ABBR[month_idx]);
    write!(out, " {day_num}, ").expect("write leaderboard date to String");
    out.push_str(year);
    out
}

#[must_use]
pub fn format_leaderboard_date(date: &str) -> String {
    format_leaderboard_date_with_empty(date, "")
}

#[must_use]
pub fn format_leaderboard_date_or_placeholder(date: &str) -> String {
    format_leaderboard_date_with_empty(date, "----------")
}

#[inline(always)]
#[must_use]
pub fn scorebox_machine_tag(machine_tag: Option<&str>, name: &str) -> String {
    let src = machine_tag.unwrap_or(name).trim();
    if src.is_empty() {
        return "----".to_string();
    }
    // Four UTF-8 scalar values occupy at most sixteen bytes.
    let mut out = String::with_capacity(16);
    for ch in src.chars().take(4) {
        out.push(ch.to_ascii_uppercase());
    }
    out
}

#[inline(always)]
#[must_use]
pub fn scorebox_score_percent(score_10000: f64) -> f64 {
    if score_10000.is_finite() {
        (score_10000 / 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

const SCOREBOX_DIGIT_PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

#[inline]
fn format_scorebox_fixed(score_10000: f64, with_percent: bool) -> String {
    // Preserve the existing finite clamp and its signed-zero result.
    let bits = scorebox_score_percent(score_10000).to_bits();
    let shift = 1075 - ((bits >> 52) & 0x7ff) as u32;
    let units = if shift >= 61 {
        // The scaled significand is below half a unit at this denominator.
        0
    } else {
        // Exact significand * 100 fits in 60 bits. Round its binary fraction
        // directly, avoiding a second floating-point rounding at half cents.
        let scaled = ((bits & 0x000f_ffff_ffff_ffff) | (1 << 52)) * 100;
        let whole = scaled >> shift;
        let remainder = scaled & ((1u64 << shift) - 1);
        let half = 1u64 << (shift - 1);
        whole + u64::from(remainder > half || (remainder == half && whole & 1 != 0))
    } as u32;
    let mut bytes = [b'0'; 8];
    let mut len = 0;
    if bits >> 63 != 0 {
        bytes[len] = b'-';
        len += 1;
    }
    let whole = units / 100;
    if whole == 100 {
        bytes[len..len + 3].copy_from_slice(b"100");
        len += 3;
    } else if whole >= 10 {
        let pair = whole as usize * 2;
        bytes[len..len + 2].copy_from_slice(&SCOREBOX_DIGIT_PAIRS[pair..pair + 2]);
        len += 2;
    } else {
        bytes[len] = b'0' + whole as u8;
        len += 1;
    }
    bytes[len] = b'.';
    let pair = (units % 100) as usize * 2;
    bytes[len + 1..len + 3].copy_from_slice(&SCOREBOX_DIGIT_PAIRS[pair..pair + 2]);
    len += 3;
    if with_percent {
        bytes[len] = b'%';
        len += 1;
    }
    std::str::from_utf8(&bytes[..len])
        .expect("score display contains only ASCII")
        .to_owned()
}

#[inline(always)]
#[must_use]
pub fn format_scorebox_score_percent(score_10000: f64) -> String {
    format_scorebox_fixed(score_10000, true)
}

#[inline(always)]
#[must_use]
pub fn format_scorebox_score_value(score_10000: f64) -> String {
    format_scorebox_fixed(score_10000, false)
}

#[inline(always)]
#[must_use]
pub fn format_scorebox_rank(rank: u32) -> String {
    let mut bytes = [b'0'; 11];
    bytes[10] = b'.';
    let mut cursor = 10;
    let mut value = rank;
    while value >= 100 {
        let pair = (value % 100) as usize * 2;
        cursor -= 2;
        bytes[cursor..cursor + 2].copy_from_slice(&SCOREBOX_DIGIT_PAIRS[pair..pair + 2]);
        value /= 100;
    }
    if value >= 10 {
        let pair = value as usize * 2;
        cursor -= 2;
        bytes[cursor..cursor + 2].copy_from_slice(&SCOREBOX_DIGIT_PAIRS[pair..pair + 2]);
    } else {
        cursor -= 1;
        bytes[cursor] = b'0' + value as u8;
    }
    std::str::from_utf8(&bytes[cursor..])
        .expect("rank contains only ASCII")
        .to_owned()
}

#[inline(always)]
fn same_leaderboard_entry(a: &LeaderboardEntry, b: &LeaderboardEntry) -> bool {
    a.rank == b.rank && a.name.eq_ignore_ascii_case(b.name.as_str())
}

#[inline(always)]
fn selected_contains(selected: &[&LeaderboardEntry], entry: &LeaderboardEntry) -> bool {
    selected
        .iter()
        .any(|chosen| same_leaderboard_entry(chosen, entry))
}

#[inline(always)]
fn leaderboard_neighbor_key(entry: &LeaderboardEntry, self_rank: Option<u32>) -> (u32, u32) {
    self_rank.map_or((0, entry.rank), |rank| {
        (entry.rank.abs_diff(rank), entry.rank)
    })
}

pub type PrioritizedLeaderboardEntryRefs<'a> = SmallVec<[&'a LeaderboardEntry; 10]>;

fn fill_prioritized_entries<'a>(
    entries: &'a [LeaderboardEntry],
    selected: &mut PrioritizedLeaderboardEntryRefs<'a>,
    max_rows: usize,
    self_rank: Option<u32>,
    include: impl Fn(&LeaderboardEntry) -> bool,
) {
    if selected.len() >= max_rows {
        return;
    }

    let phase_start = selected.len();
    let phase_capacity = max_rows - phase_start;
    for entry in entries {
        if !include(entry) {
            continue;
        }
        let key = leaderboard_neighbor_key(entry, self_rank);
        // Once full, equal/later candidates cannot enter this stable prefix.
        // Reject them before duplicate-name scans and the insertion search.
        if selected.len() == max_rows
            && key >= leaderboard_neighbor_key(selected.last().expect("full phase"), self_rank)
        {
            continue;
        }
        if selected_contains(selected.as_slice(), entry) {
            continue;
        }
        let phase_entries = &selected[phase_start..];
        let insert_offset = if phase_entries
            .first()
            .is_some_and(|chosen| key < leaderboard_neighbor_key(chosen, self_rank))
        {
            // Descending ranks/distances prepend without a binary search.
            0
        } else {
            phase_entries
                .partition_point(|chosen| leaderboard_neighbor_key(chosen, self_rank) <= key)
        };
        if phase_entries.len() < phase_capacity {
            selected.insert(phase_start + insert_offset, entry);
        } else if insert_offset < phase_capacity {
            selected.pop();
            selected.insert(phase_start + insert_offset, entry);
        }
    }
}

fn prioritized_leaderboard_entry_refs_with_neighbors(
    entries: &[LeaderboardEntry],
    max_rows: usize,
    nearest_self: bool,
) -> PrioritizedLeaderboardEntryRefs<'_> {
    if max_rows == 0 {
        return SmallVec::new();
    }
    if entries.len() <= max_rows {
        return entries.iter().collect();
    }

    select_leaderboard_entry_refs(entries, max_rows, nearest_self)
}

// Keep the selection workspace out of the common already-short-list return.
#[inline(never)]
fn select_leaderboard_entry_refs(
    entries: &[LeaderboardEntry],
    max_rows: usize,
    nearest_self: bool,
) -> PrioritizedLeaderboardEntryRefs<'_> {
    let mut top = None;
    let mut best_self = None;
    let mut next_self = None;
    for entry in entries {
        if top.is_none_or(|current: &LeaderboardEntry| entry.rank < current.rank) {
            top = Some(entry);
        }
        if !entry.is_self
            || best_self.is_some_and(|current| same_leaderboard_entry(current, entry))
            || next_self.is_some_and(|current| same_leaderboard_entry(current, entry))
        {
            continue;
        }
        if best_self.is_none_or(|current: &LeaderboardEntry| entry.rank < current.rank) {
            next_self = best_self;
            best_self = Some(entry);
        } else if next_self.is_none_or(|current: &LeaderboardEntry| entry.rank < current.rank) {
            next_self = Some(entry);
        }
    }

    let mut selected = SmallVec::with_capacity(max_rows);
    let top = top.expect("non-empty leaderboard");
    selected.push(top);
    let self_entry = if best_self.is_some_and(|entry| same_leaderboard_entry(top, entry)) {
        next_self
    } else {
        best_self
    };
    let self_rank = if nearest_self {
        self_entry.or(best_self).map(|entry| entry.rank)
    } else {
        None
    };
    if let Some(self_entry) = self_entry {
        selected.push(self_entry);
    }
    fill_prioritized_entries(entries, &mut selected, max_rows, None, |entry| {
        entry.is_rival
    });
    fill_prioritized_entries(entries, &mut selected, max_rows, self_rank, |_| true);
    selected.sort_unstable_by_key(|entry| entry.rank);
    selected
}

#[must_use]
pub fn prioritized_leaderboard_entry_refs(
    entries: &[LeaderboardEntry],
    max_rows: usize,
) -> PrioritizedLeaderboardEntryRefs<'_> {
    prioritized_leaderboard_entry_refs_with_neighbors(entries, max_rows, false)
}

/// Keeps the world record, self, and rivals visible, then fills the remaining
/// rows with the entries nearest to self.
#[must_use]
pub fn neighboring_leaderboard_entry_refs(
    entries: &[LeaderboardEntry],
    max_rows: usize,
) -> PrioritizedLeaderboardEntryRefs<'_> {
    prioritized_leaderboard_entry_refs_with_neighbors(entries, max_rows, true)
}

#[must_use]
pub fn prioritized_leaderboard_entries(
    entries: &[LeaderboardEntry],
    max_rows: usize,
) -> Vec<LeaderboardEntry> {
    prioritized_leaderboard_entry_refs(entries, max_rows)
        .into_iter()
        .cloned()
        .collect()
}

#[must_use]
pub fn machine_leaderboard_entries(
    mut plays: Vec<MachineLeaderboardPlay>,
    max_entries: usize,
) -> Vec<LeaderboardEntry> {
    plays.retain(|play| !play.is_fail);
    plays.sort_by(|a, b| {
        b.score_percent
            .partial_cmp(&a.score_percent)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.played_at_ms.cmp(&a.played_at_ms))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.machine_tag.cmp(&b.machine_tag))
    });

    let take_len = max_entries.min(plays.len());
    let mut out = Vec::with_capacity(take_len);
    for (i, play) in plays.into_iter().take(take_len).enumerate() {
        out.push(machine_leaderboard_entry(
            (i as u32).saturating_add(1),
            play,
        ));
    }
    out
}

#[must_use]
pub fn machine_replay_entries(
    mut plays: Vec<MachineReplayPlay>,
    max_entries: usize,
) -> Vec<MachineReplayEntry> {
    plays.sort_by(|a, b| {
        b.score_percent
            .partial_cmp(&a.score_percent)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.played_at_ms.cmp(&a.played_at_ms))
            .then_with(|| a.initials.cmp(&b.initials))
    });

    let take_len = max_entries.min(plays.len());
    let mut out = Vec::with_capacity(take_len);
    for (i, play) in plays.into_iter().take(take_len).enumerate() {
        out.push(machine_replay_entry((i as u32).saturating_add(1), play));
    }
    out
}

pub(crate) fn machine_leaderboard_entry(
    rank: u32,
    play: MachineLeaderboardPlay,
) -> LeaderboardEntry {
    LeaderboardEntry {
        rank,
        name: play.name,
        machine_tag: play.machine_tag,
        score: (play.score_percent * 10000.0).round(),
        date: local_score_date_string(play.played_at_ms),
        is_rival: false,
        is_self: false,
        is_fail: play.is_fail,
    }
}

pub(crate) fn machine_replay_entry(rank: u32, play: MachineReplayPlay) -> MachineReplayEntry {
    let replay = replay_edges_from_local(play.replay);
    MachineReplayEntry {
        rank,
        name: play.initials,
        score: (play.score_percent * 10000.0).round(),
        date: local_score_date_string(play.played_at_ms),
        is_fail: play.is_fail,
        replay_beat0_time_ns: play.replay_beat0_time_ns,
        replay,
    }
}

fn replay_edges_from_local(replay: Vec<LocalReplayEdge>) -> Vec<ReplayEdge> {
    // Consuming collection lets Vec reuse the equally sized edge allocation.
    replay
        .into_iter()
        .filter(|edge| !song_time_ns_invalid(edge.event_music_time_ns))
        .map(|edge| ReplayEdge {
            event_music_time_ns: edge.event_music_time_ns,
            lane_index: edge.lane,
            pressed: edge.pressed,
            source: edge.input_source(),
        })
        .collect()
}

#[inline(always)]
#[must_use]
pub fn leaderboard_username_matches(entry_name: &str, username: &str) -> bool {
    entry_name.eq_ignore_ascii_case(username) && !username.trim().is_empty()
}

#[inline(always)]
#[must_use]
pub const fn leaderboard_score_10000(score: f64, is_fail: bool) -> Option<f64> {
    if is_fail || !score.is_finite() {
        None
    } else {
        Some(score.clamp(0.0, 10000.0))
    }
}

#[inline(always)]
#[must_use]
pub const fn leaderboard_nonzero_rank(rank: u32) -> Option<u32> {
    if rank == 0 { None } else { Some(rank) }
}

#[inline(always)]
#[must_use]
pub const fn score_import_entry_matches_profile(
    entry_name: &str,
    is_self: bool,
    endpoint: ScoreImportEndpoint,
    username: &str,
) -> bool {
    if is_self {
        return true;
    }
    endpoint.requires_username() && entry_name.eq_ignore_ascii_case(username)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowCloudPaneKind {
    Itg,
    Ex,
    HardEx,
    /// The golf event's hole board, served with the core boards on golf holes.
    Golf,
}

/// Pane name of the golf event board. The scorebox and overlay key golf
/// rendering (strokes instead of percents) off this name.
pub const GOLF_LEADERBOARD_PANE_NAME: &str = "Golf (ArrowCloud)";

#[must_use]
pub fn arrowcloud_pane_kind_from_type(lb_type: &str) -> Option<ArrowCloudPaneKind> {
    let mut compact = [0; b"hardex".len()];
    let mut len = 0;
    for byte in lb_type.bytes() {
        if byte.is_ascii_alphanumeric() {
            if len == compact.len() {
                return None;
            }
            compact[len] = byte.to_ascii_lowercase();
            len += 1;
        }
    }
    match &compact[..len] {
        b"itg" => Some(ArrowCloudPaneKind::Itg),
        b"ex" => Some(ArrowCloudPaneKind::Ex),
        b"hardex" | b"hex" => Some(ArrowCloudPaneKind::HardEx),
        b"golf" => Some(ArrowCloudPaneKind::Golf),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArrowCloudUserContext {
    pub self_user_id: Option<String>,
    pub rival_user_ids: HashSet<String>,
}

#[must_use]
pub fn arrowcloud_user_id(raw: &str) -> Option<&str> {
    let user_id = raw.trim();
    (!user_id.is_empty()).then_some(user_id)
}

#[must_use]
/// Borrow the identities whose scores are still needed during pagination.
pub fn arrowcloud_target_user_ids(context: Option<&ArrowCloudUserContext>) -> HashSet<&str> {
    let Some(context) = context else {
        return HashSet::new();
    };
    let mut out = HashSet::with_capacity(
        usize::from(context.self_user_id.is_some()) + context.rival_user_ids.len(),
    );
    if let Some(self_user_id) = context.self_user_id.as_deref() {
        out.insert(self_user_id);
    }
    out.extend(context.rival_user_ids.iter().map(String::as_str));
    out
}

#[must_use]
pub fn arrowcloud_entry_flags(
    entry_user_id: Option<&str>,
    entry_is_self: bool,
    entry_is_rival: bool,
    context: Option<&ArrowCloudUserContext>,
) -> (bool, bool) {
    let is_self = entry_is_self
        || context
            .and_then(|context| context.self_user_id.as_deref())
            .is_some_and(|self_user_id| entry_user_id == Some(self_user_id));
    let is_rival = entry_is_rival
        || context.is_some_and(|context| {
            entry_user_id.is_some_and(|user_id| context.rival_user_ids.contains(user_id))
        });
    (is_self, is_rival)
}

#[must_use]
pub fn arrowcloud_leaderboard_entry(
    rank: u32,
    alias: String,
    score_percent: f64,
    date: String,
    is_self: bool,
    is_rival: bool,
) -> LeaderboardEntry {
    let score = if score_percent.is_finite() {
        (score_percent * 100.0).clamp(0.0, 10000.0)
    } else {
        0.0
    };
    LeaderboardEntry {
        rank,
        name: alias,
        machine_tag: None,
        score,
        date,
        is_rival,
        is_self,
        is_fail: false,
    }
}

/// Raw strokes per displayed stroke. `ArrowCloud` sends displayed strokes
/// (`"3.82"`); golf rows store raw strokes so the scorebox formats them the
/// same way as the native counter.
const GOLF_RAW_STROKES_PER_STROKE: f64 = 1000.0;

#[must_use]
pub fn arrowcloud_golf_leaderboard_entry(
    rank: u32,
    alias: String,
    strokes: f64,
    date: String,
    is_self: bool,
    is_rival: bool,
) -> LeaderboardEntry {
    let score = if strokes.is_finite() {
        (strokes * GOLF_RAW_STROKES_PER_STROKE).round().max(0.0)
    } else {
        0.0
    };
    LeaderboardEntry {
        rank,
        name: alias,
        machine_tag: None,
        score,
        date,
        is_rival,
        is_self,
        is_fail: false,
    }
}

#[derive(Debug, Clone)]
pub struct LeaderboardPane {
    pub name: String,
    pub entries: Vec<LeaderboardEntry>,
    pub is_ex: bool,
    pub disabled: bool,
    pub personalized: bool,
    pub arrowcloud_kind: Option<ArrowCloudPaneKind>,
}

impl LeaderboardPane {
    #[inline(always)]
    #[must_use]
    pub fn is_groovestats(&self) -> bool {
        self.name.eq_ignore_ascii_case("GrooveStats")
    }

    #[inline(always)]
    #[must_use]
    pub fn is_arrowcloud(&self) -> bool {
        self.arrowcloud_kind.is_some()
            || self.name.eq_ignore_ascii_case("ArrowCloud")
            || self.name == GOLF_LEADERBOARD_PANE_NAME
    }

    #[inline(always)]
    #[must_use]
    pub fn is_hard_ex(&self) -> bool {
        self.arrowcloud_kind == Some(ArrowCloudPaneKind::HardEx)
            || (self.arrowcloud_kind.is_none() && self.name.eq_ignore_ascii_case("ArrowCloud"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreboxPaneKind {
    Golf,
    Gs,
    Ex,
    HardEx,
    Srpg,
    Itl,
    Other,
}

/// Which boards the scorebox cycles through, chosen per online service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectMusicScoreboxFilter {
    pub groovestats_itg: bool,
    pub groovestats_ex: bool,
    /// ITL, SRPG and other event boards that come from `GrooveStats`.
    pub groovestats_events: bool,
    /// `ArrowCloud`'s ITG/EX/H.EX boards. The player picks which of them
    /// `ArrowCloud` returns in their board preferences on the site.
    pub arrowcloud_regular: bool,
    pub arrowcloud_events: bool,
    /// Golf features are enabled, which the golf event board also needs.
    pub golf: bool,
    /// Show event boards ahead of the core ITG/EX boards on charts that are
    /// in an event.
    pub events_first: bool,
}

impl Default for SelectMusicScoreboxFilter {
    fn default() -> Self {
        Self {
            groovestats_itg: true,
            groovestats_ex: true,
            groovestats_events: true,
            arrowcloud_regular: false,
            arrowcloud_events: true,
            golf: false,
            events_first: true,
        }
    }
}

#[inline(always)]
#[must_use]
pub const fn select_music_scorebox_filter_has_any(filter: SelectMusicScoreboxFilter) -> bool {
    // Golf is the only ArrowCloud event board, so event boards alone count
    // only while golf is enabled.
    filter.groovestats_itg
        || filter.groovestats_ex
        || filter.groovestats_events
        || filter.arrowcloud_regular
        || (filter.arrowcloud_events && filter.golf)
}

#[inline(always)]
#[must_use]
pub fn select_music_scorebox_filter_allows_pane(
    pane: &LeaderboardPane,
    filter: SelectMusicScoreboxFilter,
) -> bool {
    if is_golf_pane(pane) {
        filter.arrowcloud_events && filter.golf
    } else if pane.is_arrowcloud() {
        filter.arrowcloud_regular
    } else if pane.is_groovestats() {
        if pane.is_ex {
            filter.groovestats_ex
        } else {
            filter.groovestats_itg
        }
    } else {
        filter.groovestats_events
    }
}

#[inline(always)]
fn is_golf_pane(pane: &LeaderboardPane) -> bool {
    pane.arrowcloud_kind == Some(ArrowCloudPaneKind::Golf)
        || pane.name == GOLF_LEADERBOARD_PANE_NAME
}

#[must_use]
pub fn select_music_scorebox_filtered_panes(
    panes: &[LeaderboardPane],
    filter: SelectMusicScoreboxFilter,
) -> Vec<&LeaderboardPane> {
    let mut out = Vec::with_capacity(panes.len());
    for pane in panes {
        if select_music_scorebox_filter_allows_pane(pane, filter) {
            out.push(pane);
        }
    }
    if filter.events_first {
        prioritize_event_panes(&mut out);
    }
    out
}

/// Borrow filtered panes without heap storage for the usual small scorebox.
/// Larger pane lists reserve once instead of repeatedly growing after spilling.
#[inline]
#[must_use]
pub fn select_music_scorebox_pane_refs(
    panes: &[LeaderboardPane],
    filter: SelectMusicScoreboxFilter,
) -> SmallVec<[&LeaderboardPane; 8]> {
    if panes.len() > 8 {
        // Keep Vec's simple push loop for unusually large lists, then transfer
        // its existing heap allocation without copying or growing it.
        return SmallVec::from_vec(select_music_scorebox_filtered_panes(panes, filter));
    }
    let mut out = SmallVec::new();
    for pane in panes {
        if select_music_scorebox_filter_allows_pane(pane, filter) {
            out.push(pane);
        }
    }
    if filter.events_first {
        prioritize_event_panes(&mut out[..]);
    }
    out
}

#[inline(always)]
#[must_use]
pub fn scorebox_pane_kind(pane: &LeaderboardPane) -> ScoreboxPaneKind {
    if let Some(kind) = known_scorebox_pane_kind(pane) {
        return kind;
    }
    if contains_ignore_ascii_case(&pane.name, "srpg")
        || contains_ignore_ascii_case(&pane.name, "rpg")
    {
        ScoreboxPaneKind::Srpg
    } else if contains_ignore_ascii_case(&pane.name, "itl") {
        ScoreboxPaneKind::Itl
    } else if pane.is_ex {
        ScoreboxPaneKind::Ex
    } else {
        ScoreboxPaneKind::Other
    }
}

fn known_scorebox_pane_kind(pane: &LeaderboardPane) -> Option<ScoreboxPaneKind> {
    if is_golf_pane(pane) {
        return Some(ScoreboxPaneKind::Golf);
    }
    if pane.is_arrowcloud() {
        Some(if pane.is_hard_ex() {
            ScoreboxPaneKind::HardEx
        } else if pane.is_ex {
            ScoreboxPaneKind::Ex
        } else {
            ScoreboxPaneKind::Gs
        })
    } else if pane.is_groovestats() {
        Some(if pane.is_ex {
            ScoreboxPaneKind::Ex
        } else {
            ScoreboxPaneKind::Gs
        })
    } else {
        None
    }
}

#[inline]
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    needle.is_empty()
        || haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

#[inline(always)]
#[must_use]
pub const fn scorebox_pane_mode_text(kind: ScoreboxPaneKind, pane: &LeaderboardPane) -> &str {
    match kind {
        ScoreboxPaneKind::Golf => "GOLF (AC)",
        ScoreboxPaneKind::Gs => "ITG",
        ScoreboxPaneKind::Ex => "EX",
        ScoreboxPaneKind::HardEx => "H.EX",
        ScoreboxPaneKind::Srpg => "SRPG",
        ScoreboxPaneKind::Itl => "ITL",
        ScoreboxPaneKind::Other => pane.name.as_str(),
    }
}

#[inline(always)]
#[must_use]
pub const fn default_scorebox_mode_text(show_ex_score: bool) -> &'static str {
    if show_ex_score { "EX" } else { "ITG" }
}

#[must_use]
pub fn preferred_primary_scorebox_pane<'a>(
    panes: &'a [&'a LeaderboardPane],
    show_ex: bool,
    events_first: bool,
) -> Option<&'a LeaderboardPane> {
    let want = if show_ex {
        ScoreboxPaneKind::Ex
    } else {
        ScoreboxPaneKind::Gs
    };
    // An event board only exists for a chart that is in the event, and there
    // the event score is the one that matters, so it leads whatever scoring
    // mode the player uses. Panes keep the service's order, so the first event
    // board wins when a chart is in more than one event.
    if events_first
        && let Some(event) = panes
            .iter()
            .copied()
            .find(|pane| scorebox_pane_is_event(scorebox_pane_kind(pane)))
    {
        return Some(event);
    }
    let mut first_gs = None;
    let mut first_ex = None;
    for &pane in panes {
        let kind = scorebox_pane_kind(pane);
        if kind == want {
            return Some(pane);
        }
        match kind {
            ScoreboxPaneKind::Gs if first_gs.is_none() => first_gs = Some(pane),
            ScoreboxPaneKind::Ex if first_ex.is_none() => first_ex = Some(pane),
            _ => {}
        }
    }
    first_gs.or(first_ex).or_else(|| panes.first().copied())
}

/// Event boards are every board that is not one of the core ITG/EX/Hard EX
/// boards: golf, ITL, SRPG and whatever a service adds next. A service only
/// returns one for a chart that is in the event.
#[inline(always)]
#[must_use]
pub const fn scorebox_pane_is_event(kind: ScoreboxPaneKind) -> bool {
    !matches!(
        kind,
        ScoreboxPaneKind::Gs | ScoreboxPaneKind::Ex | ScoreboxPaneKind::HardEx
    )
}

/// Move event boards ahead of the core boards, keeping each group's order so
/// the service decides between events when a chart is in more than one.
pub fn prioritize_event_panes<P: std::borrow::Borrow<LeaderboardPane>>(panes: &mut [P]) {
    panes.sort_by_key(|pane| !scorebox_pane_is_event(scorebox_pane_kind(pane.borrow())));
}

#[must_use]
pub fn leaderboard_pane(
    name: &str,
    entries: Vec<LeaderboardEntry>,
    is_ex: bool,
) -> Option<LeaderboardPane> {
    if entries.is_empty() {
        return None;
    }
    Some(LeaderboardPane {
        name: name.to_string(),
        entries,
        is_ex,
        disabled: false,
        personalized: true,
        arrowcloud_kind: None,
    })
}

#[must_use]
pub fn arrowcloud_leaderboard_pane(
    kind: ArrowCloudPaneKind,
    entries: Vec<LeaderboardEntry>,
    personalized: bool,
) -> LeaderboardPane {
    let name = if kind == ArrowCloudPaneKind::Golf {
        GOLF_LEADERBOARD_PANE_NAME
    } else {
        "ArrowCloud"
    };
    LeaderboardPane {
        name: name.to_string(),
        entries,
        is_ex: kind == ArrowCloudPaneKind::Ex,
        disabled: false,
        personalized,
        arrowcloud_kind: Some(kind),
    }
}

#[inline(always)]
#[must_use]
pub fn arrowcloud_hard_ex_leaderboard_pane(
    entries: Vec<LeaderboardEntry>,
    personalized: bool,
) -> LeaderboardPane {
    arrowcloud_leaderboard_pane(ArrowCloudPaneKind::HardEx, entries, personalized)
}

#[derive(Debug, Clone)]
pub struct PlayerLeaderboardData {
    pub panes: Vec<LeaderboardPane>,
    pub srpg_self_score: Option<u32>,
    pub itl_self_score: Option<u32>,
    pub itl_self_rank: Option<u32>,
}

#[derive(Debug, Clone)]
pub enum PlayerLeaderboardCacheValue {
    Ready(Arc<PlayerLeaderboardData>),
    Error(Arc<str>),
}

#[derive(Debug, Clone)]
pub struct PlayerLeaderboardCacheEntry {
    pub value: PlayerLeaderboardCacheValue,
    pub max_entries: usize,
    pub refreshed_at: Instant,
    pub retry_after: Option<Instant>,
}

pub type PlayerLeaderboardCacheMap = deadlib_collection::HashMap<
    PlayerLeaderboardCacheKey,
    PlayerLeaderboardCacheEntry,
    deadlib_hash::RandomFxBuildHasher,
>;

#[derive(Default)]
pub struct PlayerLeaderboardCacheState {
    pub by_key: PlayerLeaderboardCacheMap,
    pub in_flight: HashMap<PlayerLeaderboardCacheKey, usize>,
    pub pending_refresh: HashMap<PlayerLeaderboardCacheKey, usize>,
    pub invalidated_after: HashMap<PlayerLeaderboardCacheKey, Instant>,
}

pub struct PlayerLeaderboardRequestDecision {
    pub snapshot: CachedPlayerLeaderboardData,
    pub should_spawn: bool,
    pub requested_max_entries: usize,
}

pub struct PlayerLeaderboardFetchRequest {
    pub key: PlayerLeaderboardCacheKey,
    pub gs_username: String,
    pub persistent_profile_id: Option<String>,
    pub auto_profile_id: Option<String>,
    pub should_auto_populate: bool,
    pub max_entries: usize,
}

pub struct PlayerLeaderboardRequestPlan {
    pub snapshot: CachedPlayerLeaderboardData,
    pub fetch: Option<PlayerLeaderboardFetchRequest>,
}

pub struct PlayerLeaderboardFetchSuccess<T> {
    pub data: PlayerLeaderboardData,
    pub imported_score: Option<T>,
    pub itl_self_found: bool,
}

pub struct QueuedPlayerLeaderboardFetch {
    pub key: PlayerLeaderboardCacheKey,
    pub max_entries: usize,
}

pub struct PlayerLeaderboardFetchCompletion<T> {
    pub fetched_itl_self: Option<(Option<u32>, Option<u32>)>,
    pub fetched_srpg_self_score: Option<u32>,
    pub fetched_imported_score: Option<T>,
    pub queued_fetch: Option<QueuedPlayerLeaderboardFetch>,
}

pub struct PlayerLeaderboardFetchJobResult<T> {
    pub key: PlayerLeaderboardCacheKey,
    pub gs_username: String,
    pub persistent_profile_id: Option<String>,
    pub auto_profile_id: Option<String>,
    pub should_auto_populate: bool,
    pub completion: PlayerLeaderboardFetchCompletion<T>,
}

impl PlayerLeaderboardCacheState {
    pub fn request_leaderboard(
        &mut self,
        key: &PlayerLeaderboardCacheKey,
        max_entries: usize,
        refresh_cached: bool,
        now: Instant,
    ) -> PlayerLeaderboardRequestDecision {
        self.request_leaderboard_with_key(
            key,
            || Cow::Borrowed(key),
            max_entries,
            refresh_cached,
            now,
        )
    }

    // Cache hits need only a borrowed probe; create owned keys for fetch bookkeeping.
    fn request_leaderboard_with_key<'a, Q>(
        &mut self,
        key_ref: &Q,
        make_key: impl FnOnce() -> Cow<'a, PlayerLeaderboardCacheKey>,
        max_entries: usize,
        refresh_cached: bool,
        now: Instant,
    ) -> PlayerLeaderboardRequestDecision
    where
        Q: std::hash::Hash + deadlib_collection::Equivalent<PlayerLeaderboardCacheKey> + ?Sized,
    {
        let entry = self.by_key.get(key_ref);
        let requested_max_entries =
            entry.map_or(max_entries, |entry| max_entries.max(entry.max_entries));
        let snapshot = entry.map_or_else(
            player_leaderboard_loading_snapshot,
            player_leaderboard_snapshot_from_entry,
        );

        let mut should_spawn = false;
        if should_fetch_player_leaderboard_entry(entry, requested_max_entries, refresh_cached, now)
        {
            let key = make_key();
            if let Some(in_flight_max_entries) = self.in_flight.get(key.as_ref()).copied() {
                if should_rerun_in_flight_player_leaderboard_fetch(
                    in_flight_max_entries,
                    requested_max_entries,
                    refresh_cached,
                ) {
                    queue_player_leaderboard_refresh(
                        &mut self.pending_refresh,
                        key.as_ref(),
                        requested_max_entries,
                    );
                }
            } else {
                self.in_flight
                    .insert(key.into_owned(), requested_max_entries);
                should_spawn = true;
            }
        }

        PlayerLeaderboardRequestDecision {
            snapshot,
            should_spawn,
            requested_max_entries,
        }
    }

    pub fn invalidate_chart_for_api(
        &mut self,
        api_key: &str,
        chart_hash: &str,
        invalidated_at: Instant,
    ) {
        let matches = |key: &PlayerLeaderboardCacheKey| {
            key.api_key == api_key && key.chart_hash.eq_ignore_ascii_case(chart_hash)
        };
        // Existing tombstones need only a new timestamp. Move removed keys from
        // the other tables instead of cloning all matches into a temporary set.
        for (key, stamp) in &mut self.invalidated_after {
            if matches(key) {
                *stamp = invalidated_at;
            }
        }
        for (key, _) in self.by_key.extract_if(|key, _| matches(key)) {
            self.invalidated_after.insert(key, invalidated_at);
        }
        for (key, _) in self.in_flight.extract_if(|key, _| matches(key)) {
            self.invalidated_after.insert(key, invalidated_at);
        }
        for (key, _) in self.pending_refresh.extract_if(|key, _| matches(key)) {
            self.invalidated_after.insert(key, invalidated_at);
        }
    }

    pub fn complete_fetch<T>(
        &mut self,
        key: &PlayerLeaderboardCacheKey,
        requested_max_entries: usize,
        request_started_at: Instant,
        refresh_finished_at: Instant,
        error_retry_interval: std::time::Duration,
        fetched: Result<PlayerLeaderboardFetchSuccess<T>, String>,
        should_auto_populate: bool,
        auto_profile_id_exists: bool,
    ) -> PlayerLeaderboardFetchCompletion<T> {
        self.in_flight.remove(key);
        let request_invalidated = player_leaderboard_request_was_invalidated(
            self.invalidated_after.get(key).copied(),
            request_started_at,
        );

        let mut fetched_itl_self = None;
        let mut fetched_srpg_self_score = None;
        let mut fetched_imported_score = None;
        if !request_invalidated {
            match fetched {
                Ok(fetched) => {
                    let cached = self.by_key.get_mut(key);
                    if !should_keep_newer_player_leaderboard_entry(
                        cached.as_deref(),
                        request_started_at,
                    ) {
                        let PlayerLeaderboardFetchSuccess {
                            data,
                            imported_score,
                            itl_self_found,
                        } = fetched;
                        if itl_self_found {
                            fetched_itl_self = Some((data.itl_self_score, data.itl_self_rank));
                        }
                        fetched_srpg_self_score = data.srpg_self_score;
                        if should_auto_populate && auto_profile_id_exists {
                            fetched_imported_score = imported_score;
                        }
                        let ready = PlayerLeaderboardCacheEntry {
                            value: PlayerLeaderboardCacheValue::Ready(Arc::new(data)),
                            max_entries: requested_max_entries,
                            refreshed_at: refresh_finished_at,
                            retry_after: None,
                        };
                        if let Some(cached) = cached {
                            *cached = ready;
                        } else {
                            self.by_key.insert(key.clone(), ready);
                        }
                        self.invalidated_after.remove(key);
                    }
                }
                Err(error) => {
                    if !should_keep_newer_player_leaderboard_entry(
                        self.by_key.get(key),
                        request_started_at,
                    ) {
                        let retry_after = Some(refresh_finished_at + error_retry_interval);
                        if let Some(entry) = self.by_key.get_mut(key)
                            && matches!(entry.value, PlayerLeaderboardCacheValue::Ready(_))
                        {
                            entry.refreshed_at = refresh_finished_at;
                            entry.retry_after = retry_after;
                        } else {
                            self.by_key.insert(
                                key.clone(),
                                PlayerLeaderboardCacheEntry {
                                    value: PlayerLeaderboardCacheValue::Error(error.into()),
                                    max_entries: requested_max_entries,
                                    refreshed_at: refresh_finished_at,
                                    retry_after,
                                },
                            );
                        }
                        self.invalidated_after.remove(key);
                    }
                }
            }
        }

        let queued_fetch = self
            .pending_refresh
            .remove_entry(key)
            .map(|(key, max_entries)| {
                self.in_flight.insert(key.clone(), max_entries);
                QueuedPlayerLeaderboardFetch { key, max_entries }
            });

        PlayerLeaderboardFetchCompletion {
            fetched_itl_self,
            fetched_srpg_self_score,
            fetched_imported_score,
            queued_fetch,
        }
    }
}


static RUNTIME_PLAYER_LEADERBOARD_CACHE: LazyLock<Mutex<PlayerLeaderboardCacheState>> =
    LazyLock::new(|| Mutex::new(PlayerLeaderboardCacheState::default()));
static RUNTIME_PLAYER_LEADERBOARD_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Current revision of cached player leaderboard presentation data.
#[inline(always)]
pub fn runtime_player_leaderboard_generation() -> u64 {
    RUNTIME_PLAYER_LEADERBOARD_GENERATION.load(AtomicOrdering::Acquire)
}

#[inline(always)]
fn mark_runtime_player_leaderboards_changed() {
    RUNTIME_PLAYER_LEADERBOARD_GENERATION.fetch_add(1, AtomicOrdering::Release);
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_request_player_leaderboard(
    key: &PlayerLeaderboardCacheKey,
    max_entries: usize,
    refresh_cached: bool,
    now: Instant,
) -> PlayerLeaderboardRequestDecision {
    RUNTIME_PLAYER_LEADERBOARD_CACHE
        .lock()
        .unwrap()
        .request_leaderboard(key, max_entries, refresh_cached, now)
}

pub fn runtime_plan_player_leaderboard_request(
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
    max_entries: usize,
    refresh_cached: bool,
    now: Instant,
) -> Option<PlayerLeaderboardRequestPlan> {
    if max_entries == 0 {
        return None;
    }
    let key_ref = player_leaderboard_cache_key_ref(chart_hash, profile_snapshot)?;
    let make_key = || PlayerLeaderboardCacheKey {
        chart_hash: key_ref.chart_hash.to_string(),
        api_key: key_ref.api_key.to_string(),
        arrowcloud_api_key: key_ref.arrowcloud_api_key.to_string(),
        include_arrowcloud: key_ref.include_arrowcloud,
        show_ex_score: key_ref.show_ex_score,
    };
    let decision = runtime_lock_player_leaderboard_cache().request_leaderboard_with_key(
        &key_ref,
        || Cow::Owned(make_key()),
        max_entries,
        refresh_cached,
        now,
    );
    let fetch = decision
        .should_spawn
        .then(|| PlayerLeaderboardFetchRequest {
            key: make_key(),
            gs_username: profile_snapshot.gs_username().to_string(),
            persistent_profile_id: profile_snapshot.persistent_profile_id().map(str::to_string),
            auto_profile_id: profile_snapshot.auto_profile_id().map(str::to_string),
            should_auto_populate: profile_snapshot.should_auto_populate(),
            max_entries: decision.requested_max_entries,
        });

    Some(PlayerLeaderboardRequestPlan {
        snapshot: decision.snapshot,
        fetch,
    })
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_complete_player_leaderboard_fetch<T>(
    key: &PlayerLeaderboardCacheKey,
    requested_max_entries: usize,
    request_started_at: Instant,
    refresh_finished_at: Instant,
    error_retry_interval: std::time::Duration,
    fetched: Result<PlayerLeaderboardFetchSuccess<T>, String>,
    should_auto_populate: bool,
    auto_profile_id_exists: bool,
) -> PlayerLeaderboardFetchCompletion<T> {
    let completion = RUNTIME_PLAYER_LEADERBOARD_CACHE
        .lock()
        .unwrap()
        .complete_fetch(
            key,
            requested_max_entries,
            request_started_at,
            refresh_finished_at,
            error_retry_interval,
            fetched,
            should_auto_populate,
            auto_profile_id_exists,
        );
    mark_runtime_player_leaderboards_changed();
    completion
}

pub fn runtime_run_player_leaderboard_fetch<T>(
    request: PlayerLeaderboardFetchRequest,
    mut fetch: impl FnMut(
        &PlayerLeaderboardCacheKey,
        &str,
        usize,
    ) -> Result<PlayerLeaderboardFetchSuccess<T>, String>,
) -> PlayerLeaderboardFetchJobResult<T> {
    let PlayerLeaderboardFetchRequest {
        key,
        gs_username,
        persistent_profile_id,
        auto_profile_id,
        should_auto_populate,
        max_entries,
    } = request;
    let request_started_at = Instant::now();
    let fetched = fetch(&key, gs_username.as_str(), max_entries);
    let refresh_finished_at = Instant::now();
    let completion = runtime_complete_player_leaderboard_fetch(
        &key,
        max_entries,
        request_started_at,
        refresh_finished_at,
        PLAYER_LEADERBOARD_ERROR_RETRY_INTERVAL,
        fetched,
        should_auto_populate,
        auto_profile_id.is_some(),
    );

    PlayerLeaderboardFetchJobResult {
        key,
        gs_username,
        persistent_profile_id,
        auto_profile_id,
        should_auto_populate,
        completion,
    }
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_cached_player_leaderboard_itl_self_rank(
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<u32> {
    let cache = RUNTIME_PLAYER_LEADERBOARD_CACHE.lock().unwrap();
    cached_player_leaderboard_itl_self_rank(&cache.by_key, chart_hash, profile_snapshot)
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_cached_player_leaderboard_srpg_self_score(
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<u32> {
    let cache = RUNTIME_PLAYER_LEADERBOARD_CACHE.lock().unwrap();
    cached_player_leaderboard_srpg_self_score(&cache.by_key, chart_hash, profile_snapshot)
}

/// Retry deadline for a cached leaderboard error, excluding requests already
/// in flight. Callers can retain presentation data until this cadence expires.
/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_player_leaderboard_retry_deadline(
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<Instant> {
    let cache = RUNTIME_PLAYER_LEADERBOARD_CACHE.lock().unwrap();
    let key_ref = player_leaderboard_cache_key_ref(chart_hash, profile_snapshot)?;
    let (key, entry) = cache.by_key.get_key_value(&key_ref)?;
    if cache.in_flight.contains_key(key) {
        return None;
    }
    entry.retry_after
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_invalidate_player_leaderboard_chart_for_api(
    api_key: &str,
    chart_hash: &str,
    invalidated_at: Instant,
) {
    RUNTIME_PLAYER_LEADERBOARD_CACHE
        .lock()
        .unwrap()
        .invalidate_chart_for_api(api_key, chart_hash, invalidated_at);
    mark_runtime_player_leaderboards_changed();
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_seed_player_leaderboard_entry(
    key: PlayerLeaderboardCacheKey,
    entry: PlayerLeaderboardCacheEntry,
) {
    RUNTIME_PLAYER_LEADERBOARD_CACHE
        .lock()
        .unwrap()
        .by_key
        .insert(key, entry);
    mark_runtime_player_leaderboards_changed();
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_remove_player_leaderboard_entry(key: &PlayerLeaderboardCacheKey) {
    let removed = RUNTIME_PLAYER_LEADERBOARD_CACHE
        .lock()
        .unwrap()
        .by_key
        .remove(key);
    if removed.is_some() {
        mark_runtime_player_leaderboards_changed();
    }
}

/// # Panics
///
/// Panics if an internal synchronization lock is poisoned.
pub fn runtime_lock_player_leaderboard_cache() -> MutexGuard<'static, PlayerLeaderboardCacheState> {
    RUNTIME_PLAYER_LEADERBOARD_CACHE.lock().unwrap()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlayerLeaderboardCacheKey {
    pub chart_hash: String,
    pub api_key: String,
    pub arrowcloud_api_key: String,
    pub include_arrowcloud: bool,
    pub show_ex_score: bool,
}

/// Borrowed view of [`PlayerLeaderboardCacheKey`] for allocation-free cache
/// probes from per-frame leaderboard rank/score lookups.
#[derive(Hash)]
pub struct PlayerLeaderboardCacheKeyRef<'a> {
    chart_hash: &'a str,
    api_key: &'a str,
    arrowcloud_api_key: &'a str,
    include_arrowcloud: bool,
    show_ex_score: bool,
}

#[derive(Debug, Clone)]
pub struct CachedPlayerLeaderboardData {
    pub loading: bool,
    pub data: Option<Arc<PlayerLeaderboardData>>,
    pub error: Option<Arc<str>>,
}

impl CachedPlayerLeaderboardData {
    #[inline(always)]
    #[must_use]
    pub const fn loading() -> Self {
        Self {
            loading: true,
            data: None,
            error: None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn ready(data: PlayerLeaderboardData) -> Self {
        Self {
            loading: false,
            data: Some(Arc::new(data)),
            error: None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn error(error: String) -> Self {
        Self {
            loading: false,
            data: None,
            error: Some(error.into()),
        }
    }
}

#[inline(always)]
#[must_use]
pub const fn player_leaderboard_loading_snapshot() -> CachedPlayerLeaderboardData {
    CachedPlayerLeaderboardData::loading()
}

#[inline(always)]
#[must_use]
pub fn player_leaderboard_snapshot_from_entry(
    entry: &PlayerLeaderboardCacheEntry,
) -> CachedPlayerLeaderboardData {
    match &entry.value {
        PlayerLeaderboardCacheValue::Ready(data) => CachedPlayerLeaderboardData {
            loading: false,
            data: Some(Arc::clone(data)),
            error: None,
        },
        PlayerLeaderboardCacheValue::Error(error) => CachedPlayerLeaderboardData {
            loading: false,
            data: None,
            error: Some(Arc::clone(error)),
        },
    }
}

#[derive(Debug, Clone, Default)]
pub struct GameplayScoreboxProfileSnapshot {
    pub display_scorebox: bool,
    /// `GrooveStats` (or `BoogieStats`) can serve this side: enabled, joined, keyed.
    pub gs_active: bool,
    /// `ArrowCloud` can serve this side: enabled, joined, keyed.
    pub ac_active: bool,
    pub show_ex_score: bool,
    api_key: String,
    arrowcloud_api_key: String,
    include_arrowcloud: bool,
    gs_username: String,
    persistent_profile_id: Option<String>,
    auto_profile_id: Option<String>,
    should_auto_populate: bool,
}

impl GameplayScoreboxProfileSnapshot {
    #[must_use]
    pub const fn new(
        display_scorebox: bool,
        gs_active: bool,
        ac_active: bool,
        show_ex_score: bool,
        api_key: String,
        arrowcloud_api_key: String,
        include_arrowcloud: bool,
        gs_username: String,
        persistent_profile_id: Option<String>,
        auto_profile_id: Option<String>,
        should_auto_populate: bool,
    ) -> Self {
        Self {
            display_scorebox,
            gs_active,
            ac_active,
            show_ex_score,
            api_key,
            arrowcloud_api_key,
            include_arrowcloud,
            gs_username,
            persistent_profile_id,
            auto_profile_id,
            should_auto_populate,
        }
    }

    /// Whether any online leaderboard service can serve this side.
    #[inline(always)]
    #[must_use]
    pub const fn online_active(&self) -> bool {
        self.gs_active || self.ac_active
    }

    #[inline(always)]
    #[must_use]
    pub const fn api_key(&self) -> &str {
        self.api_key.as_str()
    }

    #[inline(always)]
    #[must_use]
    pub const fn arrowcloud_api_key(&self) -> &str {
        self.arrowcloud_api_key.as_str()
    }

    #[inline(always)]
    #[must_use]
    pub const fn include_arrowcloud(&self) -> bool {
        self.include_arrowcloud
    }

    #[inline(always)]
    #[must_use]
    pub const fn gs_username(&self) -> &str {
        self.gs_username.as_str()
    }

    #[inline(always)]
    #[must_use]
    pub fn persistent_profile_id(&self) -> Option<&str> {
        self.persistent_profile_id.as_deref()
    }

    #[inline(always)]
    #[must_use]
    pub fn auto_profile_id(&self) -> Option<&str> {
        self.auto_profile_id.as_deref()
    }

    #[inline(always)]
    #[must_use]
    pub const fn should_auto_populate(&self) -> bool {
        self.should_auto_populate
    }
}

#[must_use]
pub fn scorebox_snapshot(
    display_scorebox: bool,
    show_ex_score: bool,
    side_joined: bool,
    enable_groovestats: bool,
    enable_arrowcloud: bool,
    auto_populate_gs_scores: bool,
    api_key: &str,
    arrowcloud_api_key: &str,
    gs_username: &str,
    persistent_profile_id: Option<String>,
) -> GameplayScoreboxProfileSnapshot {
    let api_key = api_key.trim().to_string();
    let arrowcloud_api_key = arrowcloud_api_key.trim().to_string();
    let gs_username = gs_username.trim().to_string();
    let include_arrowcloud = enable_arrowcloud && !arrowcloud_api_key.is_empty();
    let auto_profile_id = if auto_populate_gs_scores {
        persistent_profile_id.clone()
    } else {
        None
    };
    let should_auto_populate =
        auto_populate_gs_scores && auto_profile_id.is_some() && !gs_username.is_empty();
    GameplayScoreboxProfileSnapshot::new(
        display_scorebox,
        enable_groovestats && side_joined && !api_key.is_empty(),
        include_arrowcloud && side_joined,
        show_ex_score,
        api_key,
        arrowcloud_api_key,
        include_arrowcloud,
        gs_username,
        persistent_profile_id,
        auto_profile_id,
        should_auto_populate,
    )
}

#[must_use]
pub fn player_leaderboard_cache_key(
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<PlayerLeaderboardCacheKey> {
    let chart_hash = chart_hash.trim();
    if chart_hash.is_empty() || !profile_snapshot.online_active() {
        return None;
    }

    Some(PlayerLeaderboardCacheKey {
        chart_hash: chart_hash.to_string(),
        api_key: profile_snapshot.api_key.clone(),
        arrowcloud_api_key: profile_snapshot.arrowcloud_api_key.clone(),
        include_arrowcloud: profile_snapshot.include_arrowcloud,
        show_ex_score: profile_snapshot.show_ex_score,
    })
}

#[must_use]
pub fn player_leaderboard_cache_key_ref<'a>(
    chart_hash: &'a str,
    profile_snapshot: &'a GameplayScoreboxProfileSnapshot,
) -> Option<PlayerLeaderboardCacheKeyRef<'a>> {
    let chart_hash = chart_hash.trim();
    if chart_hash.is_empty() || !profile_snapshot.online_active() {
        return None;
    }
    Some(PlayerLeaderboardCacheKeyRef {
        chart_hash,
        api_key: profile_snapshot.api_key(),
        arrowcloud_api_key: profile_snapshot.arrowcloud_api_key(),
        include_arrowcloud: profile_snapshot.include_arrowcloud(),
        show_ex_score: profile_snapshot.show_ex_score,
    })
}

impl deadlib_collection::Equivalent<PlayerLeaderboardCacheKey>
    for PlayerLeaderboardCacheKeyRef<'_>
{
    fn equivalent(&self, key: &PlayerLeaderboardCacheKey) -> bool {
        self.chart_hash == key.chart_hash
            && self.api_key == key.api_key
            && self.arrowcloud_api_key == key.arrowcloud_api_key
            && self.include_arrowcloud == key.include_arrowcloud
            && self.show_ex_score == key.show_ex_score
    }
}

#[must_use]
pub fn cached_player_leaderboard_itl_self_rank(
    by_key: &PlayerLeaderboardCacheMap,
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<u32> {
    let kref = player_leaderboard_cache_key_ref(chart_hash, profile_snapshot)?;
    let entry = by_key.get(&kref)?;
    let PlayerLeaderboardCacheValue::Ready(data) = &entry.value else {
        return None;
    };
    data.itl_self_rank
}

#[must_use]
pub fn cached_player_leaderboard_srpg_self_score(
    by_key: &PlayerLeaderboardCacheMap,
    chart_hash: &str,
    profile_snapshot: &GameplayScoreboxProfileSnapshot,
) -> Option<u32> {
    let kref = player_leaderboard_cache_key_ref(chart_hash, profile_snapshot)?;
    let entry = by_key.get(&kref)?;
    let PlayerLeaderboardCacheValue::Ready(data) = &entry.value else {
        return None;
    };
    data.srpg_self_score
}

#[inline(always)]
#[must_use]
pub fn should_keep_newer_player_leaderboard_entry(
    entry: Option<&PlayerLeaderboardCacheEntry>,
    request_started_at: Instant,
) -> bool {
    entry.is_some_and(|entry| entry.refreshed_at > request_started_at)
}

#[inline(always)]
#[must_use]
pub fn player_leaderboard_request_was_invalidated(
    invalidated_after: Option<Instant>,
    request_started_at: Instant,
) -> bool {
    invalidated_after.is_some_and(|invalidated_after| request_started_at <= invalidated_after)
}

#[inline(always)]
#[must_use]
pub fn should_fetch_player_leaderboard_entry(
    entry: Option<&PlayerLeaderboardCacheEntry>,
    max_entries: usize,
    refresh_cached: bool,
    now: Instant,
) -> bool {
    let Some(entry) = entry else {
        return true;
    };
    match entry.value {
        PlayerLeaderboardCacheValue::Ready(_) => {
            if refresh_cached {
                return entry
                    .retry_after
                    .is_none_or(|retry_after| now >= retry_after);
            }
            entry.max_entries < max_entries
                && entry
                    .retry_after
                    .is_none_or(|retry_after| now >= retry_after)
        }
        PlayerLeaderboardCacheValue::Error(_) => entry
            .retry_after
            .is_none_or(|retry_after| now >= retry_after),
    }
}

#[inline(always)]
#[must_use]
pub const fn should_rerun_in_flight_player_leaderboard_fetch(
    in_flight_max_entries: usize,
    requested_max_entries: usize,
    refresh_cached: bool,
) -> bool {
    refresh_cached || requested_max_entries > in_flight_max_entries
}

#[inline(always)]
pub fn queue_player_leaderboard_refresh(
    pending_refresh: &mut HashMap<PlayerLeaderboardCacheKey, usize>,
    key: &PlayerLeaderboardCacheKey,
    requested_max_entries: usize,
) {
    if let Some(max_entries) = pending_refresh.get_mut(key) {
        *max_entries = (*max_entries).max(requested_max_entries);
    } else {
        pending_refresh.insert(key.clone(), requested_max_entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rank: u32, name: &str, is_self: bool, is_rival: bool) -> LeaderboardEntry {
        LeaderboardEntry {
            rank,
            name: name.to_string(),
            machine_tag: None,
            score: 9800.0 - f64::from(rank),
            date: String::new(),
            is_rival,
            is_self,
            is_fail: false,
        }
    }

    #[test]
    fn leaderboard_snapshots_share_cached_payloads() {
        let data = Arc::new(PlayerLeaderboardData {
            panes: vec![LeaderboardPane {
                name: "GrooveStats".to_string(),
                entries: vec![entry(1, "player", true, false)],
                is_ex: false,
                disabled: false,
                personalized: true,
                arrowcloud_kind: None,
            }],
            srpg_self_score: None,
            itl_self_score: None,
            itl_self_rank: None,
        });
        let cache_entry = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Ready(Arc::clone(&data)),
            max_entries: 5,
            refreshed_at: Instant::now(),
            retry_after: None,
        };

        let first = player_leaderboard_snapshot_from_entry(&cache_entry);
        let second = player_leaderboard_snapshot_from_entry(&cache_entry);
        assert!(Arc::ptr_eq(first.data.as_ref().unwrap(), &data));
        assert!(Arc::ptr_eq(
            first.data.as_ref().unwrap(),
            second.data.as_ref().unwrap()
        ));
    }

    #[test]
    fn runtime_retry_deadline_hides_in_flight_requests() {
        let chart_hash = format!(
            "retry-deadline-{}-{:#?}",
            std::process::id(),
            Instant::now()
        );
        let snapshot = scorebox_snapshot(
            true,
            false,
            true,
            true,
            false,
            false,
            "retry-api",
            "",
            "player",
            Some("profile".to_string()),
        );
        let key = player_leaderboard_cache_key(&chart_hash, &snapshot).unwrap();
        let now = Instant::now();
        let retry_at = now - Duration::from_millis(1);
        let generation = runtime_player_leaderboard_generation();
        runtime_seed_player_leaderboard_entry(
            key.clone(),
            PlayerLeaderboardCacheEntry {
                value: PlayerLeaderboardCacheValue::Error(Arc::from("network")),
                max_entries: 5,
                refreshed_at: now - Duration::from_secs(1),
                retry_after: Some(retry_at),
            },
        );

        assert!(runtime_player_leaderboard_generation() > generation);
        assert_eq!(
            runtime_player_leaderboard_retry_deadline(&chart_hash, &snapshot),
            Some(retry_at)
        );
        assert!(runtime_request_player_leaderboard(&key, 5, false, now).should_spawn);
        assert_eq!(
            runtime_player_leaderboard_retry_deadline(&chart_hash, &snapshot),
            None
        );

        runtime_invalidate_player_leaderboard_chart_for_api(
            snapshot.api_key(),
            &chart_hash,
            Instant::now(),
        );
    }

    #[test]
    fn leaderboard_date_formats_date_time_prefixes() {
        assert_eq!(format_leaderboard_date("2023-04-15"), "Apr 15, 2023");
        assert_eq!(
            format_leaderboard_date("2023-04-15 21:07:33"),
            "Apr 15, 2023"
        );
        assert_eq!(
            format_leaderboard_date("2023-04-15T21:07:33Z"),
            "Apr 15, 2023"
        );
    }

    #[test]
    fn leaderboard_date_handles_empty_and_invalid_values() {
        assert_eq!(format_leaderboard_date(" "), "");
        assert_eq!(format_leaderboard_date_or_placeholder(" "), "----------");
        assert_eq!(format_leaderboard_date("2023-13-01"), "2023-13-01");
        assert_eq!(format_leaderboard_date("2023-04-00"), "2023-04-00");
        assert_eq!(format_leaderboard_date("not-a-date"), "not-a-date");
    }

    #[test]
    fn scorebox_text_helpers_match_ui_policy() {
        assert_eq!(scorebox_machine_tag(Some(" abcd5 "), "fallback"), "ABCD");
        assert_eq!(scorebox_machine_tag(Some(" "), "efgh5"), "----");
        assert_eq!(scorebox_machine_tag(None, " ijkl5 "), "IJKL");

        assert_eq!(format_scorebox_score_percent(9876.0), "98.76%");
        assert_eq!(format_scorebox_score_value(9876.0), "98.76");
        assert_eq!(format_scorebox_score_percent(12000.0), "100.00%");
        assert_eq!(format_scorebox_score_value(f64::NAN), "0.00");
        assert_eq!(format_scorebox_rank(42), "42.");
    }

    #[test]
    fn prioritized_leaderboard_entries_keep_self_and_rivals_visible() {
        let mut entries = (1..=12)
            .map(|rank| entry(rank, &format!("top-{rank}"), false, false))
            .collect::<Vec<_>>();
        entries.push(entry(20, "self", true, false));
        entries.push(entry(30, "rival-a", false, true));
        entries.push(entry(40, "rival-b", false, true));

        let selected = prioritized_leaderboard_entries(entries.as_slice(), 10);
        let ranks = selected.iter().map(|entry| entry.rank).collect::<Vec<_>>();

        assert_eq!(ranks, vec![1, 2, 3, 4, 5, 6, 7, 20, 30, 40]);
    }

    #[test]
    fn neighboring_leaderboard_entries_keep_nearest_neighbors() {
        let entries = [
            entry(1, "world", false, false),
            entry(66, "far-6", false, false),
            entry(67, "far-5", false, false),
            entry(68, "far-4", false, false),
            entry(69, "near-3", false, false),
            entry(70, "near-2", false, false),
            entry(71, "near-1", false, false),
            entry(72, "self", true, false),
        ];

        let selected = neighboring_leaderboard_entry_refs(&entries, 5);
        let ranks = selected.iter().map(|entry| entry.rank).collect::<Vec<_>>();

        assert_eq!(ranks, vec![1, 69, 70, 71, 72]);
    }

    #[test]
    fn prioritized_leaderboard_entries_handles_small_caps() {
        let entries = [
            entry(1, "top", false, false),
            entry(20, "self", true, false),
            entry(30, "rival", false, true),
        ];

        assert!(prioritized_leaderboard_entries(&entries, 0).is_empty());
        let selected = prioritized_leaderboard_entries(&entries, 2);
        let ranks = selected.iter().map(|entry| entry.rank).collect::<Vec<_>>();
        assert_eq!(ranks, vec![1, 20]);
    }

    #[test]
    fn prioritized_leaderboard_refs_match_owned_selection_and_ties() {
        let entries = [
            entry(2, "rival", false, true),
            entry(1, "world", false, false),
            entry(20, "SELF", true, false),
            entry(20, "self", true, false),
            entry(3, "extra", false, false),
        ];
        let borrowed = prioritized_leaderboard_entry_refs(&entries, 4);
        let owned = prioritized_leaderboard_entries(&entries, 4);

        assert_eq!(borrowed.len(), owned.len());
        for (borrowed, owned) in borrowed.into_iter().zip(&owned) {
            assert_eq!(borrowed.rank, owned.rank);
            assert_eq!(borrowed.name, owned.name);
            assert_eq!(borrowed.is_self, owned.is_self);
            assert_eq!(borrowed.is_rival, owned.is_rival);
        }
    }

    fn pane(
        name: &str,
        is_ex: bool,
        arrowcloud_kind: Option<ArrowCloudPaneKind>,
    ) -> LeaderboardPane {
        LeaderboardPane {
            name: name.to_string(),
            entries: vec![entry(1, "score", false, false)],
            is_ex,
            disabled: false,
            personalized: true,
            arrowcloud_kind,
        }
    }

    #[test]
    fn select_music_scorebox_filter_chooses_boards_per_service() {
        let gs_itg = pane("GrooveStats", false, None);
        let gs_ex = pane("GrooveStats", true, None);
        let itl = pane("ITL 2025", false, None);
        let ac_itg = pane("ArrowCloud", false, Some(ArrowCloudPaneKind::Itg));
        let ac_ex = pane("ArrowCloud", true, Some(ArrowCloudPaneKind::Ex));
        let ac_hard_ex = pane("ArrowCloud", true, Some(ArrowCloudPaneKind::HardEx));
        let golf = pane(GOLF_LEADERBOARD_PANE_NAME, false, Some(ArrowCloudPaneKind::Golf));
        let allowed = |filter| {
            [&gs_itg, &gs_ex, &itl, &ac_itg, &ac_ex, &ac_hard_ex, &golf]
                .map(|pane| select_music_scorebox_filter_allows_pane(pane, filter))
        };
        let none = SelectMusicScoreboxFilter {
            groovestats_itg: false,
            groovestats_ex: false,
            groovestats_events: false,
            arrowcloud_regular: false,
            arrowcloud_events: false,
            golf: true,
            events_first: false,
        };
        assert!(!select_music_scorebox_filter_has_any(none));
        assert_eq!(allowed(none), [false; 7]);

        // GrooveStats boards are chosen one by one, independently of
        // ArrowCloud's boards of the same score type.
        let gs_ex_only = SelectMusicScoreboxFilter { groovestats_ex: true, ..none };
        assert_eq!(allowed(gs_ex_only), [false, true, false, false, false, false, false]);
        let gs_events = SelectMusicScoreboxFilter { groovestats_events: true, ..none };
        assert_eq!(allowed(gs_events), [false, false, true, false, false, false, false]);

        // ArrowCloud's regular boards come and go together.
        let ac_regular = SelectMusicScoreboxFilter { arrowcloud_regular: true, ..none };
        assert!(select_music_scorebox_filter_has_any(ac_regular));
        assert_eq!(allowed(ac_regular), [false, false, false, true, true, true, false]);

        // The golf board needs ArrowCloud event boards and golf features.
        let ac_events = SelectMusicScoreboxFilter { arrowcloud_events: true, ..none };
        assert_eq!(allowed(ac_events), [false, false, false, false, false, false, true]);
        let golf_off = SelectMusicScoreboxFilter { golf: false, ..ac_events };
        assert!(!select_music_scorebox_filter_has_any(golf_off));
        assert_eq!(allowed(golf_off), [false; 7]);
    }

    #[test]
    fn select_music_scorebox_filter_returns_allowed_panes() {
        let panes = [
            pane("GrooveStats", false, None),
            pane("GrooveStats", true, None),
            pane("ITL 2025", false, None),
        ];
        let filter = SelectMusicScoreboxFilter {
            groovestats_itg: false,
            groovestats_ex: true,
            groovestats_events: true,
            arrowcloud_regular: false,
            arrowcloud_events: false,
            golf: false,
            events_first: false,
        };

        let filtered = select_music_scorebox_filtered_panes(&panes, filter);
        let names = filtered
            .iter()
            .map(|pane| pane.name.as_str())
            .collect::<Vec<_>>();

        assert_eq!(names, vec!["GrooveStats", "ITL 2025"]);
        assert_eq!(scorebox_pane_kind(filtered[0]), ScoreboxPaneKind::Ex);
        assert_eq!(scorebox_pane_kind(filtered[1]), ScoreboxPaneKind::Itl);

        let events_first = SelectMusicScoreboxFilter {
            events_first: true,
            ..filter
        };
        let names = select_music_scorebox_filtered_panes(&panes, events_first)
            .iter()
            .map(|pane| pane.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["ITL 2025", "GrooveStats"]);
        let names = select_music_scorebox_pane_refs(&panes, events_first)
            .iter()
            .map(|pane| pane.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["ITL 2025", "GrooveStats"]);
    }

    #[test]
    fn preferred_primary_scorebox_pane_uses_profile_mode_then_fallbacks() {
        let gs = pane("GrooveStats", false, None);
        let ex = pane("GrooveStats", true, None);
        let itl = pane("ITL 2025", false, None);
        let only_tournament = [&itl];
        let mixed = [&itl, &gs, &ex];

        assert_eq!(
            preferred_primary_scorebox_pane(&mixed, true, false).map(scorebox_pane_kind),
            Some(ScoreboxPaneKind::Ex)
        );
        assert_eq!(
            preferred_primary_scorebox_pane(&mixed, false, false).map(scorebox_pane_kind),
            Some(ScoreboxPaneKind::Gs)
        );
        assert_eq!(
            preferred_primary_scorebox_pane(&only_tournament, true, false)
                .map(scorebox_pane_kind),
            Some(ScoreboxPaneKind::Itl)
        );
        assert!(preferred_primary_scorebox_pane(&[], true, true).is_none());
    }

    #[test]
    fn event_boards_lead_the_scorebox_when_enabled() {
        let gs = pane("GrooveStats", false, None);
        let ex = pane("GrooveStats", true, None);
        let golf = pane("Golf (ArrowCloud)", false, None);
        let srpg = pane("SRPG 9", false, None);
        let itl = pane("ITL Online 2026", true, None);
        let with_golf = [&gs, &ex, &golf];
        let two_events = [&gs, &ex, &srpg, &itl];
        for show_ex in [false, true] {
            assert_eq!(
                preferred_primary_scorebox_pane(&with_golf, show_ex, true)
                    .map(scorebox_pane_kind),
                Some(ScoreboxPaneKind::Golf)
            );
            // The service's order decides between events.
            assert_eq!(
                preferred_primary_scorebox_pane(&two_events, show_ex, true)
                    .map(scorebox_pane_kind),
                Some(ScoreboxPaneKind::Srpg)
            );
        }
        assert_eq!(
            preferred_primary_scorebox_pane(&with_golf, true, false).map(scorebox_pane_kind),
            Some(ScoreboxPaneKind::Ex)
        );
    }

    #[test]
    fn core_boards_are_never_event_boards() {
        for kind in [
            ScoreboxPaneKind::Gs,
            ScoreboxPaneKind::Ex,
            ScoreboxPaneKind::HardEx,
        ] {
            assert!(!scorebox_pane_is_event(kind));
        }
        for kind in [
            ScoreboxPaneKind::Golf,
            ScoreboxPaneKind::Itl,
            ScoreboxPaneKind::Srpg,
            ScoreboxPaneKind::Other,
        ] {
            assert!(scorebox_pane_is_event(kind));
        }
    }

    #[test]
    fn prioritize_event_panes_moves_events_first_and_keeps_each_groups_order() {
        let mut panes = vec![
            pane("GrooveStats", false, None),
            pane("ArrowCloud", false, Some(ArrowCloudPaneKind::HardEx)),
            pane("SRPG 9", false, None),
            pane("Golf (ArrowCloud)", false, None),
            pane("GrooveStats", true, None),
            pane("ITL Online 2026", true, None),
        ];
        prioritize_event_panes(&mut panes);
        let kinds: Vec<_> = panes.iter().map(scorebox_pane_kind).collect();
        assert_eq!(
            kinds,
            [
                ScoreboxPaneKind::Srpg,
                ScoreboxPaneKind::Golf,
                ScoreboxPaneKind::Itl,
                ScoreboxPaneKind::Gs,
                ScoreboxPaneKind::HardEx,
                ScoreboxPaneKind::Ex,
            ]
        );
        let mut refs: Vec<&LeaderboardPane> = panes.iter().rev().collect();
        prioritize_event_panes(&mut refs);
        assert_eq!(scorebox_pane_kind(refs[0]), ScoreboxPaneKind::Itl);
        let mut without_events =
            vec![pane("GrooveStats", true, None), pane("GrooveStats", false, None)];
        prioritize_event_panes(&mut without_events);
        assert!(without_events[0].is_ex && !without_events[1].is_ex);
    }

    #[test]
    fn player_leaderboard_cache_reuses_success_until_more_rows_are_needed() {
        let now = Instant::now();
        let ready = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Ready(Arc::new(PlayerLeaderboardData {
                panes: Vec::new(),
                srpg_self_score: None,
                itl_self_score: None,
                itl_self_rank: None,
            })),
            max_entries: 5,
            refreshed_at: now,
            retry_after: None,
        };
        assert!(!should_fetch_player_leaderboard_entry(
            Some(&ready),
            5,
            false,
            now
        ));
        assert!(!should_fetch_player_leaderboard_entry(
            Some(&ready),
            3,
            false,
            now
        ));
        assert!(should_fetch_player_leaderboard_entry(
            Some(&ready),
            10,
            false,
            now
        ));
        assert!(should_fetch_player_leaderboard_entry(
            Some(&ready),
            5,
            true,
            now
        ));

        let cooled_down_ready = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Ready(Arc::new(PlayerLeaderboardData {
                panes: Vec::new(),
                srpg_self_score: None,
                itl_self_score: None,
                itl_self_rank: None,
            })),
            max_entries: 5,
            refreshed_at: now,
            retry_after: Some(now + std::time::Duration::from_secs(10)),
        };
        assert!(!should_fetch_player_leaderboard_entry(
            Some(&cooled_down_ready),
            10,
            false,
            now
        ));
        assert!(!should_fetch_player_leaderboard_entry(
            Some(&cooled_down_ready),
            5,
            true,
            now
        ));

        let stale_error = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Error(Arc::from("boom")),
            max_entries: 5,
            refreshed_at: now - std::time::Duration::from_secs(10),
            retry_after: Some(now - std::time::Duration::from_millis(1)),
        };
        assert!(should_fetch_player_leaderboard_entry(
            Some(&stale_error),
            5,
            false,
            now
        ));
    }

    #[test]
    fn in_flight_leaderboard_fetch_reruns_for_submit_refresh() {
        assert!(!should_rerun_in_flight_player_leaderboard_fetch(
            5, 5, false
        ));
        assert!(should_rerun_in_flight_player_leaderboard_fetch(
            5, 10, false
        ));
        assert!(should_rerun_in_flight_player_leaderboard_fetch(5, 5, true));
    }

    #[test]
    fn queued_leaderboard_refresh_keeps_largest_request() {
        let key = PlayerLeaderboardCacheKey {
            chart_hash: "deadbeef".to_string(),
            api_key: "gs".to_string(),
            arrowcloud_api_key: "ac".to_string(),
            include_arrowcloud: true,
            show_ex_score: false,
        };
        let mut pending_refresh = HashMap::new();

        queue_player_leaderboard_refresh(&mut pending_refresh, &key, 5);
        queue_player_leaderboard_refresh(&mut pending_refresh, &key, 10);
        queue_player_leaderboard_refresh(&mut pending_refresh, &key, 3);

        assert_eq!(pending_refresh.get(&key), Some(&10));
    }

    #[test]
    fn runtime_leaderboard_request_plan_builds_spawn_payload() {
        let chart_hash = format!("plan-{}", std::process::id());
        let snapshot = scorebox_snapshot(
            true,
            true,
            true,
            true,
            true,
            true,
            "  gs-key  ",
            "  ac-key  ",
            "  player  ",
            Some("profile-1".to_string()),
        );

        let plan = runtime_plan_player_leaderboard_request(
            chart_hash.as_str(),
            &snapshot,
            7,
            false,
            Instant::now(),
        )
        .expect("active leaderboard should plan");

        assert!(plan.snapshot.loading);
        let fetch = plan.fetch.expect("uncached leaderboard should fetch");
        assert_eq!(fetch.key.chart_hash, chart_hash);
        assert_eq!(fetch.key.api_key, "gs-key");
        assert_eq!(fetch.key.arrowcloud_api_key, "ac-key");
        assert!(fetch.key.include_arrowcloud);
        assert!(fetch.key.show_ex_score);
        assert_eq!(fetch.gs_username, "player");
        assert_eq!(fetch.persistent_profile_id.as_deref(), Some("profile-1"));
        assert_eq!(fetch.auto_profile_id.as_deref(), Some("profile-1"));
        assert!(fetch.should_auto_populate);
        assert_eq!(fetch.max_entries, 7);

        let mut cache = runtime_lock_player_leaderboard_cache();
        cache.in_flight.remove(&fetch.key);
        cache.pending_refresh.remove(&fetch.key);
        cache.invalidated_after.remove(&fetch.key);
        cache.by_key.remove(&fetch.key);
    }

    #[test]
    fn runtime_leaderboard_fetch_job_completes_cache_and_keeps_context() {
        let chart_hash = format!("job-{}", std::process::id());
        let snapshot = scorebox_snapshot(
            true,
            true,
            true,
            true,
            true,
            true,
            "gs-key",
            "ac-key",
            "player",
            Some("profile-1".to_string()),
        );
        let fetch = runtime_plan_player_leaderboard_request(
            chart_hash.as_str(),
            &snapshot,
            5,
            false,
            Instant::now(),
        )
        .and_then(|plan| plan.fetch)
        .expect("fetch should be planned");

        let result = runtime_run_player_leaderboard_fetch(fetch, |key, username, max_entries| {
            assert_eq!(key.chart_hash, chart_hash);
            assert_eq!(username, "player");
            assert_eq!(max_entries, 5);
            Ok(PlayerLeaderboardFetchSuccess {
                data: PlayerLeaderboardData {
                    panes: Vec::new(),
                    srpg_self_score: Some(9910),
                    itl_self_score: Some(9900),
                    itl_self_rank: Some(7),
                },
                imported_score: Some("score"),
                itl_self_found: true,
            })
        });

        assert_eq!(result.gs_username, "player");
        assert_eq!(result.persistent_profile_id.as_deref(), Some("profile-1"));
        assert_eq!(result.auto_profile_id.as_deref(), Some("profile-1"));
        assert!(result.should_auto_populate);
        assert_eq!(
            result.completion.fetched_itl_self,
            Some((Some(9900), Some(7)))
        );
        assert_eq!(result.completion.fetched_srpg_self_score, Some(9910));
        assert_eq!(result.completion.fetched_imported_score, Some("score"));

        let mut cache = runtime_lock_player_leaderboard_cache();
        cache.in_flight.remove(&result.key);
        cache.pending_refresh.remove(&result.key);
        cache.invalidated_after.remove(&result.key);
        cache.by_key.remove(&result.key);
    }

    #[test]
    fn runtime_leaderboard_request_plan_rejects_zero_rows() {
        let snapshot = scorebox_snapshot(
            true, true, true, true, true, true, "gs", "ac", "player", None,
        );

        assert!(
            runtime_plan_player_leaderboard_request(
                "deadbeef",
                &snapshot,
                0,
                false,
                Instant::now(),
            )
            .is_none()
        );
    }

    #[test]
    fn newer_player_leaderboard_entry_blocks_older_fetch_result() {
        let newer_entry = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Ready(Arc::new(PlayerLeaderboardData {
                panes: Vec::new(),
                srpg_self_score: None,
                itl_self_score: None,
                itl_self_rank: None,
            })),
            max_entries: 0,
            refreshed_at: Instant::now(),
            retry_after: None,
        };
        let older_request_started_at = Instant::now() - std::time::Duration::from_millis(1);
        assert!(should_keep_newer_player_leaderboard_entry(
            Some(&newer_entry),
            older_request_started_at,
        ));

        let older_entry = PlayerLeaderboardCacheEntry {
            value: PlayerLeaderboardCacheValue::Ready(Arc::new(PlayerLeaderboardData {
                panes: Vec::new(),
                srpg_self_score: None,
                itl_self_score: None,
                itl_self_rank: None,
            })),
            max_entries: 0,
            refreshed_at: Instant::now() - std::time::Duration::from_secs(1),
            retry_after: None,
        };
        assert!(!should_keep_newer_player_leaderboard_entry(
            Some(&older_entry),
            Instant::now(),
        ));
    }

    #[test]
    fn leaderboard_fetch_completion_stores_ready_data_and_effects() {
        let key = PlayerLeaderboardCacheKey {
            chart_hash: "deadbeef".to_string(),
            api_key: "gs".to_string(),
            arrowcloud_api_key: "ac".to_string(),
            include_arrowcloud: true,
            show_ex_score: false,
        };
        let request_started_at = Instant::now();
        let refresh_finished_at = request_started_at + std::time::Duration::from_millis(5);
        let mut cache = PlayerLeaderboardCacheState::default();
        cache.in_flight.insert(key.clone(), 5);

        let completion = cache.complete_fetch(
            &key,
            5,
            request_started_at,
            refresh_finished_at,
            std::time::Duration::from_secs(10),
            Ok(PlayerLeaderboardFetchSuccess {
                data: PlayerLeaderboardData {
                    panes: Vec::new(),
                    srpg_self_score: Some(9910),
                    itl_self_score: Some(9900),
                    itl_self_rank: Some(7),
                },
                imported_score: Some("score"),
                itl_self_found: true,
            }),
            true,
            true,
        );

        assert_eq!(completion.fetched_itl_self, Some((Some(9900), Some(7))));
        assert_eq!(completion.fetched_srpg_self_score, Some(9910));
        assert_eq!(completion.fetched_imported_score, Some("score"));
        assert!(completion.queued_fetch.is_none());
        assert!(cache.in_flight.is_empty());
        assert!(matches!(
            cache.by_key.get(&key).map(|entry| &entry.value),
            Some(PlayerLeaderboardCacheValue::Ready(data))
                if data.srpg_self_score == Some(9910)
        ));
    }

    #[test]
    fn leaderboard_fetch_completion_keeps_stale_ready_on_error() {
        let key = PlayerLeaderboardCacheKey {
            chart_hash: "deadbeef".to_string(),
            api_key: "gs".to_string(),
            arrowcloud_api_key: String::new(),
            include_arrowcloud: false,
            show_ex_score: false,
        };
        let request_started_at = Instant::now();
        let refresh_finished_at = request_started_at + std::time::Duration::from_millis(5);
        let retry = std::time::Duration::from_secs(10);
        let mut cache = PlayerLeaderboardCacheState::default();
        cache.in_flight.insert(key.clone(), 5);
        cache.by_key.insert(
            key.clone(),
            PlayerLeaderboardCacheEntry {
                value: PlayerLeaderboardCacheValue::Ready(Arc::new(PlayerLeaderboardData {
                    panes: Vec::new(),
                    srpg_self_score: Some(9910),
                    itl_self_score: None,
                    itl_self_rank: None,
                })),
                max_entries: 5,
                refreshed_at: request_started_at - std::time::Duration::from_secs(1),
                retry_after: None,
            },
        );

        let completion = cache.complete_fetch::<&str>(
            &key,
            5,
            request_started_at,
            refresh_finished_at,
            retry,
            Err("network".to_string()),
            true,
            true,
        );

        assert!(completion.fetched_itl_self.is_none());
        assert!(completion.fetched_imported_score.is_none());
        let entry = cache.by_key.get(&key).unwrap();
        assert!(matches!(entry.value, PlayerLeaderboardCacheValue::Ready(_)));
        assert_eq!(entry.refreshed_at, refresh_finished_at);
        assert_eq!(entry.retry_after, Some(refresh_finished_at + retry));
    }

    #[test]
    fn leaderboard_fetch_completion_queues_pending_refresh() {
        let key = PlayerLeaderboardCacheKey {
            chart_hash: "deadbeef".to_string(),
            api_key: "gs".to_string(),
            arrowcloud_api_key: String::new(),
            include_arrowcloud: false,
            show_ex_score: false,
        };
        let request_started_at = Instant::now();
        let mut cache = PlayerLeaderboardCacheState::default();
        cache.in_flight.insert(key.clone(), 5);
        cache.pending_refresh.insert(key.clone(), 10);

        let completion = cache.complete_fetch::<&str>(
            &key,
            5,
            request_started_at,
            request_started_at + std::time::Duration::from_millis(5),
            std::time::Duration::from_secs(10),
            Err("network".to_string()),
            false,
            false,
        );

        let queued = completion.queued_fetch.expect("queued refresh");
        assert_eq!(queued.key, key);
        assert_eq!(queued.max_entries, 10);
        assert_eq!(cache.in_flight.get(&queued.key), Some(&10));
        assert!(cache.pending_refresh.is_empty());
    }
}


#[cfg(test)]
mod golf_tests {
    use super::*;

    #[test]
    fn golf_board_type_maps_to_the_golf_pane() {
        assert_eq!(arrowcloud_pane_kind_from_type("Golf"), Some(ArrowCloudPaneKind::Golf));
        let pane = arrowcloud_leaderboard_pane(ArrowCloudPaneKind::Golf, Vec::new(), true);
        assert_eq!(pane.name, GOLF_LEADERBOARD_PANE_NAME);
        assert!(pane.is_arrowcloud());
        assert!(!pane.is_ex);
        assert!(!pane.is_hard_ex());
        assert_eq!(scorebox_pane_kind(&pane), ScoreboxPaneKind::Golf);
    }

    #[test]
    fn golf_entries_store_raw_strokes_instead_of_percents() {
        let entry = arrowcloud_golf_leaderboard_entry(1, "ACE".into(), 3.82, String::new(), true, false);
        assert_eq!(entry.score, 3820.0, "displayed strokes become raw strokes, never a clamped percent");
        assert!(entry.is_self);
        let invalid = arrowcloud_golf_leaderboard_entry(2, "NaN".into(), f64::NAN, String::new(), false, false);
        assert_eq!(invalid.score, 0.0);
        let negative = arrowcloud_golf_leaderboard_entry(3, "Neg".into(), -1.0, String::new(), false, false);
        assert_eq!(negative.score, 0.0);
    }
    #[test]
    fn golf_board_requires_explicit_filter_selection() {
        let panes = [LeaderboardPane { name: "Golf (ArrowCloud)".into(), entries: Vec::new(), is_ex: false, disabled: false, personalized: false, arrowcloud_kind: None }];
        let mut filter = SelectMusicScoreboxFilter::default();
        assert!(select_music_scorebox_pane_refs(&panes, filter).is_empty());
        filter.golf = true;
        assert_eq!(select_music_scorebox_pane_refs(&panes, filter).len(), 1);
        filter.arrowcloud_events = false;
        assert!(select_music_scorebox_pane_refs(&panes, filter).is_empty());
        assert_eq!(scorebox_pane_kind(&panes[0]), ScoreboxPaneKind::Golf);
        assert!(!panes[0].is_hard_ex());
    }
}
