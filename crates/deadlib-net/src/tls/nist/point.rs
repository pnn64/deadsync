//! Jacobian arithmetic shared by P-256, P-384 and P-521. All have a = -3
//! and cofactor one. The parent module specializes widths and field ops.
use super::field::{F, N, minus, words};
use super::{BASE, BITS, BYTES, LIMBS, PUBLIC, WINDOW as W};

pub struct Secret<const LEN: usize = BYTES>(pub(super) [u8; LEN]);
impl<const LEN: usize> Secret<LEN> {
    pub fn bytes(&self) -> &[u8; LEN] {
        &self.0
    }
}
impl<const LEN: usize> Drop for Secret<LEN> {
    fn drop(&mut self) {
        // SAFETY: this is an exclusive, initialized array. Wipe the owned
        // bytes even on error. Compiler-created temporaries may still exist.
        unsafe { core::ptr::write_volatile(&mut self.0, [0; LEN]) };
    }
}

// This path handles public verification inputs only. Secret ECDH scalars
// continue to use the fixed-work routines below.
#[path = "verify.rs"]
pub(super) mod verify;

#[derive(Clone, Copy)]
pub(super) struct Point<const FAST: bool> {
    pub x: F<FAST>,
    pub y: F<FAST>,
    pub z: F<FAST>,
}

impl<const FAST: bool> Point<FAST> {
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() != PUBLIC || b[0] != 4 {
            return None;
        }
        let width = BITS.div_ceil(8);
        let coordinate = |raw: &[u8]| {
            let mut buf = [0; BYTES];
            buf[BYTES - width..].copy_from_slice(raw);
            F::parse(&buf)
        };
        let x = coordinate(&b[1..1 + width])?;
        let y = coordinate(&b[1 + width..])?;
        // Finite, canonical coordinates satisfying
        // y^2 = x^3 - 3x + b suffice (RFC 8446 section 4.2.8.2).
        let rhs = x.square().mul(x).sub_wide(x.triple()).add(F::B);
        (rhs == y.square()).then_some(Self { x, y, z: F::ONE })
    }
    pub fn public(self) -> [u8; PUBLIC] {
        let inv = self.z.inverse();
        let inv2 = inv.square();
        let mut b = [4; PUBLIC];
        let width = BITS.div_ceil(8);
        b[1..1 + width].copy_from_slice(&self.x.mul(inv2).encode()[BYTES - width..]);
        b[1 + width..].copy_from_slice(&self.y.mul(inv2.mul(inv)).encode()[BYTES - width..]);
        b
    }
    pub fn shared(self) -> [u8; BYTES] {
        self.x.mul(self.z.inverse().square()).encode()
    }
    // Jacobian coordinates x = X/Z^2, y = Y/Z^3. Divide the tangent
    // numerator by two in the field so Z' = YZ.
    fn double(self) -> Self {
        let zz = self.z.squared();
        let yy = self.y.squared();
        let t = self.x.sub(zz).product(self.x.add(zz));
        let s = self.x.product(yy);
        let m = t.add(t.half());
        let y4 = yy.squared();
        let x = m.squared().sub_pair(s, s);
        let z = self.y.product(self.z);
        let y = m.product(s.sub_wide(x)).sub(y4);
        Self { x, y, z }
    }
    fn select(self, r: Self, mask: u64) -> Self {
        Self {
            x: self.x.select(r.x, mask),
            y: self.y.select(r.y, mask),
            z: self.z.select(r.z, mask),
        }
    }
    // The nonzero odd digit representation excludes infinity and
    // opposite points. Only the final addition can have equal inputs.
    fn add<const AFFINE: bool, const LAST: bool>(self, r: Self, rr: F<FAST>, rrr: F<FAST>) -> Self {
        let (sum, h) = self.sum::<AFFINE>(r, rr, rrr);
        if LAST {
            sum.select(r.double(), opaque(h.zero_mask()))
        } else {
            sum
        }
    }

    #[inline(never)]
    fn sum<const AFFINE: bool>(self, r: Self, rr: F<FAST>, rrr: F<FAST>) -> (Self, F<FAST>) {
        let zz = self.z.squared();
        let u = r.x.product(zz);
        let v = r.y.product(zz.product(self.z));
        let (a, b, z) = if AFFINE {
            (self.x, self.y, self.z)
        } else {
            (self.x.product(rr), self.y.product(rrr), self.z.product(r.z))
        };
        let h = u.sub_wide(a);
        let k = v.sub_wide(b);
        let hh = h.squared();
        let hhh = h.product(hh);
        let t = a.product(hh);
        let x = k.squared().sub_pair(hhh, t.twice());
        let y = k.product(t.sub_wide(x)).sub(b.product(hhh));
        let sum = Self {
            x,
            y,
            z: z.product(h),
        };
        (sum, h)
    }
    fn signed(self, mask: u64) -> Self {
        Self {
            y: self.y.select(F::ZERO.sub_wide(self.y), mask),
            ..self
        }
    }
    pub fn times(self, scalar: &[u8; BYTES]) -> Self {
        const LEN: usize = (BYTES * 8).div_ceil(5);
        let (digits, _) = recode::<5, LEN>(scalar);
        // Cache Z^2 and Z^3 once for each odd multiple.
        let mut table = [[F::ONE; 5]; 16];
        let step = self.double();
        let rr = step.z.square();
        let rrr = rr.mul(step.z);
        let mut current = self;
        table[0] = [self.x, self.y, F::ONE, F::ONE, F::ONE];
        for entry in &mut table[1..] {
            current = current.add::<false, false>(step, rr, rrr);
            let z2 = current.z.square();
            *entry = [current.x, current.y, current.z, z2, z2.mul(current.z)];
        }
        // The leading digit is positive. P-256 has a single forced
        // one at bit 255. P-384 retains three additional high bits.
        // Negating the scalar leaves the shared x coordinate unchanged.
        let mut acc = if BYTES * 8 % 5 == 1 {
            self
        } else {
            let (idx, _) = digit::<5>(digits.0[LEN - 1]);
            let [x, y, z, _, _] = select(&table, idx);
            Self { x, y, z }
        };
        for i in (0..LEN - 1).rev() {
            for _ in 0..5 {
                acc = acc.double();
            }
            let (idx, sign) = digit::<5>(digits.0[i]);
            let [x, y, z, rr, rrr] = select(&table, idx);
            let r = Self { x, y, z }.signed(sign);
            acc = if i == 0 {
                acc.add::<false, true>(r, rr, rrr)
            } else {
                acc.add::<false, false>(r, rr, rrr)
            };
        }
        acc
    }
}

#[inline(always)]
fn opaque(mask: u64) -> u64 {
    // SAFETY: read a live local to prevent specialization into a branch.
    unsafe { core::ptr::read_volatile(&mask) }
}
#[inline(always)]
fn equal(idx: usize, j: usize) -> u64 {
    opaque(0u64.wrapping_sub((idx == j) as u64))
}

// Make k odd by replacing even k with n-k. Each radix-2^W digit
// retains its upper W-1 bits and has low bit one. Subtract the radix
// if the next original bit was zero, cancelling the next forced one.
// A partial prefix at bit i>0 is floor(k/2^i)|1. Its scaled value is
// nonzero modulo n. Before the final window, all unscaled prefixes
// and intermediate sums are below n, so doubling can only be needed
// for a modular coincidence on the last addition.
fn recode<const W: usize, const L: usize>(scalar: &[u8; BYTES]) -> (Secret<L>, u64) {
    let input = words(scalar);
    let flip = opaque((input[0] & 1).wrapping_sub(1));
    let odd = F::<false>(input).select(F(minus(N, input).0), flip).0;
    let mut digits = [0; L];
    for (i, d) in digits.iter_mut().enumerate() {
        let offset = i * W + 1;
        let j = offset / 64;
        let k = offset % 64;
        let lo = odd.get(j).copied().unwrap_or(0);
        let hi = odd.get(j + 1).copied().unwrap_or(0);
        *d = (((lo as u128 | ((hi as u128) << 64)) >> k) as u8) & ((1 << W) - 1);
    }
    digits[L - 1] |= 1 << (W - 1);
    (Secret(digits), flip)
}
#[inline(always)]
fn digit<const W: usize>(bits: u8) -> (usize, u64) {
    let neg = opaque(((bits >> (W - 1)) as u64).wrapping_sub(1));
    (
        ((bits as usize) ^ (neg as usize)) & ((1 << (W - 1)) - 1),
        neg,
    )
}

// P-521 verifies signatures only, so one row suffices for its
// interleaved multiplication. ECDH curves use a full fixed-base table.
const JOINT: bool = BITS == 521;
const ROWS: usize = if JOINT { 1 } else { BITS.div_ceil(W) };
const ENTRY: usize = 2 * BYTES;
const SIZE: usize = 1 << (W - 1);
// Row i stores (2j+1) * 2^(W*i) * G in the curve field representation.
// The unit test reconstructs every entry from the standard generator.
pub(super) const TABLE_BYTES: usize = ROWS * SIZE * ENTRY;
fn lookup<const FAST: bool>(row: usize, bits: u8) -> Point<FAST> {
    let (idx, sign) = digit::<W>(bits);
    let entries = &BASE[row * SIZE * ENTRY..][..SIZE * ENTRY];
    let mut out = [0u64; 2 * LIMBS];
    #[cfg(target_arch = "x86_64")]
    if matches!(BYTES, 32 | 48) && FAST && std::is_x86_feature_detected!("avx2") {
        // SAFETY: this row contains SIZE pairs of field elements.
        let [x, y] = unsafe { scan::<FAST, 2>(entries.as_ptr(), SIZE, idx) };
        return Point { x, y, z: F::ONE }.signed(sign);
    }
    for (j, entry) in entries.as_chunks::<ENTRY>().0.iter().enumerate() {
        let mask = equal(idx, j);
        for (dst, b) in out.iter_mut().zip(entry.as_chunks::<8>().0) {
            *dst |= u64::from_le_bytes(*b) & mask;
        }
    }
    let x = F(core::array::from_fn(|i| out[i]));
    let y = F(core::array::from_fn(|i| out[i + LIMBS]));
    Point { x, y, z: F::ONE }.signed(sign)
}

pub(super) fn generate<const FAST: bool>(scalar: &[u8; BYTES]) -> Point<FAST> {
    let (digits, flip) = recode::<W, ROWS>(scalar);
    let mut acc = lookup(ROWS - 1, digits.0[ROWS - 1]);
    for i in (1..ROWS).rev().skip(1) {
        acc = acc.add::<true, false>(lookup(i, digits.0[i]), F::ONE, F::ONE);
    }
    acc.add::<true, true>(lookup(0, digits.0[0]), F::ONE, F::ONE)
        .signed(flip)
}

fn select<const FAST: bool>(table: &[[F<FAST>; 5]; 16], idx: usize) -> [F<FAST>; 5] {
    #[cfg(target_arch = "x86_64")]
    if matches!(BYTES, 32 | 48) && FAST && std::is_x86_feature_detected!("avx2") {
        // SAFETY: F is transparent and all five coordinates are contiguous.
        return unsafe { scan::<FAST, 5>(table.as_ptr().cast(), table.len(), idx) };
    }
    let mut out = [F::ZERO; 5];
    for (j, p) in table.iter().enumerate() {
        let mask = equal(idx, j);
        for (dst, v) in out.iter_mut().zip(p) {
            *dst = dst.select(*v, mask);
        }
    }
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scan<const FAST: bool, const L: usize>(
    ptr: *const u8,
    len: usize,
    idx: usize,
) -> [F<FAST>; L] {
    use core::arch::x86_64::*;
    assert!(matches!(BYTES, 32 | 48));
    assert!(L == 2 || L == 5);
    let mut out = [_mm256_setzero_si256(); 7];
    let mut tail = _mm_setzero_si128();
    let wanted = _mm256_set1_epi32(idx as i32);
    // SAFETY: at most seven whole vectors. Only a five-coordinate
    // P-384 entry has a 16-byte tail. Read every entry in order.
    unsafe {
        for j in 0..len {
            let m = _mm256_cmpeq_epi32(wanted, _mm256_set1_epi32(j as i32));
            let base = ptr.add(j * L * BYTES);
            for (i, dst) in out[..L * BYTES / 32].iter_mut().enumerate() {
                let v = _mm256_loadu_si256(base.add(i * 32).cast());
                *dst = _mm256_or_si256(*dst, _mm256_and_si256(m, v));
            }
            if L == 5 && BYTES == 48 {
                tail = _mm_or_si128(
                    tail,
                    _mm_and_si128(
                        _mm256_castsi256_si128(m),
                        _mm_loadu_si128(base.add(224).cast()),
                    ),
                );
            }
        }
        let mut result = [F::ZERO; L];
        let base = result.as_mut_ptr().cast::<u8>();
        for (i, v) in out[..L * BYTES / 32].iter().enumerate() {
            _mm256_storeu_si256(base.add(i * 32).cast(), *v);
        }
        if L == 5 && BYTES == 48 {
            _mm_storeu_si128(base.add(224).cast(), tail);
        }
        result
    }
}
#[test]
fn generator_table_matches_odd_multiples() {
    let mut base = Point::<false> {
        x: F::GX,
        y: F::GY,
        z: F::ONE,
    };
    for row in 0..ROWS {
        let step = base.double();
        let rr = step.z.square();
        let mut r = base;
        for j in 0..SIZE {
            let item = lookup::<false>(row, (j + SIZE) as u8);
            let z2 = r.z.square();
            assert_eq!(z2.zero_mask(), 0);
            assert!(item.x.mul(z2) == r.x);
            assert!(item.y.mul(z2.mul(r.z)) == r.y);
            r = r.add::<false, false>(step, rr, rr.mul(step.z));
        }
        for _ in 0..W {
            base = base.double();
        }
    }
}
