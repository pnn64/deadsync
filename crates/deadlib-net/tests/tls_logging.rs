//! Preserve the historical TLS log targets and runtime level filter.
use deadlib_log::{Level, LevelFilter, Log, Record};
use std::sync::Mutex;

struct Capture(Mutex<Vec<(Level, String, String)>>);
static EVENTS: Capture = Capture(Mutex::new(Vec::new()));

impl Log for Capture {
    fn enabled(&self, _: Level, _: &str) -> bool {
        true
    }
    fn log(&self, record: Record<'_>) {
        self.0.lock().unwrap().push((
            record.level,
            record.target.to_owned(),
            record.args.to_string(),
        ));
    }
    fn flush(&self) {}
}

fn check_level(level: LevelFilter) {
    let events = std::mem::take(&mut *EVENTS.0.lock().unwrap());
    assert!(
        events
            .iter()
            .all(|(severity, _, _)| level.allows(*severity))
    );
    let debug: Vec<_> = events
        .into_iter()
        .filter_map(|(severity, target, text)| {
            (severity == Level::Debug && target == "rustls::client::hs").then_some(text)
        })
        .collect();
    if level.allows(Level::Debug) {
        assert_eq!(debug.len(), 2);
        assert!(debug[0].starts_with("No cached session for "));
        assert_eq!(debug[1], "Not resuming any session");
    } else {
        assert!(debug.is_empty());
    }
}

#[test]
fn client_obeys_the_live_native_level_and_preserves_its_target() {
    let native = deadlib_net::Connector::default();
    deadlib_log::set_logger(&EVENTS).unwrap();
    for level in [
        LevelFilter::Off,
        LevelFilter::Debug,
        LevelFilter::Warn,
        LevelFilter::Trace,
    ] {
        deadlib_log::set_max_level(level);
        for host in ["fixture.invalid", "127.0.0.1", "::1"] {
            // Capture the ClientHello diagnostics without contacting a server.
            assert!(
                native
                    .connect(host, std::io::Cursor::new(Vec::new()))
                    .is_err()
            );
            check_level(level);
        }
    }
}
