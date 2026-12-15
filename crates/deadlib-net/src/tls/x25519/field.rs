//! Field arithmetic modulo 2^255 - 19, radix 2^51.
const MASK: u64 = (1 << 51) - 1;

#[derive(Clone, Copy)]
pub(crate) struct Field([u64; 5]);

impl Field {
    pub const ZERO: Self = Self([0; 5]);
    pub const ONE: Self = Self([1, 0, 0, 0, 0]);
    #[cfg(test)]
    pub const BASE: Self = Self([9, 0, 0, 0, 0]);

    #[allow(dead_code)]
    pub(crate) const fn constant(limbs: [u64; 5]) -> Self {
        let mut i = 0;
        while i < 5 {
            assert!(limbs[i] <= MASK);
            i += 1;
        }
        Self(limbs)
    }

    // RFC 7748 permits non-canonical inputs and ignores bit 255.
    pub fn decode(bytes: &[u8; 32]) -> Self {
        let limb = |i: usize| {
            let shift = i * 51;
            let offset = (shift / 8).min(24);
            let word = u64::from_le_bytes(*bytes[offset..].first_chunk().unwrap());
            (word >> (shift - offset * 8)) & MASK
        };
        Self(core::array::from_fn(limb))
    }

    pub fn encode(self) -> [u8; 32] {
        // Determine whether adding 19 would overflow 255 bits. A product
        // is below 2p, so this needs at most one subtraction of p.
        let mut carry = 19;
        for v in self.0 {
            carry = (v + carry) >> 51;
        }
        carry *= 19;
        let mut words = [0u64; 4];
        for (i, v) in self.0.into_iter().enumerate() {
            let value = v + carry;
            carry = value >> 51;
            let bits = value & MASK;
            let offset = i * 51;
            let j = offset / 64;
            let k = offset % 64;
            words[j] |= bits << k;
            if k > 13 {
                words[j + 1] |= bits >> (64 - k);
            }
        }
        let mut out = [0; 32];
        for (dst, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(words) {
            *dst = word.to_le_bytes();
        }
        out
    }

    #[inline(always)]
    pub fn swap(a: &mut Self, b: &mut Self, mask: u64) {
        for i in 0..5 {
            let d = (a.0[i] ^ b.0[i]) & mask;
            a.0[i] ^= d;
            b.0[i] ^= d;
        }
    }

    // Subtract only a reduced product or decoded coordinate. The 2p
    // bias keeps each limb nonnegative, including limb 1's small excess.
    #[inline(always)]
    pub fn add(self, rhs: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + rhs.0[i]))
    }
    #[inline(always)]
    pub fn sub(self, rhs: Self) -> Self {
        let bias = [2 * (MASK - 18), 2 * MASK, 2 * MASK, 2 * MASK, 2 * MASK];
        Self(core::array::from_fn(|i| self.0[i] + bias[i] - rhs.0[i]))
    }

    // Products accept loose limbs below 6 * 2^51 (including the sums
    // in Edwards doubling). The largest column fits in 114 bits. The
    // last column has five terms, so 19 times its carry fits in u64.
    #[inline(always)]
    fn reduce([a, mut b, mut c, mut d, mut e]: [u128; 5]) -> Self {
        b += a >> 51;
        c += b >> 51;
        d += c >> 51;
        e += d >> 51;
        let low = (a as u64 & MASK) + 19 * ((e >> 51) as u64);
        // Only limb 1 can retain a small excess (less than 2^12).
        Self([
            low & MASK,
            (b as u64 & MASK) + (low >> 51),
            c as u64 & MASK,
            d as u64 & MASK,
            e as u64 & MASK,
        ])
    }

    #[inline(always)]
    pub fn scale(self, n: u64) -> Self {
        Self::reduce(self.0.map(|x| wide(x, n)))
    }

    #[inline(always)]
    pub fn mul(self, rhs: Self) -> Self {
        let [a, b, c, d, e] = self.0;
        let [u, v, w, x, y] = rhs.0;
        let [v19, w19, x19, y19] = [v, w, x, y].map(|n| n * 19);
        Self::reduce([
            wide(a, u) + wide(b, y19) + wide(c, x19) + wide(d, w19) + wide(e, v19),
            wide(a, v) + wide(b, u) + wide(c, y19) + wide(d, x19) + wide(e, w19),
            wide(a, w) + wide(b, v) + wide(c, u) + wide(d, y19) + wide(e, x19),
            wide(a, x) + wide(b, w) + wide(c, v) + wide(d, u) + wide(e, y19),
            wide(a, y) + wide(b, x) + wide(c, w) + wide(d, v) + wide(e, u),
        ])
    }

    #[inline(always)]
    pub fn square(self) -> Self {
        let [a, b, c, d, e] = self.0;
        Self::reduce([
            wide(a, a) + wide(b * 38, e) + wide(c * 38, d),
            wide(2 * a, b) + wide(c * 38, e) + wide(d * 19, d),
            wide(2 * a, c) + wide(b, b) + wide(d * 38, e),
            wide(2 * a, d) + wide(2 * b, c) + wide(e * 19, e),
            wide(2 * a, e) + wide(2 * b, d) + wide(c, c),
        ])
    }

    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn tight(self) -> Self {
        self.scale(1)
    }
}

use Field as F;
include!("../pow25519.rs");

#[inline(always)]
fn wide(a: u64, b: u64) -> u128 {
    a as u128 * b as u128
}
