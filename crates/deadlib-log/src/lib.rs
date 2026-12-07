//! Dependency-free log record filters, formatting, scoped file context and
//! synchronized sinks, and a process-wide logging facade. External logging
//! ecosystems can adapt their borrowed records at the platform boundary.
#![forbid(unsafe_code)]

mod ansi;
mod ansi_table;
mod facade;
pub use facade::{
    __TargetCache, __cached_target_enabled, __emit, __target_enabled, Log, SetLoggerError,
    level_enabled, logger, max_level, set_logger, set_logger_with_static_policy, set_max_level,
    set_max_level_hook,
};
mod timestamp;

use std::{
    cell::RefCell,
    fmt,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};
use timestamp::TimestampCache;

#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Level {
    Error = 1,
    Warn,
    Info,
    Debug,
    Trace,
}
impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        })
    }
}
impl Level {
    const fn padded(self) -> &'static [u8; 5] {
        match self {
            Self::Error => b"ERROR",
            Self::Warn => b"WARN ",
            Self::Info => b"INFO ",
            Self::Debug => b"DEBUG",
            Self::Trace => b"TRACE",
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum LevelFilter {
    Off = 0,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}
impl LevelFilter {
    #[inline]
    pub const fn allows(self, level: Level) -> bool {
        level as u8 <= self as u8
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Directive {
    prefix: &'static str,
    max: LevelFilter,
}
impl Directive {
    pub const fn new(prefix: &'static str, max: LevelFilter) -> Self {
        Self { prefix, max }
    }
}

/// Longest-prefix target filters, with a default for unmatched targets.
/// Per-severity first-byte bitsets skip prefix comparisons when every
/// rule for that initial byte agrees with the default decision.
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    rules: &'static [Directive],
    first: [[u64; 4]; 5],
    default: LevelFilter,
}
impl Filter {
    /// Rules must be nonempty prefixes in descending length order; for
    /// equal lengths, the earlier rule wins. Empty target uses the default.
    pub const fn new(default: LevelFilter, rules: &'static [Directive]) -> Self {
        let mut first = [[0; 4]; 5];
        let mut i = 0;
        while i < rules.len() {
            let prefix = rules[i].prefix.as_bytes();
            assert!(!prefix.is_empty());
            if i != 0 {
                assert!(rules[i - 1].prefix.len() >= prefix.len());
            }
            let b = prefix[0] as usize;
            let mut level = 0;
            while level < 5 {
                if (rules[i].max as usize > level) != (default as usize > level) {
                    first[level][b / 64] |= 1u64 << (b % 64);
                }
                level += 1;
            }
            i += 1;
        }
        Self {
            rules,
            first,
            default,
        }
    }
    #[inline]
    pub fn enabled(&self, level: Level, target: &str) -> bool {
        if let Some(&b) = target.as_bytes().first() {
            let b = b as usize;
            if self.first[level as usize - 1][b / 64] & (1u64 << (b % 64)) != 0 {
                for rule in self.rules {
                    if target.starts_with(rule.prefix) {
                        return rule.max.allows(level);
                    }
                }
            }
        }
        self.default.allows(level)
    }
}

/// Optional static filter policy. Implementing this on a zero-sized type
/// allows the caller's constant rules to be specialized without a vtable.
pub trait RecordFilter {
    fn enabled(&self, level: Level, target: &str) -> bool;
}
impl RecordFilter for Filter {
    #[inline]
    fn enabled(&self, level: Level, target: &str) -> bool {
        Filter::enabled(self, level, target)
    }
}

#[derive(Clone, Copy)]
pub struct Record<'a> {
    pub level: Level,
    pub target: &'a str,
    pub args: fmt::Arguments<'a>,
}
impl<'a> Record<'a> {
    pub const fn new(level: Level, target: &'a str, args: fmt::Arguments<'a>) -> Self {
        Self {
            level,
            target,
            args,
        }
    }
}

thread_local! {
    static FILE_CONTEXT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static FORMATTER: RefCell<Formatter> = const { RefCell::new(Formatter::new()) };
}
struct FileContext(Option<PathBuf>);
impl Drop for FileContext {
    fn drop(&mut self) {
        FILE_CONTEXT.set(self.0.take());
    }
}
/// Attach a path to synchronous records emitted by this thread, restoring
/// the previous scope both on normal return and unwinding.
pub fn with_file_context<T>(path: &Path, read: impl FnOnce() -> T) -> T {
    let _context = FileContext(FILE_CONTEXT.replace(Some(path.to_owned())));
    read()
}

/// Reusable plain-text formatter. Timestamps are checked on every record,
/// but only converted to civil date fields when the second changes.
pub struct Formatter {
    bytes: Vec<u8>,
    timestamp: TimestampCache,
}
impl Default for Formatter {
    fn default() -> Self {
        Self::new()
    }
}
impl Formatter {
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            timestamp: TimestampCache::new(),
        }
    }
    /// Render a record with an explicit time and optional file path. The
    /// returned buffer remains valid until the next formatting operation.
    pub fn format_at(
        &mut self,
        now: SystemTime,
        record: Record<'_>,
        path: Option<&Path>,
    ) -> io::Result<&[u8]> {
        self.bytes.clear();
        let stamp = self
            .timestamp
            .get(now)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "timestamp out of range"))?;
        self.bytes.push(b'[');
        self.bytes.extend_from_slice(stamp);
        self.bytes.push(b' ');
        self.bytes.extend_from_slice(record.level.padded());
        let plain_prefix = self.bytes.len();
        if !record.target.is_empty() {
            self.bytes.push(b' ');
            self.bytes.extend_from_slice(record.target.as_bytes());
        }
        self.bytes.extend_from_slice(b"] ");
        // The old formatter uses its suffix for embedded newlines. A
        // file-context record sets that suffix to empty before adding the
        // file annotation, so those line breaks become four spaces.
        let mut indent = Indent {
            out: &mut self.bytes,
            contextual: path.is_some(),
        };
        indent.write_fmt(record.args)?;
        if let Some(path) = path {
            write!(self.bytes, " [file: {}]", path.display())?;
        }
        self.bytes.push(b'\n');
        ansi::strip(&mut self.bytes, plain_prefix);
        Ok(&self.bytes)
    }
}
struct Indent<'a> {
    out: &'a mut Vec<u8>,
    contextual: bool,
}
impl Write for Indent<'_> {
    #[inline]
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.contains(&b'\n') {
            self.out.extend_from_slice(bytes);
        } else {
            let mut chunks = bytes.split(|&b| b == b'\n');
            self.out
                .extend_from_slice(chunks.next().unwrap_or_default());
            let newline: &[u8] = if self.contextual { b"    " } else { b"\n    " };
            for chunk in chunks {
                self.out.extend_from_slice(newline);
                self.out.extend_from_slice(chunk);
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Filter, format outside the writer mutex, then write and flush one whole
/// record under the mutex. A thread-local scratch buffer avoids per-record
/// allocation; nested Display logging and TLS teardown use a separate buffer.
pub struct Logger<W, F = Filter> {
    filter: F,
    writer: Mutex<W>,
}
impl<W: Write + Send, F: RecordFilter> Logger<W, F> {
    pub const fn new(filter: F, writer: W) -> Self {
        Self {
            filter,
            writer: Mutex::new(writer),
        }
    }
    #[inline]
    pub fn enabled(&self, level: Level, target: &str) -> bool {
        self.filter.enabled(level, target)
    }
    #[inline]
    pub fn log(&self, record: Record<'_>) {
        if self.enabled(record.level, record.target) {
            self.print(record);
        }
    }
    fn print(&self, record: Record<'_>) {
        let print = |formatter: &mut Formatter| {
            // Hold the scope borrow only during formatting, not during I/O.
            let result = FILE_CONTEXT.try_with(|path| {
                let path = path.borrow();
                formatter
                    .format_at(SystemTime::now(), record, path.as_deref())
                    .map(|_| ())
            });
            let formatted = match result {
                Ok(result) => result,
                Err(_) => formatter
                    .format_at(SystemTime::now(), record, None)
                    .map(|_| ()),
            };
            if formatted.is_ok() {
                let mut writer = self.writer.lock().expect("no panics while held");
                let _ = writer
                    .write_all(&formatter.bytes)
                    .and_then(|_| writer.flush());
            }
        };
        if FORMATTER
            .try_with(|slot| {
                if let Ok(mut formatter) = slot.try_borrow_mut() {
                    print(&mut formatter);
                } else {
                    print(&mut Formatter::new());
                }
            })
            .is_err()
        {
            print(&mut Formatter::new());
        }
    }
    /// Records are synchronously flushed as they are written. Explicit
    /// facade flushes therefore need no additional I/O.
    pub const fn flush(&self) {}
}

impl<W: Write + Send, F: RecordFilter + Send + Sync> Log for Logger<W, F> {
    #[inline]
    fn enabled(&self, level: Level, target: &str) -> bool {
        Logger::enabled(self, level, target)
    }

    #[inline]
    fn log(&self, record: Record<'_>) {
        Logger::log(self, record);
    }

    fn flush(&self) {
        Logger::flush(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn longest_prefix_overrides_default_and_shorter_rules() {
        const FILTER: Filter = Filter::new(
            LevelFilter::Warn,
            &[
                Directive::new("module::detail", LevelFilter::Trace),
                Directive::new("module", LevelFilter::Off),
                Directive::new("α", LevelFilter::Info),
            ],
        );
        assert!(!FILTER.enabled(Level::Error, "module"));
        assert!(FILTER.enabled(Level::Trace, "module::detail::sub"));
        assert!(!FILTER.enabled(Level::Trace, "ordinary"));
        assert!(FILTER.enabled(Level::Warn, ""));
        assert!(FILTER.enabled(Level::Info, "α::text"));
        assert!(!FILTER.enabled(Level::Debug, "α::text"));
    }

    #[test]
    fn severity_masks_preserve_longest_prefix_and_duplicate_order() {
        const RULES: &[Directive] = &[
            Directive::new("prefix::nested::detail", LevelFilter::Warn),
            Directive::new("prefix::nested", LevelFilter::Trace),
            Directive::new("prefix::other", LevelFilter::Off),
            Directive::new("prefix", LevelFilter::Info),
            Directive::new("prefix", LevelFilter::Trace),
            Directive::new("other", LevelFilter::Error),
            Directive::new("α", LevelFilter::Debug),
        ];
        for default in [
            LevelFilter::Off,
            LevelFilter::Error,
            LevelFilter::Warn,
            LevelFilter::Info,
            LevelFilter::Debug,
            LevelFilter::Trace,
        ] {
            let filter = Filter::new(default, RULES);
            for level in [
                Level::Error,
                Level::Warn,
                Level::Info,
                Level::Debug,
                Level::Trace,
            ] {
                for target in [
                    "",
                    "unrelated",
                    "prefix::nested::detail::sub",
                    "prefix::nested",
                    "prefix::other::sub",
                    "prefix::unknown",
                    "prefix",
                    "pre",
                    "other",
                    "otherwise",
                    "α::text",
                    "β::text",
                ] {
                    let expected = RULES
                        .iter()
                        .find(|rule| target.starts_with(rule.prefix))
                        .map_or(default, |rule| rule.max)
                        .allows(level);
                    assert_eq!(
                        filter.enabled(level, target),
                        expected,
                        "{default:?} {level:?} {target}"
                    );
                }
            }
        }
    }

    #[test]
    fn timestamp_and_record_reuse_include_backward_clock_changes() {
        let epoch = SystemTime::UNIX_EPOCH;
        let mut f = Formatter::new();
        let record = Record::new(Level::Info, "target", format_args!("line 1\nline 2"));
        for (time, stamp) in [
            (epoch, "1970-01-01T00:00:00Z"),
            (epoch + Duration::from_millis(999), "1970-01-01T00:00:00Z"),
            (epoch + Duration::from_secs(1), "1970-01-01T00:00:01Z"),
            (epoch - Duration::from_millis(1), "1969-12-31T23:59:59Z"),
            (
                epoch + Duration::from_secs(951_782_400),
                "2000-02-29T00:00:00Z",
            ),
        ] {
            assert_eq!(
                f.format_at(time, record, None).unwrap(),
                format!("[{stamp} INFO  target] line 1\n    line 2\n").as_bytes()
            );
            assert_eq!(
                f.format_at(time, record, Some(Path::new("song.ogg")))
                    .unwrap(),
                format!("[{stamp} INFO  target] line 1    line 2 [file: song.ogg]\n").as_bytes()
            );
        }
    }
}
