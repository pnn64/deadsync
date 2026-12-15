use deadlib_os::calendar::{CivilDateTime, DateFormat, LocalDateTime};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

#[cfg(not(windows))]
use std::ffi::OsStr;

/// Total number of log files to retain: the live log plus the most
/// recent `MAX_LOG_FILES - 1` timestamped backups of previous runs.
const MAX_LOG_FILES: usize = 3;
static FILE_LOGGING_ENABLED: AtomicBool = AtomicBool::new(true);
static LOG_FILE: OnceLock<Mutex<Option<File>>> = OnceLock::new();
static LOG_FILE_PATH: OnceLock<PathBuf> = OnceLock::new();

pub use deadlib_log::with_file_context;
use deadlib_log::{Level, LevelFilter, Logger, Record};

mod filter;
use filter::{PlatformFilter, platform_target_enabled};

static LOGGER: OnceLock<Logger<TeeWriter, PlatformFilter>> = OnceLock::new();

#[derive(Debug, Clone, Copy)]
pub struct StartupBuildInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub build_hash: &'static str,
    pub build_stamp: &'static str,
}

struct TeeWriter {
    stderr: io::Stderr,
}

impl TeeWriter {
    fn new() -> Self {
        Self {
            stderr: io::stderr(),
        }
    }

    fn write_file(&self, buf: &[u8]) {
        if !FILE_LOGGING_ENABLED.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut slot) = log_file_slot().lock()
            && let Some(file) = slot.as_mut()
        {
            let _ = file.write_all(buf);
        }
    }

    fn flush_file(&self) {
        if !FILE_LOGGING_ENABLED.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut slot) = log_file_slot().lock()
            && let Some(file) = slot.as_mut()
        {
            let _ = file.flush();
        }
    }
}

impl Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stderr.write_all(buf)?;
        self.write_file(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stderr.flush()?;
        self.flush_file();
        Ok(())
    }
}

fn log_file_slot() -> &'static Mutex<Option<File>> {
    LOG_FILE.get_or_init(|| Mutex::new(None))
}

fn reset_log_file(path: &Path) {
    if let Ok(mut slot) = log_file_slot().lock() {
        *slot = open_log_file(path);
    }
}

/// Rotates logs so the previous run is preserved under a timestamped name.
///
/// The live path always points at the current run. Before it is truncated the
/// existing file is archived with a timestamp in its name (stamped from
/// its last-modified time), then older backups are pruned so at most
/// `keep` files total remain on disk (the live log plus `keep - 1` backups).
fn rotate_log_files(path: &Path, keep: usize) {
    let backups = match keep.checked_sub(1) {
        Some(n) if n > 0 => n,
        // Only the live log is retained; truncation alone handles that.
        _ => return,
    };
    if path.exists()
        && let Some(dest) = timestamped_backup_path(path)
    {
        let _ = std::fs::rename(path, dest);
    }
    prune_old_logs(path, backups);
}

/// Builds a unique timestamped backup path next to `path`, e.g.
/// `application.log` -> `application-2026-06-15_175005.log`. A numeric suffix is
/// appended if a backup from the same second already exists.
fn timestamped_backup_path(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or_else(|_| SystemTime::now());
    let stamp = LocalDateTime::from_system_time(modified)
        .expect("file timestamp outside supported calendar range")
        .format(DateFormat::FileStamp);
    let name = |suffix: &str| match &ext {
        Some(ext) => format!("{stem}-{stamp}{suffix}.{ext}"),
        None => format!("{stem}-{stamp}{suffix}"),
    };
    let mut candidate = dir.join(name(""));
    let mut counter = 1;
    while candidate.exists() {
        candidate = dir.join(name(&format!("-{counter}")));
        counter += 1;
    }
    Some(candidate)
}

/// Deletes the oldest timestamped backups, keeping the newest `keep`.
fn prune_old_logs(path: &Path, keep: usize) {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let scan_dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
        return;
    };
    let prefix = format!("{stem}-");
    let suffix = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    let Ok(entries) = std::fs::read_dir(scan_dir) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(&prefix) {
                return None;
            }
            if let Some(suffix) = &suffix
                && !name.ends_with(suffix)
            {
                return None;
            }
            let path = entry.path();
            path.is_file().then_some(path)
        })
        .collect();
    if backups.len() <= keep {
        return;
    }
    // Timestamped names sort chronologically, so the oldest sort first.
    backups.sort();
    let remove_count = backups.len() - keep;
    for old in backups.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(old);
    }
}

fn open_log_file(path: &Path) -> Option<File> {
    if FILE_LOGGING_ENABLED.load(Ordering::Relaxed) {
        rotate_log_files(path, MAX_LOG_FILES);
    }
    match OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
    {
        Ok(file) => Some(file),
        Err(err) => {
            eprintln!("Failed to open '{}' for logging: {err}", path.display());
            None
        }
    }
}

fn emit_info_line(message: &str) {
    // Startup diagnostics intentionally bypass the configured ceiling.
    deadlib_log::logger().log(Record::new(
        Level::Info,
        "startup",
        format_args!("{message}"),
    ));
}

#[cfg(target_os = "linux")]
fn os_summary() -> String {
    let pretty = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|content| {
            content.lines().find_map(|line| {
                let value = line.strip_prefix("PRETTY_NAME=")?;
                Some(value.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string());
    format!(
        "{pretty} [{} {}]",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

#[cfg(not(target_os = "linux"))]
fn os_summary() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

#[inline(always)]
fn logical_cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(1)
}

#[cfg(target_os = "linux")]
fn cpu_name() -> Option<String> {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()?
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            matches!(key.trim(), "model name" | "Processor" | "Hardware")
                .then(|| value.trim().to_string())
        })
        .filter(|name| !name.is_empty())
}

#[cfg(windows)]
fn cpu_name() -> Option<String> {
    std::env::var("PROCESSOR_IDENTIFIER")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn cpu_name() -> Option<String> {
    None
}

fn cpu_summary() -> String {
    let logical = logical_cpu_count();
    cpu_name().map_or_else(
        || format!("{logical} logical cores"),
        |name| format!("{name} ({logical} logical cores)"),
    )
}

#[cfg(target_os = "linux")]
fn memory_summary() -> Option<String> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let total = meminfo_kib(&meminfo, "MemTotal")?;
    let swap_total = meminfo_kib(&meminfo, "SwapTotal").unwrap_or(0);
    let swap_free = meminfo_kib(&meminfo, "SwapFree").unwrap_or(0);
    Some(if swap_total > 0 {
        format!(
            "{} total, {} swap ({} swap avail)",
            kib_to_mb(total),
            kib_to_mb(swap_total),
            kib_to_mb(swap_free)
        )
    } else {
        format!("{} total", kib_to_mb(total))
    })
}

#[cfg(not(target_os = "linux"))]
const fn memory_summary() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
fn meminfo_kib(meminfo: &str, key: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim() != key {
            return None;
        }
        value
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<u64>().ok())
    })
}

#[cfg(target_os = "linux")]
#[inline(always)]
fn kib_to_mb(kib: u64) -> u64 {
    kib / 1024
}

#[cfg(windows)]
fn path_volume(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.as_os_str().to_string_lossy().to_string(),
        _ => "<unknown>".to_string(),
    }
}

#[cfg(not(windows))]
fn path_volume(path: &Path) -> String {
    let mut parts = path.components();
    match (parts.next(), parts.next(), parts.next()) {
        (
            Some(Component::RootDir),
            Some(Component::Normal(mnt)),
            Some(Component::Normal(drive)),
        ) if mnt == OsStr::new("mnt") => {
            format!("/mnt/{}", drive.to_string_lossy())
        }
        (Some(Component::RootDir), ..) => "/".to_string(),
        _ => "<unknown>".to_string(),
    }
}

pub fn write_startup_report(build: StartupBuildInfo, lines: &[String]) {
    emit_info_line(&format!(
        "{} {} (build {}, {})",
        build.name, build.version, build.build_hash, build.build_stamp
    ));
    emit_info_line("--------------------------------------");
    emit_info_line(&format!(
        "Log starting {}",
        CivilDateTime::local_now().format(DateFormat::Timestamp)
    ));
    emit_info_line(&format!("OS: {}", os_summary()));
    emit_info_line(&format!("CPU: {}", cpu_summary()));
    if let Some(memory) = memory_summary() {
        emit_info_line(&format!("Memory: {memory}"));
    }
    if let Ok(exe) = std::env::current_exe() {
        emit_info_line(&format!("Executable: {}", exe.display()));
    }
    if let Ok(cwd) = std::env::current_dir() {
        emit_info_line(&format!("Runtime dir: {}", cwd.display()));
        emit_info_line(&format!("Drive: {}", path_volume(&cwd)));
    }
    for line in lines {
        emit_info_line(line);
    }
}

pub fn write_report_block(title: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    emit_info_line(&format!("{title}:"));
    for line in lines {
        emit_info_line(line);
    }
}

pub fn init(file_logging_enabled: bool, log_file_path: PathBuf) {
    FILE_LOGGING_ENABLED.store(file_logging_enabled, Ordering::Relaxed);
    let path = LOG_FILE_PATH.get_or_init(|| log_file_path);
    reset_log_file(path);
    let logger = LOGGER.get_or_init(|| Logger::new(PlatformFilter, TeeWriter::new()));
    if deadlib_log::set_logger_with_static_policy(logger, platform_target_enabled).is_ok() {
        deadlib_log::set_max_level(LevelFilter::Trace);
    }
}

#[inline(always)]
pub fn set_file_logging_enabled(enabled: bool) {
    FILE_LOGGING_ENABLED.store(enabled, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;
    #[cfg(feature = "reference-tests")]
    use std::time::Duration;

    #[derive(Default)]
    struct Captured {
        writes: Vec<Vec<u8>>,
        flushes: usize,
    }
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Captured>>);
    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().writes.push(bytes.to_vec());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.lock().unwrap().flushes += 1;
            Ok(())
        }
    }
    impl Capture {
        fn take(&self) -> Captured {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    fn body(bytes: &[u8]) -> &[u8] {
        let space = bytes.iter().position(|&b| b == b' ').unwrap();
        assert_eq!(bytes[0], b'[');
        &bytes[space..]
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn utc_timestamp_matches_reference_over_calendar_boundaries_and_clock_changes() {
        let mut formatter = deadlib_log::Formatter::new();
        let mut seed = 0x8b01_4c98_2617_332du64;
        let mut seconds = vec![
            0,
            -1,
            1,
            -86_400,
            86_400,
            951_782_400,
            1_709_164_800,
            1_798_000_000,
            -2_208_988_800,
            -62_167_219_200,
            -377_705_023_201,
            -377_705_023_202,
            253_402_207_200,
            253_402_207_201,
        ];
        for _ in 0..1024 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seconds.push(-377_705_023_201 + (seed % 631_107_230_402) as i64);
        }
        for s in seconds {
            for nanos in [0, 1, 999_999_999] {
                let duration = Duration::new(s.unsigned_abs(), nanos);
                let now = if s < 0 {
                    SystemTime::UNIX_EPOCH.checked_sub(duration)
                } else {
                    SystemTime::UNIX_EPOCH.checked_add(duration)
                };
                let Some(now) = now else {
                    continue;
                };
                let record = Record::new(Level::Info, "startup", format_args!("clock"));
                match jiff::Timestamp::try_from(now) {
                    Ok(timestamp) => {
                        let expected = format!("[{timestamp:.0} INFO  startup] clock\n");
                        assert_eq!(
                            formatter.format_at(now, record, None).unwrap(),
                            expected.as_bytes(),
                            "{s} {nanos}"
                        );
                    }
                    Err(_) => assert!(
                        formatter.format_at(now, record, None).is_err(),
                        "{s} {nanos}"
                    ),
                }
            }
        }
    }

    #[test]
    fn native_context_is_thread_local_and_restored_after_unwind() {
        let capture = Capture::default();
        let logger = Logger::new(PlatformFilter, capture.clone());
        let emit =
            |text: &str| logger.log(Record::new(Level::Warn, "fixture", format_args!("{text}")));
        with_file_context(Path::new("outer.ogg"), || {
            emit("outer before");
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_file_context(Path::new("inner.ogg"), || {
                    emit("inner");
                    panic!("fixture unwind");
                });
            }));
            emit("outer after");
        });
        emit("no context");
        let got = capture.take();
        let expected = [
            " WARN  fixture] outer before [file: outer.ogg]\n",
            " WARN  fixture] inner [file: inner.ogg]\n",
            " WARN  fixture] outer after [file: outer.ogg]\n",
            " WARN  fixture] no context\n",
        ];
        for (line, expected) in got.writes.iter().zip(expected) {
            assert_eq!(body(line), expected.as_bytes());
        }
        assert_eq!(got.writes.len(), 4);
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let logger = &logger;
                scope.spawn(move || {
                    let path = PathBuf::from(format!("worker-{worker}.ogg"));
                    with_file_context(&path, || {
                        for index in 0..100 {
                            logger.log(Record::new(
                                Level::Info,
                                "fixture",
                                format_args!("{worker}:{index}"),
                            ));
                        }
                    });
                });
            }
        });
        let got = capture.take();
        assert_eq!(got.writes.len(), 400);
        assert_eq!(got.flushes, 400);
        let mut seen = std::collections::HashSet::new();
        for record in got.writes {
            let text = std::str::from_utf8(body(&record)).unwrap();
            let (value, suffix) = text
                .strip_prefix(" INFO  fixture] ")
                .unwrap()
                .split_once(" [file: ")
                .unwrap();
            let (worker, index) = value.split_once(':').unwrap();
            assert_eq!(suffix, format!("worker-{worker}.ogg]\n"));
            assert!(seen.insert((
                worker.parse::<u32>().unwrap(),
                index.parse::<u32>().unwrap()
            )));
        }
        assert_eq!(seen.len(), 400);
    }

    #[test]
    fn nested_display_logging_uses_independent_formatter_storage() {
        struct Nested<'a>(&'a dyn deadlib_log::Log);
        impl std::fmt::Display for Nested<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0
                    .log(Record::new(Level::Info, "inner", format_args!("nested")));
                f.write_str("outer")
            }
        }
        let capture = Capture::default();
        let logger = Logger::new(PlatformFilter, capture.clone());
        with_file_context(Path::new("context"), || {
            logger.log(Record::new(
                Level::Warn,
                "outer",
                format_args!("{}", Nested(&logger)),
            ));
        });
        let output = capture.take();
        assert_eq!(output.writes.len(), 2);
        assert_eq!(
            body(&output.writes[0]),
            b" INFO  inner] nested [file: context]\n"
        );
        assert_eq!(
            body(&output.writes[1]),
            b" WARN  outer] outer [file: context]\n"
        );
    }

    #[test]
    fn opening_a_host_log_archives_and_reopens_the_configured_path() {
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deadlib-log-{}-{time}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("observatory.trace");
        std::fs::write(&path, "previous run").unwrap();

        let mut file = open_log_file(&path).unwrap();
        file.write_all(b"current run").unwrap();
        drop(file);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "current run");
        let archive = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|entry| entry != &path)
            .unwrap();
        assert!(
            archive
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("observatory-")
        );
        assert_eq!(archive.extension(), path.extension());
        assert_eq!(std::fs::read_to_string(&archive).unwrap(), "previous run");
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
