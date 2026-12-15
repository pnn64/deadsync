//! Public arithmetic modulo 2^521 - 1. Scalar words use radix 2^64.
//! Field products use eight 58-bit limbs and a 57-bit high limb.
use super::{BYTES, LIMBS};
type Words = [u64; LIMBS];
pub(super) const N: Words = [
    0xbb6fb71e91386409,
    0x3bb5c9b8899c47ae,
    0x7fcc0148f709a5d0,
    0x51868783bf2f966b,
    0xfffffffffffffffa,
    0xffffffffffffffff,
    0xffffffffffffffff,
    0xffffffffffffffff,
    0x1ff,
];
const MASK: u64 = (1 << 58) - 1;
const HIGH: u64 = MASK >> 1;
const P: Words = [MASK, MASK, MASK, MASK, MASK, MASK, MASK, MASK, HIGH];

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

#[derive(Clone, Copy)]
pub(super) struct F<const FAST: bool>(pub Words);
impl<const FAST: bool> PartialEq for F<FAST> {
    fn eq(&self, other: &Self) -> bool {
        self.canonical() == other.canonical()
    }
}

impl<const FAST: bool> F<FAST> {
    pub const ZERO: Self = Self([0; LIMBS]);
    pub const ONE: Self = Self([1, 0, 0, 0, 0, 0, 0, 0, 0]);
    pub const B: Self = Self([
        0x3451fd46b503f00,
        0xf7e20f4b0d3c7b,
        0xbd3bb1bf07357,
        0x147b1fa4dec594b,
        0x18ef109e1561939,
        0x26cc57cee2d2264,
        0x540eea2da725b9,
        0x2687e4a688682da,
        0x51953eb9618e1c,
    ]);
    #[cfg(test)]
    pub const GX: Self = Self([
        0x17e7e31c2e5bd66,
        0x22cf0615a90a6fe,
        0x127a2ffa8de334,
        0x1dfbf9d64a3f877,
        0x6b4d3dbaa14b5e,
        0x14fed487e0a2bd8,
        0x15b4429c6481390,
        0x3a73678fb2d988e,
        0xc6858e06b70404,
    ]);
    #[cfg(test)]
    pub const GY: Self = Self([
        0xbe94769fd16650,
        0x31c21a89cb09022,
        0x39013fad0761353,
        0x2657bd099031542,
        0x3273e662c97ee72,
        0x1e6d11a05ebef45,
        0x3d1bd998f544495,
        0x3001172297ed0b1,
        0x11839296a789a3b,
    ]);

    pub fn parse(b: &[u8; BYTES]) -> Option<Self> {
        let w = words(b);
        if w[8] > 511 {
            return None;
        }
        let x = core::array::from_fn(|i| {
            let k = i * 58 / 64;
            let block = w[k] as u128 | ((w[k + 1] as u128) << 64);
            ((block >> (i * 58 % 64)) as u64) & MASK
        });
        (x != P).then_some(Self(x))
    }

    fn canonical(self) -> Words {
        let mut a = self.0;
        // A first pass leaves only the end-around carry. If it
        // ripples through every limb the second wrap is at most one.
        for _ in 0..2 {
            for i in 0..8 {
                a[i + 1] += a[i] >> 58;
                a[i] &= MASK;
            }
            a[0] += a[8] >> 57;
            a[8] &= HIGH;
        }
        if a == P { [0; LIMBS] } else { a }
    }
    pub fn encode(self) -> [u8; BYTES] {
        let mut w = [0u64; LIMBS];
        for (i, v) in self.canonical().into_iter().enumerate() {
            let k = i * 58 / 64;
            let block = (v as u128) << (i * 58 % 64);
            w[k] |= block as u64;
            w[k + 1] |= (block >> 64) as u64;
        }
        let mut b = [0; BYTES];
        for (dst, v) in b.as_chunks_mut::<8>().0.iter_mut().zip(w.into_iter().rev()) {
            *dst = v.to_be_bytes();
        }
        b
    }
    pub fn select(self, r: Self, mask: u64) -> Self {
        Self(core::array::from_fn(|i| {
            (self.0[i] & !mask) | (r.0[i] & mask)
        }))
    }
    pub fn zero_mask(self) -> u64 {
        0u64.wrapping_sub((self == Self::ZERO) as u64)
    }
    #[inline(always)]
    pub fn add(self, r: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + r.0[i]))
    }
    // Keep differences loose, with enough copies of p to prevent
    // limb underflow. Products have at most 2048 excess in limbs 0
    // and 4. Subtract a product with 2p, or up to three with 4p.
    // Jacobian X and Y then stay below 5 and 3 radix units plus
    // that excess. A signed Y can reach 6p limbwise, so use 6p
    // when subtracting an arbitrary coordinate.
    #[inline(always)]
    pub fn sub(self, r: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + 2 * P[i] - r.0[i]))
    }
    #[inline(always)]
    pub fn sub_pair(self, r: Self, s: Self) -> Self {
        Self(core::array::from_fn(|i| {
            self.0[i] + 4 * P[i] - r.0[i] - s.0[i]
        }))
    }
    #[inline(always)]
    pub fn sub_wide(self, x: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + 6 * P[i] - x.0[i]))
    }
    pub fn twice(self) -> Self {
        self.add(self)
    }
    pub fn triple(self) -> Self {
        self.twice().add(self)
    }
    pub fn half(self) -> Self {
        Self(core::array::from_fn(|i| {
            (self.0[i] >> 1) + ((self.0[(i + 1) % 9] & 1) << if i == 8 { 56 } else { 57 })
        }))
    }
    pub fn square(&self) -> Self {
        self.squared()
    }
    pub fn mul(&self, r: Self) -> Self {
        self.product(r)
    }

    // With B = 2^58, B^9 = 2 modulo p. Product inputs are
    // below 7B + 4096 per limb, including loose sums. At most 17
    // weighted terms per column fit within 126 bits.
    #[inline(always)]
    pub fn product(&self, r: Self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: verify selects this specialization after checking BMI2.
            return unsafe { self.bmi2::<false>(&r) };
        }
        self.portable::<false>(&r)
    }
    #[inline(always)]
    pub fn squared(&self) -> Self {
        #[cfg(target_arch = "x86_64")]
        if FAST {
            // SAFETY: as for product.
            return unsafe { self.bmi2::<true>(self) };
        }
        self.portable::<true>(self)
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "bmi2")]
    unsafe fn bmi2<const SQUARE: bool>(&self, r: &Self) -> Self {
        self.convolution::<SQUARE>(r)
    }
    #[inline(never)]
    fn portable<const SQUARE: bool>(&self, r: &Self) -> Self {
        self.convolution::<SQUARE>(r)
    }
    #[inline(always)]
    fn convolution<const SQUARE: bool>(&self, r: &Self) -> Self {
        let r = if SQUARE { self } else { r };
        // For column k, use j = k - i mod 9. Fold wraparound by
        // doubling one factor. For squares combine symmetric pairs.
        macro_rules! term {
            ($k:literal,$i:literal) => {{
                const J: usize = ($k + 9 - $i) % 9;
                if SQUARE && $i < J {
                    0u128
                } else {
                    let shift = ($i > $k) as u32 + (SQUARE && $i != J) as u32;
                    ((self.0[$i] << shift) as u128) * r.0[J] as u128
                }
            }};
        }
        macro_rules! column {
            ($k:literal) => {
                term!($k, 0)
                    + term!($k, 1)
                    + term!($k, 2)
                    + term!($k, 3)
                    + term!($k, 4)
                    + term!($k, 5)
                    + term!($k, 6)
                    + term!($k, 7)
                    + term!($k, 8)
            };
        }
        // Start two carry chains. At their junctions keep a small
        // excess instead of serializing all nine columns.
        let a = column!(8);
        let b = column!(3);
        let t0 = column!(0) + (a >> 57);
        let t1 = column!(1) + (t0 >> 58);
        let t2 = column!(2) + (t1 >> 58);
        let t3 = (b & MASK as u128) + (t2 >> 58);
        let t4 = column!(4) + (b >> 58);
        let t5 = column!(5) + (t4 >> 58);
        let t6 = column!(6) + (t5 >> 58);
        let t7 = column!(7) + (t6 >> 58);
        let t8 = (a & HIGH as u128) + (t7 >> 58);
        Self([
            (t0 as u64 & MASK) + (t8 >> 57) as u64,
            t1 as u64 & MASK,
            t2 as u64 & MASK,
            t3 as u64 & MASK,
            (t4 as u64 & MASK) + (t3 >> 58) as u64,
            t5 as u64 & MASK,
            t6 as u64 & MASK,
            t7 as u64 & MASK,
            t8 as u64 & HIGH,
        ])
    }
    pub fn sqrt(mut self) -> Self {
        // Reduce the loose curve equation before repeated squaring.
        self = Self(self.canonical());
        // (p+1)/4 = 2^519.
        for _ in 0..519 {
            self = self.square();
        }
        self
    }
    pub fn inverse(self) -> Self {
        // Used only for reconstructing affine points in the shared tests.
        let mut a = self;
        for _ in 0..518 {
            a = a.square().mul(self);
        }
        a.square().square().mul(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_wire_coordinates() {
        let mut b = [255; BYTES];
        b[..6].fill(0);
        b[6] = 1;
        assert!(F::<false>::parse(&b).is_none());
        b[6] = 2;
        assert!(F::<false>::parse(&b).is_none());
        b[6] = 1;
        b[71] = 254;
        let x = F::<false>::parse(&b).unwrap();
        assert_eq!(x.encode(), b);
        assert!(x.square() == F::ONE);
        assert!(x.add(F::ONE) == F::ZERO);
        assert!(F::<false>(P.map(|x| 6 * x)) == F::ZERO);
    }

    // Independent schoolbook product, wrapping powers of 2^521 by
    // repeated carries. Exercise excess limbs on both field paths.
    fn check<const FAST: bool>() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        for i in 0..256 {
            let mut sample = || {
                F::<FAST>(core::array::from_fn(|j| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let max = 7 * P[j] + 4096;
                    if i == 0 { max } else { seed % max }
                }))
            };
            let a = sample();
            for b in [a, sample()] {
                let mut out = [0u128; 17];
                for j in 0..9 {
                    for k in 0..9 {
                        out[j + k] += a.0[j] as u128 * b.0[k] as u128;
                    }
                }
                for j in 9..17 {
                    out[j - 9] += 2 * out[j];
                }
                for _ in 0..4 {
                    for j in 0..8 {
                        out[j + 1] += out[j] >> 58;
                        out[j] &= MASK as u128;
                    }
                    out[0] += out[8] >> 57;
                    out[8] &= HIGH as u128;
                }
                let expected = F(core::array::from_fn(|i| out[i] as u64));
                assert!(a.mul(b) == expected);
                if a.0 == b.0 {
                    assert!(a.square() == expected);
                }
            }
        }
    }
    #[test]
    fn wide_products() {
        check::<false>();
        if super::super::accelerated() {
            check::<true>();
        }
    }
}
