//! Verify Cargo routes Rustls itself through the application facade.
use deadlib_log::{Level, LevelFilter, Log, Record};
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::sync::{Arc, Mutex};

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

#[test]
fn rustls_client_obeys_the_live_native_level_and_preserves_its_target() {
    let config = Arc::new(
        ClientConfig::builder()
            .with_root_certificates(RootCertStore::empty())
            .with_no_client_auth(),
    );
    deadlib_log::set_logger(&EVENTS).unwrap();
    for level in [
        LevelFilter::Off,
        LevelFilter::Debug,
        LevelFilter::Warn,
        LevelFilter::Trace,
    ] {
        deadlib_log::set_max_level(level);
        let name = "fixture.invalid".try_into().unwrap();
        let _client = ClientConnection::new(config.clone(), name).unwrap();
        let events = std::mem::take(&mut *EVENTS.0.lock().unwrap());
        assert!(
            events
                .iter()
                .all(|(severity, _, _)| level.allows(*severity))
        );
        assert_eq!(
            events
                .iter()
                .filter(|(severity, target, text)| {
                    *severity == Level::Debug
                        && target == "rustls::client::hs"
                        && text.starts_with("No cached session for ")
                        && text.contains("fixture.invalid")
                })
                .count(),
            usize::from(level.allows(Level::Debug))
        );
    }
}
