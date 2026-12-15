//! Public ECDSA verification only. P-521 is not a key exchange group
//! in the pinned client. Keep these variable-time operations private.
mod field;
#[allow(dead_code)]
#[path = "../nist/point.rs"]
mod point;

const BITS: usize = 521;
const LIMBS: usize = BITS.div_ceil(64);
const BYTES: usize = LIMBS * 8;
const PUBLIC: usize = 1 + 2 * BITS.div_ceil(8);
// One row of 64 odd multiples for a width-8 signed digit.
const WINDOW: usize = 7;
const BASE: &[u8; point::TABLE_BYTES] = include_bytes!("base.bin");

fn accelerated() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

pub(crate) fn verify_ecdsa(key: &[u8], digest: &[u8], r: &[u8], s: &[u8]) -> bool {
    point::verify::check(key, digest, r, s)
}
