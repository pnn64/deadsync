//! Montgomery arithmetic modulo 2^384 - 2^128 - 2^96 + 2^32 - 1.
//! All field operations return canonical six-limb residues. The shared
//! point code uses the same interface as P-256, with portable and BMI2 + ADX backends.
use super::{BYTES, LIMBS};
#[cfg(target_arch = "x86_64")]
#[path = "x86.rs"]
mod x86;
type Words = [u64; LIMBS];
const P: Words = [
    0xffffffff,
    0xffffffff00000000,
    0xfffffffffffffffe,
    0xffffffffffffffff,
    0xffffffffffffffff,
    0xffffffffffffffff,
];
pub(super) const N: Words = [
    0xecec196accc52973,
    0x581a0db248b0a77a,
    0xc7634d81f4372ddf,
    0xffffffffffffffff,
    0xffffffffffffffff,
    0xffffffffffffffff,
];

pub(super) fn words(b: &[u8; BYTES]) -> Words {
    let chunks = b.as_chunks::<8>().0;
    core::array::from_fn(|i| u64::from_be_bytes(chunks[LIMBS - 1 - i]))
}
#[inline(always)]
pub(super) fn minus(a: Words, b: Words) -> (Words, bool) {
    let mut borrow = false;
    let diff = core::array::from_fn(|i| {
        let (word, next) = a[i].borrowing_sub(b[i], borrow);
        borrow = next;
        word
    });
    (diff, borrow)
}
#[inline(always)]
fn plus(a: Words, b: Words) -> (Words, bool) {
    let mut carry = false;
    let sum = core::array::from_fn(|i| {
        let (word, next) = a[i].carrying_add(b[i], carry);
        carry = next;
        word
    });
    (sum, carry)
}

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq)]
pub(super) struct F<const FAST: bool>(pub Words);
impl<const FAST: bool> F<FAST> {
    pub const ONE: Self = Self([0xffffffff00000001, 0xffffffff, 0x1, 0x0, 0x0, 0x0]);
    const R2: Self = Self([
        0xfffffffe00000001,
        0x200000000,
        0xfffffffe00000000,
        0x200000000,
        0x1,
        0x0,
    ]);
    pub const B: Self = Self([
        0x81188719d412dcc,
        0xf729add87a4c32ec,
        0x77f2209b1920022e,
        0xe3374bee94938ae2,
        0xb62b21f41f022094,
        0xcd08114b604fbff9,
    ]);
    #[cfg(test)]
    pub const GX: Self = Self([
        0x3dd0756649c0b528,
        0x20e378e2a0d6ce38,
        0x879c3afc541b4d6e,
        0x6454868459a30eff,
        0x812ff723614ede2b,
        0x4d3aadc2299e1513,
    ]);
    #[cfg(test)]
    pub const GY: Self = Self([
        0x23043dad4b03a4fe,
        0xa1bfa8bf7bb4a9ac,
        0x8bade7562e83b050,
        0xc6c3521968f4ffd9,
        0xdd8002263969a840,
        0x2b78abc25a15c5e9,
    ]);
    pub const ZERO: Self = Self([0; LIMBS]);
    pub fn parse(b: &[u8; BYTES]) -> Option<Self> {
        let x = words(b);
        minus(x, P).1.then(|| Self(x).mul(Self::R2))
    }
    pub fn encode(self) -> [u8; BYTES] {
        let limbs = self.mul(Self([1, 0, 0, 0, 0, 0])).0;
        let mut b = [0; BYTES];
        for (out, x) in b
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(limbs.into_iter().rev())
        {
            *out = x.to_be_bytes();
        }
        b
    }
    #[inline(always)]
    pub fn zero_mask(self) -> u64 {
        let v = self.0.into_iter().fold(0, |x, y| x | y);
        0u64.wrapping_sub((v == 0) as u64)
    }
    #[inline(always)]
    pub fn select(self, r: Self, mask: u64) -> Self {
        Self(core::array::from_fn(|i| {
            self.0[i] ^ ((self.0[i] ^ r.0[i]) & mask)
        }))
    }
    #[inline(always)]
    fn reduce(a: Words, top: u64) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            return Self(x86::canonical(&a, top));
        }
        // The input is below 2p. A set top bit always implies a borrow.
        let (diff, borrow) = minus(a, P);
        Self(diff).select(Self(a), top.wrapping_sub(borrow as u64))
    }
    #[inline(always)]
    pub fn add(self, r: Self) -> Self {
        let (sum, c) = plus(self.0, r.0);
        Self::reduce(sum, c as u64)
    }
    #[inline(always)]
    pub fn sub_pair(self, r: Self, s: Self) -> Self {
        self.sub(r).sub(s)
    }
    pub fn sub_wide(self, x: Self) -> Self {
        self.sub(x)
    }
    #[inline(always)]
    pub fn sub(self, r: Self) -> Self {
        let (diff, c) = minus(self.0, r.0);
        let mask = 0u64.wrapping_sub(c as u64);
        Self(plus(diff, P.map(|w| w & mask)).0)
    }
    pub fn twice(self) -> Self {
        self.add(self)
    }
    pub fn triple(self) -> Self {
        self.twice().add(self)
    }
    pub fn half(self) -> Self {
        let mask = 0u64.wrapping_sub(self.0[0] & 1);
        let ([a, b, c, d, e, f], g) = plus(self.0, P.map(|w| w & mask));
        Self([
            a >> 1 | b << 63,
            b >> 1 | c << 63,
            c >> 1 | d << 63,
            d >> 1 | e << 63,
            e >> 1 | f << 63,
            f >> 1 | (g as u64) << 63,
        ])
    }
    pub fn square(self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: FAST requires BMI2 and ADX.
            let (z, high) = unsafe { x86::square(&self.0) };
            return Self::reduce(z, high);
        }
        self.mul(self)
    }
    pub fn squared(self) -> Self {
        self.square()
    }
    pub fn product(self, r: Self) -> Self {
        self.mul(r)
    }
    #[inline(never)]
    pub fn mul(self, r: Self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: FAST is selected only after the BMI2 and ADX checks.
            let (z, high) = unsafe { x86::product(&self.0, &r.0) };
            return Self::reduce(z, high);
        }
        let mut z = [0u64; LIMBS];
        let mut high = 0u64;
        for x in self.0 {
            let mut carry = 0;
            for (dst, y) in z.iter_mut().zip(r.0) {
                let t = x as u128 * y as u128 + *dst as u128 + carry;
                *dst = t as u64;
                carry = t >> 64;
            }
            // m = -z[0]/p (mod 2^64). Compute z + m*p as
            // z - m*(2^384-p) + m*2^384. The low limb cancels.
            let m = z[0].wrapping_mul(0x100000001);
            let lo = (m as u128) * 0xffffffff00000001;
            let mid = (m as u128) * 0xffffffff + (lo >> 64);
            let hi = (m as u128) + (mid >> 64);
            let (a, c) = z[1].overflowing_sub(mid as u64);
            let (b, c) = z[2].borrowing_sub(hi as u64, c);
            let (d, c) = z[3].borrowing_sub((hi >> 64) as u64, c);
            let (e, c) = z[4].borrowing_sub(0, c);
            let (f, c) = z[5].borrowing_sub(0, c);
            let top = high as u128 + carry + m as u128 - c as u128;
            z = [a, b, d, e, f, top as u64];
            high = (top >> 64) as u64;
        }
        Self::reduce(z, high)
    }
    fn squares(mut self, n: usize) -> Self {
        for _ in 0..n {
            self = self.square();
        }
        self
    }
    fn powers(self) -> (Self, Self, Self) {
        // x_k is self raised to 2^k - 1.
        let x2 = self.square().mul(self);
        let x4 = x2.squares(2).mul(x2);
        let x8 = x4.squares(4).mul(x4);
        let x16 = x8.squares(8).mul(x8);
        let x24 = x16.squares(8).mul(x8);
        let x28 = x24.squares(4).mul(x4);
        let x30 = x28.squares(2).mul(x2);
        let x31 = x30.square().mul(self);
        let x32 = x31.square().mul(self);
        let x63 = x31.squares(32).mul(x32);
        let x64 = x63.square().mul(self);
        let x127 = x63.squares(64).mul(x64);
        let x128 = x127.square().mul(self);
        let x255 = x127.squares(128).mul(x128);
        (x30, x32, x255)
    }
    // Raise to (p+1)/4. Verification checks the result.
    pub fn sqrt(self) -> Self {
        let (_, x32, x255) = self.powers();
        x255.squares(33).mul(x32).squares(64).mul(self).squares(30)
    }
    pub fn inverse(self) -> Self {
        let (x30, x32, x255) = self.powers();
        x255.squares(33)
            .mul(x32)
            .squares(94)
            .mul(x30)
            .squares(2)
            .mul(self)
    }
}
