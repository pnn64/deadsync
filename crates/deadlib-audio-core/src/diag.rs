//! Diagnostic messages without a logging dependency.
//!
//! The audio crates report through [`error!`](crate::error), [`warn!`](crate::warn),
//! [`info!`](crate::info), [`debug!`](crate::debug) and [`trace!`](crate::trace),
//! tagged with the calling module. The host installs one [`LogSink`];
//! `deadlib-audio` forwards to the application's logger. Without a sink the
//! messages are discarded and [`log_enabled!`](crate::log_enabled) is false.

use std::fmt::Arguments;
use std::sync::OnceLock;

/// Message severity, most severe first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Error = 1,
    Warn,
    Info,
    Debug,
    Trace,
}

/// Where the audio crates' messages go. `target` is the calling module path.
#[derive(Clone, Copy, Debug)]
pub struct LogSink {
    pub enabled: fn(Level, &str) -> bool,
    pub write: fn(Level, &str, Arguments<'_>),
}

static SINK: OnceLock<LogSink> = OnceLock::new();

/// Installs the process-wide sink. Returns false when one was already set.
pub fn install_log_sink(sink: LogSink) -> bool {
    SINK.set(sink).is_ok()
}

/// Whether a message at `level` from `target` would be written.
#[inline(always)]
#[must_use]
pub fn enabled(level: Level, target: &str) -> bool {
    SINK.get().is_some_and(|sink| (sink.enabled)(level, target))
}

/// Writes one message. Use the macros, which skip formatting when disabled.
#[inline]
pub fn write(level: Level, target: &str, message: Arguments<'_>) {
    if let Some(sink) = SINK.get() {
        (sink.write)(level, target, message);
    }
}

/// Whether messages at a [`Level`] from this module are written.
#[macro_export]
macro_rules! log_enabled {
    ($level:expr) => {
        $crate::diag::enabled($level, ::core::module_path!())
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __audio_message {
    ($level:expr, $($arg:tt)+) => {{
        let level = $level;
        if $crate::diag::enabled(level, ::core::module_path!()) {
            $crate::diag::write(level, ::core::module_path!(), ::core::format_args!($($arg)+));
        }
    }};
}

#[macro_export]
macro_rules! error {
    ($($arg:tt)+) => { $crate::__audio_message!($crate::diag::Level::Error, $($arg)+) };
}

#[macro_export]
macro_rules! warn {
    ($($arg:tt)+) => { $crate::__audio_message!($crate::diag::Level::Warn, $($arg)+) };
}

#[macro_export]
macro_rules! info {
    ($($arg:tt)+) => { $crate::__audio_message!($crate::diag::Level::Info, $($arg)+) };
}

#[macro_export]
macro_rules! debug {
    ($($arg:tt)+) => { $crate::__audio_message!($crate::diag::Level::Debug, $($arg)+) };
}

#[macro_export]
macro_rules! trace {
    ($($arg:tt)+) => { $crate::__audio_message!($crate::diag::Level::Trace, $($arg)+) };
}
