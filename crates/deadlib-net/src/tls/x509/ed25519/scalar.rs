//! Scalars for public verification only. Little-endian, modulo the order L.
pub(super) type Scalar = [u64; 4];
pub(super) const L: Scalar = [0x5812631a5cf5d3ed, 0x14def9dea2f79cd6, 0, 1 << 60];

pub(super) fn scalar(bytes: &[u8; 32]) -> Option<Scalar> {
    let s = bytes.as_chunks::<8>().0;
    let s: Scalar = core::array::from_fn(|i| u64::from_le_bytes(s[i]));
    s.iter().rev().lt(L.iter().rev()).then_some(s)
}

// Each step divides a five-limb window by L = 2^252 + c, c < 2^125.
// Ignoring c overestimates the quotient by at most one, since the
// preceding remainder is below L. Correct a borrow by adding L back.
pub(super) fn reduce(bytes: [u8; 64]) -> Scalar {
    let mut x = [0; 9];
    for (dst, word) in x.iter_mut().zip(bytes.as_chunks::<8>().0) {
        *dst = u64::from_le_bytes(*word);
    }
    for i in (0..=4).rev() {
        let q = if x[i + 4] >= 1 << 60 {
            u64::MAX
        } else {
            (x[i + 4] << 4) | (x[i + 3] >> 60)
        };
        let lo = u128::from(q) * u128::from(L[0]);
        let hi = u128::from(q) * u128::from(L[1]) + (lo >> 64);
        let product = [lo as u64, hi as u64, (hi >> 64) as u64, q << 60, q >> 4];
        let mut borrow = false;
        for (v, w) in x[i..].iter_mut().zip(product) {
            (*v, borrow) = v.borrowing_sub(w, borrow);
        }
        if borrow {
            let mut carry = false;
            for (v, w) in x[i..].iter_mut().zip(L) {
                (*v, carry) = v.carrying_add(w, carry);
            }
        }
    }
    x[..4].try_into().unwrap()
}

// Signed odd digits separated by at least W positions. The sign and
// table index depend on public signature and challenge bits.
pub(super) fn digits<const W: usize>(s: Scalar) -> [i8; 254] {
    let mut out = [0; 254];
    let mut carry = 0u64;
    let mut i = 0;
    while i < 254 {
        let j = i / 64;
        let shift = i % 64;
        let mut bits = s[j] >> shift;
        if shift > 64 - W && j < 3 {
            bits |= s[j + 1] << (64 - shift);
        }
        if bits & 1 == carry {
            let zeros = (bits ^ carry.wrapping_neg()).trailing_zeros() as usize;
            i += zeros.min(64 - shift);
            continue;
        }
        let bits = (bits & ((1 << W) - 1)) + carry;
        carry = bits >> (W - 1);
        out[i] = (bits as i16 - ((carry as i16) << W)) as i8;
        i += W;
    }
    debug_assert_eq!(carry, 0);
    out
}
