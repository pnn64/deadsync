//! Offline P-256 comparison. Each key is consumed by at most one agreement.
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

mod exchange_peer;
mod memory;
use rustls::crypto::aws_lc_rs::kx_group::SECP256R1 as GROUP;
const LABEL: &str = "p256";
#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
use std::hint::black_box;

#[path = "../../crates/deadlib-net/src/tls/p256/mod.rs"]
mod p256;
use p256::Exchange;

mod nist_peer;
const ZERO_Y: &str = "66485c780e2f83d72433bd5d84a06bb6541c2af31dae871728bf856a174f93f4";
const PRIME: &str = "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff";

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=p256-only");
    nist_peer::check();
    exchange_peer::run();
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if let Some(n) = std::env::args().nth(1) {
        exchange_peer::measure(n.parse().unwrap());
    }
}
