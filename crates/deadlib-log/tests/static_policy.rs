use deadlib_log::{Level, LevelFilter, Log, Record};
use std::sync::atomic::{AtomicUsize, Ordering};

struct StaticLogger;
static LOGGER: StaticLogger = StaticLogger;
static QUERIES: AtomicUsize = AtomicUsize::new(0);

fn policy(level: Level, target: &str) -> bool {
    QUERIES.fetch_add(1, Ordering::Relaxed);
    target == "fixture" && level <= Level::Info
}
impl Log for StaticLogger {
    fn enabled(&self, level: Level, target: &str) -> bool {
        policy(level, target)
    }
    fn log(&self, _: Record<'_>) {}
    fn flush(&self) {}
}

fn fixture(level: Level) -> bool {
    deadlib_log::log_enabled!(target: "fixture", level)
}
fn missing(level: Level) -> bool {
    deadlib_log::log_enabled!(target: "missing", level)
}
fn variable(target: &str, level: Level) -> bool {
    deadlib_log::log_enabled!(target: target, level)
}
fn concurrent(level: Level) -> bool {
    deadlib_log::log_enabled!(target: "fixture", level)
}

#[test]
fn literal_policy_is_cached_only_after_registration_and_ceiling_remains_live() {
    deadlib_log::set_max_level(LevelFilter::Trace);
    assert!(!fixture(Level::Info));
    assert_eq!(QUERIES.load(Ordering::Relaxed), 0);
    deadlib_log::set_logger_with_static_policy(&LOGGER, policy).unwrap();
    assert!(fixture(Level::Info));
    assert!(!fixture(Level::Trace));
    assert!(fixture(Level::Error));
    assert_eq!(QUERIES.load(Ordering::Relaxed), 5);
    assert!(!missing(Level::Error));
    assert!(!missing(Level::Info));
    assert_eq!(QUERIES.load(Ordering::Relaxed), 10);

    deadlib_log::set_max_level(LevelFilter::Warn);
    assert!(!fixture(Level::Info));
    assert!(fixture(Level::Warn));
    deadlib_log::set_max_level(LevelFilter::Trace);
    assert!(fixture(Level::Info));
    assert_eq!(QUERIES.load(Ordering::Relaxed), 10);

    // Unlike a literal target, an expression can vary on the same call site.
    assert!(variable("fixture", Level::Info));
    assert!(!variable("missing", Level::Info));
    assert_eq!(QUERIES.load(Ordering::Relaxed), 12);

    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..1000 {
                    assert!(concurrent(Level::Warn));
                    assert!(!concurrent(Level::Trace));
                }
            });
        }
    });
    let after_first_queries = QUERIES.load(Ordering::Relaxed);
    assert!((17..=52).contains(&after_first_queries));
    assert!(concurrent(Level::Info));
    assert_eq!(QUERIES.load(Ordering::Relaxed), after_first_queries);
}
