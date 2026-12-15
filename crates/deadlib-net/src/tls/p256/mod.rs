//! Single-use secp256r1 exchanges for TLS 1.2 and 1.3.
#[path = "../nist/exchange.rs"]
mod exchange;
mod field;
#[path = "../nist/point.rs"]
mod point;
#[cfg(test)]
mod tests;

pub use exchange::{Exchange, Seed};

const BYTES: usize = 32;
const BITS: usize = BYTES * 8;
const LIMBS: usize = BYTES / 8;
const PUBLIC: usize = 1 + 2 * BYTES;
const WINDOW: usize = 6;
const BASE: &[u8; point::TABLE_BYTES] = include_bytes!("base.bin");

fn accelerated() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("adx")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

// Also compiled in the standalone ECDH comparison binaries.
#[allow(dead_code)]
pub(crate) fn verify_ecdsa(key: &[u8], digest: &[u8], r: &[u8], s: &[u8]) -> bool {
    point::verify::check(key, digest, r, s)
}
