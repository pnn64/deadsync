//! GHASH in the same reflected representation as the PCLMULQDQ path.
//! See NIST SP 800-38D sections 6.3 and 6.4.
#[cfg(any(test, not(all(target_arch = "x86", target_feature = "sse2"))))]
#[inline(always)]
fn product(a: u64, b: u64) -> u128 {
    // Split each input into four base-16 integers with binary digits.
    // Peel off the bottom digit of each slice of a. A coefficient in
    // any individual integer product is then at most 15, so carries
    // never reach the next coefficient. Keep just the parity bits.
    const STRIPE: u64 = 0x1111_1111_1111_1111;
    let lane = |x: u64, i: u32| (x & (STRIPE << i)) as u128;
    let [p, q, r, s] = core::array::from_fn(|i| lane(a & !15, i as u32));
    let [w, x, y, z] = core::array::from_fn(|i| lane(b, i as u32));
    let m = (STRIPE as u128) | ((STRIPE as u128) << 64);
    let even = ((p * w) ^ (q * z) ^ (r * y) ^ (s * x)) & m;
    let one = ((p * x) ^ (q * w) ^ (r * z) ^ (s * y)) & (m << 1);
    let two = ((p * y) ^ (q * x) ^ (r * w) ^ (s * z)) & (m << 2);
    let three = ((p * z) ^ (q * y) ^ (r * x) ^ (s * w)) & (m << 3);
    let mut out = even | one | two | three;
    for i in 0..4 {
        let mask = 0u64.wrapping_sub((a >> i) & 1);
        out ^= ((b & mask) as u128) << i;
    }
    out
}

#[cfg(any(test, not(all(target_arch = "x86", target_feature = "sse2"))))]
#[inline]
pub(super) fn mul(h: u128, x: u128) -> u128 {
    let a = h as u64;
    let b = (h >> 64) as u64;
    let c = x as u64;
    let d = (x >> 64) as u64;
    let lo = product(a, c);
    let hi = product(b, d);
    let mid = product(a ^ b, c ^ d) ^ lo ^ hi;
    let mut low = lo ^ (mid << 64);
    // Cancel 64 low coefficients per step with the same polynomial
    // used in aes::reduce. The implicit constant term cancels itself.
    for _ in 0..2 {
        let t = low as u64 as u128;
        low = low.rotate_left(64) ^ (t << 63) ^ (t << 62) ^ (t << 57);
    }
    low ^ hi ^ (mid >> 64)
}

use super::sbox;
pub(super) fn subword(word: u32) -> u32 {
    let v = core::array::from_fn(|i| (word >> i) & 0x01010101);
    let mut out = 0x63636363;
    for (j, b) in sbox::substitute(v).into_iter().enumerate() {
        out ^= b << j;
    }
    out
}

pub(super) fn schedule<const K: usize>(bytes: &[u8; K], words: &mut [u32; 60]) {
    let last = if K == 16 { 10 } else { 14 };
    let stride = K / 4;
    for (dst, b) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *dst = u32::from_le_bytes(*b);
    }
    let mut rc = 1u8;
    for i in stride..4 * (last + 1) {
        let mut prev = words[i - 1];
        if i % stride == 0 {
            prev = subword(prev.rotate_right(8)) ^ u32::from(rc);
            rc = (rc << 1) ^ (0x1b & 0u8.wrapping_sub(rc >> 7));
        } else if stride == 8 && i % 8 == 4 {
            prev = subword(prev);
        }
        words[i] = words[i - stride] ^ prev;
    }
}
