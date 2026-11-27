//! Audio output backends, realtime mixing, and buffered stream decoding.

mod launch;

pub use deadlib_audio_core::*;
#[cfg(target_os = "linux")]
pub use launch::available_linux_backends;
pub use launch::{InitConfig, OutputPlan, prepare_output};

pub mod stream;

/// Sample the host clock used by the active audio callback with its fitted device clock.
#[must_use]
pub fn callback_clock_snapshot_now() -> (std::time::Instant, u64, CallbackClockSource, DeviceClockSnapshot) {
    load_device_clock_now(|valid_at, source| match source {
        CallbackClockSource::Instant => Some(deadlib_platform::host_time::instant_nanos(valid_at)),
        #[cfg(windows)]
        CallbackClockSource::Qpc => deadlib_platform::windows_rt::current_qpc_nanos(),
    })
}

/// Routes the dependency-free audio crates' diagnostics to the `log` facade,
/// keeping each message's module target. Later calls change nothing.
pub fn install_log_sink() {
    deadlib_audio_core::diag::install_log_sink(deadlib_audio_core::diag::LogSink {
        enabled: log_sink_enabled,
        write: log_sink_write,
    });
}

const fn log_level(level: deadlib_audio_core::diag::Level) -> log::Level {
    use deadlib_audio_core::diag::Level;
    match level {
        Level::Error => log::Level::Error,
        Level::Warn => log::Level::Warn,
        Level::Info => log::Level::Info,
        Level::Debug => log::Level::Debug,
        Level::Trace => log::Level::Trace,
    }
}

fn log_sink_enabled(level: deadlib_audio_core::diag::Level, target: &str) -> bool {
    log::log_enabled!(target: target, log_level(level))
}

fn log_sink_write(
    level: deadlib_audio_core::diag::Level,
    target: &str,
    message: std::fmt::Arguments<'_>,
) {
    log::log!(target: target, log_level(level), "{message}");
}
