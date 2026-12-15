use crate::network;
use deadlib_archive::zip::ZipArchive;
use std::collections::HashSet;
use std::fmt::{self, Display, Formatter, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

pub const WEBSITE_URL: &str = "https://stepmaniaonline.net/";
const CATALOG_URL: &str = "https://stepmaniaonline.net/api/packs";
const DOWNLOAD_URL_PREFIX: &str = "https://stepmaniaonline.net/download/pack";

const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
const MAX_CATALOG_ROWS: usize = 20_000;
const MAX_CATALOG_LINE_BYTES: usize = 2 * 1024;
const INLINE_QUERY_TOKENS: usize = 8;
const MAX_INSTALLS: usize = 64;
const DOWNLOAD_QUEUE_CAPACITY: usize = 8;
const PROGRESS_STEP_BYTES: u64 = 512 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 200_000;
pub(crate) const MAX_ARCHIVE_PATH_BYTES: usize = 768;
const MAX_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024 * 1024;
const UNCOMPRESSED_HEADROOM_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const DESTINATION_MAX_CHARS: usize = 160;
pub(crate) const WINDOWS_RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogPhase {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    Queued,
    Downloading,
    Extracting,
    Installed,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackInfo {
    pub id: u64,
    pub name: String,
    pub song_count: u32,
    pub size_bytes: u64,
    pub sync: Option<String>,
    pub pack_type: Option<String>,
    pub substyle: Option<String>,
    pub min_version: Option<String>,
    normalized_name_len: usize,
    search_text: String,
}

impl PackInfo {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        id: u64,
        name: String,
        song_count: u32,
        size_bytes: u64,
        sync: Option<String>,
        pack_type: Option<String>,
        substyle: Option<String>,
        min_version: Option<String>,
    ) -> Self {
        let (normalized_name_len, search_text) = pack_search_index(
            id,
            name.as_str(),
            [
                sync.as_deref(),
                pack_type.as_deref(),
                substyle.as_deref(),
                min_version.as_deref(),
            ],
        );
        Self {
            id,
            name,
            song_count,
            size_bytes,
            sync,
            pack_type,
            substyle,
            min_version,
            normalized_name_len,
            search_text,
        }
    }

    #[inline(always)]
    fn normalized_name(&self) -> &str {
        &self.search_text[..self.normalized_name_len]
    }
}

fn pack_search_index(id: u64, name: &str, metadata: [Option<&str>; 4]) -> (usize, String) {
    let capacity = name.len()
        + metadata
            .iter()
            .flatten()
            .map(|value| value.len() + 1)
            .sum::<usize>()
        + 21;
    let mut search_text = String::with_capacity(capacity);
    if name.is_ascii() {
        search_text.push_str(name);
        search_text.make_ascii_lowercase();
    } else {
        search_text.extend(name.chars().flat_map(char::to_lowercase));
    }
    let normalized_name_len = search_text.len();
    for value in metadata.into_iter().flatten() {
        search_text.push(' ');
        if value.is_ascii() {
            let start = search_text.len();
            search_text.push_str(value);
            search_text[start..].make_ascii_lowercase();
        } else {
            search_text.extend(value.chars().flat_map(char::to_lowercase));
        }
    }
    search_text.push(' ');
    write!(&mut search_text, "{id}").expect("writing to a String cannot fail");
    (normalized_name_len, search_text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallSnapshot {
    pub pack_id: u64,
    pub phase: InstallPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub phase: CatalogPhase,
    pub catalog: Arc<[PackInfo]>,
    pub revision: u64,
    pub message: Option<String>,
    pub installs: Vec<InstallSnapshot>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            phase: CatalogPhase::Idle,
            catalog: Arc::from(Vec::<PackInfo>::new()),
            revision: 0,
            message: None,
            installs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepManiaOnlineError {
    Network(network::NetworkError),
    Catalog(String),
    Io {
        action: &'static str,
        message: String,
    },
    Archive(String),
    AlreadyInstalled(String),
}

impl Display for StepManiaOnlineError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(error) => write!(f, "StepManiaOnline request failed: {error}"),
            Self::Catalog(message) => write!(f, "Invalid StepManiaOnline catalog: {message}"),
            Self::Io { action, message } => write!(f, "Failed to {action}: {message}"),
            Self::Archive(message) => write!(f, "Unsafe or invalid pack archive: {message}"),
            Self::AlreadyInstalled(name) => write!(f, "'{name}' is already installed"),
        }
    }
}

impl std::error::Error for StepManiaOnlineError {}

impl From<network::NetworkError> for StepManiaOnlineError {
    fn from(error: network::NetworkError) -> Self {
        Self::Network(error)
    }
}

/// Reusable allocations for repeated catalog searches.
#[derive(Clone, Debug, Default)]
pub struct CatalogSearchScratch {
    normalized_query: String,
    buckets: [Vec<usize>; 5],
}

/// Returns matching catalog indices in relevance order. A blank query keeps
/// the server's natural catalog order. Prefer [`search_catalog_into`] for
/// repeated searches so its output and scratch allocations can be retained.
pub fn search_catalog(catalog: &[PackInfo], query: &str) -> Vec<usize> {
    let mut results = Vec::new();
    search_catalog_into(
        catalog,
        query,
        &mut results,
        &mut CatalogSearchScratch::default(),
    );
    results
}

/// Replaces `results` with matching catalog indices in relevance order while
/// retaining all caller-owned capacities for the next query.
pub fn search_catalog_into(
    catalog: &[PackInfo],
    query: &str,
    results: &mut Vec<usize>,
    scratch: &mut CatalogSearchScratch,
) {
    results.clear();
    let query = query.trim();
    if query.is_empty() {
        results.extend(0..catalog.len());
        return;
    }
    let CatalogSearchScratch {
        normalized_query,
        buckets,
    } = scratch;
    normalized_query.clear();
    let query = if is_lowercase(query) {
        query
    } else {
        normalized_query.extend(query.chars().flat_map(char::to_lowercase));
        normalized_query.as_str()
    };
    let mut inline_tokens = [""; INLINE_QUERY_TOKENS];
    let mut token_count = 0;
    let mut overflow_tokens = Vec::new();
    for token in query.split_whitespace() {
        if token_count < inline_tokens.len() {
            inline_tokens[token_count] = token;
        } else {
            if overflow_tokens.is_empty() {
                overflow_tokens.extend_from_slice(&inline_tokens);
            }
            overflow_tokens.push(token);
        }
        token_count += 1;
    }
    let tokens = if overflow_tokens.is_empty() {
        &inline_tokens[..token_count]
    } else {
        overflow_tokens.as_slice()
    };
    let multiple_tokens = tokens.len() > 1;
    for bucket in &mut *buckets {
        bucket.clear();
    }
    for (idx, pack) in catalog.iter().enumerate() {
        let normalized_name = pack.normalized_name();
        let rank = if normalized_name == query {
            Some(0)
        } else if normalized_name.starts_with(query) {
            Some(1)
        } else if normalized_name.contains(query) {
            Some(2)
        } else if multiple_tokens && tokens.iter().all(|token| normalized_name.contains(token)) {
            Some(3)
        } else if if multiple_tokens {
            tokens.iter().all(|token| pack.search_text.contains(token))
        } else {
            pack.search_text.contains(query)
        } {
            Some(4)
        } else {
            None
        };
        if let Some(rank) = rank {
            buckets[rank].push(idx);
        }
    }
    let result_len = buckets.iter().map(Vec::len).sum::<usize>();
    let Some(first_rank) = buckets.iter().position(|bucket| !bucket.is_empty()) else {
        return;
    };
    std::mem::swap(results, &mut buckets[first_rank]);
    results.reserve(result_len - results.len());
    for bucket in &mut buckets[first_rank + 1..] {
        results.append(bucket);
    }
}

fn is_lowercase(text: &str) -> bool {
    if text.is_ascii() {
        return !text.bytes().any(|byte| byte.is_ascii_uppercase());
    }
    text.chars()
        .all(|ch| ch.to_lowercase().eq(std::iter::once(ch)))
}

pub fn parse_catalog(text: &str) -> Result<Vec<PackInfo>, StepManiaOnlineError> {
    if text.len() > MAX_CATALOG_BYTES {
        return Err(StepManiaOnlineError::Catalog(format!(
            "response exceeds {MAX_CATALOG_BYTES} bytes"
        )));
    }
    let mut lines = text.lines();
    let header = lines
        .next()
        .map(|line| line.trim_start_matches('\u{feff}').trim_end_matches('\r'))
        .ok_or_else(|| StepManiaOnlineError::Catalog("response is empty".to_string()))?;
    if header != "ID, Pack Name, Song Count, Size, Sync, PackType, Substyle, Min Version" {
        return Err(StepManiaOnlineError::Catalog(
            "unexpected header".to_string(),
        ));
    }

    let row_capacity = lines.clone().take(MAX_CATALOG_ROWS + 1).count();
    let row_capacity = row_capacity.min(MAX_CATALOG_ROWS);
    let mut packs = Vec::with_capacity(row_capacity);
    let mut ids = HashSet::with_capacity(row_capacity);
    for (idx, raw_line) in lines.enumerate() {
        let line_number = idx + 2;
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if packs.len() == MAX_CATALOG_ROWS {
            return Err(StepManiaOnlineError::Catalog(format!(
                "catalog exceeds {MAX_CATALOG_ROWS} packs"
            )));
        }
        if line.len() > MAX_CATALOG_LINE_BYTES {
            return Err(catalog_line_error(line_number, "row is too long"));
        }
        let pack = parse_catalog_line(line, line_number)?;
        if !ids.insert(pack.id) {
            return Err(catalog_line_error(line_number, "duplicate pack ID"));
        }
        packs.push(pack);
    }
    if packs.is_empty() {
        return Err(StepManiaOnlineError::Catalog(
            "catalog contains no packs".to_string(),
        ));
    }
    Ok(packs)
}

fn parse_catalog_line(line: &str, line_number: usize) -> Result<PackInfo, StepManiaOnlineError> {
    // The upstream endpoint wraps names in quotes but does not CSV-escape
    // embedded quotes. Its six trailing columns have fixed, comma-free value
    // domains, so parsing from the right preserves names containing commas.
    let mut fields = [""; 7];
    let mut split = line.rsplitn(fields.len(), ", ");
    for field in &mut fields {
        *field = split
            .next()
            .ok_or_else(|| catalog_line_error(line_number, "expected eight columns"))?;
    }
    let (id_text, quoted_name) = fields[6]
        .split_once(", ")
        .ok_or_else(|| catalog_line_error(line_number, "missing pack name"))?;
    let name = quoted_name
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .ok_or_else(|| catalog_line_error(line_number, "pack name is not quoted"))?;
    if name.trim().is_empty() {
        return Err(catalog_line_error(line_number, "pack name is empty"));
    }
    let id = parse_catalog_number(id_text, line_number, "ID")?;
    let song_count = parse_catalog_number(fields[5], line_number, "song count")?;
    let size_bytes = parse_catalog_number(fields[4], line_number, "size")?;
    Ok(PackInfo::new(
        id,
        name.to_string(),
        song_count,
        size_bytes,
        catalog_sync_value(fields[3]),
        optional_catalog_value(fields[2]),
        optional_catalog_value(fields[1]),
        optional_catalog_value(fields[0]),
    ))
}

fn parse_catalog_number<T>(
    text: &str,
    line_number: usize,
    field: &str,
) -> Result<T, StepManiaOnlineError>
where
    T: std::str::FromStr,
{
    text.parse()
        .map_err(|_| catalog_line_error(line_number, format!("invalid {field}").as_str()))
}

fn optional_catalog_value(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") || text.eq_ignore_ascii_case("null") {
        None
    } else {
        Some(text.to_string())
    }
}

/// The sync column, which has its own vocabulary: here the literal `null` is
/// the site saying the pack is null-synced -- its one positive answer -- not
/// an unset field, so it is kept rather than read as absent.
fn catalog_sync_value(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(text.to_string())
    }
}

fn catalog_line_error(line_number: usize, message: &str) -> StepManiaOnlineError {
    StepManiaOnlineError::Catalog(format!("line {line_number}: {message}"))
}

/// Runtime/cache contract:
///
/// - Owner: `StepManiaOnline` catalog and install workers; UI only snapshots it.
/// - Thread safety: one mutex guards immutable `Arc` snapshots and ready paths.
/// - Lifetime: process session; no disk catalog cache is maintained.
/// - Capacity: 20,000 catalog rows, 64 install records, eight queued downloads,
///   and at most 64 targeted reload paths before they coalesce to `songs/`.
/// - Warmup: asynchronously when the Options pack browser first opens.
/// - Miss behavior: an idle catalog starts one background HTTP request; gameplay
///   never calls this runtime and never performs network or filesystem work.
/// - Eviction: only the oldest terminal install record is evicted at the cap;
///   active records are never evicted and catalog rows live for the session.
/// - Destruction: `Arc` data is dropped by whichever non-audio thread releases
///   the last snapshot; temporary archives/staging dirs are worker-cleaned.
/// - Instrumentation: catalog loads, installs, failures, and history evictions
///   are logged; UI snapshots expose phases, byte progress, and messages.
/// - Worst frame cost: one mutex acquisition plus an `Arc` clone. Install list
///   cloning is worker-only and bounded to 64 records.
struct RuntimeState {
    generation: u64,
    snapshot: Arc<Snapshot>,
    ready_song_dirs: Vec<PathBuf>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            generation: 0,
            snapshot: Arc::new(Snapshot::default()),
            ready_song_dirs: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct DownloadJob {
    pack: PackInfo,
    songs_root: PathBuf,
}

static RUNTIME: LazyLock<Mutex<RuntimeState>> =
    LazyLock::new(|| Mutex::new(RuntimeState::default()));
static DOWNLOAD_QUEUE: LazyLock<Result<SyncSender<DownloadJob>, String>> =
    LazyLock::new(start_download_worker);

fn lock_runtime() -> MutexGuard<'static, RuntimeState> {
    RUNTIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[must_use]
pub fn runtime_snapshot() -> Arc<Snapshot> {
    Arc::clone(&lock_runtime().snapshot)
}

pub fn runtime_ensure_catalog() {
    start_catalog_request(false);
}

pub fn runtime_refresh_catalog() {
    start_catalog_request(true);
}

pub fn runtime_queue_download(pack_id: u64, songs_root: PathBuf) -> Result<(), String> {
    if songs_root.as_os_str().is_empty() {
        return Err("Songs directory is empty.".to_string());
    }
    let sender = DOWNLOAD_QUEUE
        .as_ref()
        .map_err(|error| (*error).clone())?
        .clone();
    let pack = {
        let mut runtime = lock_runtime();
        let pack = runtime
            .snapshot
            .catalog
            .iter()
            .find(|pack| pack.id == pack_id)
            .cloned()
            .ok_or_else(|| format!("Pack {pack_id} is not in the current catalog."))?;
        queue_install_snapshot(&mut runtime, &pack)?;
        pack
    };
    let job = DownloadJob { pack, songs_root };
    match sender.try_send(job) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(job)) => {
            let message = format!(
                "The download queue is full (maximum {DOWNLOAD_QUEUE_CAPACITY} waiting packs)."
            );
            set_install_error(job.pack.id, message.clone());
            Err(message)
        }
        Err(TrySendError::Disconnected(job)) => {
            let message = "The pack download worker stopped unexpectedly.".to_string();
            set_install_error(job.pack.id, message.clone());
            Err(message)
        }
    }
}

#[must_use]
pub fn runtime_take_ready_song_dirs() -> Vec<PathBuf> {
    std::mem::take(&mut lock_runtime().ready_song_dirs)
}

fn start_catalog_request(force: bool) {
    let generation = {
        let mut runtime = lock_runtime();
        if runtime.snapshot.phase == CatalogPhase::Loading
            || !force && runtime.snapshot.phase == CatalogPhase::Ready
        {
            return;
        }
        runtime.generation = runtime.generation.wrapping_add(1);
        let generation = runtime.generation;
        let mut snapshot = (*runtime.snapshot).clone();
        snapshot.phase = CatalogPhase::Loading;
        snapshot.message = Some(if snapshot.catalog.is_empty() {
            "Loading the StepManiaOnline pack catalog...".to_string()
        } else {
            "Refreshing the StepManiaOnline pack catalog...".to_string()
        });
        runtime.snapshot = Arc::new(snapshot);
        generation
    };

    let spawn = thread::Builder::new()
        .name("smo-catalog".to_string())
        .spawn(move || finish_catalog_request(generation, fetch_catalog()));
    if let Err(error) = spawn {
        finish_catalog_request(
            generation,
            Err(StepManiaOnlineError::Io {
                action: "start the catalog worker",
                message: error.to_string(),
            }),
        );
    }
}

fn fetch_catalog() -> Result<Vec<PackInfo>, StepManiaOnlineError> {
    let response = network::get_agent()
        .get(CATALOG_URL)
        .call()
        .map_err(network::error_from_http)?;
    let text = network::read_text_body_bounded(response, MAX_CATALOG_BYTES)?;
    parse_catalog(text.as_str())
}

fn finish_catalog_request(generation: u64, result: Result<Vec<PackInfo>, StepManiaOnlineError>) {
    let mut runtime = lock_runtime();
    if runtime.generation != generation {
        deadlib_log::debug!("Discarding stale StepManiaOnline catalog generation {generation}.");
        return;
    }
    let snapshot = Arc::make_mut(&mut runtime.snapshot);
    snapshot.installs.shrink_to_fit();
    match result {
        Ok(packs) => {
            let count = packs.len();
            snapshot.phase = CatalogPhase::Ready;
            snapshot.catalog = Arc::from(packs);
            snapshot.revision = snapshot.revision.wrapping_add(1);
            snapshot.message = None;
            deadlib_log::info!("Loaded {count} StepManiaOnline packs.");
        }
        Err(error) => {
            deadlib_log::warn!("StepManiaOnline catalog request failed: {error}");
            snapshot.phase = CatalogPhase::Error;
            snapshot.message = Some(error.to_string());
        }
    }
}

fn start_download_worker() -> Result<SyncSender<DownloadJob>, String> {
    let (sender, receiver) = sync_channel::<DownloadJob>(DOWNLOAD_QUEUE_CAPACITY);
    thread::Builder::new()
        .name("smo-downloads".to_string())
        .spawn(move || {
            while let Ok(job) = receiver.recv() {
                run_download_job(job);
            }
        })
        .map_err(|error| format!("Failed to start the pack download worker: {error}"))?;
    Ok(sender)
}

fn queue_install_snapshot(runtime: &mut RuntimeState, pack: &PackInfo) -> Result<(), String> {
    if let Some(index) = runtime
        .snapshot
        .installs
        .iter()
        .position(|install| install.pack_id == pack.id)
    {
        match runtime.snapshot.installs[index].phase {
            InstallPhase::Queued | InstallPhase::Downloading | InstallPhase::Extracting => {
                return Err(format!("'{}' is already queued.", pack.name));
            }
            InstallPhase::Installed => {
                return Err(format!(
                    "'{}' was already installed this session.",
                    pack.name
                ));
            }
            InstallPhase::Error => {
                let snapshot = Arc::make_mut(&mut runtime.snapshot);
                snapshot.installs[index] = queued_install(pack);
                snapshot.installs.shrink_to_fit();
                return Ok(());
            }
        }
    }
    let evict = if runtime.snapshot.installs.len() == MAX_INSTALLS {
        let terminal = runtime.snapshot.installs.iter().position(|install| {
            matches!(install.phase, InstallPhase::Installed | InstallPhase::Error)
        });
        let Some(index) = terminal else {
            return Err("Too many pack installs are active.".to_string());
        };
        Some(index)
    } else {
        None
    };
    let snapshot = Arc::make_mut(&mut runtime.snapshot);
    if let Some(index) = evict {
        let evicted = snapshot.installs.remove(index);
        deadlib_log::debug!(
            "Evicted terminal StepManiaOnline install history for pack {}.",
            evicted.pack_id
        );
    }
    snapshot.installs.push(queued_install(pack));
    // Reuse must not retain more install storage than rebuilding the list.
    let max_capacity = if evict.is_some() {
        snapshot.installs.len()
    } else {
        snapshot
            .installs
            .len()
            .saturating_sub(1)
            .saturating_mul(2)
            .max(4)
    };
    if snapshot.installs.capacity() > max_capacity {
        snapshot.installs.shrink_to_fit();
    }
    Ok(())
}

fn queued_install(pack: &PackInfo) -> InstallSnapshot {
    InstallSnapshot {
        pack_id: pack.id,
        phase: InstallPhase::Queued,
        downloaded_bytes: 0,
        total_bytes: pack.size_bytes,
        message: Some("Waiting for the download slot...".to_string()),
    }
}

fn run_download_job(job: DownloadJob) {
    set_install_phase(
        job.pack.id,
        InstallPhase::Downloading,
        Some("Connecting to StepManiaOnline...".to_string()),
    );
    match install_pack(&job) {
        Ok(destination) => {
            let mut runtime = lock_runtime();
            queue_ready_dir(&mut runtime, destination, &job.songs_root);
            update_install(&mut runtime, job.pack.id, |install| {
                install.phase = InstallPhase::Installed;
                install.downloaded_bytes = install.total_bytes.max(install.downloaded_bytes);
                install.message = Some("Installed. Song indexing is ready.".to_string());
            });
            deadlib_log::info!("Installed StepManiaOnline pack '{}'.", job.pack.name);
        }
        Err(error) => {
            deadlib_log::warn!(
                "Failed to install StepManiaOnline pack '{}': {error}",
                job.pack.name
            );
            set_install_error(job.pack.id, error.to_string());
        }
    }
}

/// Hand a finished install elsewhere in the crate to the same reload queue a
/// pack install uses, so the browser's reload prompt and the shell's rescan
/// pick it up without knowing where it came from.
///
/// The content relay's single-song installs land here with their singles
/// group as `destination`: one rescan of the group covers every song added to
/// it, and a second song into the same group is coalesced rather than queued
/// twice.
pub(crate) fn queue_ready_song_dir(destination: PathBuf, songs_root: &Path) {
    let mut runtime = lock_runtime();
    queue_ready_dir(&mut runtime, destination, songs_root);
}

fn queue_ready_dir(runtime: &mut RuntimeState, destination: PathBuf, songs_root: &Path) {
    if runtime
        .ready_song_dirs
        .iter()
        .any(|queued| queued == &destination || queued == songs_root)
    {
        return;
    }
    if runtime.ready_song_dirs.len() == MAX_INSTALLS {
        runtime.ready_song_dirs.clear();
        runtime.ready_song_dirs.push(songs_root.to_path_buf());
    } else {
        runtime.ready_song_dirs.push(destination);
    }
}

fn set_install_phase(pack_id: u64, phase: InstallPhase, message: Option<String>) {
    let mut runtime = lock_runtime();
    update_install(&mut runtime, pack_id, |install| {
        install.phase = phase;
        install.message = message;
    });
}

fn set_install_progress(pack_id: u64, downloaded_bytes: u64, total_bytes: u64) {
    let mut runtime = lock_runtime();
    update_install_progress(&mut runtime, pack_id, downloaded_bytes, total_bytes);
}

fn update_install_progress(
    runtime: &mut RuntimeState,
    pack_id: u64,
    downloaded_bytes: u64,
    total_bytes: u64,
) {
    update_install(runtime, pack_id, |install| {
        install.phase = InstallPhase::Downloading;
        install.downloaded_bytes = downloaded_bytes;
        install.total_bytes = total_bytes;
        const MESSAGE: &str = "Downloading pack archive...";
        if install.message.as_deref() != Some(MESSAGE) {
            install.message = Some(MESSAGE.to_string());
        }
    });
}

fn set_install_error(pack_id: u64, message: String) {
    let mut runtime = lock_runtime();
    update_install(&mut runtime, pack_id, |install| {
        install.phase = InstallPhase::Error;
        install.message = Some(message);
    });
}

fn update_install(
    runtime: &mut RuntimeState,
    pack_id: u64,
    update: impl FnOnce(&mut InstallSnapshot),
) {
    if let Some(index) = runtime
        .snapshot
        .installs
        .iter()
        .position(|install| install.pack_id == pack_id)
    {
        update(&mut Arc::make_mut(&mut runtime.snapshot).installs[index]);
    }
}

fn install_pack(job: &DownloadJob) -> Result<PathBuf, StepManiaOnlineError> {
    fs::create_dir_all(&job.songs_root)
        .map_err(|error| io_error("create the Songs directory", error))?;
    let destination = choose_destination(&job.songs_root, &job.pack)?;
    let downloads_dir = crate::runtime::downloads_dir();
    fs::create_dir_all(&downloads_dir)
        .map_err(|error| io_error("create the Downloads directory", error))?;
    let archive_path = downloads_dir.join(format!(".deadsync-smo-{}.part.zip", job.pack.id));
    let staging = job
        .songs_root
        .join(format!(".deadsync-smo-{}.part", job.pack.id));
    remove_temp_path(&archive_path)?;
    remove_temp_path(&staging)?;

    let result = (|| {
        let archive_bytes = download_archive(&job.pack, &archive_path)?;
        set_install_phase(
            job.pack.id,
            InstallPhase::Extracting,
            Some("Verifying and extracting the pack...".to_string()),
        );
        extract_archive(&archive_path, &staging, archive_bytes)?;
        if child_exists_case_insensitive(
            &job.songs_root,
            destination.file_name().unwrap_or_default(),
        )? {
            return Err(StepManiaOnlineError::AlreadyInstalled(
                destination
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ));
        }
        fs::rename(&staging, &destination)
            .map_err(|error| io_error("commit the installed pack", error))?;
        Ok(destination)
    })();

    if let Err(error) = remove_temp_path(&archive_path) {
        deadlib_log::warn!("Could not remove StepManiaOnline temporary archive: {error}");
    }
    if result.is_err()
        && let Err(error) = remove_temp_path(&staging)
    {
        deadlib_log::warn!("Could not remove StepManiaOnline staging directory: {error}");
    }
    result
}

/// How a pack download rides out a connection that drops or goes quiet.
#[derive(Clone, Copy, Debug)]
struct Resume<'a> {
    /// The wait before each try in a row that brings nothing new. A try that
    /// brings more starts the list over, so a long download over a line that
    /// keeps dropping still finishes, while a line that is down for good
    /// gives up after the last wait.
    delays: &'a [Duration],
    /// How long the server may send nothing before the connection counts as
    /// dropped. A connection that died without closing -- a network change,
    /// a router that forgot it -- would otherwise hold the download still
    /// forever.
    stall: Duration,
}

const PACK_RESUME: Resume<'static> = Resume {
    delays: &[
        Duration::from_secs(1),
        Duration::from_secs(2),
        Duration::from_secs(4),
        Duration::from_secs(8),
        Duration::from_secs(15),
        Duration::from_secs(30),
    ],
    stall: Duration::from_secs(30),
};

fn download_archive(pack: &PackInfo, archive_path: &Path) -> Result<u64, StepManiaOnlineError> {
    let url = format!("{DOWNLOAD_URL_PREFIX}/{}/", pack.id);
    download_archive_from(pack, archive_path, &url, PACK_RESUME)
}

fn download_archive_from(
    pack: &PackInfo,
    archive_path: &Path,
    url: &str,
    resume: Resume<'_>,
) -> Result<u64, StepManiaOnlineError> {
    let body = ResumableBody::open(network::get_streaming_agent(), url, resume)?;
    // Use the decoded body's length; a raw Content-Length can describe an
    // HTTP-compressed representation instead of the ZIP we write to disk.
    let content_length = body.length;
    write_archive_download(pack, archive_path, body, content_length)
}

/// A download body that rides out its connection dropping or going quiet
/// partway: it asks the server for the rest, from the first byte not yet
/// read, and carries on. A drop used to throw away everything fetched so
/// far -- on a pack of a gigabyte or more, often most of the download -- and
/// the player had to start again from nothing.
///
/// The rest is asked for with `Range`, guarded by `If-Range` with the first
/// response's ETag, so a pack that changed in the meantime comes back whole
/// rather than as the new pack's tail on the old one's head. That, a range
/// that starts anywhere but where the body stopped, or a refusal ends the
/// download with the error that dropped it, as does running out of waits.
struct ResumableBody<'a> {
    agent: network::HttpAgent,
    url: &'a str,
    resume: Resume<'a>,
    reader: Box<dyn Read>,
    /// The first response's strong ETag, which `If-Range` sends back.
    etag: Option<String>,
    /// The whole body's length, once a response has said.
    length: Option<u64>,
    /// Bytes handed on so far, which is where the next range starts.
    read: u64,
    /// Tries in a row that brought nothing new.
    misses: usize,
}

/// Why a resume did not pick the body up again.
enum Reopen {
    /// The request itself failed: worth another try after the next wait.
    Again(std::io::Error),
    /// The server answered, but not with the rest.
    Refused(String),
}

impl<'a> ResumableBody<'a> {
    fn open(
        agent: network::HttpAgent,
        url: &'a str,
        resume: Resume<'a>,
    ) -> Result<Self, network::NetworkError> {
        let reply = get_from(&agent, url, resume.stall, 0, None)?;
        Ok(Self {
            etag: crate::pack_archive::strong_etag(reply.etag.as_deref()),
            length: reply.length,
            reader: reply.body,
            agent,
            url,
            resume,
            read: 0,
            misses: 0,
        })
    }

    /// Wait, then pick the body up where it stopped; or, once the waits run
    /// out or the server will not continue, hand back why it stopped.
    fn pick_up(&mut self, mut error: std::io::Error) -> std::io::Result<()> {
        loop {
            let Some(&delay) = self.resume.delays.get(self.misses) else {
                return Err(std::io::Error::new(
                    error.kind(),
                    format!("the connection kept dropping ({error})"),
                ));
            };
            self.misses += 1;
            deadlib_log::warn!(
                "Download from {} stopped after {} bytes ({error}); asking for the rest in {delay:?}.",
                self.url,
                self.read
            );
            thread::sleep(delay);
            match self.reopen() {
                Ok(reader) => {
                    self.reader = reader;
                    return Ok(());
                }
                Err(Reopen::Again(next)) => error = next,
                Err(Reopen::Refused(reason)) => {
                    return Err(std::io::Error::new(
                        error.kind(),
                        format!(
                            "the connection dropped ({error}) and the download could not resume: {reason}"
                        ),
                    ));
                }
            }
        }
    }

    fn reopen(&mut self) -> Result<Box<dyn Read>, Reopen> {
        let reply = match get_from(
            &self.agent,
            self.url,
            self.resume.stall,
            self.read,
            self.etag.as_deref(),
        ) {
            Ok(reply) => reply,
            // The server meant it; asking again would not change its answer.
            Err(network::NetworkError::HttpStatus(status))
                if !matches!(status, 429 | 500..=599) =>
            {
                return Err(Reopen::Refused(format!("http status {status}")));
            }
            Err(error) => return Err(Reopen::Again(std::io::Error::other(error))),
        };
        if reply.status != 206 {
            return Err(Reopen::Refused(
                "the server sent the pack from the start".to_string(),
            ));
        }
        let Some((start, _, total)) = reply
            .content_range
            .as_deref()
            .and_then(crate::pack_archive::parse_content_range)
        else {
            return Err(Reopen::Refused(
                "the server did not say which bytes it sent".to_string(),
            ));
        };
        if start != self.read || self.length.is_some_and(|length| length != total) {
            return Err(Reopen::Refused(format!(
                "asked for bytes {}- of {:?}, got {start}- of {total}",
                self.read, self.length
            )));
        }
        self.length = Some(total);
        deadlib_log::info!(
            "Download from {} picked up again at byte {}.",
            self.url,
            self.read
        );
        Ok(reply.body)
    }
}

impl Read for ResumableBody<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let error = match self.reader.read(buf) {
                // A range the server ended before the whole: ask for more.
                Ok(0)
                    if !buf.is_empty() && self.length.is_some_and(|length| self.read < length) =>
                {
                    std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "the server sent part of the rest",
                    )
                }
                Ok(read) => {
                    if read > 0 {
                        self.read += read as u64;
                        self.misses = 0;
                    }
                    return Ok(read);
                }
                Err(error) => error,
            };
            self.pick_up(error)?;
        }
    }
}

/// What one GET of a download brought back.
struct Reply {
    status: u16,
    etag: Option<String>,
    content_range: Option<String>,
    /// The decoded body's length, when the server gave one.
    length: Option<u64>,
    body: Box<dyn Read>,
}

/// GET `url` from byte `from` on, under `If-Range: etag` when there is one.
/// It gives up on a server gone quiet for `stall`, so a connection that died
/// without closing reads as a dropped one.
fn get_from(
    agent: &network::HttpAgent,
    url: &str,
    stall: Duration,
    from: u64,
    etag: Option<&str>,
) -> Result<Reply, network::NetworkError> {
    let mut request = agent.get(url).timeout_per_read(Some(stall));
    if from > 0 {
        request = request
            .header("Range", format!("bytes={from}-"))
            // A range is a range of the file as stored. Under a compressed
            // transfer it would be a range of something else.
            .header("Accept-Encoding", "identity");
        if let Some(etag) = etag {
            request = request.header("If-Range", etag);
        }
    }
    let response = request.call().map_err(network::error_from_http)?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let etag = header("etag");
    let content_range = header("content-range");
    let status = response.status().as_u16();
    let body = response.into_body();
    Ok(Reply {
        status,
        etag,
        content_range,
        length: body.content_length(),
        body: Box::new(body.into_reader()),
    })
}

fn write_archive_download(
    pack: &PackInfo,
    archive_path: &Path,
    reader: impl Read,
    content_length: Option<u64>,
) -> Result<u64, StepManiaOnlineError> {
    // Catalog sizes can be stale. They are only a progress estimate when the
    // response has no known length, never an integrity check or a size limit.
    let total_bytes = content_length.unwrap_or(pack.size_bytes.min(MAX_ARCHIVE_BYTES));
    let mut next_report = 0u64;
    let downloaded = stream_to_file(
        archive_path,
        reader,
        content_length,
        MAX_ARCHIVE_BYTES,
        |downloaded| {
            if downloaded >= next_report {
                set_install_progress(pack.id, downloaded, total_bytes);
                next_report = downloaded.saturating_add(PROGRESS_STEP_BYTES);
            }
            true
        },
    )?;
    if downloaded != pack.size_bytes {
        deadlib_log::warn!(
            "StepManiaOnline pack '{}' downloaded {downloaded} bytes, catalog listed {}; continuing with archive validation.",
            pack.name,
            pack.size_bytes
        );
    }
    set_install_progress(pack.id, downloaded, downloaded);
    Ok(downloaded)
}

/// Stream a response body into a new file at `path`, a chunk at a time.
///
/// The one download loop in the crate: pack archives, single-song archives
/// and preview audio all come through here, so the rules a body is held to are
/// the same everywhere. A declared length outside `1..=max_bytes` is refused
/// before anything touches the disk; without one, `max_bytes` bounds what is
/// written; and a body that stops short of what it declared is an error
/// rather than a smaller file.
///
/// `on_progress` hears `0` once the file is open and the running total after
/// every chunk. It throttles its own reporting -- it is called per 64 KiB --
/// and returning `false` abandons the download, which is how a preview that
/// has been replaced stops spending bandwidth on audio nobody will play.
///
/// The file is created with `create_new`, so a leftover from an earlier run
/// is an error rather than something appended to; callers clear their temp
/// path first. On error the partial file is left for the caller to remove,
/// because only the caller knows whether the path is safe to delete.
pub(crate) fn stream_to_file(
    path: &Path,
    mut reader: impl Read,
    content_length: Option<u64>,
    max_bytes: u64,
    mut on_progress: impl FnMut(u64) -> bool,
) -> Result<u64, StepManiaOnlineError> {
    if let Some(length) = content_length
        && (length == 0 || length > max_bytes)
    {
        return Err(StepManiaOnlineError::Archive(format!(
            "server reported {length} bytes, outside the supported range"
        )));
    }
    let download_limit = content_length.unwrap_or(max_bytes);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| io_error("create the temporary download", error))?;
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    if !on_progress(0) {
        return Err(download_abandoned());
    }
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| io_error("read the download", error))?;
        if read == 0 {
            break;
        }
        let next = downloaded.saturating_add(read as u64);
        if next > download_limit {
            return Err(StepManiaOnlineError::Archive(format!(
                "download exceeds {download_limit} bytes"
            )));
        }
        file.write_all(&buffer[..read])
            .map_err(|error| io_error("write the temporary download", error))?;
        downloaded = next;
        if !on_progress(downloaded) {
            return Err(download_abandoned());
        }
    }
    file.flush()
        .map_err(|error| io_error("flush the temporary download", error))?;
    if downloaded == 0 {
        return Err(StepManiaOnlineError::Archive(
            "download is empty".to_string(),
        ));
    }
    if let Some(expected) = content_length
        && downloaded != expected
    {
        return Err(StepManiaOnlineError::Archive(format!(
            "downloaded {downloaded} bytes, server reported {expected}"
        )));
    }
    Ok(downloaded)
}

/// What a download stopped by its own caller reports. Never shown: the only
/// caller that stops one is a preview that has already been replaced, and a
/// replaced preview publishes nothing.
fn download_abandoned() -> StepManiaOnlineError {
    StepManiaOnlineError::Io {
        action: "finish the download",
        message: "abandoned by its caller".to_string(),
    }
}

#[derive(Debug)]
struct ArchivePlan {
    prefix: String,
}

fn extract_archive(
    archive_path: &Path,
    staging: &Path,
    archive_bytes: u64,
) -> Result<(), StepManiaOnlineError> {
    extract_archive_root(archive_path, staging, archive_bytes).map(drop)
}

/// Validate an archive by the pack installer's rules, extract what is beneath
/// its one top-level folder into `staging`, and say what that folder was
/// called.
///
/// A pack install throws the name away -- the catalogue names the pack. A
/// single song keeps it: the relay's song archive is that song's own folder,
/// and its name is the folder the song lands as.
pub(crate) fn extract_archive_root(
    archive_path: &Path,
    staging: &Path,
    archive_bytes: u64,
) -> Result<String, StepManiaOnlineError> {
    let plan = inspect_archive(archive_path, archive_bytes)?;
    fs::create_dir(staging).map_err(|error| io_error("create the staging directory", error))?;
    let file =
        File::open(archive_path).map_err(|error| io_error("open the pack archive", error))?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
        let parts = portable_archive_parts(&name)?;
        if parts
            .iter()
            .next()
            .is_none_or(|prefix| prefix != plan.prefix)
        {
            return Err(StepManiaOnlineError::Archive(
                "archive roots changed while extracting".to_string(),
            ));
        }
        if parts.len == 1 {
            continue;
        }
        let output = parts.output_path(staging);
        let is_dir = entry.is_dir() || name.ends_with('\\');
        if is_dir {
            fs::create_dir_all(&output)
                .map_err(|error| io_error("create an extracted directory", error))?;
            continue;
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| io_error("create an extracted directory", error))?;
        }
        let mut output_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)
            .map_err(|error| io_error("create an extracted file", error))?;
        let expected = entry.size();
        let mut limited = (&mut entry).take(expected.saturating_add(1));
        let copied = std::io::copy(&mut limited, &mut output_file)
            .map_err(|error| io_error("extract a pack file", error))?;
        if copied != expected {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{}' produced {copied} bytes, expected {expected}",
                entry
                    .name()
                    .map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?
            )));
        }
    }
    Ok(plan.prefix)
}

fn inspect_archive(
    archive_path: &Path,
    archive_bytes: u64,
) -> Result<ArchivePlan, StepManiaOnlineError> {
    let file =
        File::open(archive_path).map_err(|error| io_error("open the pack archive", error))?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
    if archive.is_empty() {
        return Err(StepManiaOnlineError::Archive(
            "archive is empty".to_string(),
        ));
    }
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(StepManiaOnlineError::Archive(format!(
            "archive exceeds {MAX_ARCHIVE_ENTRIES} entries"
        )));
    }
    let uncompressed_limit = archive_bytes
        .saturating_mul(12)
        .saturating_add(UNCOMPRESSED_HEADROOM_BYTES)
        .min(MAX_UNCOMPRESSED_BYTES);
    let mut prefix: Option<String> = None;
    let mut total_bytes = 0u64;
    let mut has_simfile = false;
    let mut output_files = HashSet::with_capacity(archive.len().min(4096));
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|error| StepManiaOnlineError::Archive(error.to_string()))?;
        if name.len() > MAX_ARCHIVE_PATH_BYTES {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry path exceeds {MAX_ARCHIVE_PATH_BYTES} bytes"
            )));
        }
        if entry.enclosed_name().is_none() {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{}' escapes the pack root",
                name
            )));
        }
        if entry.is_symlink() {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{}' is a symbolic link",
                name
            )));
        }
        let is_dir = entry.is_dir() || name.ends_with('\\');
        if !safe_unix_entry_type(entry.unix_mode(), is_dir) {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{}' is not a regular file or directory",
                name
            )));
        }
        let parts = portable_archive_parts(&name)?;
        let entry_prefix = parts
            .iter()
            .next()
            .ok_or_else(|| StepManiaOnlineError::Archive("entry has no path".to_string()))?;
        match &prefix {
            Some(expected) if expected != entry_prefix => {
                return Err(StepManiaOnlineError::Archive(
                    "archive does not have one top-level pack directory".to_string(),
                ));
            }
            None => prefix = Some(entry_prefix.to_string()),
            _ => {}
        }
        if is_dir {
            continue;
        }
        if parts.len == 1 {
            return Err(StepManiaOnlineError::Archive(
                "archive contains a file outside its pack directory".to_string(),
            ));
        }
        total_bytes = total_bytes.checked_add(entry.size()).ok_or_else(|| {
            StepManiaOnlineError::Archive("uncompressed size overflow".to_string())
        })?;
        if total_bytes > uncompressed_limit {
            return Err(StepManiaOnlineError::Archive(format!(
                "uncompressed content exceeds {uncompressed_limit} bytes"
            )));
        }
        let output_key = parts.output_key();
        if !output_files.insert(output_key) {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{}' duplicates another output path",
                name
            )));
        }
        has_simfile |= is_simfile(parts.iter().next_back().unwrap_or_default());
    }
    if !has_simfile {
        return Err(StepManiaOnlineError::Archive(
            "archive contains no .sm, .ssc, or .dwi simfiles".to_string(),
        ));
    }
    Ok(ArchivePlan {
        prefix: prefix.unwrap_or_default(),
    })
}

#[derive(Debug)]
pub(crate) struct ArchiveParts<'a> {
    name: &'a str,
    len: usize,
}

impl ArchiveParts<'_> {
    fn iter(&self) -> impl DoubleEndedIterator<Item = &str> + Clone {
        self.name.split(['/', '\\']).filter(|part| !part.is_empty())
    }

    fn output_key(&self) -> String {
        let mut key = String::with_capacity(self.name.len());
        for part in self.iter().skip(1) {
            if !key.is_empty() {
                key.push('/');
            }
            key.push_str(part);
        }
        if key.is_ascii() {
            key.make_ascii_lowercase();
            key
        } else {
            // Keep str's contextual Unicode casing (for example final sigma).
            key.to_lowercase()
        }
    }

    fn output_path(&self, root: &Path) -> PathBuf {
        let mut path = PathBuf::with_capacity(root.as_os_str().len() + 1 + self.name.len());
        path.push(root);
        for part in self.iter().skip(1) {
            path.push(part);
        }
        path
    }
}

pub(crate) fn portable_archive_parts(name: &str) -> Result<ArchiveParts<'_>, StepManiaOnlineError> {
    if name.is_empty() || name.starts_with('/') || name.starts_with('\\') || name.contains('\0') {
        return Err(StepManiaOnlineError::Archive(format!(
            "entry '{name}' has an invalid path"
        )));
    }
    let mut len = 0;
    for part in name.split(['/', '\\']) {
        if part.is_empty() {
            continue;
        }
        let is_prefix = len == 0;
        let drive_prefix = is_prefix
            && part.len() == 2
            && part.as_bytes()[0].is_ascii_alphabetic()
            && part.as_bytes()[1] == b':';
        let invalid_output_name = !is_prefix && part.chars().any(invalid_path_char);
        if part == "."
            || part == ".."
            || part.chars().any(char::is_control)
            || drive_prefix
            || invalid_output_name
        {
            return Err(StepManiaOnlineError::Archive(format!(
                "entry '{name}' has an invalid path component"
            )));
        }
        len += 1;
    }
    if len == 0 {
        return Err(StepManiaOnlineError::Archive(format!(
            "entry '{name}' has no path components"
        )));
    }
    Ok(ArchiveParts { name, len })
}

pub(crate) fn safe_unix_entry_type(mode: Option<u32>, is_dir: bool) -> bool {
    const FILE_TYPE_MASK: u32 = 0o170_000;
    const REGULAR_FILE: u32 = 0o100_000;
    const DIRECTORY: u32 = 0o040_000;
    let Some(kind) = mode.map(|mode| mode & FILE_TYPE_MASK) else {
        return true;
    };
    kind == 0 || is_dir && kind == DIRECTORY || !is_dir && kind == REGULAR_FILE
}

pub(crate) fn is_simfile(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("sm")
                || extension.eq_ignore_ascii_case("ssc")
                || extension.eq_ignore_ascii_case("dwi")
        })
}

#[must_use]
pub fn sanitize_pack_name(raw: &str, pack_id: u64) -> String {
    sanitized_pack_name(raw, pack_id).0
}

fn sanitized_pack_name(raw: &str, pack_id: u64) -> (String, bool) {
    let trimmed = raw.trim();
    let mut changed = trimmed != raw;
    let mut output = String::with_capacity(trimmed.len().min(DESTINATION_MAX_CHARS));
    let mut output_chars = 0;
    for ch in trimmed.chars() {
        let replacement = invalid_path_char(ch) || matches!(ch, '/' | '\\');
        if replacement {
            changed = true;
            if !output.ends_with('_') {
                output.push('_');
                output_chars += 1;
            }
        } else if output_chars < DESTINATION_MAX_CHARS {
            output.push(ch);
            output_chars += 1;
        } else {
            changed = true;
        }
    }
    let clean_len = output.trim_end_matches([' ', '.']).len();
    if clean_len != output.len() {
        output.truncate(clean_len);
        changed = true;
    }
    if output.is_empty() || matches!(output.as_str(), "." | "..") {
        output = "StepManiaOnline Pack".to_string();
        changed = true;
    }
    let stem = output.split('.').next().unwrap_or_default();
    if WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(stem))
    {
        output.insert(0, '_');
        changed = true;
    }
    if changed {
        append_pack_id(&mut output, pack_id);
    }
    (output, changed)
}

pub(crate) const fn invalid_path_char(ch: char) -> bool {
    ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*')
}

fn with_pack_id(name: &str, pack_id: u64) -> String {
    let suffix = format!(" [SMO {pack_id}]");
    let keep = DESTINATION_MAX_CHARS.saturating_sub(suffix.chars().count());
    let mut base: String = name.chars().take(keep).collect();
    let clean_len = base.trim_end_matches([' ', '.']).len();
    base.truncate(clean_len);
    base.push_str(suffix.as_str());
    base
}

fn append_pack_id(name: &mut String, pack_id: u64) {
    let suffix_len = 7 + pack_id.checked_ilog10().unwrap_or(0) as usize + 1;
    let keep = DESTINATION_MAX_CHARS.saturating_sub(suffix_len);
    if let Some((end, _)) = name.char_indices().nth(keep) {
        name.truncate(end);
    }
    name.truncate(name.trim_end_matches([' ', '.']).len());
    name.reserve(suffix_len);
    write!(name, " [SMO {pack_id}]").expect("writing to a String cannot fail");
}

fn choose_destination(root: &Path, pack: &PackInfo) -> Result<PathBuf, StepManiaOnlineError> {
    let (base, changed) = sanitized_pack_name(pack.name.as_str(), pack.id);
    if !child_exists_case_insensitive(root, base.as_ref())? {
        return Ok(root.join(base));
    }
    let alternate = if changed {
        base
    } else {
        with_pack_id(base.as_str(), pack.id)
    };
    if child_exists_case_insensitive(root, alternate.as_ref())? {
        return Err(StepManiaOnlineError::AlreadyInstalled(alternate));
    }
    Ok(root.join(alternate))
}

pub(crate) fn child_exists_case_insensitive(
    root: &Path,
    child_name: &std::ffi::OsStr,
) -> Result<bool, StepManiaOnlineError> {
    let wanted = child_name.to_string_lossy();
    let entries =
        fs::read_dir(root).map_err(|error| io_error("inspect the Songs directory", error))?;
    for entry in entries {
        let entry = entry.map_err(|error| io_error("inspect the Songs directory", error))?;
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(&wanted)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn remove_temp_path(path: &Path) -> Result<(), StepManiaOnlineError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error("inspect a temporary download path", error)),
    };
    if metadata.file_type().is_symlink() || metadata.is_file() {
        fs::remove_file(path).map_err(|error| io_error("remove a temporary download file", error))
    } else if metadata.is_dir() {
        fs::remove_dir_all(path)
            .map_err(|error| io_error("remove a temporary download directory", error))
    } else {
        Err(StepManiaOnlineError::Io {
            action: "remove a temporary download path",
            message: "path is not a regular file or directory".to_string(),
        })
    }
}

pub(crate) fn io_error(action: &'static str, error: std::io::Error) -> StepManiaOnlineError {
    StepManiaOnlineError::Io {
        action,
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "reference-tests")]
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(feature = "reference-tests")]
    use zip::ZipWriter;
    #[cfg(feature = "reference-tests")]
    use zip::write::SimpleFileOptions;

    const HEADER: &str = "ID, Pack Name, Song Count, Size, Sync, PackType, Substyle, Min Version\n";
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

    fn pack(id: u64, name: &str, pack_type: Option<&str>, substyle: Option<&str>) -> PackInfo {
        PackInfo::new(
            id,
            name.to_string(),
            10,
            1_000,
            Some("n/a".to_string()),
            pack_type.map(str::to_string),
            substyle.map(str::to_string),
            Some("Stepmania 5".to_string()),
        )
    }

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("deadsync-smo-{label}-{}-{id}", std::process::id()))
    }

    #[cfg(feature = "reference-tests")]
    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut bytes = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut bytes));
            for (name, contents) in entries {
                zip.start_file(*name, SimpleFileOptions::default())
                    .expect("start fixture entry");
                zip.write_all(contents).expect("write fixture entry");
            }
            zip.finish().expect("finish fixture archive");
        }
        fs::write(path, bytes).expect("write fixture archive");
    }

    #[test]
    fn catalog_parser_keeps_commas_and_embedded_quotes_in_names() {
        let text = format!(
            "{HEADER}42, \"Alice's \"Mix\", Volume 2\", 17, 123456, 9ms, pad, technical, Stepmania 5\n"
        );
        let packs = parse_catalog(text.as_str()).expect("catalog parses");
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].id, 42);
        assert_eq!(packs[0].name, "Alice's \"Mix\", Volume 2");
        assert_eq!(packs[0].song_count, 17);
        assert_eq!(packs[0].size_bytes, 123_456);
        assert_eq!(packs[0].pack_type.as_deref(), Some("pad"));
    }

    #[test]
    fn catalog_parser_maps_upstream_none_values() {
        let text = format!("{HEADER}7, \"Pack\", 1, 99, n/a, None, None, Stepmania 3.9\n");
        let packs = parse_catalog(text.as_str()).expect("catalog parses");
        assert_eq!(packs[0].sync.as_deref(), Some("n/a"));
        assert_eq!(packs[0].pack_type, None);
        assert_eq!(packs[0].substyle, None);
    }

    #[test]
    fn catalog_parser_keeps_a_null_sync_as_the_site_wrote_it() {
        let text = format!("{HEADER}7, \"Pack\", 1, 99, null, None, None, Stepmania 3.9\n");
        let packs = parse_catalog(text.as_str()).expect("catalog parses");
        assert_eq!(packs[0].sync.as_deref(), Some("null"));
    }

    #[test]
    fn catalog_parser_rejects_duplicate_ids() {
        let row = "7, \"Pack\", 1, 99, n/a, None, None, Stepmania 3.9\n";
        let error = parse_catalog(format!("{HEADER}{row}{row}").as_str()).unwrap_err();
        assert!(error.to_string().contains("duplicate pack ID"));
    }

    #[test]
    fn catalog_search_ranks_name_hits_before_metadata_hits() {
        let catalog = [
            pack(1, "Technical Spectrum", Some("pad"), Some("technical")),
            pack(2, "Spectrum", Some("pad"), Some("technical")),
            pack(3, "Other Pack", Some("spectrum"), Some("technical")),
        ];
        assert_eq!(search_catalog(&catalog, "spectrum"), vec![1, 0, 2]);
        assert_eq!(search_catalog(&catalog, "other technical"), vec![2]);
        assert_eq!(search_catalog(&catalog, "   "), vec![0, 1, 2]);
    }

    #[test]
    fn sanitizer_handles_windows_names_and_path_characters() {
        assert_eq!(sanitize_pack_name("CON", 9), "_CON [SMO 9]");
        assert_eq!(
            sanitize_pack_name("Bad/Pack: Name. ", 12),
            "Bad_Pack_ Name [SMO 12]"
        );
        assert_eq!(sanitize_pack_name("Clean Pack", 3), "Clean Pack");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn download_accepts_stale_catalog_sizes_with_and_without_content_length() {
        let root = temp_dir("stale-size");
        fs::create_dir_all(&root).expect("create fixture root");
        let source = root.join("source.zip");
        write_zip(&source, &[("Pack/Song/song.ssc", b"#TITLE:Song;")]);
        let bytes = fs::read(&source).unwrap();
        let actual_size = bytes.len() as u64;
        let mut pack = pack(1, "Pack", None, None);

        for catalog_size in [
            0,
            actual_size - 1,
            actual_size,
            actual_size + 1,
            MAX_ARCHIVE_BYTES + 1,
        ] {
            pack.size_bytes = catalog_size;
            for content_length in [Some(actual_size), None] {
                let archive = root.join("download.zip");
                let staging = root.join("staging");
                let downloaded =
                    write_archive_download(&pack, &archive, bytes.as_slice(), content_length)
                        .expect("catalog size is only advisory");
                assert_eq!(downloaded, actual_size);
                assert_eq!(fs::read(&archive).unwrap(), bytes);
                extract_archive(&archive, &staging, downloaded).expect("extract downloaded ZIP");
                assert_eq!(
                    fs::read(staging.join("Song/song.ssc")).unwrap(),
                    b"#TITLE:Song;"
                );
                fs::remove_file(archive).unwrap();
                fs::remove_dir_all(staging).unwrap();
            }
        }

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[test]
    fn download_rejects_truncated_and_overlong_response_bodies() {
        let root = temp_dir("response-size");
        fs::create_dir_all(&root).expect("create fixture root");
        let archive = root.join("download.zip");
        let mut pack = pack(1, "Pack", None, None);
        pack.size_bytes = 4;

        let error = write_archive_download(&pack, &archive, &b"data"[..], Some(5)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("downloaded 4 bytes, server reported 5")
        );
        fs::remove_file(&archive).unwrap();

        let error = write_archive_download(&pack, &archive, &b"data"[..], Some(3)).unwrap_err();
        assert!(error.to_string().contains("download exceeds 3 bytes"));
        assert_eq!(fs::metadata(&archive).unwrap().len(), 0);

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[test]
    fn download_rejects_empty_and_oversized_responses() {
        let root = temp_dir("response-limit");
        fs::create_dir_all(&root).expect("create fixture root");
        let archive = root.join("download.zip");
        let pack = pack(1, "Pack", None, None);

        for length in [0, MAX_ARCHIVE_BYTES + 1] {
            let error = write_archive_download(&pack, &archive, std::io::empty(), Some(length))
                .unwrap_err();
            assert!(error.to_string().contains("outside the supported range"));
            assert!(!archive.exists());
        }
        let error = write_archive_download(&pack, &archive, std::io::empty(), None).unwrap_err();
        assert!(error.to_string().contains("download is empty"));

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn generated_pack_download_and_extract() {
        let root = temp_dir("generated-http-pack");
        fs::create_dir_all(&root).expect("create fixture root");
        let source = root.join("source.zip");
        write_zip(&source, &[
            ("Generated Pack/Song/song.ssc", b"#TITLE:Generated;"),
            ("Generated Pack/Song/music.ogg", b"audio"),
        ]);
        let bytes = fs::read(&source).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/download/pack/327/", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap(); request.push(byte[0]);
                assert!(request.len() < 8192);
            }
            assert!(request.starts_with(b"GET /download/pack/327/ HTTP/1.1\r\n"));
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
            stream.write_all(&bytes).unwrap();
        });
        let archive = root.join("download.zip");
        let staging = root.join("staging");
        let mut pack = pack(327, "Generated Pack", Some("itg"), Some("stamina"));
        // A stale catalog size must not override the actual HTTP body length.
        pack.size_bytes = 103_325_333;

        let downloaded = download_archive_from(&pack, &archive, &url, PACK_RESUME).expect("download generated pack");
        server.join().unwrap();
        assert_eq!(downloaded, fs::metadata(&archive).unwrap().len());
        extract_archive(&archive, &staging, downloaded).expect("extract generated pack");
        assert_eq!(fs::read(staging.join("Song/song.ssc")).unwrap(), b"#TITLE:Generated;");
        assert_eq!(fs::read(staging.join("Song/music.ogg")).unwrap(), b"audio");

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    /// Resume waits short enough for a test; the stall is long enough that a
    /// busy machine never trips it by accident.
    const QUICK_RESUME: Resume<'static> = Resume {
        delays: &[Duration::ZERO, Duration::ZERO],
        stall: Duration::from_secs(2),
    };

    #[cfg(feature = "reference-tests")]
    type Reply = Box<dyn FnOnce(&mut std::net::TcpStream) + Send>;

    #[cfg(feature = "reference-tests")]
    /// A local server that answers one connection per entry of `replies`, in
    /// order, each on its own thread so a reply that goes quiet holds up no
    /// other, and gives back each request's head, lowercased.
    fn serve_in_turn(replies: Vec<Reply>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/download/pack/327/", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let mut connections = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                connections.push(thread::spawn(move || {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(10)))
                        .unwrap();
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") {
                        stream.read_exact(&mut byte).unwrap();
                        head.push(byte[0]);
                        assert!(head.len() < 8192);
                    }
                    reply(&mut stream);
                    String::from_utf8(head).unwrap().to_ascii_lowercase()
                }));
            }
            connections
                .into_iter()
                .map(|connection| connection.join().unwrap())
                .collect()
        });
        (url, server)
    }

    #[cfg(feature = "reference-tests")]
    /// Answers 200 for all of `bytes`, sends the first `upto` of them, then
    /// either hangs up or, given `quiet`, holds the connection open silently.
    fn reply_then_drop(
        bytes: &Arc<Vec<u8>>,
        upto: usize,
        etag: &'static str,
        quiet: Option<Duration>,
    ) -> Reply {
        let bytes = Arc::clone(bytes);
        Box::new(move |stream| {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: {etag}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes[..upto]).unwrap();
            stream.flush().unwrap();
            if let Some(quiet) = quiet {
                thread::sleep(quiet);
            }
        })
    }

    #[cfg(feature = "reference-tests")]
    /// Answers 206 with `bytes[from..to]` of the whole. The body may go
    /// unread -- a refused answer is hung up on -- so a failed write is fine.
    fn reply_range(bytes: &Arc<Vec<u8>>, from: usize, to: usize) -> Reply {
        let bytes = Arc::clone(bytes);
        Box::new(move |stream| {
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n",
                to - from,
                to - 1,
                bytes.len()
            )
            .unwrap();
            let _ = stream.write_all(&bytes[from..to]);
        })
    }

    #[cfg(feature = "reference-tests")]
    /// A pack archive big enough to take several reads, with a song in it.
    fn resumable_pack(root: &Path) -> Arc<Vec<u8>> {
        let source = root.join("source.zip");
        // Scrambled bytes, so deflate can't shrink the archive to one read.
        let audio: Vec<u8> = (0..300_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        write_zip(
            &source,
            &[
                ("Resumed Pack/Song/song.ssc", b"#TITLE:Resumed;"),
                ("Resumed Pack/Song/music.ogg", &audio),
            ],
        );
        Arc::new(fs::read(&source).unwrap())
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn pack_download_picks_up_where_a_dropped_connection_left_off() {
        let root = temp_dir("resumed-http-pack");
        fs::create_dir_all(&root).expect("create fixture root");
        let bytes = resumable_pack(&root);
        let (first, second, whole) = (bytes.len() / 3, bytes.len() * 2 / 3, bytes.len());
        // Dropped a third of the way in; then a range the server ends at two
        // thirds, which has to be asked on from; then the rest.
        let (url, server) = serve_in_turn(vec![
            reply_then_drop(&bytes, first, "\"v1\"", None),
            reply_range(&bytes, first, second),
            reply_range(&bytes, second, whole),
        ]);
        let archive = root.join("download.zip");
        let staging = root.join("staging");
        let pack = pack(327, "Resumed Pack", None, None);

        let downloaded = download_archive_from(&pack, &archive, &url, QUICK_RESUME)
            .expect("the download resumes");
        let heads = server.join().unwrap();
        assert!(!heads[0].contains("\r\nrange:"));
        assert!(heads[1].contains(&format!("\r\nrange: bytes={first}-\r\n")));
        assert!(heads[1].contains("\r\nif-range: \"v1\"\r\n"));
        assert!(heads[1].contains("\r\naccept-encoding: identity\r\n"));
        assert!(heads[2].contains(&format!("\r\nrange: bytes={second}-\r\n")));
        assert_eq!(downloaded, whole as u64);
        assert_eq!(fs::read(&archive).unwrap(), *bytes);
        extract_archive(&archive, &staging, downloaded).expect("extract the resumed pack");
        assert_eq!(
            fs::read(staging.join("Song/song.ssc")).unwrap(),
            b"#TITLE:Resumed;"
        );

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn pack_download_picks_up_after_the_server_goes_quiet() {
        let root = temp_dir("stalled-http-pack");
        fs::create_dir_all(&root).expect("create fixture root");
        let bytes = resumable_pack(&root);
        let half = bytes.len() / 2;
        let resume = Resume {
            stall: Duration::from_millis(250),
            ..QUICK_RESUME
        };
        let (url, server) = serve_in_turn(vec![
            reply_then_drop(&bytes, half, "\"v1\"", Some(Duration::from_secs(3))),
            reply_range(&bytes, half, bytes.len()),
        ]);
        let archive = root.join("download.zip");
        let pack = pack(327, "Resumed Pack", None, None);

        download_archive_from(&pack, &archive, &url, resume).expect("the download resumes");
        let heads = server.join().unwrap();
        assert!(heads[1].contains(&format!("\r\nrange: bytes={half}-\r\n")));
        assert_eq!(fs::read(&archive).unwrap(), *bytes);

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn pack_download_gives_up_on_a_connection_that_keeps_dropping() {
        let root = temp_dir("dropping-http-pack");
        fs::create_dir_all(&root).expect("create fixture root");
        let bytes = resumable_pack(&root);
        // One answer, then a hang-up for each of the two waits.
        let (url, server) = serve_in_turn(vec![
            reply_then_drop(&bytes, bytes.len() / 3, "\"v1\"", None),
            Box::new(|_| {}),
            Box::new(|_| {}),
        ]);
        let archive = root.join("download.zip");
        let pack = pack(327, "Resumed Pack", None, None);

        let error = download_archive_from(&pack, &archive, &url, QUICK_RESUME).unwrap_err();
        assert_eq!(server.join().unwrap().len(), 3);
        assert!(
            error.to_string().contains("the connection kept dropping"),
            "{error}"
        );

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn pack_download_never_stitches_an_answer_that_is_not_the_rest() {
        let root = temp_dir("restitched-http-pack");
        fs::create_dir_all(&root).expect("create fixture root");
        let bytes = resumable_pack(&root);
        let third = bytes.len() / 3;
        let changed = Arc::new(bytes.iter().rev().copied().collect::<Vec<u8>>());
        let whole_again: Reply = {
            let changed = Arc::clone(&changed);
            Box::new(move |stream| {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v2\"\r\nConnection: close\r\n\r\n",
                    changed.len()
                )
                .unwrap();
                let _ = stream.write_all(&changed);
            })
        };
        let cases: [(Reply, &str); 2] = [
            // The pack changed, so If-Range brought the new one back whole.
            (whole_again, "the server sent the pack from the start"),
            // A range that starts somewhere else.
            (reply_range(&changed, 0, third), "got 0-"),
        ];
        for (reply, reason) in cases {
            let (url, server) =
                serve_in_turn(vec![reply_then_drop(&bytes, third, "\"v1\"", None), reply]);
            let archive = root.join("download.zip");
            let pack = pack(327, "Resumed Pack", None, None);

            let error = download_archive_from(&pack, &archive, &url, QUICK_RESUME).unwrap_err();
            server.join().unwrap();
            let message = error.to_string();
            assert!(message.contains("could not resume"), "{message}");
            assert!(message.contains(reason), "{message}");
            assert_eq!(fs::read(&archive).unwrap(), bytes[..third]);
            fs::remove_file(&archive).unwrap();
        }

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn archive_extracts_beneath_stripped_top_level_directory() {
        let root = temp_dir("extract");
        fs::create_dir_all(&root).expect("create fixture root");
        let archive = root.join("pack.zip");
        let staging = root.join("staging");
        write_zip(
            &archive,
            &[
                ("Original Pack/Song/song.ssc", b"#TITLE:Song;"),
                ("Original Pack/Song/music.ogg", b"audio"),
            ],
        );
        let archive_bytes = fs::metadata(&archive).unwrap().len();

        extract_archive(&archive, &staging, archive_bytes).expect("extract fixture");
        assert!(staging.join("Song/song.ssc").is_file());
        assert!(!staging.join("Original Pack").exists());

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn archive_rejects_traversal_and_multiple_roots() {
        let root = temp_dir("unsafe");
        fs::create_dir_all(&root).expect("create fixture root");
        assert!(portable_archive_parts("Pack/../escape.ssc").is_err());
        assert!(portable_archive_parts("Pack\\..\\escape.ssc").is_err());

        let roots = root.join("roots.zip");
        write_zip(
            &roots,
            &[("Pack A/a.ssc", b"chart"), ("Pack B/b.ssc", b"chart")],
        );
        let error = inspect_archive(&roots, fs::metadata(&roots).unwrap().len()).unwrap_err();
        assert!(error.to_string().contains("one top-level pack directory"));

        fs::remove_dir_all(root).expect("clean fixture root");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn archive_requires_a_supported_simfile() {
        let root = temp_dir("no-simfile");
        fs::create_dir_all(&root).expect("create fixture root");
        let archive = root.join("pack.zip");
        write_zip(&archive, &[("Pack/Song/music.ogg", b"audio")]);
        let error = inspect_archive(&archive, fs::metadata(&archive).unwrap().len()).unwrap_err();
        assert!(error.to_string().contains("contains no .sm"));
        fs::remove_dir_all(root).expect("clean fixture root");
    }
}
