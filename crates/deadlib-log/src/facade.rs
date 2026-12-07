//! Process-wide logging facade. Keep the hot severity check independent of
//! logger registration and all target, record construction and formatting work.

use crate::{Level, LevelFilter, Record};
use std::{
    fmt,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
};

/// A process-wide record consumer. Like direct Logger calls, direct trait
/// calls intentionally bypass the facade's global severity ceiling.
pub trait Log: Send + Sync {
    fn enabled(&self, level: Level, target: &str) -> bool;
    fn log(&self, record: Record<'_>);
    fn flush(&self);
}

struct Registration {
    logger: &'static dyn Log,
    enabled: fn(Level, &str) -> bool,
    static_policy: bool,
}
static LOGGER: OnceLock<Registration> = OnceLock::new();
static MAX_LEVEL: AtomicUsize = AtomicUsize::new(LevelFilter::Off as usize);
// Level changes happen at startup or a configuration change, never on the
// record path. Serialize the optional ecosystem bridge with native updates.
static LEVEL_UPDATE: Mutex<()> = Mutex::new(());
static LEVEL_HOOK: OnceLock<fn(LevelFilter)> = OnceLock::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetLoggerError;

impl fmt::Display for SetLoggerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("attempted to set a logger after the logging system was already initialized")
    }
}

impl std::error::Error for SetLoggerError {}

/// Register a single process-wide logger, without changing the max level.
pub fn set_logger(logger: &'static dyn Log) -> Result<(), SetLoggerError> {
    register(logger, dynamic_enabled, false)
}

/// Register a logger whose target decisions are immutable for its lifetime.
/// Only use this for policies that depend solely on level and target, with
/// no thread-local state or side effects. The supplied function must
/// implement the same policy as the logger's enabled method. Literal and
/// module-path call sites may cache these decisions; the ceiling stays live.
pub fn set_logger_with_static_policy(
    logger: &'static dyn Log,
    enabled: fn(Level, &str) -> bool,
) -> Result<(), SetLoggerError> {
    register(logger, enabled, true)
}

fn register(
    logger: &'static dyn Log,
    enabled: fn(Level, &str) -> bool,
    static_policy: bool,
) -> Result<(), SetLoggerError> {
    LOGGER
        .set(Registration {
            logger,
            enabled,
            static_policy,
        })
        .map_err(|_| SetLoggerError)
}

fn dynamic_enabled(level: Level, target: &str) -> bool {
    LOGGER
        .get()
        .is_some_and(|entry| entry.logger.enabled(level, target))
}

struct Noop;
impl Log for Noop {
    fn enabled(&self, _: Level, _: &str) -> bool {
        false
    }

    fn log(&self, _: Record<'_>) {}

    fn flush(&self) {}
}

static NOOP: Noop = Noop;

/// Direct access for explicit flushes and unconditional report records.
#[inline]
pub fn logger() -> &'static dyn Log {
    LOGGER.get().map_or(&NOOP, |entry| entry.logger)
}

/// Update the native ceiling and the optional third-party logging bridge.
pub fn set_max_level(level: LevelFilter) {
    let _guard = LEVEL_UPDATE.lock().unwrap_or_else(|e| e.into_inner());
    MAX_LEVEL.store(level as usize, Ordering::Relaxed);
    if let Some(hook) = LEVEL_HOOK.get() {
        hook(level);
    }
}

/// Install a one-time hook for an ecosystem logging adapter. Synchronizes
/// it immediately with the current ceiling and serializes future changes.
/// The callback must not reenter either level-setting function.
pub fn set_max_level_hook(hook: fn(LevelFilter)) -> Result<(), SetLoggerError> {
    let _guard = LEVEL_UPDATE.lock().unwrap_or_else(|e| e.into_inner());
    LEVEL_HOOK.set(hook).map_err(|_| SetLoggerError)?;
    hook(max_level());
    Ok(())
}

#[inline]
pub fn max_level() -> LevelFilter {
    match MAX_LEVEL.load(Ordering::Relaxed) {
        1 => LevelFilter::Error,
        2 => LevelFilter::Warn,
        3 => LevelFilter::Info,
        4 => LevelFilter::Debug,
        5 => LevelFilter::Trace,
        _ => LevelFilter::Off,
    }
}

/// Only the global severity ceiling, without a target-filter check.
#[inline(always)]
pub fn level_enabled(level: Level) -> bool {
    level as usize <= MAX_LEVEL.load(Ordering::Relaxed)
}

/// Macro dispatch after the global severity check. A target-filter miss
/// does not suppress evaluation of the macro arguments, matching our old
/// facade; callers may explicitly query log_enabled! before expensive work.
#[doc(hidden)]
#[inline]
pub fn __emit(args: fmt::Arguments<'_>, level: Level, target: &str) {
    if let Some(entry) = LOGGER.get() {
        entry.logger.log(Record::new(level, target, args));
    }
}

#[doc(hidden)]
#[inline(always)]
pub fn __target_enabled(level: Level, target: &str) -> bool {
    LOGGER
        .get()
        .is_some_and(|entry| (entry.enabled)(level, target))
}

/// A call-site mask of immutable target decisions. Bit zero marks a
/// completed mask; bits one through five correspond to Level discriminants.
#[doc(hidden)]
pub struct __TargetCache(AtomicU8);

impl __TargetCache {
    pub const fn new() -> Self {
        Self(AtomicU8::new(0))
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn __cached_target_enabled(level: Level, target: &'static str, cache: &__TargetCache) -> bool {
    let mask = cache.0.load(Ordering::Relaxed);
    if mask != 0 {
        return mask & (1 << level as usize) != 0;
    }
    fill_target_cache(level, target, cache)
}

#[cold]
#[inline(never)]
fn fill_target_cache(level: Level, target: &'static str, cache: &__TargetCache) -> bool {
    let Some(entry) = LOGGER.get() else {
        return false;
    };
    if !entry.static_policy {
        return entry.logger.enabled(level, target);
    }
    let mut mask = 1;
    for candidate in [
        Level::Error,
        Level::Warn,
        Level::Info,
        Level::Debug,
        Level::Trace,
    ] {
        mask |= u8::from((entry.enabled)(candidate, target)) << candidate as usize;
    }
    // Registration is immutable, so concurrent first queries compute
    // the same mask. The relaxed store never publishes mutable data.
    cache.0.store(mask, Ordering::Relaxed);
    mask & (1 << level as usize) != 0
}

/// Dispatch a record if its level passes the global ceiling. The target
/// defaults to the call site's module path.
#[macro_export]
macro_rules! log {
    (target: $target:expr, $level:expr, $($args:tt)+) => {{
        let level = $level;
        if $crate::level_enabled(level) {
            $crate::__emit(::core::format_args!($($args)+), level, $target);
        }
    }};
    ($level:expr, $($args:tt)+) => {
        $crate::log!(target: ::core::module_path!(), $level, $($args)+)
    };
}

/// Test both the global level and the registered logger's target policy.
#[macro_export]
macro_rules! log_enabled {
    (target: $target:literal, $level:expr $(,)?) => {{
        static CACHE: $crate::__TargetCache = $crate::__TargetCache::new();
        let level = $level;
        $crate::level_enabled(level) && $crate::__cached_target_enabled(level, $target, &CACHE)
    }};
    (target: $target:expr, $level:expr $(,)?) => {{
        let level = $level;
        $crate::level_enabled(level) && $crate::__target_enabled(level, $target)
    }};
    ($level:expr $(,)?) => {{
        static CACHE: $crate::__TargetCache = $crate::__TargetCache::new();
        let level = $level;
        $crate::level_enabled(level)
            && $crate::__cached_target_enabled(level, ::core::module_path!(), &CACHE)
    }};
}

#[macro_export]
macro_rules! error {
    (target: $target:expr, $($args:tt)+) => {
        $crate::log!(target: $target, $crate::Level::Error, $($args)+)
    };
    ($($args:tt)+) => {
        $crate::log!($crate::Level::Error, $($args)+)
    };
}

#[macro_export]
macro_rules! warn {
    (target: $target:expr, $($args:tt)+) => {
        $crate::log!(target: $target, $crate::Level::Warn, $($args)+)
    };
    ($($args:tt)+) => {
        $crate::log!($crate::Level::Warn, $($args)+)
    };
}

#[macro_export]
macro_rules! info {
    (target: $target:expr, $($args:tt)+) => {
        $crate::log!(target: $target, $crate::Level::Info, $($args)+)
    };
    ($($args:tt)+) => {
        $crate::log!($crate::Level::Info, $($args)+)
    };
}

#[macro_export]
macro_rules! debug {
    (target: $target:expr, $($args:tt)+) => {
        $crate::log!(target: $target, $crate::Level::Debug, $($args)+)
    };
    ($($args:tt)+) => {
        $crate::log!($crate::Level::Debug, $($args)+)
    };
}

#[macro_export]
macro_rules! trace {
    (target: $target:expr, $($args:tt)+) => {
        $crate::log!(target: $target, $crate::Level::Trace, $($args)+)
    };
    ($($args:tt)+) => {
        $crate::log!($crate::Level::Trace, $($args)+)
    };
}
