//! Audio output backends, realtime mixing, and buffered stream decoding.

mod launch;

pub use deadlib_audio_core::*;
#[cfg(target_os = "linux")]
pub use launch::available_linux_backends;
pub use launch::{InitConfig, OutputPlan, prepare_output};

pub mod stream;

/// Sample the host clock used by the active audio callback with its timing window.
#[must_use]
pub fn callback_clock_snapshot_now() -> (u64, CallbackClockWindow) {
    load_callback_clock_snapshot_now(deadlib_platform::host_time::now_nanos)
}

/// Routes the dependency-free audio crates' diagnostics to the application's
/// logger, preserving each message's module target. Later calls change nothing.
pub fn install_log_sink() {
    deadlib_audio_core::diag::install_log_sink(deadlib_audio_core::diag::LogSink {
        enabled: log_sink_enabled,
        write: log_sink_write,
    });
}

const fn log_level(level: deadlib_audio_core::diag::Level) -> deadlib_log::Level {
    use deadlib_audio_core::diag::Level;
    match level {
        Level::Error => deadlib_log::Level::Error,
        Level::Warn => deadlib_log::Level::Warn,
        Level::Info => deadlib_log::Level::Info,
        Level::Debug => deadlib_log::Level::Debug,
        Level::Trace => deadlib_log::Level::Trace,
    }
}

fn log_sink_enabled(level: deadlib_audio_core::diag::Level, target: &str) -> bool {
    deadlib_log::log_enabled!(target: target, log_level(level))
}

fn log_sink_write(
    level: deadlib_audio_core::diag::Level,
    target: &str,
    message: std::fmt::Arguments<'_>,
) {
    deadlib_log::log!(target: target, log_level(level), "{message}");
}
