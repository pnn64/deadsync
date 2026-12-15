//! Offline P-384 comparison. Each key is consumed by at most one agreement.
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
use rustls::crypto::aws_lc_rs::kx_group::SECP384R1 as GROUP;
const LABEL: &str = "p384";
#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
use std::hint::black_box;

#[path = "../../crates/deadlib-net/src/tls/p384/mod.rs"]
mod p384;
use p384::Exchange;

mod nist_peer;
const ZERO_Y: &str = "c306610fb0ae5a159cf45c06069f22a6c5eb3641c602d42dea2c4b4f75550793406d80d2b91ad54f9048bd487af1ade1";
const PRIME: &str = "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff";

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=p384-only");
    nist_peer::check();
    exchange_peer::run();
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if let Some(n) = std::env::args().nth(1) {
        exchange_peer::measure(n.parse().unwrap());
    }
}
