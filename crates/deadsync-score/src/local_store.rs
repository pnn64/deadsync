use deadlib_hash::{FxBuildHasher, FxHashMap};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::fs;
use std::hash::BuildHasher;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::leaderboard::{machine_leaderboard_entry, machine_replay_entry};
use crate::{
    ArrowCloudScores, CachedScore, Grade, GsScoreEntry, LeaderboardEntry, LocalScoreEntry,
    LocalScoreHeader, LocalScoreIndex, MachineBest, MachineBestScalar, MachineLeaderboardPlay,
    MachineLocalScoreBests, MachineReplayEntry, MachineReplayPlay, decode_gs_score_entry,
    decode_local_score_entry, decode_local_score_header, decode_local_score_index,
    encode_gs_score_entry, encode_local_score_entry, encode_local_score_index, fix_gs_cached_score,
    grade_from_code, gs_score_entry_from_cached, is_better_itg, parse_score_file_name,
    score_file_shard, update_local_score_index,
};

#[derive(Debug)]
pub enum ScoreStoreWriteStatus {
    SkippedDuplicate,
    Written(PathBuf),
}

#[derive(Debug)]
pub enum ScoreStoreWriteError {
    CreateDir {
        dir: PathBuf,
        error: std::io::Error,
    },
    Encode {
        chart_hash: String,
    },
    WriteFile {
        path: PathBuf,
        error: std::io::Error,
    },
    CommitFile {
        path: PathBuf,
        tmp_path: PathBuf,
        error: std::io::Error,
    },
}

#[derive(Debug)]
pub enum ScoreIndexWriteError {
    CreateDir {
        dir: PathBuf,
        error: std::io::Error,
    },
    Encode {
        path: PathBuf,
    },
    WriteTemp {
        tmp_path: PathBuf,
        error: std::io::Error,
    },
    Commit {
        path: PathBuf,
        tmp_path: PathBuf,
        error: std::io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreProfilePaths {
    profile_dir: PathBuf,
}

#[derive(Debug)]
pub struct GsScoreCacheLoad {
    pub by_chart: FxHashMap<String, CachedScore>,
    pub write_error: Option<ScoreIndexWriteError>,
}

#[derive(Debug)]
pub struct LocalScoreCacheLoad {
    pub index: LocalScoreIndex,
    pub best_itg_count: usize,
    pub best_ex_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocalScoreAppendRecord {
    pub path: PathBuf,
    pub header: LocalScoreHeader,
    pub cached_score: CachedScore,
}

impl ScoreProfilePaths {
    #[inline(always)]
    pub fn new(profile_dir: impl Into<PathBuf>) -> Self {
        Self {
            profile_dir: profile_dir.into(),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }

    #[inline(always)]
    #[must_use]
    pub fn scores_dir(&self) -> PathBuf {
        self.score_path(&["scores"])
    }

    #[inline(always)]
    #[must_use]
    pub fn gs_dir(&self) -> PathBuf {
        self.score_path(&["scores", "gs"])
    }

    #[inline(always)]
    #[must_use]
    pub fn gs_chart_dir(&self, chart_hash: &str) -> PathBuf {
        self.score_path(&["scores", "gs", score_file_shard(chart_hash)])
    }

    #[inline(always)]
    #[must_use]
    pub fn gs_index_path(&self) -> PathBuf {
        self.score_path(&["scores", "gs", "index.bin"])
    }

    #[inline(always)]
    #[must_use]
    pub fn ac_dir(&self) -> PathBuf {
        self.score_path(&["scores", "ac"])
    }

    #[inline(always)]
    #[must_use]
    pub fn ac_index_path(&self) -> PathBuf {
        self.score_path(&["scores", "ac", "index.bin"])
    }

    #[inline(always)]
    #[must_use]
    pub fn local_dir(&self) -> PathBuf {
        self.score_path(&["scores", "local"])
    }

    #[inline(always)]
    #[must_use]
    pub fn local_index_path(&self) -> PathBuf {
        self.score_path(&["scores", "local", "index.bin"])
    }

    #[inline]
    fn score_path(&self, components: &[&str]) -> PathBuf {
        let mut path = self.profile_dir.clone();
        path.reserve_exact(components.iter().map(|part| part.len() + 1).sum());
        for component in components {
            path.push(component);
        }
        path
    }
}

fn write_index_file<T: bincode::Encode>(
    path: &Path,
    value: &T,
) -> Result<(), ScoreIndexWriteError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent).map_err(|error| ScoreIndexWriteError::CreateDir {
        dir: parent.to_path_buf(),
        error,
    })?;
    let buf = bincode::encode_to_vec(value, bincode::config::standard()).map_err(|_| {
        ScoreIndexWriteError::Encode {
            path: path.to_path_buf(),
        }
    })?;
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, buf).map_err(|error| ScoreIndexWriteError::WriteTemp {
        tmp_path: tmp_path.clone(),
        error,
    })?;
    if let Err(error) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ScoreIndexWriteError::Commit {
            path: path.to_path_buf(),
            tmp_path,
            error,
        });
    }
    Ok(())
}

#[must_use]
pub fn load_gs_score_index_file(path: &Path) -> Option<(FxHashMap<String, CachedScore>, bool)> {
    let bytes = fs::read(path).ok()?;
    let (mut by_chart, _) = bincode::decode_from_slice::<FxHashMap<String, CachedScore>, _>(
        &bytes,
        bincode::config::standard(),
    )
    .ok()?;
    let mut changed = false;
    for score in by_chart.values_mut() {
        let fixed = fix_gs_cached_score(*score);
        changed |= fixed != *score;
        *score = fixed;
    }
    Some((by_chart, changed))
}

pub fn save_gs_score_index_file<S: BuildHasher>(
    path: &Path,
    by_chart: &HashMap<String, CachedScore, S>,
) -> Result<(), ScoreIndexWriteError> {
    write_index_file(path, by_chart)
}

#[must_use]
pub fn load_gs_score_index_or_scan(
    paths: &ScoreProfilePaths,
) -> (FxHashMap<String, CachedScore>, Option<ScoreIndexWriteError>) {
    let index_path = paths.gs_index_path();
    if let Some((by_chart, changed)) = load_gs_score_index_file(&index_path) {
        let write_error = changed
            .then(|| save_gs_score_index_file(&index_path, &by_chart).err())
            .flatten();
        return (by_chart, write_error);
    }

    let scanned = best_gs_scores_from_dir(&paths.gs_dir());
    let write_error = save_gs_score_index_file(&index_path, &scanned).err();
    (scanned, write_error)
}

#[must_use]
pub fn load_gs_score_cache_from_paths(paths: &ScoreProfilePaths) -> GsScoreCacheLoad {
    let (by_chart, write_error) = load_gs_score_index_or_scan(paths);
    GsScoreCacheLoad {
        by_chart,
        write_error,
    }
}

#[must_use]
pub fn load_ac_score_index_file(path: &Path) -> Option<FxHashMap<String, ArrowCloudScores>> {
    let bytes = fs::read(path).ok()?;
    let (by_chart, _) = bincode::decode_from_slice::<FxHashMap<String, ArrowCloudScores>, _>(
        &bytes,
        bincode::config::standard(),
    )
    .ok()?;
    Some(by_chart)
}

pub fn save_ac_score_index_file<S: BuildHasher>(
    path: &Path,
    by_chart: &HashMap<String, ArrowCloudScores, S>,
) -> Result<(), ScoreIndexWriteError> {
    write_index_file(path, by_chart)
}

#[must_use]
pub fn load_ac_score_index_for_profile(
    paths: &ScoreProfilePaths,
) -> FxHashMap<String, ArrowCloudScores> {
    load_ac_score_index_file(&paths.ac_index_path()).unwrap_or_default()
}

#[must_use]
pub fn load_local_score_index_file(path: &Path) -> Option<LocalScoreIndex> {
    let bytes = fs::read(path).ok()?;
    decode_local_score_index(&bytes)
}

pub fn save_local_score_index_file(
    path: &Path,
    index: &LocalScoreIndex,
) -> Result<(), ScoreIndexWriteError> {
    let Some(buf) = encode_local_score_index(index) else {
        return Err(ScoreIndexWriteError::Encode {
            path: path.to_path_buf(),
        });
    };
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent).map_err(|error| ScoreIndexWriteError::CreateDir {
        dir: parent.to_path_buf(),
        error,
    })?;
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, buf).map_err(|error| ScoreIndexWriteError::WriteTemp {
        tmp_path: tmp_path.clone(),
        error,
    })?;
    if let Err(error) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ScoreIndexWriteError::Commit {
            path: path.to_path_buf(),
            tmp_path,
            error,
        });
    }
    Ok(())
}

#[must_use]
pub fn load_local_score_cache_from_paths(paths: &ScoreProfilePaths) -> LocalScoreCacheLoad {
    let index = load_local_score_index_from_root(&paths.local_dir());
    LocalScoreCacheLoad {
        best_itg_count: index.best_itg.len(),
        best_ex_count: index.best_ex.len(),
        index,
    }
}

// Local stores accept files at the root and exactly one directory level below.
// A regular file needs only its name; full paths are needed for directories
// and for following symlinks with the same semantics as Path::is_file/is_dir.
fn visit_local_score_files(dir: &Path, descend: bool, visitor: &mut impl FnMut(&std::ffi::OsStr)) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_file() {
            visitor(&entry.file_name());
        } else if kind.is_dir() {
            if descend {
                visit_local_score_files(&entry.path(), false, visitor);
            }
        } else if kind.is_symlink() {
            let path = entry.path();
            if path.is_file() {
                visitor(&entry.file_name());
            } else if descend && path.is_dir() {
                visit_local_score_files(&path, false, visitor);
            }
        }
    }
}

#[must_use]
pub fn total_local_score_bins_in_root(root: &Path) -> u32 {
    if !root.is_dir() {
        return 0;
    }
    let mut total = 0u32;
    visit_local_score_files(root, true, &mut |name| {
        if Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
        {
            total = total.saturating_add(1);
        }
    });
    total
}

type FxMap<K, V> = HashMap<K, V, FxBuildHasher>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayedChartHistory {
    pub recent_chart_hashes: Vec<String>,
    pub played_chart_counts: Vec<(String, u32)>,
}

#[derive(Clone, Copy)]
struct ChartPlayHistory {
    latest_ms: i64,
    count: u32,
}

fn note_recent<S: BuildHasher>(
    latest_by_chart: &mut HashMap<String, i64, S>,
    chart_hash: &str,
    played_at_ms: i64,
) {
    match latest_by_chart.get_mut(chart_hash) {
        Some(existing) => *existing = (*existing).max(played_at_ms),
        None => {
            latest_by_chart.insert(chart_hash.to_owned(), played_at_ms);
        }
    }
}

fn note_count<S: BuildHasher>(counts_by_chart: &mut HashMap<String, u32, S>, chart_hash: &str) {
    match counts_by_chart.get_mut(chart_hash) {
        Some(count) => *count = count.saturating_add(1),
        None => {
            counts_by_chart.insert(chart_hash.to_owned(), 1);
        }
    }
}

fn note_history(history_by_chart: &mut FxMap<String, ChartPlayHistory>, name: &str) {
    let Some((chart_hash, played_at_ms)) = parse_score_file_name(name) else {
        return;
    };
    match history_by_chart.get_mut(chart_hash) {
        Some(history) => {
            history.latest_ms = history.latest_ms.max(played_at_ms);
            history.count = history.count.saturating_add(1);
        }
        None => {
            history_by_chart.insert(
                chart_hash.to_owned(),
                ChartPlayHistory {
                    latest_ms: played_at_ms,
                    count: 1,
                },
            );
        }
    }
}

pub fn collect_recent_local_plays_in_root<S: BuildHasher>(
    root: &Path,
    latest_by_chart: &mut HashMap<String, i64, S>,
) {
    visit_local_score_files(root, true, &mut |name| {
        if let Some((hash, time)) = name.to_str().and_then(parse_score_file_name) {
            note_recent(latest_by_chart, hash, time);
        }
    });
}

fn collect_local_history_in_root(
    root: &Path,
    history_by_chart: &mut FxMap<String, ChartPlayHistory>,
) {
    visit_local_score_files(root, true, &mut |name| {
        if let Some(name) = name.to_str() {
            note_history(history_by_chart, name);
        }
    });
}

fn rank_recent<S: BuildHasher>(latest_by_chart: HashMap<String, i64, S>) -> Vec<String> {
    let mut ranked: Vec<(i64, String)> = latest_by_chart
        .into_iter()
        .map(|(chart_hash, played_at_ms)| (played_at_ms, chart_hash))
        .collect();
    ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked
        .into_iter()
        .map(|(_, chart_hash)| chart_hash)
        .collect()
}

fn rank_counts<S: BuildHasher>(counts_by_chart: HashMap<String, u32, S>) -> Vec<(String, u32)> {
    let mut ranked: Vec<(String, u32)> = counts_by_chart.into_iter().collect();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked
}

fn rank_history(history_by_chart: FxMap<String, ChartPlayHistory>) -> PlayedChartHistory {
    let mut recent: Vec<(String, ChartPlayHistory)> = history_by_chart.into_iter().collect();
    let mut played_chart_counts = Vec::with_capacity(recent.len());
    for (chart_hash, history) in &recent {
        played_chart_counts.push((chart_hash.clone(), history.count));
    }
    played_chart_counts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    recent.sort_unstable_by(|a, b| {
        b.1.latest_ms
            .cmp(&a.1.latest_ms)
            .then_with(|| a.0.cmp(&b.0))
    });
    PlayedChartHistory {
        recent_chart_hashes: recent
            .into_iter()
            .map(|(chart_hash, _)| chart_hash)
            .collect(),
        played_chart_counts,
    }
}

#[must_use]
pub fn recent_played_chart_hashes_in_root(root: &Path) -> Vec<String> {
    if !root.is_dir() {
        return Vec::new();
    }

    let mut latest_by_chart = FxMap::default();
    collect_recent_local_plays_in_root(root, &mut latest_by_chart);
    rank_recent(latest_by_chart)
}

#[must_use]
pub fn recent_played_chart_hashes_in_profiles_root(profiles_root: &Path) -> Vec<String> {
    let Ok(read_dir) = fs::read_dir(profiles_root) else {
        return Vec::new();
    };

    let mut latest_by_chart = FxMap::default();
    for entry in read_dir.flatten() {
        let profile_dir = entry.path();
        if !profile_dir.is_dir() {
            continue;
        }
        let local_root = profile_dir.join("scores").join("local");
        if local_root.is_dir() {
            collect_recent_local_plays_in_root(&local_root, &mut latest_by_chart);
        }
    }

    rank_recent(latest_by_chart)
}

pub fn collect_local_play_counts_in_root<S: BuildHasher>(
    root: &Path,
    counts_by_chart: &mut HashMap<String, u32, S>,
) {
    visit_local_score_files(root, true, &mut |name| {
        if let Some((hash, _)) = name.to_str().and_then(parse_score_file_name) {
            note_count(counts_by_chart, hash);
        }
    });
}

#[must_use]
pub fn played_chart_counts_in_root(root: &Path) -> Vec<(String, u32)> {
    if !root.is_dir() {
        return Vec::new();
    }

    let mut counts_by_chart = FxMap::default();
    collect_local_play_counts_in_root(root, &mut counts_by_chart);
    rank_counts(counts_by_chart)
}

#[must_use]
pub fn played_chart_counts_in_profiles_root(profiles_root: &Path) -> Vec<(String, u32)> {
    let Ok(read_dir) = fs::read_dir(profiles_root) else {
        return Vec::new();
    };

    let mut counts_by_chart = FxMap::default();
    for entry in read_dir.flatten() {
        let profile_dir = entry.path();
        if !profile_dir.is_dir() {
            continue;
        }
        let local_root = profile_dir.join("scores").join("local");
        if local_root.is_dir() {
            collect_local_play_counts_in_root(&local_root, &mut counts_by_chart);
        }
    }

    rank_counts(counts_by_chart)
}

#[must_use]
pub fn played_chart_history_in_root(root: &Path) -> PlayedChartHistory {
    if !root.is_dir() {
        return PlayedChartHistory::default();
    }
    let mut history_by_chart = FxMap::default();
    collect_local_history_in_root(root, &mut history_by_chart);
    rank_history(history_by_chart)
}

#[must_use]
pub fn played_chart_history_in_profiles_root(profiles_root: &Path) -> PlayedChartHistory {
    let Ok(read_dir) = fs::read_dir(profiles_root) else {
        return PlayedChartHistory::default();
    };
    let mut history_by_chart = FxMap::default();
    for entry in read_dir.flatten() {
        let profile_dir = entry.path();
        if !profile_dir.is_dir() {
            continue;
        }
        let local_root = profile_dir.join("scores").join("local");
        if local_root.is_dir() {
            collect_local_history_in_root(&local_root, &mut history_by_chart);
        }
    }
    rank_history(history_by_chart)
}

#[must_use]
pub fn read_local_score_header(path: &Path) -> Option<LocalScoreHeader> {
    let mut buf = Vec::with_capacity(1024);
    read_local_score_header_into(path, &mut buf)
}

fn read_local_score_header_into(path: &Path, buf: &mut Vec<u8>) -> Option<LocalScoreHeader> {
    let file = fs::File::open(path).ok()?;
    buf.clear();
    if file.take(1024).read_to_end(buf).is_err() || buf.is_empty() {
        return None;
    }
    decode_local_score_header(buf)
}

#[must_use]
pub fn read_local_score_entry(path: &Path) -> Option<LocalScoreEntry> {
    let bytes = fs::read(path).ok()?;
    decode_local_score_entry(&bytes)
}

pub fn scan_local_scores_dir(dir: &Path, index: &mut LocalScoreIndex) {
    let mut buf = Vec::with_capacity(1024);
    scan_local_scores_dir_into(dir, index, &mut buf);
}

fn scan_local_scores_dir_into(dir: &Path, index: &mut LocalScoreIndex, buf: &mut Vec<u8>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for item in read_dir.flatten() {
        let path = item.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((chart_hash, _played_at_ms)) = parse_score_file_name(name) else {
            continue;
        };
        if !item
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Some(header) = read_local_score_header_into(&path, buf) else {
            continue;
        };

        update_local_score_index(index, chart_hash, &header);
    }
}

#[must_use]
pub fn load_local_score_index_from_root(root: &Path) -> LocalScoreIndex {
    if !root.is_dir() {
        return LocalScoreIndex::default();
    }
    let index_path = root.join("index.bin");
    if let Some(index) = load_local_score_index_file(&index_path) {
        return index;
    }

    let mut index = LocalScoreIndex::default();

    let mut buf = Vec::with_capacity(1024);
    scan_local_scores_dir_into(root, &mut index, &mut buf);
    let Ok(read_dir) = fs::read_dir(root) else {
        return index;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && path.is_dir()))
        {
            scan_local_scores_dir_into(&path, &mut index, &mut buf);
        }
    }

    let _ = save_local_score_index_file(&index_path, &index);
    index
}

pub fn push_local_leaderboard_plays_from_dir(
    dir: &Path,
    chart_hash: &str,
    name: &str,
    machine_tag: Option<&str>,
    out: &mut Vec<MachineLeaderboardPlay>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((file_hash, played_at_ms)) = parse_score_file_name(file_name) else {
            continue;
        };
        if file_hash != chart_hash {
            continue;
        }
        // Regular files use the type from directory enumeration; links retain
        // the existing follow-target behavior. Other charts need neither.
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Some(header) = read_local_score_header(&path) else {
            continue;
        };
        out.push(MachineLeaderboardPlay {
            name: name.to_string(),
            machine_tag: machine_tag.map(str::to_string),
            score_percent: header.score_percent,
            played_at_ms,
            is_fail: grade_from_code(header.grade_code) == Grade::Failed
                || header.fail_time.is_some(),
        });
    }
}

pub fn push_local_replay_plays_from_dir(
    dir: &Path,
    chart_hash: &str,
    initials: &str,
    out: &mut Vec<MachineReplayPlay>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((file_hash, played_at_ms)) = parse_score_file_name(name) else {
            continue;
        };
        if file_hash != chart_hash {
            continue;
        }
        // Regular files use the type from directory enumeration; links retain
        // the existing follow-target behavior. Other charts need neither.
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Some(full) = read_local_score_entry(&path) else {
            continue;
        };
        out.push(MachineReplayPlay {
            initials: initials.to_string(),
            score_percent: full.score_percent,
            played_at_ms,
            is_fail: grade_from_code(full.grade_code) == Grade::Failed || full.fail_time.is_some(),
            replay_beat0_time_ns: full.beat0_time_ns,
            replay: full.replay,
        });
    }
}

#[derive(Clone, Debug)]
pub struct LocalScoreProfileSource {
    pub root: PathBuf,
    pub initials: String,
    pub display_name: String,
}

#[must_use]
pub fn machine_local_score_bests_from_profiles(
    profiles: &[LocalScoreProfileSource],
) -> MachineLocalScoreBests {
    let mut best = MachineLocalScoreBests::default();
    for profile in profiles {
        let idx = load_local_score_index_from_root(&profile.root);
        for (chart_hash, score) in idx.best_itg {
            match best.itg.get_mut(&chart_hash) {
                Some(existing) => {
                    if is_better_itg(&score, &existing.score) {
                        existing.score = score;
                        existing.initials.clone_from(&profile.initials);
                    }
                }
                None => {
                    best.itg.insert(
                        chart_hash,
                        MachineBest {
                            score,
                            initials: profile.initials.clone(),
                        },
                    );
                }
            }
        }
        merge_machine_scalars(&mut best.ex, idx.best_ex, profile.initials.as_str());
        merge_machine_scalars(
            &mut best.hard_ex,
            idx.best_hard_ex,
            profile.initials.as_str(),
        );
    }
    best
}

fn merge_machine_scalars(
    machine: &mut HashMap<String, MachineBestScalar>,
    profile: FxHashMap<String, crate::LocalScoreBestScalar>,
    initials: &str,
) {
    for (chart_hash, score) in profile {
        match machine.get_mut(&chart_hash) {
            Some(existing)
                if crate::is_better_scalar_score(
                    score.grade,
                    score.percent,
                    existing.score.grade,
                    existing.score.percent,
                ) =>
            {
                existing.score = score;
                existing.initials = initials.to_string();
            }
            Some(_) => {}
            None => {
                machine.insert(
                    chart_hash,
                    MachineBestScalar {
                        score,
                        initials: initials.to_string(),
                    },
                );
            }
        }
    }
}

struct LocalLeaderboardCandidate<'a> {
    name: &'a str,
    machine_tag: Option<&'a str>,
    score_percent: f64,
    played_at_ms: i64,
    is_fail: bool,
    ordinal: usize,
}

fn compare_local_leaderboard_candidates(
    a: &LocalLeaderboardCandidate<'_>,
    b: &LocalLeaderboardCandidate<'_>,
) -> Ordering {
    b.score_percent
        .partial_cmp(&a.score_percent)
        .unwrap_or(Ordering::Equal)
        .then_with(|| b.played_at_ms.cmp(&a.played_at_ms))
        .then_with(|| a.name.cmp(b.name))
        .then_with(|| a.machine_tag.cmp(&b.machine_tag))
        .then_with(|| a.ordinal.cmp(&b.ordinal))
}

fn truncate_to_best<T>(values: &mut Vec<T>, max_entries: usize, compare: fn(&T, &T) -> Ordering) {
    if values.len() <= max_entries {
        return;
    }
    values.select_nth_unstable_by(max_entries, compare);
    values.truncate(max_entries);
}

fn candidate_capacity(max_entries: usize) -> usize {
    max_entries.saturating_mul(2).min(1024)
}

#[allow(clippy::too_many_arguments)]
fn push_local_leaderboard_candidates_from_dir<'a>(
    dir: &Path,
    chart_hash: &str,
    name: &'a str,
    machine_tag: Option<&'a str>,
    max_entries: usize,
    include_failed: bool,
    header_buf: &mut Vec<u8>,
    next_ordinal: &mut usize,
    out: &mut Vec<LocalLeaderboardCandidate<'a>>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((file_hash, played_at_ms)) = parse_score_file_name(file_name) else {
            continue;
        };
        if file_hash != chart_hash {
            continue;
        }
        // Regular files use the type from directory enumeration; links retain
        // the existing follow-target behavior. Other charts need neither.
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Some(header) = read_local_score_header_into(&path, header_buf) else {
            continue;
        };
        let is_fail =
            grade_from_code(header.grade_code) == Grade::Failed || header.fail_time.is_some();
        if is_fail && !include_failed {
            continue;
        }
        out.push(LocalLeaderboardCandidate {
            name,
            machine_tag,
            score_percent: header.score_percent,
            played_at_ms,
            is_fail,
            ordinal: *next_ordinal,
        });
        *next_ordinal = next_ordinal.saturating_add(1);

        if out.len() > max_entries.saturating_mul(2) {
            truncate_to_best(out, max_entries, compare_local_leaderboard_candidates);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_local_leaderboard_candidates_from_root<'a>(
    root: &Path,
    chart_hash: &str,
    name: &'a str,
    machine_tag: Option<&'a str>,
    max_entries: usize,
    include_failed: bool,
    header_buf: &mut Vec<u8>,
    next_ordinal: &mut usize,
    out: &mut Vec<LocalLeaderboardCandidate<'a>>,
) {
    push_local_leaderboard_candidates_from_dir(
        root,
        chart_hash,
        name,
        machine_tag,
        max_entries,
        include_failed,
        header_buf,
        next_ordinal,
        out,
    );
    push_local_leaderboard_candidates_from_dir(
        &local_score_shard_dir(root, chart_hash),
        chart_hash,
        name,
        machine_tag,
        max_entries,
        include_failed,
        header_buf,
        next_ordinal,
        out,
    );
}

fn local_leaderboard_entries(
    mut candidates: Vec<LocalLeaderboardCandidate<'_>>,
    max_entries: usize,
) -> Vec<LeaderboardEntry> {
    truncate_to_best(
        &mut candidates,
        max_entries,
        compare_local_leaderboard_candidates,
    );
    candidates.sort_unstable_by(compare_local_leaderboard_candidates);

    let mut entries = Vec::with_capacity(candidates.len());
    for (index, candidate) in candidates.into_iter().enumerate() {
        entries.push(machine_leaderboard_entry(
            (index as u32).saturating_add(1),
            MachineLeaderboardPlay {
                name: candidate.name.to_owned(),
                machine_tag: candidate.machine_tag.map(str::to_owned),
                score_percent: candidate.score_percent,
                played_at_ms: candidate.played_at_ms,
                is_fail: candidate.is_fail,
            },
        ));
    }
    entries
}

struct LocalReplayCandidate<'a> {
    initials: &'a str,
    path: PathBuf,
    score_percent: f64,
    played_at_ms: i64,
    ordinal: usize,
}

fn compare_local_replay_candidates(
    a: &LocalReplayCandidate<'_>,
    b: &LocalReplayCandidate<'_>,
) -> Ordering {
    b.score_percent
        .partial_cmp(&a.score_percent)
        .unwrap_or(Ordering::Equal)
        .then_with(|| b.played_at_ms.cmp(&a.played_at_ms))
        .then_with(|| a.initials.cmp(b.initials))
        .then_with(|| a.ordinal.cmp(&b.ordinal))
}

// Constructed only for candidates without NaN scores, for which the existing
// score/date/name/ordinal comparison is a total order. Reverse for best-first pop.
struct BestReplayCandidate<'a>(LocalReplayCandidate<'a>);

impl PartialEq for BestReplayCandidate<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for BestReplayCandidate<'_> {}

impl PartialOrd for BestReplayCandidate<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BestReplayCandidate<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_local_replay_candidates(&other.0, &self.0)
    }
}

enum OrderedReplayCandidates<'a> {
    Sorted(std::vec::IntoIter<LocalReplayCandidate<'a>>),
    Heap {
        candidates: BinaryHeap<BestReplayCandidate<'a>>,
        remaining_before_sort: usize,
    },
}

impl<'a> Iterator for OrderedReplayCandidates<'a> {
    type Item = LocalReplayCandidate<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Sorted(candidates) => candidates.next(),
            Self::Heap {
                remaining_before_sort: 0,
                ..
            } => {
                // Many unreadable winners can require most of the history.
                // Sort the remaining buffer instead of paying for every pop.
                let Self::Heap { candidates, .. } =
                    std::mem::replace(self, Self::Sorted(Vec::new().into_iter()))
                else {
                    unreachable!("heap variant matched above")
                };
                let mut candidates: Vec<_> = candidates
                    .into_vec()
                    .into_iter()
                    .map(|candidate| candidate.0)
                    .collect();
                candidates.sort_unstable_by(compare_local_replay_candidates);
                *self = Self::Sorted(candidates.into_iter());
                self.next()
            }
            Self::Heap {
                candidates,
                remaining_before_sort,
            } => {
                *remaining_before_sort -= 1;
                candidates.pop().map(|candidate| candidate.0)
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Sorted(candidates) => candidates.size_hint(),
            Self::Heap { candidates, .. } => (candidates.len(), Some(candidates.len())),
        }
    }
}

impl ExactSizeIterator for OrderedReplayCandidates<'_> {}

fn ordered_replay_candidates(
    mut candidates: Vec<LocalReplayCandidate<'_>>,
    max_entries: usize,
) -> OrderedReplayCandidates<'_> {
    if candidates.len() <= 64
        || max_entries > candidates.len() / 8
        || candidates
            .iter()
            .any(|candidate| candidate.score_percent.is_nan())
    {
        candidates.sort_unstable_by(compare_local_replay_candidates);
        OrderedReplayCandidates::Sorted(candidates.into_iter())
    } else if candidates.is_sorted_by(|a, b| compare_local_replay_candidates(a, b).is_le()) {
        OrderedReplayCandidates::Sorted(candidates.into_iter())
    } else if candidates.is_sorted_by(|a, b| compare_local_replay_candidates(a, b).is_gt()) {
        candidates.reverse();
        OrderedReplayCandidates::Sorted(candidates.into_iter())
    } else {
        // Vec's consuming map retains the candidate allocation. Heapifying is
        // linear, and later pops continue past unreadable files as needed.
        OrderedReplayCandidates::Heap {
            candidates: BinaryHeap::from(
                candidates
                    .into_iter()
                    .map(BestReplayCandidate)
                    .collect::<Vec<_>>(),
            ),
            remaining_before_sort: max_entries.saturating_mul(4).max(16),
        }
    }
}

fn push_local_replay_candidates_from_dir<'a>(
    dir: &Path,
    chart_hash: &str,
    initials: &'a str,
    header_buf: &mut Vec<u8>,
    next_ordinal: &mut usize,
    out: &mut Vec<LocalReplayCandidate<'a>>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((file_hash, played_at_ms)) = parse_score_file_name(file_name) else {
            continue;
        };
        if file_hash != chart_hash {
            continue;
        }
        // Regular files use the type from directory enumeration; links retain
        // the existing follow-target behavior. Other charts need neither.
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Some(header) = read_local_score_header_into(&path, header_buf) else {
            continue;
        };
        out.push(LocalReplayCandidate {
            initials,
            path,
            score_percent: header.score_percent,
            played_at_ms,
            ordinal: *next_ordinal,
        });
        *next_ordinal = next_ordinal.saturating_add(1);
    }
}

fn local_replay_entries(
    candidates: Vec<LocalReplayCandidate<'_>>,
    max_entries: usize,
) -> Vec<MachineReplayEntry> {
    let candidates = ordered_replay_candidates(candidates, max_entries);
    let mut entries = Vec::with_capacity(max_entries.min(candidates.len()));
    for candidate in candidates {
        let Some(full) = read_local_score_entry(&candidate.path) else {
            continue;
        };
        let rank = (entries.len() as u32).saturating_add(1);
        entries.push(machine_replay_entry(
            rank,
            MachineReplayPlay {
                initials: candidate.initials.to_owned(),
                score_percent: full.score_percent,
                played_at_ms: candidate.played_at_ms,
                is_fail: grade_from_code(full.grade_code) == Grade::Failed
                    || full.fail_time.is_some(),
                replay_beat0_time_ns: full.beat0_time_ns,
                replay: full.replay,
            },
        ));
        if entries.len() == max_entries {
            break;
        }
    }
    entries
}

#[must_use]
pub fn machine_leaderboard_local_from_profiles(
    profiles: &[LocalScoreProfileSource],
    chart_hash: &str,
    max_entries: usize,
    use_display_names: bool,
) -> Vec<LeaderboardEntry> {
    if chart_hash.trim().is_empty() || max_entries == 0 {
        return Vec::new();
    }

    // ITGmania excludes failed songs, but AddCourseScore permits failed
    // courses. Course summaries use a separate "course-" score namespace.
    let include_failed = chart_hash.starts_with("course-");
    let mut candidates = Vec::with_capacity(candidate_capacity(max_entries));
    let mut header_buf = Vec::with_capacity(1024);
    let mut next_ordinal = 0;
    for profile in profiles {
        if use_display_names {
            push_local_leaderboard_candidates_from_root(
                &profile.root,
                chart_hash,
                profile.display_name.as_str(),
                Some(profile.initials.as_str()),
                max_entries,
                include_failed,
                &mut header_buf,
                &mut next_ordinal,
                &mut candidates,
            );
        } else {
            push_local_leaderboard_candidates_from_root(
                &profile.root,
                chart_hash,
                profile.initials.as_str(),
                None,
                max_entries,
                include_failed,
                &mut header_buf,
                &mut next_ordinal,
                &mut candidates,
            );
        }
    }
    local_leaderboard_entries(candidates, max_entries)
}

#[must_use]
pub fn personal_leaderboard_local_from_root(
    root: &Path,
    chart_hash: &str,
    initials: &str,
    max_entries: usize,
) -> Vec<LeaderboardEntry> {
    if chart_hash.trim().is_empty() || max_entries == 0 {
        return Vec::new();
    }

    let mut candidates = Vec::with_capacity(candidate_capacity(max_entries));
    let mut header_buf = Vec::with_capacity(1024);
    let mut next_ordinal = 0;
    push_local_leaderboard_candidates_from_root(
        root,
        chart_hash,
        initials,
        None,
        max_entries,
        true,
        &mut header_buf,
        &mut next_ordinal,
        &mut candidates,
    );
    local_leaderboard_entries(candidates, max_entries)
}

#[must_use]
pub fn machine_replays_local_from_profiles(
    profiles: &[LocalScoreProfileSource],
    chart_hash: &str,
    max_entries: usize,
) -> Vec<MachineReplayEntry> {
    if chart_hash.trim().is_empty() || max_entries == 0 {
        return Vec::new();
    }

    let mut candidates = Vec::with_capacity(candidate_capacity(max_entries));
    let mut header_buf = Vec::with_capacity(1024);
    let mut next_ordinal = 0;
    for profile in profiles {
        push_local_replay_candidates_from_dir(
            &profile.root,
            chart_hash,
            profile.initials.as_str(),
            &mut header_buf,
            &mut next_ordinal,
            &mut candidates,
        );
        push_local_replay_candidates_from_dir(
            &local_score_shard_dir(&profile.root, chart_hash),
            chart_hash,
            profile.initials.as_str(),
            &mut header_buf,
            &mut next_ordinal,
            &mut candidates,
        );
    }
    local_replay_entries(candidates, max_entries)
}

#[must_use]
pub fn local_score_shard_dir(root: &Path, chart_hash: &str) -> PathBuf {
    root.join(score_file_shard(chart_hash))
}

pub fn write_local_score_entry_file(
    dir: &Path,
    chart_hash: &str,
    entry: &mut LocalScoreEntry,
) -> Result<PathBuf, ScoreStoreWriteError> {
    fs::create_dir_all(dir).map_err(|error| ScoreStoreWriteError::CreateDir {
        dir: dir.to_path_buf(),
        error,
    })?;

    let mut played_at_ms = entry.played_at_ms;
    let mut path = dir.join(format!("{chart_hash}-{played_at_ms}.bin"));
    while path.exists() {
        played_at_ms = played_at_ms.saturating_add(1);
        path = dir.join(format!("{chart_hash}-{played_at_ms}.bin"));
    }
    entry.played_at_ms = played_at_ms;

    let tmp_path = dir.join(format!(".{chart_hash}-{played_at_ms}.tmp"));
    let Some(buf) = encode_local_score_entry(entry) else {
        return Err(ScoreStoreWriteError::Encode {
            chart_hash: chart_hash.to_string(),
        });
    };
    fs::write(&tmp_path, buf).map_err(|error| ScoreStoreWriteError::WriteFile {
        path: tmp_path.clone(),
        error,
    })?;
    if let Err(error) = fs::rename(&tmp_path, &path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ScoreStoreWriteError::CommitFile {
            path,
            tmp_path,
            error,
        });
    }

    Ok(path)
}

pub fn write_local_score_entry_for_profile(
    paths: &ScoreProfilePaths,
    chart_hash: &str,
    entry: &mut LocalScoreEntry,
) -> Result<LocalScoreAppendRecord, ScoreStoreWriteError> {
    let dir = local_score_shard_dir(&paths.local_dir(), chart_hash);
    let path = write_local_score_entry_file(&dir, chart_hash, entry)?;
    let header = entry.header();
    Ok(LocalScoreAppendRecord {
        path,
        header,
        cached_score: crate::cached_score_from_local_header(&header),
    })
}

pub fn save_local_score_index_after_append(
    paths: &ScoreProfilePaths,
    chart_hash: &str,
    header: &LocalScoreHeader,
    loaded_snapshot: Option<&LocalScoreIndex>,
) -> Result<(), ScoreIndexWriteError> {
    let index_path = paths.local_index_path();
    if let Some(index) = loaded_snapshot {
        return save_local_score_index_file(&index_path, index);
    }

    let mut index = load_local_score_index_from_root(&paths.local_dir());
    update_local_score_index(&mut index, chart_hash, header);
    save_local_score_index_file(&index_path, &index)
}

pub fn import_local_scores_with_writer<F, C, W>(
    scores: &mut [(String, LocalScoreEntry)],
    mut on_progress: F,
    should_cancel: C,
    mut write_score: W,
) -> (usize, bool)
where
    F: FnMut(usize, usize),
    C: Fn() -> bool,
    W: FnMut(&str, &mut LocalScoreEntry) -> bool,
{
    let total = scores.len();
    let mut written = 0usize;
    for (idx, (chart_hash, entry)) in scores.iter_mut().enumerate() {
        if should_cancel() {
            return (written, true);
        }
        if write_score(chart_hash, entry) {
            written += 1;
        }
        on_progress(idx + 1, total);
    }
    (written, false)
}

fn scan_gs_scores_dir(
    dir: &Path,
    best_by_chart: &mut FxHashMap<String, CachedScore>,
    buf: &mut Vec<u8>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    for item in read_dir.flatten() {
        let path = item.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".bin") {
            continue;
        }
        let base = &name[..name.len().saturating_sub(4)];
        let Some(idx) = base.rfind('-') else {
            continue;
        };
        if idx == 0 {
            continue;
        }
        let chart_hash = &base[..idx];

        if !item
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Ok(mut file) = fs::File::open(&path) else {
            continue;
        };
        buf.clear();
        // Reuse storage across every shard; larger records can still grow it.
        buf.reserve(128);
        if file.read_to_end(buf).is_err() {
            continue;
        }
        let Some(entry) = crate::decode_gs_score_entry_ref(buf) else {
            continue;
        };
        let cached = entry.cached_score();

        match best_by_chart.get_mut(chart_hash) {
            Some(existing) => {
                if is_better_itg(&cached, existing) {
                    *existing = cached;
                }
            }
            None => {
                best_by_chart.insert(chart_hash.to_string(), cached);
            }
        }
    }
}

#[must_use]
pub fn best_gs_scores_from_dir(dir: &Path) -> FxHashMap<String, CachedScore> {
    let mut best_by_chart: FxHashMap<String, CachedScore> = FxHashMap::default();

    if !dir.is_dir() {
        return best_by_chart;
    }

    let Ok(read_dir) = fs::read_dir(dir) else {
        return best_by_chart;
    };
    let mut buf = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && path.is_dir()))
        {
            scan_gs_scores_dir(&path, &mut best_by_chart, &mut buf);
        }
    }

    best_by_chart
}

#[must_use]
pub fn gs_entries_for_chart(chart_hash: &str, dir: &Path) -> Vec<GsScoreEntry> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let prefix = format!("{chart_hash}-");
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(".bin") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if let Some(entry) = decode_gs_score_entry(&bytes) {
            entries.push(entry);
        }
    }
    entries
}

fn gs_score_is_duplicate(dir: &Path, chart_hash: &str, new_entry: &GsScoreEntry) -> bool {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return false;
    };
    let mut bytes = Vec::new();
    for item in read_dir.flatten() {
        let path = item.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.ends_with(".bin")
            || !name
                .strip_prefix(chart_hash)
                .is_some_and(|rest| rest.starts_with('-'))
        {
            continue;
        }
        if !item
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let Ok(mut file) = fs::File::open(&path) else {
            continue;
        };
        bytes.clear();
        // Most records fit here; allocate only after finding a readable match.
        // Reuse any larger capacity until this directory scan is finished.
        bytes.reserve(128);
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        let Some(existing) = crate::decode_gs_score_entry_ref(&bytes) else {
            continue;
        };
        if existing.username.eq_ignore_ascii_case(&new_entry.username)
            && (existing.score_percent - new_entry.score_percent).abs() <= 1e-9_f64
            && existing.lamp_index == new_entry.lamp_index
            && existing.lamp_judge_count == new_entry.lamp_judge_count
            && existing.grade_code == new_entry.grade_code
        {
            return true;
        }
    }
    false
}

pub fn write_gs_score_entry_file(
    dir: &Path,
    chart_hash: &str,
    score: CachedScore,
    username: &str,
    fetched_at_ms: i64,
) -> Result<ScoreStoreWriteStatus, ScoreStoreWriteError> {
    if username.trim().is_empty() {
        return Ok(ScoreStoreWriteStatus::SkippedDuplicate);
    }

    let new_entry = gs_score_entry_from_cached(score, username, fetched_at_ms);
    if gs_score_is_duplicate(dir, chart_hash, &new_entry) {
        return Ok(ScoreStoreWriteStatus::SkippedDuplicate);
    }

    fs::create_dir_all(dir).map_err(|error| ScoreStoreWriteError::CreateDir {
        dir: dir.to_path_buf(),
        error,
    })?;

    let path = dir.join(format!("{chart_hash}-{fetched_at_ms}.bin"));
    let Some(buf) = encode_gs_score_entry(&new_entry) else {
        return Err(ScoreStoreWriteError::Encode {
            chart_hash: chart_hash.to_string(),
        });
    };
    fs::write(&path, buf).map_err(|error| ScoreStoreWriteError::WriteFile {
        path: path.clone(),
        error,
    })?;

    Ok(ScoreStoreWriteStatus::Written(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_core::input::InputSource;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempTree(PathBuf);

    impl TempTree {
        fn new(label: &str) -> Self {
            let id = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "deadsync-score-{label}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("test temp directory should be creatable");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn touch(dir: &Path, name: &str) {
        fs::create_dir_all(dir).expect("score shard should be creatable");
        fs::write(dir.join(name), []).expect("score fixture should be writable");
    }

    fn score_entry(
        played_at_ms: i64,
        score_percent: f64,
        failed: bool,
        replay_len: usize,
    ) -> LocalScoreEntry {
        LocalScoreEntry {
            version: crate::LOCAL_SCORE_VERSION,
            played_at_ms,
            music_rate: 1.0,
            score_percent,
            grade_code: crate::grade_to_code(if failed { Grade::Failed } else { Grade::Tier03 }),
            lamp_index: Some(2),
            lamp_judge_count: Some(4),
            ex_score_percent: score_percent * 100.0,
            hard_ex_score_percent: score_percent * 100.0,
            judgment_counts: [100, 4, 3, 2, 1, 0],
            holds_held: 5,
            holds_total: 6,
            rolls_held: 7,
            rolls_total: 8,
            mines_avoided: 9,
            mines_total: 10,
            hands_achieved: 11,
            fail_time: failed.then_some(42.0),
            beat0_time_ns: -250_000_000,
            replay: (0..replay_len)
                .map(|index| {
                    crate::LocalReplayEdge::new(
                        1_000_000_000 + index as i64 * 8_000_000,
                        (index % 8) as u8,
                        index.is_multiple_of(2),
                        if index.is_multiple_of(3) {
                            InputSource::Gamepad
                        } else {
                            InputSource::Keyboard
                        },
                    )
                })
                .collect(),
        }
    }

    fn write_score(
        dir: &Path,
        chart_hash: &str,
        played_at_ms: i64,
        score_percent: f64,
        failed: bool,
        replay_len: usize,
    ) -> PathBuf {
        fs::create_dir_all(dir).expect("score directory should be creatable");
        let path = dir.join(format!("{chart_hash}-{played_at_ms}.bin"));
        let bytes = encode_local_score_entry(&score_entry(
            played_at_ms,
            score_percent,
            failed,
            replay_len,
        ))
        .expect("score fixture should encode");
        fs::write(&path, bytes).expect("score fixture should be writable");
        path
    }

    #[test]
    fn old_local_index_rebuilds_earned_lamps() {
        let tree = TempTree::new("lamp-index-upgrade");
        let paths = ScoreProfilePaths::new(tree.path());
        let mut fc = score_entry(1, 0.98, false, 0);
        fc.holds_held = fc.holds_total;
        fc.rolls_held = fc.rolls_total;
        let mut high_score = score_entry(2, 0.99, false, 0);
        high_score.lamp_index = None;
        high_score.lamp_judge_count = None;
        write_local_score_entry_for_profile(&paths, "chart", &mut fc).unwrap();
        write_local_score_entry_for_profile(&paths, "chart", &mut high_score).unwrap();

        let mut index = LocalScoreIndex::default();
        update_local_score_index(&mut index, "chart", &high_score.header());
        // Version 3 stored only these four maps, so it cannot recover the FC.
        let old_bytes = bincode::encode_to_vec(
            (
                3u16,
                (&index.best_itg, &index.best_ex),
                (&index.best_hard_ex, &index.best_pass_rate),
            ),
            bincode::config::standard(),
        )
        .unwrap();
        fs::write(paths.local_index_path(), &old_bytes).unwrap();

        let rebuilt = load_local_score_index_from_root(&paths.local_dir());
        assert_eq!(rebuilt.best_itg, index.best_itg);
        assert_eq!(
            rebuilt.best_lamp["chart"],
            crate::CachedLamp {
                index: 2,
                judge_count: Some(4),
            }
        );
        assert_eq!(
            load_local_score_index_file(&paths.local_index_path()),
            Some(rebuilt.clone())
        );

        // An import/append can be the first access after an upgrade as well.
        fs::write(paths.local_index_path(), old_bytes).unwrap();
        save_local_score_index_after_append(&paths, "chart", &high_score.header(), None).unwrap();
        assert_eq!(
            load_local_score_index_file(&paths.local_index_path()),
            Some(rebuilt)
        );
    }

    #[test]
    fn old_local_index_removes_lamps_with_dropped_holds() {
        for (held, rolled) in [(5, 8), (6, 7)] {
            let tree = TempTree::new("hold-lamp-upgrade");
            let paths = ScoreProfilePaths::new(tree.path());
            let mut valid = score_entry(1, 0.98, false, 0);
            valid.holds_held = valid.holds_total;
            valid.rolls_held = valid.rolls_total;
            let mut dropped = score_entry(2, 0.99, false, 0);
            dropped.holds_held = held;
            dropped.rolls_held = rolled;
            dropped.lamp_index = Some(1);
            let mut index = LocalScoreIndex::default();
            update_local_score_index(&mut index, "chart", &valid.header());
            write_local_score_entry_for_profile(&paths, "chart", &mut valid).expect("save FC");
            for chart in ["chart", "drop-only"] {
                write_local_score_entry_for_profile(&paths, chart, &mut dropped)
                    .expect("save drop");
                // Version 4 accepted these lamps without checking hold results.
                index.best_itg.insert(
                    chart.into(),
                    crate::cached_score(Grade::Tier03, 0.99, Some(1), Some(4)),
                );
                index.best_lamp.insert(
                    chart.into(),
                    crate::CachedLamp {
                        index: 1,
                        judge_count: Some(4),
                    },
                );
            }
            let bytes = bincode::encode_to_vec((4u16, index), bincode::config::standard())
                .expect("encode old index");
            fs::write(paths.local_index_path(), bytes).expect("write old index");

            let rebuilt = load_local_score_index_from_root(&paths.local_dir());
            assert_eq!(
                rebuilt.best_lamp["chart"],
                crate::CachedLamp {
                    index: 2,
                    judge_count: Some(4)
                }
            );
            assert!(!rebuilt.best_lamp.contains_key("drop-only"));
            for chart in ["chart", "drop-only"] {
                assert_eq!(rebuilt.best_itg[chart].score_percent, 0.99);
                assert_eq!(rebuilt.best_itg[chart].lamp_index, None);
                assert_eq!(rebuilt.best_itg[chart].lamp_judge_count, None);
            }
            assert_eq!(
                load_local_score_index_file(&paths.local_index_path()),
                Some(rebuilt)
            );
        }
    }

    #[test]
    fn machine_records_exclude_fails_before_limiting_but_personal_history_keeps_them() {
        let tree = TempTree::new("failed-machine-records");
        let hash = "0123456789abcdef";
        let shard = local_score_shard_dir(tree.path(), hash);
        write_score(tree.path(), hash, 100, 0.0, true, 1);
        write_score(&shard, hash, 200, 0.99, true, 1);
        write_score(tree.path(), hash, 300, 0.75, false, 1);
        write_score(&shard, hash, 400, 0.80, false, 1);
        // A fail timestamp also makes an otherwise passing grade a failure.
        let mut failed = score_entry(500, 1.0, false, 1);
        failed.fail_time = Some(10.0);
        fs::write(
            tree.path().join(format!("{hash}-500.bin")),
            encode_local_score_entry(&failed).unwrap(),
        )
        .unwrap();
        let profiles = [LocalScoreProfileSource {
            root: tree.path().to_owned(),
            initials: "LIS".into(),
            display_name: "Lisek".into(),
        }];

        for use_display_names in [false, true] {
            let machine =
                machine_leaderboard_local_from_profiles(&profiles, hash, 1, use_display_names);
            assert_eq!(machine.len(), 1);
            assert_eq!(machine[0].rank, 1);
            assert_eq!(machine[0].score, 8000.0);
            assert!(!machine[0].is_fail);
        }
        let personal = personal_leaderboard_local_from_root(tree.path(), hash, "LIS", 10);
        assert_eq!(personal.len(), 5);
        assert_eq!(personal.iter().filter(|entry| entry.is_fail).count(), 3);
        assert!(
            personal
                .iter()
                .any(|entry| entry.score == 0.0 && entry.is_fail)
        );
        assert_eq!(
            machine_replays_local_from_profiles(&profiles, hash, 10).len(),
            5
        );

        let course_hash = "course-0123456789abcdef";
        write_score(tree.path(), course_hash, 600, 0.5, true, 0);
        let course = machine_leaderboard_local_from_profiles(&profiles, course_hash, 1, false);
        assert_eq!(course.len(), 1);
        assert!(course[0].is_fail);
    }

    #[test]
    fn lazy_replay_loading_skips_corrupt_winners() {
        let tree = TempTree::new("lazy-replays");
        let chart_hash = "0123456789abcdef";
        let roots = [tree.path().join("p1"), tree.path().join("p2")];
        for (profile, root) in roots.iter().enumerate() {
            for play in 0usize..18 {
                let dir = if play.is_multiple_of(2) {
                    root.clone()
                } else {
                    local_score_shard_dir(root, chart_hash)
                };
                write_score(
                    &dir,
                    chart_hash,
                    1_700_000_000_000 + (profile * 100 + play) as i64,
                    0.70 + ((play * 13 + profile * 7) % 28) as f64 / 100.0,
                    play.is_multiple_of(17),
                    24 + play,
                );
            }
        }

        let corrupt_path = write_score(&roots[0], chart_hash, 1_800_000_000_000, 0.9999, false, 64);
        let mut corrupt = fs::read(&corrupt_path).expect("corrupt candidate should be readable");
        corrupt.truncate(corrupt.len() - 1);
        fs::write(&corrupt_path, corrupt).expect("corrupt candidate should be writable");
        assert!(read_local_score_header(&corrupt_path).is_some());
        assert!(read_local_score_entry(&corrupt_path).is_none());

        let profiles = vec![
            LocalScoreProfileSource {
                root: roots[0].clone(),
                initials: "AAA".to_owned(),
                display_name: "Alice".to_owned(),
            },
            LocalScoreProfileSource {
                root: roots[1].clone(),
                initials: "BBB".to_owned(),
                display_name: "Bob".to_owned(),
            },
        ];
        let actual = machine_replays_local_from_profiles(&profiles, chart_hash, 7);

        assert_eq!(actual.len(), 7);
    }

    #[test]
    fn combined_history_preserves_root_and_shard_behavior() {
        let tree = TempTree::new("history-root");
        touch(tree.path(), "delta-150.bin");
        touch(&tree.path().join("aa"), "alpha-100.bin");
        touch(&tree.path().join("aa"), "alpha-300.bin");
        touch(&tree.path().join("bb"), "beta-250.bin");
        touch(&tree.path().join("bb"), "beta-200.bin");
        touch(&tree.path().join("cc"), "gamma-300.bin");
        touch(&tree.path().join("cc"), "ignored.txt");

        let history = played_chart_history_in_root(tree.path());
        assert_eq!(
            history.recent_chart_hashes,
            recent_played_chart_hashes_in_root(tree.path())
        );
        assert_eq!(
            history.played_chart_counts,
            played_chart_counts_in_root(tree.path())
        );
        assert_eq!(
            history.recent_chart_hashes,
            ["alpha", "gamma", "beta", "delta"]
        );
    }

    #[test]
    fn combined_machine_history_preserves_profile_aggregation() {
        let tree = TempTree::new("history-profiles");
        let p1 = tree.path().join("p1").join("scores").join("local");
        let p2 = tree.path().join("p2").join("scores").join("local");
        touch(&p1.join("aa"), "alpha-100.bin");
        touch(&p1.join("bb"), "beta-300.bin");
        touch(&p2.join("aa"), "alpha-400.bin");
        touch(&p2.join("cc"), "gamma-200.bin");

        let history = played_chart_history_in_profiles_root(tree.path());
        assert_eq!(
            history.recent_chart_hashes,
            recent_played_chart_hashes_in_profiles_root(tree.path())
        );
        assert_eq!(
            history.played_chart_counts,
            played_chart_counts_in_profiles_root(tree.path())
        );
        assert_eq!(history.recent_chart_hashes, ["alpha", "beta", "gamma"]);
        assert_eq!(
            history.played_chart_counts,
            [
                ("alpha".to_owned(), 2),
                ("beta".to_owned(), 1),
                ("gamma".to_owned(), 1)
            ]
        );
    }
}
