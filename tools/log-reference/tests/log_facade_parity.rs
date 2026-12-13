use deadlib_log::{Level, LevelFilter, Log, Record};
use std::{
    cell::RefCell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

// Separate facade instances let us compare the registry macros to the local exports.
type Event = (usize, String, String);
struct Capture {
    events: Mutex<Vec<Event>>,
    flushes: AtomicUsize,
    active: AtomicBool,
}
impl Capture {
    const fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            flushes: AtomicUsize::new(0),
            active: AtomicBool::new(true),
        }
    }
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
    fn accepts(&self, level: usize, target: &str) -> bool {
        self.active.load(Ordering::Relaxed)
            && !target.starts_with("ureq_proto::util")
            && (!target.starts_with("calloop") || level <= Level::Warn as usize)
    }
    fn record(&self, level: usize, target: &str, args: std::fmt::Arguments<'_>) {
        if self.accepts(level, target) {
            self.events
                .lock()
                .unwrap()
                .push((level, target.to_owned(), args.to_string()));
        }
    }
}

static NATIVE: Capture = Capture::new();
static EXTERNAL: Capture = Capture::new();

impl Log for Capture {
    fn enabled(&self, level: Level, target: &str) -> bool {
        self.accepts(level as usize, target)
    }
    fn log(&self, record: Record<'_>) {
        self.record(record.level as usize, record.target, record.args);
    }
    fn flush(&self) {
        self.flushes.fetch_add(1, Ordering::Relaxed);
    }
}
impl log::Log for Capture {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.accepts(metadata.level() as usize, metadata.target())
    }
    fn log(&self, record: &log::Record<'_>) {
        self.record(record.level() as usize, record.target(), *record.args());
    }
    fn flush(&self) {
        self.flushes.fetch_add(1, Ordering::Relaxed);
    }
}

fn external_level(level: LevelFilter) {
    log::set_max_level(match level {
        LevelFilter::Off => log::LevelFilter::Off,
        LevelFilter::Error => log::LevelFilter::Error,
        LevelFilter::Warn => log::LevelFilter::Warn,
        LevelFilter::Info => log::LevelFilter::Info,
        LevelFilter::Debug => log::LevelFilter::Debug,
        LevelFilter::Trace => log::LevelFilter::Trace,
    });
}

#[test]
fn native_facade_matches_external_calls_and_concurrent_level_updates() {
    assert_eq!(deadlib_log::max_level(), LevelFilter::Off);
    assert!(!compat::log_enabled!(Level::Error));
    deadlib_log::set_max_level(LevelFilter::Trace);
    assert!(!compat::log_enabled!(Level::Error));
    // The original log macro evaluates args after the global gate, even if
    // no logger is registered. Native preserves that exact evaluation.
    let mut before_install = 0;
    compat::info!("{}", {
        before_install += 1;
        before_install
    });
    assert_eq!(before_install, 1);

    deadlib_log::set_logger(&NATIVE).unwrap();
    log::set_logger(&EXTERNAL).unwrap();
    assert!(deadlib_log::set_logger(&NATIVE).is_err());
    external_level(LevelFilter::Trace);
    assert_eq!(log::max_level(), log::LevelFilter::Trace);

    let levels = [
        (Level::Error, log::Level::Error),
        (Level::Warn, log::Level::Warn),
        (Level::Info, log::Level::Info),
        (Level::Debug, log::Level::Debug),
        (Level::Trace, log::Level::Trace),
    ];
    for max in [
        LevelFilter::Off,
        LevelFilter::Error,
        LevelFilter::Warn,
        LevelFilter::Info,
        LevelFilter::Debug,
        LevelFilter::Trace,
    ] {
        deadlib_log::set_max_level(max);
        external_level(max);
        assert_eq!(deadlib_log::max_level(), max);
        assert_eq!(log::max_level() as usize, max as usize);
        for (native, old) in levels {
            assert_eq!(native.to_string(), old.to_string());
            for target in [
                "",
                "ordinary",
                "calloop::loop_logic",
                "ureq_proto::util",
                "α::text",
            ] {
                assert_eq!(
                    log::log_enabled!(target: target, old),
                    compat::log_enabled!(target: target, native),
                );
                let order = RefCell::new(Vec::new());
                let arg = || {
                    order.borrow_mut().push("arg");
                    123
                };
                let get_target = || {
                    order.borrow_mut().push("target");
                    target
                };
                let get_old = || {
                    order.borrow_mut().push("level");
                    old
                };
                log::log!(target: get_target(), get_old(), "value {}", arg());
                let expected = order.replace(Vec::new());
                let get_native = || {
                    order.borrow_mut().push("level");
                    native
                };
                compat::log!(target: get_target(), get_native(), "value {}", arg());
                assert_eq!(order.take(), expected);
                assert_eq!(NATIVE.take(), EXTERNAL.take());
            }
        }
        // Every shorthand uses the caller's actual module path and the
        // same formatting argument rules (including named captures).
        let text = "fixture";
        log::error!("{text}");
        log::warn!("{text}");
        log::info!("{text}");
        log::debug!("{text}");
        log::trace!("{text}");
        compat::error!("{text}");
        compat::warn!("{text}");
        compat::info!("{text}");
        compat::debug!("{text}");
        compat::trace!("{text}");
        assert_eq!(NATIVE.take(), EXTERNAL.take());
    }
    deadlib_log::set_max_level(LevelFilter::Trace);
    external_level(LevelFilter::Trace);
    let native_query = || compat::log_enabled!(target: "ordinary", Level::Warn);
    let external_query = || log::log_enabled!(target: "ordinary", log::Level::Warn);
    for active in [true, false, true] {
        NATIVE.active.store(active, Ordering::Relaxed);
        EXTERNAL.active.store(active, Ordering::Relaxed);
        assert_eq!(native_query(), external_query());
        assert_eq!(native_query(), active);
    }

    deadlib_log::set_max_level(LevelFilter::Off);
    external_level(LevelFilter::Off);
    deadlib_log::logger().log(Record::new(Level::Info, "startup", format_args!("report")));
    log::logger().log(
        &log::Record::builder()
            .level(log::Level::Info)
            .target("startup")
            .args(format_args!("report"))
            .build(),
    );
    assert_eq!(NATIVE.take(), EXTERNAL.take());
    deadlib_log::logger().flush();
    log::logger().flush();
    assert_eq!(
        NATIVE.flushes.load(Ordering::Relaxed),
        EXTERNAL.flushes.load(Ordering::Relaxed)
    );

    std::thread::scope(|scope| {
        for level in [
            LevelFilter::Info,
            LevelFilter::Warn,
            LevelFilter::Trace,
            LevelFilter::Off,
        ] {
            scope.spawn(move || {
                for _ in 0..1_000 {
                    deadlib_log::set_max_level(level);
                }
            });
        }
    });
    let final_level = deadlib_log::max_level();
    assert!(matches!(
        final_level,
        LevelFilter::Info | LevelFilter::Warn | LevelFilter::Trace | LevelFilter::Off
    ));
    assert_eq!(compat::max_level(), final_level);
    assert_eq!(
        compat::log_enabled!(Level::Debug),
        final_level.allows(Level::Debug)
    );
}
