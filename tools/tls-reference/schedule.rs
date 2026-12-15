//! Replay TLS 1.3 handshakes from disposable, in-memory Rustls peers.
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/kdf.rs"]
mod kdf;

#[cfg(target_arch = "x86_64")]
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/record/mod.rs"]
mod record;
#[path = "../../crates/deadlib-net/src/tls/schedule/mod.rs"]
mod schedule;
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
mod schedule_bench;
#[cfg(target_arch = "x86_64")]
mod schedule_peer;

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=tls13-schedule-only");
    #[cfg(target_arch = "x86_64")]
    schedule_peer::run();
    #[cfg(not(target_arch = "x86_64"))]
    panic!("record replay requires x86-64");
}
