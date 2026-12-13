//! Only the logging surface used by Rustls and the reference codecs.
//! Re-exporting the macros preserves the caller's module path and dispatches
//! to the application's existing logger, including its live level and context.
#![forbid(unsafe_code)]

pub use deadlib_log::{
    Level, LevelFilter, debug, error, info, log, log_enabled, max_level, trace, warn,
};
