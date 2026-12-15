//! Generate the RFC 7748 public coordinate with the equivalent Edwards
//! base point. The table stores (y-x, y+x, 2dxy) for j * 256^i * B,
//! i=0..31, j=1..8. The test below reconstructs every entry.
use super::Field as F;
const TABLE: &[u8; 32 * 8 * 96] = include_bytes!("base.bin");

struct Point {
    x: F,
    y: F,
    z: F,
    t: F,
}
impl Point {
    const ID: Self = Self {
        x: F::ZERO,
        y: F::ONE,
        z: F::ONE,
        t: F::ZERO,
    };
    fn double(self) -> Self {
        let a = self.x.square();
        let b = self.y.square();
        let zz = self.z.square();
        let g = b.sub(a);
        let h = a.add(b);
        let e = self.x.add(self.y).square().sub(h.tight());
        let f = zz.add(zz).sub(g.tight());
        Self {
            x: e.mul(f),
            y: g.mul(h),
            z: f.mul(g),
            t: e.mul(h),
        }
    }
    #[inline(always)]
    fn add(self, [minus, plus, td]: [F; 3]) -> Self {
        let a = self.y.sub(self.x).mul(minus);
        let b = self.y.add(self.x).mul(plus);
        let c = self.t.mul(td);
        let d = self.z.add(self.z);
        let e = b.sub(a);
        let f = d.sub(c);
        let g = d.add(c);
        let h = b.add(a);
        Self {
            x: e.mul(f),
            y: g.mul(h),
            z: f.mul(g),
            t: e.mul(h),
        }
    }
}
#[inline(always)]
fn select(row: &[u8; 768], digit: i8) -> [F; 3] {
    // Scan the full row. A zero digit selects the identity. Hide mask
    // ranges from optimizer transforms into branches or indexed loads.
    let mut value = [0u64; 12];
    value[0] = 1;
    value[4] = 1;
    let magnitude = digit.unsigned_abs();
    for (i, candidate) in row.as_chunks::<96>().0.iter().enumerate() {
        let mask = 0u64.wrapping_sub(u64::from(magnitude == i as u8 + 1));
        // SAFETY: a live initialized local.
        let mask = unsafe { core::ptr::read_volatile(&mask) };
        for (dst, word) in value.iter_mut().zip(candidate.as_chunks::<8>().0) {
            *dst ^= (*dst ^ u64::from_le_bytes(*word)) & mask;
        }
    }
    let bytes = value.map(u64::to_le_bytes);
    let [mut minus, mut plus, mut td] =
        core::array::from_fn(|i| F::decode(&bytes.as_flattened().as_chunks::<32>().0[i]));
    let sign = ((digit as i64) >> 63) as u64;
    // SAFETY: a live initialized local.
    let sign = unsafe { core::ptr::read_volatile(&sign) };
    F::swap(&mut minus, &mut plus, sign);
    let mut neg = F::ZERO.sub(td);
    F::swap(&mut td, &mut neg, sign);
    [minus, plus, td]
}

pub(super) fn public(scalar: &[u8; 32]) -> [u8; 32] {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("bmi2") {
        // SAFETY: both features checked.
        return unsafe { fast(scalar) };
    }
    compute(scalar)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi2")]
fn fast(scalar: &[u8; 32]) -> [u8; 32] {
    compute(scalar)
}
#[inline(always)]
fn compute(scalar: &[u8; 32]) -> [u8; 32] {
    let mut digits = [0i8; 64];
    for (&b, d) in scalar.iter().zip(digits.as_chunks_mut::<2>().0) {
        *d = [(b & 15) as i8, (b >> 4) as i8];
    }
    // Clamping leaves the top nibble at most seven before the final carry.
    for i in 0..63 {
        let carry = (digits[i] + 8) >> 4;
        digits[i] -= carry << 4;
        digits[i + 1] += carry;
    }
    let mut p = Point::ID;
    for offset in [1, 0] {
        if offset == 0 {
            for _ in 0..4 {
                p = p.double();
            }
        }
        for (i, row) in TABLE.as_chunks::<768>().0.iter().enumerate() {
            p = p.add(select(row, digits[2 * i + offset]));
        }
    }
    // SAFETY: clear our local copy of the signed scalar digits.
    unsafe { core::ptr::write_volatile(&mut digits, [0; 64]) };
    p.z.add(p.y).mul(p.z.sub(p.y).tight().invert()).encode()
}

#[cfg(test)]
fn affine(p: &Point) -> [F; 3] {
    let inv = p.z.invert();
    let x = p.x.mul(inv);
    let y = p.y.mul(inv);
    let d2 = F::constant([
        1859910466990425,
        932731440258426,
        1072319116312658,
        1815898335770999,
        633789495995903,
    ]);
    [y.sub(x).tight(), y.add(x).tight(), x.mul(y).mul(d2)]
}

#[test]
fn table_matches_edwards_base() {
    let x = F::constant([
        1738742601995546,
        1146398526822698,
        2070867633025821,
        562264141797630,
        587772402128613,
    ]);
    let y = F::constant([
        1801439850948184,
        1351079888211148,
        450359962737049,
        900719925474099,
        1801439850948198,
    ]);
    let mut base = Point {
        x,
        y,
        z: F::ONE,
        t: x.mul(y),
    };
    for row in TABLE.as_chunks::<768>().0 {
        let step = affine(&base);
        let mut p = Point::ID;
        for data in row.as_chunks::<96>().0 {
            p = p.add(step);
            assert_eq!(affine(&p).map(F::encode).as_flattened(), data);
        }
        for _ in 0..8 {
            base = base.double();
        }
    }
}

#[test]
fn fixed_window_matches_ladder() {
    for byte in 0..=255u8 {
        let mut scalar = [byte; 32];
        scalar[0] &= 248;
        scalar[31] = (scalar[31] & 127) | 64;
        let reference = super::ladder::<true>(&scalar, F::BASE);
        assert_eq!(compute(&scalar), reference);
        assert_eq!(public(&scalar), reference);
        let point = F::decode(&reference);
        assert_eq!(
            super::ladder::<false>(&scalar, point),
            super::Exchange {
                private: super::Secret(scalar),
                public: reference
            }
            .complete(&reference)
            .unwrap()
            .0
        );
    }
}
