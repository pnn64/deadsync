//! Pre-removal record adapter from 338465e0d, for comparisons only.
use deadlib_log::{Level, Logger, Record};
use std::io::Write;

#[path = "../../../crates/deadlib-platform/src/logging/filter.rs"]
mod filter;
use filter::PlatformFilter;

#[inline]
fn native_level(level: log::Level) -> Level {
    match level {
        log::Level::Error => Level::Error,
        log::Level::Warn => Level::Warn,
        log::Level::Info => Level::Info,
        log::Level::Debug => Level::Debug,
        log::Level::Trace => Level::Trace,
    }
}

struct PlatformLogger<W>(Logger<W, PlatformFilter>);
impl<W: Write + Send> log::Log for PlatformLogger<W> {
    #[inline]
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.0
            .enabled(native_level(metadata.level()), metadata.target())
    }

    #[inline]
    fn log(&self, record: &log::Record<'_>) {
        self.0.log(Record::new(
            native_level(record.level()),
            record.target(),
            *record.args(),
        ));
    }

    fn flush(&self) {
        self.0.flush();
    }
}

#[cfg(feature = "allocations")]
#[path = "../../serial-reference/allocations.rs"]
mod measure;
#[cfg(not(feature = "allocations"))]
#[path = "../../serial-reference/cycles.rs"]
mod measure;

#[cfg(not(feature = "control"))]
use compat as candidate;
#[cfg(feature = "control")]
use log as candidate;
use measure::compare;
use std::{hint::black_box, io, path::Path};

struct Sink;
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(black_box(buf).len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn main() {
    // Both facades write to the very same native logger, including the TLS
    // formatter, clock, mutex, per-record flush and target filter.
    let logger = Box::leak(Box::new(PlatformLogger(Logger::new(PlatformFilter, Sink))));
    log::set_logger(logger).unwrap();
    deadlib_log::set_logger_with_static_policy(&logger.0, filter::platform_target_enabled).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    deadlib_log::set_max_level(compat::LevelFilter::Warn);
    compare(
        "disabled",
        1_000_000,
        || log::debug!("No cached session for {:?}", black_box("fixture.invalid")),
        || candidate::debug!("No cached session for {:?}", black_box("fixture.invalid")),
    );
    log::set_max_level(log::LevelFilter::Trace);
    deadlib_log::set_max_level(compat::LevelFilter::Trace);
    #[cfg(feature = "allocations")]
    cold_allocations();
    compare(
        "filtered",
        100_000,
        || log::debug!(target: "calloop::loop_logic", "event {}", black_box(23)),
        || candidate::debug!(target: "calloop::loop_logic", "event {}", black_box(23)),
    );
    compare(
        "enabled_query",
        100_000,
        || {
            black_box(log::log_enabled!(log::Level::Debug));
        },
        || {
            black_box(candidate::log_enabled!(candidate::Level::Debug));
        },
    );
    compare(
        "literal",
        16384,
        || log::warn!("Received a warning alert"),
        || candidate::warn!("Received a warning alert"),
    );
    compare(
        "tls_debug",
        16384,
        || log::debug!(target: "rustls::client::hs", "No cached session for {:?}", black_box("fixture.invalid")),
        || candidate::debug!(target: "rustls::client::hs", "No cached session for {:?}", black_box("fixture.invalid")),
    );
    deadlib_log::with_file_context(Path::new("track.ogg"), || {
        compare(
            "context",
            16384,
            || log::warn!(target: "audio", "line 1\nline {}", black_box(2)),
            || candidate::warn!(target: "audio", "line 1\nline {}", black_box(2)),
        );
    });
}

// Separate threads start with empty formatting buffers. Thread creation
// and destruction are outside the measured sections.
#[cfg(feature = "allocations")]
fn cold_allocations() {
    for name in ["old", "new"] {
        std::thread::spawn(move || {
            let text = "a".repeat(4096);
            let mut messages = [16, 128, 1024, 4096].into_iter();
            measure::measure("first_and_growing", name, messages.len(), &mut || {
                let message = &text[..messages.next().unwrap()];
                if name == "old" {
                    log::debug!(target: "rustls::client::hs", "{message}");
                } else {
                    candidate::debug!(target: "rustls::client::hs", "{message}");
                }
            });
        })
        .join()
        .unwrap();
    }
}
