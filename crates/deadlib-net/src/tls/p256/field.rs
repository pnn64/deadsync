//! Canonical Montgomery residues modulo p = 2^256 - 2^224 + 2^192 + 2^96 - 1.
//! Limbs are little endian. Wire coordinates are big endian.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq)]
pub(super) struct F<const FAST: bool>(pub [u64; 4]);

const P: [u64; 4] = [0xffffffffffffffff, 0xffffffff, 0x0, 0xffffffff00000001];
pub(super) const N: [u64; 4] = [
    0xf3b9cac2fc632551,
    0xbce6faada7179e84,
    0xffffffffffffffff,
    0xffffffff00000000,
];

pub(super) fn words(b: &[u8; 32]) -> [u64; 4] {
    let chunks = b.as_chunks::<8>().0;
    core::array::from_fn(|i| u64::from_be_bytes(chunks[3 - i]))
}

#[inline(always)]
pub(super) fn minus(a: [u64; 4], b: [u64; 4]) -> ([u64; 4], bool) {
    let (a0, c) = a[0].overflowing_sub(b[0]);
    let (a1, c) = a[1].borrowing_sub(b[1], c);
    let (a2, c) = a[2].borrowing_sub(b[2], c);
    let (a3, c) = a[3].borrowing_sub(b[3], c);
    ([a0, a1, a2, a3], c)
}

#[inline(always)]
fn plus(a: [u64; 4], b: [u64; 4]) -> ([u64; 4], bool) {
    let (a0, c) = a[0].overflowing_add(b[0]);
    let (a1, c) = a[1].carrying_add(b[1], c);
    let (a2, c) = a[2].carrying_add(b[2], c);
    let (a3, c) = a[3].carrying_add(b[3], c);
    ([a0, a1, a2, a3], c)
}

#[cfg(target_arch = "x86_64")]
#[path = "x86.rs"]
mod x86;

impl<const FAST: bool> F<FAST> {
    pub const ONE: Self = Self([0x1, 0xffffffff00000000, 0xffffffffffffffff, 0xfffffffe]);
    const R2: Self = Self([0x3, 0xfffffffbffffffff, 0xfffffffffffffffe, 0x4fffffffd]);
    pub const B: Self = Self([
        0xd89cdf6229c4bddf,
        0xacf005cd78843090,
        0xe5a220abf7212ed6,
        0xdc30061d04874834,
    ]);
    #[cfg(test)]
    pub const GX: Self = Self([
        0x79e730d418a9143c,
        0x75ba95fc5fedb601,
        0x79fb732b77622510,
        0x18905f76a53755c6,
    ]);
    #[cfg(test)]
    pub const GY: Self = Self([
        0xddf25357ce95560a,
        0x8b4ab8e4ba19e45c,
        0xd2e88688dd21f325,
        0x8571ff1825885d85,
    ]);
    pub const ZERO: Self = Self([0; 4]);
    pub fn parse(b: &[u8; 32]) -> Option<Self> {
        let x = words(b);
        minus(x, P).1.then(|| Self(x).mul(Self::R2))
    }
    pub fn encode(self) -> [u8; 32] {
        let limbs = self.mul(Self([1, 0, 0, 0])).0;
        let mut b = [0; 32];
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
        let [a, b, c, d] = self.0;
        0u64.wrapping_sub(((a | b | c | d) == 0) as u64)
    }
    #[inline(always)]
    pub fn select(self, r: Self, mask: u64) -> Self {
        Self(core::array::from_fn(|i| {
            self.0[i] ^ ((self.0[i] ^ r.0[i]) & mask)
        }))
    }
    #[inline(always)]
    fn reduce(a: [u64; 4], top: u64) -> Self {
        let (diff, borrow) = minus(a, P);
        let mask = top.wrapping_sub(borrow as u64);
        Self(diff).select(Self(a), mask)
    }
    #[inline(always)]
    pub fn add(self, r: Self) -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            x86::add(self, r)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self.portable_add(r)
        }
    }
    #[cfg(any(test, not(target_arch = "x86_64")))]
    pub fn portable_add(self, r: Self) -> Self {
        let (a, c) = plus(self.0, r.0);
        Self::reduce(a, c as u64)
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
        #[cfg(target_arch = "x86_64")]
        {
            x86::sub(self, r)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self.portable_sub(r)
        }
    }
    #[cfg(any(test, not(target_arch = "x86_64")))]
    pub fn portable_sub(self, r: Self) -> Self {
        let (diff, c) = minus(self.0, r.0);
        let mask = 0u64.wrapping_sub(c as u64);
        Self(plus(diff, P.map(|w| w & mask)).0)
    }
    #[inline(always)]
    pub fn twice(self) -> Self {
        self.add(self)
    }
    #[inline(always)]
    pub fn triple(self) -> Self {
        self.twice().add(self)
    }
    #[inline(always)]
    pub fn half(self) -> Self {
        let mask = 0u64.wrapping_sub(self.0[0] & 1);
        let ([a, b, c, d], e) = plus(self.0, P.map(|w| w & mask));
        Self([
            a >> 1 | b << 63,
            b >> 1 | c << 63,
            c >> 1 | d << 63,
            d >> 1 | (e as u64) << 63,
        ])
    }
    // Keep infrequent operations out of line. Doubling, addition and
    // the inversion loop inline the arithmetic to avoid spilling limbs.
    #[inline(never)]
    pub fn square(&self) -> Self {
        self.squared()
    }
    #[inline(never)]
    pub fn mul(&self, r: Self) -> Self {
        self.product(r)
    }
    #[inline(always)]
    pub fn squared(&self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: the exchange dispatches to FAST only with BMI2 and ADX.
            return unsafe { x86::square(self) };
        }
        self.portable_mul(*self)
    }
    #[inline(always)]
    pub fn product(&self, r: Self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: checked both features.
            return unsafe { x86::product(self, &r) };
        }
        self.portable_mul(r)
    }
    #[inline(never)]
    pub fn portable_mul(self, r: Self) -> Self {
        let mut z = [0; 5];
        for x in self.0 {
            let mut carry = 0;
            for (dst, y) in z.iter_mut().zip(r.0) {
                let t = x as u128 * y as u128 + *dst as u128 + carry;
                *dst = t as u64;
                carry = t >> 64;
            }
            let top = z[4] as u128 + carry;
            // z[0] * p cancels the low limb. The carry into limb one
            // combines with (2^32 - 1) * z[0] to give z[0] << 32.
            let m = z[0];
            let t = z[1] as u128 + ((m as u128) << 32);
            z[0] = t as u64;
            let t = z[2] as u128 + (t >> 64);
            z[1] = t as u64;
            let t = z[3] as u128 + (t >> 64) + m as u128 * P[3] as u128;
            z[2] = t as u64;
            let t = top + (t >> 64);
            z[3] = t as u64;
            z[4] = (t >> 64) as u64;
        }
        Self::reduce([z[0], z[1], z[2], z[3]], z[4])
    }
    #[inline(never)]
    fn squares(mut self, n: usize) -> Self {
        for _ in 0..n {
            self = self.squared();
        }
        self
    }
    fn powers(self) -> (Self, Self) {
        // x_k is self raised to 2^k - 1.
        let x2 = self.square().mul(self);
        let x4 = x2.squares(2).mul(x2);
        let x8 = x4.squares(4).mul(x4);
        let x16 = x8.squares(8).mul(x8);
        let x24 = x16.squares(8).mul(x8);
        let x28 = x24.squares(4).mul(x4);
        let x30 = x28.squares(2).mul(x2);
        (x30, x30.squares(2).mul(x2))
    }
    // p = 3 mod 4. The caller checks the candidate root by squaring.
    pub fn sqrt(self) -> Self {
        self.powers()
            .1
            .squares(32)
            .mul(self)
            .squares(96)
            .mul(self)
            .squares(94)
    }
    pub fn inverse(self) -> Self {
        let (x30, x32) = self.powers();
        x32.squares(32)
            .mul(self)
            .squares(128)
            .mul(x32)
            .squares(32)
            .mul(x32)
            .squares(30)
            .mul(x30)
            .squares(2)
            .mul(self)
    }
}
