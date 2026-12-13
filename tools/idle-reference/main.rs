//! Exercise the actual lifecycle. Only run against private test displays.
mod native;
mod old;

#[cfg(feature = "allocations")]
#[cfg_attr(feature = "heap", path = "heap.rs")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;

use deadlib_log::{Level, LevelFilter, Log, Record};
use std::hint::black_box;

struct Trace;
impl Log for Trace {
    fn enabled(&self, _: Level, _: &str) -> bool {
        true
    }
    fn log(&self, r: Record<'_>) {
        println!("{} {}", r.level, r.args);
    }
    fn flush(&self) {}
}

fn main() {
    fn thread_safe<T: Send + Sync>() {}
    thread_safe::<old::IdleInhibitor>();
    thread_safe::<native::IdleInhibitor>();
    let args: Vec<_> = std::env::args().collect();
    if let Some("old" | "new") = args.get(1).map(String::as_str) {
        deadlib_log::set_logger(&Trace).unwrap();
        deadlib_log::set_max_level(LevelFilter::Debug);
        let acquired = if args[1] == "old" {
            old::IdleInhibitor::acquire().is_some()
        } else {
            native::IdleInhibitor::acquire().is_some()
        };
        println!("acquired={acquired}");
        return;
    }
    let case = args.get(2).expect("pairs and case required");
    let n = match case.as_str() {
        "unset" => 10000,
        "invalid" => 512,
        _ => 32,
    };
    let expected = matches!(case.as_str(), "saver" | "both" | "dpms");
    assert_eq!(old::IdleInhibitor::acquire().is_some(), expected);
    assert_eq!(native::IdleInhibitor::acquire().is_some(), expected);
    compare(
        case,
        n,
        || drop(black_box(old::IdleInhibitor::acquire())),
        || drop(black_box(native::IdleInhibitor::acquire())),
    );
}
