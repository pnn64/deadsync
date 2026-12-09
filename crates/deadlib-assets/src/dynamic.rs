use deadlib_hash::Xxh64;
use deadlib_image::RgbaImage;
use deadlib_log::{debug, warn};
use deadlib_hash::FxHashSet;
use std::{
    collections::HashSet,
    fs,
    hash::{BuildHasher, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Instant,
};

static BANNER_CACHE_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);


#[derive(Clone, Copy, Debug)]
pub struct BannerCacheOptions {
    pub enabled: bool,
}

fn banner_cache_opthash(opts: BannerCacheOptions) -> u64 {
    // XXHash64(seed 0) after write_u8(1), write_u8(enabled), for both options.
    [0xdd8f_621d_bf7f_57f1, 0x52fc_4823_a13c_997a][usize::from(opts.enabled)]
}

const BANNER_CACHE_MAGIC: [u8; 8] = *b"DSBNR02\0";
const BANNER_CACHE_HEADER_SIZE: usize = 16;

#[must_use]
pub fn dynamic_image_cache_path_for(
    path: &Path,
    opts: BannerCacheOptions,
    cache_dir: &Path,
) -> Option<(PathBuf, String)> {
    let canonical = path.canonicalize().ok()?;
    let path_hash = banner_path_hash(&canonical.to_string_lossy());
    let path_hex = format!("{path_hash:016x}");
    let opt_hash = banner_cache_opthash(opts);
    let mut filename = *b"0000000000000000-0000000000000000.rgba";
    filename[..16].copy_from_slice(path_hex.as_bytes());
    let hex = b"0123456789abcdef";
    for (i, byte) in opt_hash.to_be_bytes().into_iter().enumerate() {
        filename[17 + i * 2] = hex[usize::from(byte >> 4)];
        filename[18 + i * 2] = hex[usize::from(byte & 15)];
    }
    // Reserve both separators, the two-character shard, and the fixed filename.
    let mut cache_path = PathBuf::with_capacity(cache_dir.as_os_str().len() + filename.len() + 4);
    cache_path.push(cache_dir);
    cache_path.push(&path_hex[..2]);
    cache_path.push(std::str::from_utf8(&filename).expect("cache filename is ASCII hex"));
    Some((cache_path, path_hex))
}

fn banner_path_hash(path: &str) -> u64 {
    let mut hasher = Xxh64::with_seed(0);
    let bytes = path.as_bytes();
    let mut start = 0;
    for index in deadlib_text::bytes::matches(b'\\', bytes) {
        hasher.write(&bytes[start..index]);
        hasher.write(b"/");
        start = index + 1;
    }
    hasher.write(&bytes[start..]);
    hasher.finish()
}

fn source_newer_than_cache(src: &Path, cache: &fs::Metadata) -> bool {
    let src_m = fs::metadata(src).ok().and_then(|m| m.modified().ok());
    let cache_m = cache.modified().ok();
    match (src_m, cache_m) {
        (Some(src_m), Some(cache_m)) => src_m > cache_m,
        (Some(_), None) => true,
        _ => false,
    }
}

fn ensure_cache_parent(cache_path: &Path) -> bool {
    if let Some(parent) = cache_path.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        warn!(
            "Failed to create banner cache directory '{}': {e}",
            parent.display()
        );
        return false;
    }
    true
}

fn load_raw_cached_banner_image(file: &mut fs::File, file_len: usize) -> Option<RgbaImage> {
    let (width, height, payload_len) = read_raw_banner_header(file, file_len)?;
    let mut payload = vec![0_u8; payload_len];
    file.read_exact(&mut payload).ok()?;
    RgbaImage::from_raw(width, height, payload)
}

fn read_raw_banner_header(reader: &mut impl Read, file_len: usize) -> Option<(u32, u32, usize)> {
    let mut header = [0_u8; BANNER_CACHE_HEADER_SIZE];
    reader.read_exact(&mut header).ok()?;
    if header[..8] != BANNER_CACHE_MAGIC {
        return None;
    }

    let width = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let height = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let payload_len = usize::try_from(width.checked_mul(height)?.checked_mul(4)?).ok()?;
    if file_len != BANNER_CACHE_HEADER_SIZE.checked_add(payload_len)? {
        return None;
    }

    // Match ImageBuffer's channel-first layout check, including empty images
    // with extreme widths on 32-bit targets.
    4usize
        .checked_mul(width as usize)?
        .checked_mul(height as usize)?;
    Some((width, height, payload_len))
}

fn validate_raw_banner(reader: &mut impl Read, file_len: usize) -> Option<()> {
    // Prewarming checks the header against the opened file's length, not its
    // pixels. Payload I/O errors are handled by the full read when the image
    // is actually loaded, which can then rebuild the cache from its source.
    read_raw_banner_header(reader, file_len).map(|_| ())
}

pub fn save_raw_cached_banner_image(cache_path: &Path, rgba: &RgbaImage) -> bool {
    if !ensure_cache_parent(cache_path) {
        return false;
    }
    let parent = cache_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = cache_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("banner.rgba");
    let tmp_seq = BANNER_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp-{}-{tmp_seq}", std::process::id()));

    let write_result =
        fs::File::create(&tmp_path).and_then(|file| write_raw_cached_banner(file, rgba));
    if let Err(e) = write_result {
        warn!(
            "Failed to save raw banner cache '{}': {e}",
            cache_path.to_string_lossy()
        );
        let _ = fs::remove_file(&tmp_path);
        return false;
    }

    if fs::rename(&tmp_path, cache_path).is_err() {
        let _ = fs::remove_file(cache_path);
        if let Err(e) = fs::rename(&tmp_path, cache_path) {
            warn!(
                "Failed to finalize raw banner cache '{}': {e}",
                cache_path.to_string_lossy()
            );
            let _ = fs::remove_file(&tmp_path);
            return false;
        }
    }

    true
}

fn write_raw_cached_banner(mut writer: impl Write, rgba: &RgbaImage) -> std::io::Result<()> {
    let mut header = [0u8; BANNER_CACHE_HEADER_SIZE];
    header[..8].copy_from_slice(&BANNER_CACHE_MAGIC);
    header[8..12].copy_from_slice(&rgba.width().to_le_bytes());
    header[12..16].copy_from_slice(&rgba.height().to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(rgba.as_raw())
}

fn load_cached_banner_image(cache_path: &Path, source_path: &Path) -> Option<RgbaImage> {
    with_cached_banner(cache_path, source_path, load_raw_cached_banner_image)
}

fn with_cached_banner<T>(
    cache_path: &Path,
    source_path: &Path,
    read: impl FnOnce(&mut fs::File, usize) -> Option<T>,
) -> Option<T> {
    let mut file = match fs::File::open(cache_path) {
        Ok(file) => Some(file),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => None,
    };
    // Read freshness, length and pixels from the same opened cache entry.
    // If opening fails, preserve the existing stale/invalid cleanup policy.
    let metadata = file
        .as_ref()
        .map_or_else(|| fs::metadata(cache_path), fs::File::metadata)
        .ok()?;
    if metadata.is_file() && !source_newer_than_cache(source_path, &metadata) {
        if let Some(value) = file
            .as_mut()
            .and_then(|file| read(file, usize::try_from(metadata.len()).ok()?))
        {
            return Some(value);
        }
        drop(file);
        let _ = fs::remove_file(cache_path);
        debug!(
            "Invalid raw banner cache '{}'; rebuilding.",
            cache_path.to_string_lossy()
        );
    }
    None
}

fn prune_stale_banner_cache_variants(cache_path: &Path, path_hex: &str) {
    let Some(parent) = cache_path.parent() else {
        return;
    };
    let Some(current_name) = cache_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };

    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == current_name
            || !name
                .strip_prefix(path_hex)
                .is_some_and(|suffix| suffix.starts_with('-'))
        {
            continue;
        }
        if !(name.ends_with(".rgba") || name.ends_with(".png")) {
            continue;
        }
        let path = entry.path();
        let is_file = match entry.file_type() {
            Ok(kind) if !kind.is_symlink() => kind.is_file(),
            _ => path.is_file(),
        };
        if !is_file {
            continue;
        }
        if let Err(e) = fs::remove_file(&path) {
            warn!(
                "Failed to remove stale banner cache variant '{}': {e}",
                path.display()
            );
        }
    }
}

pub fn save_cached_banner_image(cache_path: &Path, path_hex: &str, rgba: &RgbaImage) {
    if !save_raw_cached_banner_image(cache_path, rgba) {
        return;
    }
    prune_stale_banner_cache_variants(cache_path, path_hex);
}

pub fn load_or_build_cached_dynamic_image(
    path: &Path,
    opts: BannerCacheOptions,
    cache_dir: &Path,
    decode: fn(&Path) -> deadlib_image_io::ImageResult<RgbaImage>,
) -> deadlib_image_io::ImageResult<RgbaImage> {
    let Some((cache_path, path_hex)) = dynamic_image_cache_path_for(path, opts, cache_dir) else {
        return decode(path);
    };

    if let Some(rgba) = load_cached_banner_image(&cache_path, path) {
        return Ok(rgba);
    }

    let rgba = decode(path)?;
    save_cached_banner_image(&cache_path, &path_hex, &rgba);
    Ok(rgba)
}

#[inline(always)]
#[must_use]
pub fn is_cacheable_dynamic_image_path(path: &Path) -> bool {
    path_has_extension(
        path,
        &[
            "png", "jpg", "jpeg", "gif", "bmp", "webp", "tga", "tif", "tiff", "mp4", "avi", "f4v",
            "flv", "m4v", "mov", "ogv", "webm", "mkv", "mpg", "mpeg", "wmv",
        ],
    )
}

#[inline(always)]
#[must_use]
pub fn is_dynamic_video_path(path: &Path) -> bool {
    path_has_extension(
        path,
        &[
            "mp4", "avi", "f4v", "flv", "m4v", "mov", "ogv", "webm", "mkv", "mpg", "mpeg", "wmv",
        ],
    )
}

#[inline(always)]
fn path_has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

pub fn ensure_cached_dynamic_image_on_disk(
    path: &Path,
    opts: BannerCacheOptions,
    cache_dir: &Path,
    decode: fn(&Path) -> deadlib_image_io::ImageResult<RgbaImage>,
) -> deadlib_image_io::ImageResult<bool> {
    let Some((cache_path, path_hex)) = dynamic_image_cache_path_for(path, opts, cache_dir) else {
        return Ok(false);
    };
    ensure_cached_dynamic_image_at(path, &cache_path, &path_hex, decode)
}

fn ensure_cached_dynamic_image_at(
    path: &Path,
    cache_path: &Path,
    path_hex: &str,
    decode: fn(&Path) -> deadlib_image_io::ImageResult<RgbaImage>,
) -> deadlib_image_io::ImageResult<bool> {
    if with_cached_banner(cache_path, path, validate_raw_banner).is_some() {
        return Ok(false);
    }
    let rgba = decode(path)?;
    save_cached_banner_image(cache_path, path_hex, &rgba);
    Ok(true)
}

pub enum DynamicImagePrewarmOutcome {
    Built { path: PathBuf, millis: f64 },
    Reused { path: PathBuf, millis: f64 },
    SkippedNonFile { path: PathBuf },
    SkippedNonImage { path: PathBuf },
    Failed { path: PathBuf, msg: String },
}

#[derive(Clone)]
pub struct DynamicImagePrewarmJob {
    pub path: PathBuf,
    pub opts: BannerCacheOptions,
    pub cache_dir: Arc<Path>,
    pub label: &'static str,
    cache_location: Option<DynamicImageCacheLocation>,
}

#[derive(Clone)]
struct DynamicImageCacheLocation {
    path: PathBuf,
    path_hex: String,
}

struct DynamicImagePrewarmResult {
    label: &'static str,
    outcome: DynamicImagePrewarmOutcome,
}

pub fn push_dynamic_image_prewarm_jobs<S: BuildHasher>(
    jobs: &mut Vec<DynamicImagePrewarmJob>,
    unique: &mut HashSet<String, S>,
    paths: &[PathBuf],
    opts: BannerCacheOptions,
    cache_dir: &Path,
    label: &'static str,
) -> usize {
    if !opts.enabled {
        return 0;
    }
    let mut duplicate = 0usize;
    let mut shared_cache_dir = None;
    for path in paths {
        let cache_location = dynamic_image_cache_path_for(path, opts, cache_dir)
            .map(|(path, path_hex)| DynamicImageCacheLocation { path, path_hex });
        let dedupe_key = cache_location.as_ref().map_or_else(
            || path.to_string_lossy().replace('\\', "/"),
            |location| location.path.to_string_lossy().replace('\\', "/"),
        );
        if unique.insert(dedupe_key) {
            let cache_dir = shared_cache_dir.get_or_insert_with(|| Arc::<Path>::from(cache_dir));
            jobs.push(DynamicImagePrewarmJob {
                path: path.clone(),
                opts,
                cache_dir: Arc::clone(cache_dir),
                label,
                cache_location,
            });
        } else {
            duplicate += 1;
        }
    }
    duplicate
}

#[inline(always)]
#[must_use]
pub fn dynamic_image_prewarm_dedupe_key(
    path: &Path,
    opts: BannerCacheOptions,
    cache_dir: &Path,
) -> String {
    dynamic_image_cache_path_for(path, opts, cache_dir).map_or_else(
        || path.to_string_lossy().replace('\\', "/"),
        |(cache_path, _)| cache_path.to_string_lossy().replace('\\', "/"),
    )
}

#[inline(always)]
pub fn dynamic_image_prewarm_workers(job_count: usize) -> usize {
    if job_count == 0 {
        return 0;
    }
    std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(1)
        .min(job_count.div_ceil(DYNAMIC_IMAGE_PREWARM_BATCH_SIZE))
}

#[inline(always)]
fn prewarm_one_dynamic_image(
    job: DynamicImagePrewarmJob,
    decode: fn(&Path) -> deadlib_image_io::ImageResult<RgbaImage>,
) -> DynamicImagePrewarmOutcome {
    let DynamicImagePrewarmJob {
        path,
        opts,
        cache_dir,
        cache_location,
        ..
    } = job;
    if !path.is_file() {
        return DynamicImagePrewarmOutcome::SkippedNonFile { path };
    }
    if !is_cacheable_dynamic_image_path(&path) {
        return DynamicImagePrewarmOutcome::SkippedNonImage { path };
    }

    let started = Instant::now();
    let cached = cache_location.map_or_else(
        || ensure_cached_dynamic_image_on_disk(&path, opts, &cache_dir, decode),
        |location| {
            ensure_cached_dynamic_image_at(&path, &location.path, &location.path_hex, decode)
        },
    );
    match cached {
        Ok(true) => DynamicImagePrewarmOutcome::Built {
            path,
            millis: started.elapsed().as_secs_f64() * 1000.0,
        },
        Ok(false) => DynamicImagePrewarmOutcome::Reused {
            path,
            millis: started.elapsed().as_secs_f64() * 1000.0,
        },
        Err(e) => DynamicImagePrewarmOutcome::Failed {
            path,
            msg: e.to_string(),
        },
    }
}

// Eight jobs amortize each scheduler and result-channel operation while still
// redistributing work often enough for differently sized artwork files.
const DYNAMIC_IMAGE_PREWARM_BATCH_SIZE: usize = 8;

struct DynamicImagePrewarmResultBatch<R> {
    items: [Option<R>; DYNAMIC_IMAGE_PREWARM_BATCH_SIZE],
}

impl<R> DynamicImagePrewarmResultBatch<R> {
    fn new() -> Self {
        Self {
            items: std::array::from_fn(|_| None),
        }
    }

    fn push(&mut self, index: usize, result: R) {
        self.items[index] = Some(result);
    }
}

fn claim_dynamic_image_prewarm_batch<T>(
    jobs: &Mutex<std::vec::IntoIter<T>>,
    batch: &mut Vec<T>,
) -> bool {
    batch.clear();
    let Ok(mut jobs) = jobs.lock() else {
        return false;
    };
    for _ in 0..DYNAMIC_IMAGE_PREWARM_BATCH_SIZE {
        let Some(job) = jobs.next() else {
            break;
        };
        batch.push(job);
    }
    !batch.is_empty()
}

fn parallel_map_dynamic_image_prewarm_batches<T, R>(
    jobs: Vec<T>,
    worker_count: usize,
    work: impl Fn(T) -> R + Sync,
    mut consume: impl FnMut(DynamicImagePrewarmResultBatch<R>),
) where
    T: Send,
    R: Send,
{
    let jobs = Mutex::new(jobs.into_iter());
    let (result_tx, result_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let result_tx = result_tx.clone();
            let jobs = &jobs;
            let work = &work;
            workers.push(scope.spawn(move || {
                let mut job_batch = Vec::with_capacity(DYNAMIC_IMAGE_PREWARM_BATCH_SIZE);
                while claim_dynamic_image_prewarm_batch(jobs, &mut job_batch) {
                    let mut results = DynamicImagePrewarmResultBatch::new();
                    for (index, job) in job_batch.drain(..).enumerate() {
                        results.push(index, work(job));
                    }
                    if result_tx.send(results).is_err() {
                        return;
                    }
                }
            }));
        }
        drop(result_tx);
        for results in result_rx {
            consume(results);
        }
        for worker in workers {
            let _ = worker.join();
        }
    });
}

pub fn prewarm_dynamic_image_jobs_with_progress<F>(
    input_count: usize,
    jobs: Vec<DynamicImagePrewarmJob>,
    duplicate: usize,
    label: &'static str,
    decode: fn(&Path) -> deadlib_image_io::ImageResult<RgbaImage>,
    progress: &mut F,
) where
    F: FnMut(usize, usize, Option<&Path>),
{
    let started = Instant::now();
    let worker_count = dynamic_image_prewarm_workers(jobs.len());
    let total_jobs = jobs.len();
    progress(0, total_jobs, None);
    debug!(
        "{label} cache prewarm start: {input_count} input, {total_jobs} unique, {duplicate} duplicate, {worker_count} worker threads."
    );

    let mut prepared = 0usize;
    let mut built = 0usize;
    let mut reused = 0usize;
    let mut skipped_non_file = 0usize;
    let mut skipped_non_image = 0usize;
    let mut failed = 0usize;
    let mut built_ms = 0.0f64;
    let mut reused_ms = 0.0f64;
    let mut completed = 0usize;
    parallel_map_dynamic_image_prewarm_batches(
        jobs,
        worker_count,
        |job| {
            let label = job.label;
            let outcome = prewarm_one_dynamic_image(job, decode);
            DynamicImagePrewarmResult { label, outcome }
        },
        |results| {
            for result in results.items.into_iter().flatten() {
                let current_path = match &result.outcome {
                    DynamicImagePrewarmOutcome::Built { path, .. }
                    | DynamicImagePrewarmOutcome::Reused { path, .. }
                    | DynamicImagePrewarmOutcome::SkippedNonFile { path }
                    | DynamicImagePrewarmOutcome::SkippedNonImage { path }
                    | DynamicImagePrewarmOutcome::Failed { path, .. } => Some(path.as_path()),
                };
                completed = completed.saturating_add(1);
                progress(completed, total_jobs, current_path);
                match result.outcome {
                    DynamicImagePrewarmOutcome::Built { millis, .. } => {
                        prepared += 1;
                        built += 1;
                        built_ms += millis;
                    }
                    DynamicImagePrewarmOutcome::Reused { millis, .. } => {
                        prepared += 1;
                        reused += 1;
                        reused_ms += millis;
                    }
                    DynamicImagePrewarmOutcome::SkippedNonFile { .. } => skipped_non_file += 1,
                    DynamicImagePrewarmOutcome::SkippedNonImage { .. } => skipped_non_image += 1,
                    DynamicImagePrewarmOutcome::Failed { path, msg } => {
                        failed += 1;
                        warn!(
                            "{} cache prewarm failed for '{}': {}",
                            result.label,
                            path.display(),
                            msg
                        );
                    }
                }
            }
        },
    );

    let elapsed = started.elapsed().as_secs_f64();
    let prep_per_sec = if elapsed > 0.0 {
        prepared as f64 / elapsed
    } else {
        0.0
    };
    let built_avg_ms = if built > 0 {
        built_ms / built as f64
    } else {
        0.0
    };
    let reused_avg_ms = if reused > 0 {
        reused_ms / reused as f64
    } else {
        0.0
    };
    debug!(
        "{} cache prewarm complete in {:.2}s: prepared={} (built={}, reused={}), \
         skipped={} (non-file={}, non-image={}, duplicate={}), failed={}, workers={}, \
         throughput={:.1}/s, avg_ms={{built:{:.2}, reused:{:.2}}}.",
        label,
        elapsed,
        prepared,
        built,
        reused,
        skipped_non_file + skipped_non_image + duplicate,
        skipped_non_file,
        skipped_non_image,
        duplicate,
        failed,
        worker_count,
        prep_per_sec,
        built_avg_ms,
        reused_avg_ms
    );
}

#[must_use]
pub fn dedupe_dynamic_keys(keys: Vec<String>) -> Vec<String> {
    let mut keys = keys;
    let mut seen =
        FxHashSet::<&str>::with_capacity_and_hasher(keys.len(), deadlib_hash::FxBuildHasher);
    let mut keep = Vec::with_capacity(keys.len());
    keep.extend(keys.iter().map(|key| seen.insert(key.as_str())));
    drop(seen);

    let mut keep = keep.into_iter();
    keys.retain(|_| keep.next().expect("one keep flag per dynamic key"));
    keys
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicVideoTiming {
    anchor_gameplay_sec: f32,
    anchor_media_sec: f32,
    rate: f32,
}

impl DynamicVideoTiming {
    #[inline(always)]
    #[must_use]
    pub const fn new(anchor_gameplay_sec: f32, rate: f32) -> Self {
        Self {
            anchor_gameplay_sec,
            anchor_media_sec: 0.0,
            rate: normalize_video_rate(rate),
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn rate(&self) -> f32 {
        self.rate
    }

    #[inline(always)]
    #[must_use]
    pub fn play_time(&self, gameplay_time_sec: f32) -> f32 {
        dynamic_video_play_time(
            gameplay_time_sec,
            self.anchor_gameplay_sec,
            self.anchor_media_sec,
            self.rate,
        )
    }

    #[inline(always)]
    pub fn set_rate(&mut self, rate: f32, gameplay_time_sec: f32) {
        let media_time = self.play_time(gameplay_time_sec);
        self.anchor_gameplay_sec = gameplay_time_sec;
        self.anchor_media_sec = media_time;
        self.rate = normalize_video_rate(rate);
    }
}

#[inline(always)]
#[must_use]
pub const fn normalize_video_rate(rate: f32) -> f32 {
    if rate.is_finite() { rate.max(0.0) } else { 1.0 }
}

#[inline(always)]
#[must_use]
pub fn dynamic_video_play_time(
    gameplay_time_sec: f32,
    anchor_gameplay_sec: f32,
    anchor_media_sec: f32,
    rate: f32,
) -> f32 {
    let elapsed = (gameplay_time_sec - anchor_gameplay_sec).max(0.0);
    (anchor_media_sec.max(0.0) + elapsed * normalize_video_rate(rate)).max(0.0)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TMP_ID: AtomicUsize = AtomicUsize::new(1);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let id = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "deadlib-assets-{name}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn test_rgba(color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_raw(1, 1, color.to_vec()).expect("test pixel should match image size")
    }

    fn write_test_png(path: &Path, color: [u8; 4]) {
        deadlib_image_io::save_png(path, &test_rgba(color)).unwrap();
    }

    fn load_raw_cached_banner_image(path: &Path) -> Option<RgbaImage> {
        super::load_cached_banner_image(path, path)
    }

    #[test]
    fn dedupe_dynamic_keys_preserves_first_owner_order() {
        assert_eq!(
            dedupe_dynamic_keys(vec![
                "banner.mp4".to_string(),
                "shared.mp4".to_string(),
                "banner.mp4".to_string(),
                "shared.mp4".to_string(),
                "bg.mp4".to_string(),
            ]),
            vec![
                "banner.mp4".to_string(),
                "shared.mp4".to_string(),
                "bg.mp4".to_string(),
            ]
        );
    }

    #[test]
    fn dedupe_dynamic_keys_handles_empty_unique_and_repeated_inputs() {
        assert!(dedupe_dynamic_keys(Vec::new()).is_empty());
        assert_eq!(
            dedupe_dynamic_keys(vec!["a".into(), "b".into(), "c".into()]),
            vec!["a", "b", "c"]
        );
        assert_eq!(
            dedupe_dynamic_keys(vec!["same".into(), "same".into(), "same".into()]),
            vec!["same"]
        );
    }

    #[test]
    fn dynamic_video_play_time_uses_local_anchor() {
        assert_eq!(dynamic_video_play_time(12.5, 10.0, 0.0, 1.0), 2.5);
        assert_eq!(dynamic_video_play_time(9.0, 10.0, 0.0, 1.0), 0.0);
        assert_eq!(dynamic_video_play_time(12.5, 10.0, 4.0, 0.5), 5.25);
        assert_eq!(dynamic_video_play_time(20.0, 10.0, 3.0, 0.0), 3.0);
        assert_eq!(dynamic_video_play_time(-2.0, -3.0, 0.0, 1.0), 1.0);
        assert_eq!(dynamic_video_play_time(0.0, -3.0, 0.0, 1.0), 3.0);
    }

    #[test]
    fn dynamic_video_timing_rate_change_preserves_media_time() {
        let mut timing = DynamicVideoTiming::new(10.0, 1.0);
        assert_eq!(timing.play_time(12.0), 2.0);

        timing.set_rate(0.0, 12.0);
        assert_eq!(timing.play_time(20.0), 2.0);

        timing.set_rate(2.0, 20.0);
        assert_eq!(timing.play_time(21.5), 5.0);
    }

    #[test]
    fn video_timing_keeps_neg_start() {
        let timing = DynamicVideoTiming::new(-3.0, 1.0);

        assert_eq!(timing.play_time(-4.0), 0.0);
        assert_eq!(timing.play_time(-2.0), 1.0);
        assert_eq!(timing.play_time(0.0), 3.0);
    }

    #[test]
    fn dynamic_image_prewarm_workers_are_bounded_by_jobs() {
        assert_eq!(dynamic_image_prewarm_workers(0), 0);
        assert_eq!(dynamic_image_prewarm_workers(1), 1);
    }

    #[test]
    fn dynamic_image_prewarm_jobs_share_one_cache_directory_allocation() {
        let opts = BannerCacheOptions { enabled: true };
        let cache_dir = Path::new("cache/artwork");
        let mut jobs = Vec::new();
        let mut unique = HashSet::new();
        let paths = [PathBuf::from("a.png"), PathBuf::from("b.png")];

        assert_eq!(
            push_dynamic_image_prewarm_jobs(
                &mut jobs,
                &mut unique,
                &paths,
                opts,
                cache_dir,
                "Banner",
            ),
            0
        );

        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].cache_dir.as_ref(), cache_dir);
        assert!(Arc::ptr_eq(&jobs[0].cache_dir, &jobs[1].cache_dir));
    }

    #[test]
    fn prepared_dynamic_image_cache_location_builds_the_expected_entry() {
        let dir = TempDir::new("prepared-prewarm-location");
        let cache_dir = dir.path().join("cache");
        let source = dir.path().join("banner.mp4");
        let opts = BannerCacheOptions { enabled: true };
        fs::write(&source, b"poster source").unwrap();
        let expected_cache = dynamic_image_cache_path_for(&source, opts, &cache_dir)
            .expect("test source canonicalizes")
            .0;
        let mut jobs = Vec::new();
        let mut unique = HashSet::new();
        assert_eq!(
            push_dynamic_image_prewarm_jobs(
                &mut jobs,
                &mut unique,
                std::slice::from_ref(&source),
                opts,
                &cache_dir,
                "Banner",
            ),
            0
        );
        let mut progress = Vec::new();

        prewarm_dynamic_image_jobs_with_progress(
            1,
            jobs,
            0,
            "Artwork",
            |path| {
                assert_eq!(path.file_name().unwrap(), "banner.mp4");
                Ok(test_rgba([4, 3, 2, 1]))
            },
            &mut |completed, total, path| {
                progress.push((completed, total, path.map(Path::to_path_buf)));
            },
        );

        assert_eq!(
            load_raw_cached_banner_image(&expected_cache),
            Some(test_rgba([4, 3, 2, 1]))
        );
        assert_eq!(progress, [(0, 1, None), (1, 1, Some(source))]);
    }

    #[test]
    fn batched_dynamic_image_prewarm_reports_every_job() {
        let opts = BannerCacheOptions { enabled: true };
        let cache_dir = Path::new("cache/artwork");
        let paths = (0..19)
            .map(|index| PathBuf::from(format!("missing-{index}.png")))
            .collect::<Vec<_>>();
        let mut jobs = Vec::with_capacity(paths.len());
        let mut unique = HashSet::with_capacity(paths.len());
        let duplicate = push_dynamic_image_prewarm_jobs(
            &mut jobs,
            &mut unique,
            &paths,
            opts,
            cache_dir,
            "Banner",
        );
        let mut progress = Vec::new();

        prewarm_dynamic_image_jobs_with_progress(
            paths.len(),
            jobs,
            duplicate,
            "Artwork",
            |_| panic!("missing artwork must never reach the decoder"),
            &mut |completed, total, path| {
                progress.push((completed, total, path.map(Path::to_path_buf)));
            },
        );

        assert_eq!(progress.len(), paths.len() + 1);
        assert_eq!(progress[0], (0, paths.len(), None));
        assert!(
            progress
                .iter()
                .enumerate()
                .all(|(index, (completed, total, _))| {
                    *completed == index && *total == paths.len()
                })
        );
        let mut reported = progress
            .into_iter()
            .skip(1)
            .filter_map(|(_, _, path)| path)
            .collect::<Vec<_>>();
        reported.sort_unstable();
        let mut expected = paths;
        expected.sort_unstable();
        assert_eq!(reported, expected);
    }

    #[test]
    fn push_dynamic_image_prewarm_jobs_dedupes_by_cache_path() {
        let dir = TempDir::new("prewarm-job-dedupe");
        let cache_dir = dir.path().join("cache");
        let src = dir.path().join("banner.png");
        let opts = BannerCacheOptions { enabled: true };
        let mut jobs = Vec::new();
        let mut unique = HashSet::new();

        let duplicates = push_dynamic_image_prewarm_jobs(
            &mut jobs,
            &mut unique,
            &[src.clone(), src],
            opts,
            &cache_dir,
            "Banner",
        );

        assert_eq!(duplicates, 1);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].label, "Banner");
        assert_eq!(jobs[0].cache_dir.as_ref(), cache_dir);
    }

    #[test]
    fn raw_banner_cache_load_round_trips_exact_pixels() {
        let dir = TempDir::new("raw-cache-round-trip");
        let cache_path = dir.path().join("banner.rgba");
        let expected = RgbaImage::from_fn(7, 3, |x, y| {
            deadlib_image::Rgba([x as u8, y as u8, x.wrapping_mul(y) as u8, 255])
        });

        assert!(save_raw_cached_banner_image(&cache_path, &expected));
        assert_eq!(load_raw_cached_banner_image(&cache_path), Some(expected));
    }

    #[test]
    fn streamed_raw_cache_bytes_match_cache_layout() {
        let rgba = RgbaImage::from_raw(2, 2, (0..16).collect()).unwrap();
        let mut expected = Vec::with_capacity(BANNER_CACHE_HEADER_SIZE + rgba.as_raw().len());
        expected.extend_from_slice(&BANNER_CACHE_MAGIC);
        expected.extend_from_slice(&rgba.width().to_le_bytes());
        expected.extend_from_slice(&rgba.height().to_le_bytes());
        expected.extend_from_slice(rgba.as_raw());
        let mut actual = Vec::new();

        write_raw_cached_banner(&mut actual, &rgba).unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn raw_banner_prewarm_reads_only_the_header() {
        let rgba = RgbaImage::from_pixel(512, 128, deadlib_image::Rgba([1, 2, 3, 4]));
        let mut bytes = Vec::new();
        write_raw_cached_banner(&mut bytes, &rgba).unwrap();
        let file_len = bytes.len();

        // The reader exposes no payload bytes, but the opened file's metadata
        // would report its complete length. Prewarming must not request pixels.
        let mut header = &bytes[..BANNER_CACHE_HEADER_SIZE];
        assert_eq!(validate_raw_banner(&mut header, file_len), Some(()));
        assert!(header.is_empty());
    }

    #[test]
    fn raw_banner_prewarm_rejects_invalid_headers_and_lengths() {
        let rgba = test_rgba([1, 2, 3, 4]);
        let mut bytes = Vec::new();
        write_raw_cached_banner(&mut bytes, &rgba).unwrap();
        let file_len = bytes.len();
        assert_eq!(
            validate_raw_banner(&mut bytes.as_slice(), file_len - 1),
            None
        );
        assert_eq!(
            validate_raw_banner(&mut bytes.as_slice(), file_len + 1),
            None
        );
        assert_eq!(validate_raw_banner(&mut &bytes[..8], file_len), None);

        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 1;
        assert_eq!(
            validate_raw_banner(&mut bad_magic.as_slice(), file_len),
            None
        );

        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(validate_raw_banner(&mut bytes.as_slice(), file_len), None);
    }

    #[test]
    fn artwork_prewarm_reuses_fresh_cache_and_rebuilds_invalid_or_stale_cache() {
        let dir = TempDir::new("prewarm-cache-freshness");
        let src = dir.path().join("banner.png");
        let cache_dir = dir.path().join("cache");
        let opts = BannerCacheOptions { enabled: true };
        let expected = test_rgba([1, 2, 3, 4]);
        write_test_png(&src, [1, 2, 3, 4]);
        let (cache_path, _) = dynamic_image_cache_path_for(&src, opts, &cache_dir).unwrap();
        assert!(save_raw_cached_banner_image(&cache_path, &expected));

        assert!(
            !ensure_cached_dynamic_image_on_disk(&src, opts, &cache_dir, |_| {
                panic!("fresh artwork cache must not decode its source")
            })
            .unwrap()
        );

        let rebuild = || {
            ensure_cached_dynamic_image_on_disk(&src, opts, &cache_dir, deadlib_image_io::open)
                .unwrap()
        };

        let file = fs::OpenOptions::new()
            .write(true)
            .open(&cache_path)
            .unwrap();
        file.set_len((BANNER_CACHE_HEADER_SIZE + 3) as u64).unwrap();
        drop(file);
        assert!(rebuild());
        assert_eq!(
            load_cached_banner_image(&cache_path, &src),
            Some(expected.clone())
        );

        let file = fs::OpenOptions::new()
            .write(true)
            .open(&cache_path)
            .unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1))
            .unwrap();
        drop(file);
        assert!(rebuild());
        assert_eq!(load_cached_banner_image(&cache_path, &src), Some(expected));
    }

    #[test]
    fn raw_banner_cache_load_rejects_wrong_payload_lengths() {
        let dir = TempDir::new("raw-cache-length-validation");
        let cache_path = dir.path().join("banner.rgba");
        let expected = RgbaImage::from_pixel(4, 2, deadlib_image::Rgba([1, 2, 3, 4]));
        assert!(save_raw_cached_banner_image(&cache_path, &expected));

        let mut truncated = fs::read(&cache_path).unwrap();
        truncated.pop();
        fs::write(&cache_path, truncated).unwrap();
        assert_eq!(load_raw_cached_banner_image(&cache_path), None);

        assert!(save_raw_cached_banner_image(&cache_path, &expected));
        let mut oversized = fs::read(&cache_path).unwrap();
        oversized.push(0);
        fs::write(&cache_path, oversized).unwrap();
        assert_eq!(load_raw_cached_banner_image(&cache_path), None);
    }

    #[test]
    fn cache_hit_skips_stale_variant_prune() {
        let dir = TempDir::new("cache-hit-no-prune");
        let src = dir.path().join("banner.png");
        let cache_dir = dir.path().join("cache");
        let opts = BannerCacheOptions { enabled: true };
        let expected = test_rgba([1, 2, 3, 4]);

        write_test_png(&src, [1, 2, 3, 4]);
        let (cache_path, path_hex) = dynamic_image_cache_path_for(&src, opts, &cache_dir).unwrap();
        let stale_path = cache_path
            .parent()
            .unwrap()
            .join(format!("{path_hex}-ffffffffffffffff.rgba"));
        assert!(save_raw_cached_banner_image(&cache_path, &expected));
        assert!(save_raw_cached_banner_image(
            &stale_path,
            &test_rgba([9, 8, 7, 6])
        ));

        let rgba = load_or_build_cached_dynamic_image(&src, opts, &cache_dir, |_| {
            panic!("cache hit must not decode the source")
        })
        .expect("cache hit should load cached image");

        assert_eq!(rgba, expected);
        assert!(stale_path.is_file());
    }

    #[test]
    fn cache_write_prunes_stale_variants() {
        let dir = TempDir::new("cache-write-prune");
        let src = dir.path().join("banner.png");
        let cache_dir = dir.path().join("cache");
        let opts = BannerCacheOptions { enabled: true };
        let current = test_rgba([4, 3, 2, 1]);

        write_test_png(&src, [4, 3, 2, 1]);
        let (cache_path, path_hex) = dynamic_image_cache_path_for(&src, opts, &cache_dir).unwrap();
        let stale_path = cache_path
            .parent()
            .unwrap()
            .join(format!("{path_hex}-eeeeeeeeeeeeeeee.rgba"));
        assert!(save_raw_cached_banner_image(
            &stale_path,
            &test_rgba([7, 7, 7, 7])
        ));

        save_cached_banner_image(&cache_path, &path_hex, &current);

        assert!(cache_path.is_file());
        assert!(!stale_path.exists());
    }
}
