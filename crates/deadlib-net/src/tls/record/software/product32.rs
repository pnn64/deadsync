//! Two independent 32-bit carryless products per SSE2 vector.
//! This avoids lowering 64 x 64 -> 128 multiplication to software on i686.
use super::V;
use core::arch::x86::*;

// The low word of each 64-bit lane supplies a factor. Each base-16
// coefficient has at most eight terms, so integer carries cannot cross
// a digit boundary. Only the parity of each coefficient is needed.
#[inline(always)]
fn pair(a: V, b: V) -> V {
    // SAFETY: this module is selected only on SSE2 targets.
    unsafe {
        let mask = _mm_set1_epi32(0x11111111);
        let stripe = |x, i| _mm_and_si128(x, _mm_sll_epi32(mask, _mm_cvtsi32_si128(i)));
        let [p, q, r, s] = core::array::from_fn(|i| stripe(a, i as i32));
        let [w, x, y, z] = core::array::from_fn(|i| stripe(b, i as i32));
        let dot = |a, b, c, d, i| {
            stripe(
                _mm_xor_si128(
                    _mm_xor_si128(_mm_mul_epu32(p, a), _mm_mul_epu32(q, b)),
                    _mm_xor_si128(_mm_mul_epu32(r, c), _mm_mul_epu32(s, d)),
                ),
                i,
            )
        };
        _mm_or_si128(
            _mm_or_si128(dot(w, z, y, x, 0), dot(x, w, z, y, 1)),
            _mm_or_si128(dot(y, x, w, z, 2), dot(z, y, x, w, 3)),
        )
    }
}

#[inline]
pub(in super::super) fn mul(h: u128, x: u128) -> u128 {
    // SAFETY: SSE2 is a target requirement. Both representations are
    // 128 bits, and x86 uses little-endian lanes.
    unsafe {
        let a = core::mem::transmute::<u128, V>(h);
        let b = core::mem::transmute::<u128, V>(x);
        let xor = |a, b| _mm_xor_si128(a, b);
        // Two levels of Karatsuba. First compute both 64-bit products
        // in parallel, then the product of the XORs of their halves.
        let upper = |v| _mm_srli_epi64::<32>(v);
        let halves = |v| xor(v, _mm_srli_si128::<8>(v));
        let p = pair(a, b);
        let q = pair(upper(a), upper(b));
        let r = xor(xor(p, q), pair(xor(a, upper(a)), xor(b, upper(b))));
        let left = xor(p, _mm_slli_epi64::<32>(r));
        let right = xor(q, upper(r));
        let lo = _mm_unpacklo_epi64(left, right);
        let hi = _mm_unpackhi_epi64(left, right);
        let a = halves(a);
        let b = halves(b);
        let ends = pair(_mm_shuffle_epi32::<0x50>(a), _mm_shuffle_epi32::<0x50>(b));
        let cross = xor(halves(ends), pair(xor(a, upper(a)), xor(b, upper(b))));
        let center = _mm_slli_si128::<4>(_mm_unpacklo_epi64(cross, _mm_setzero_si128()));
        let mid = xor(xor(ends, center), xor(lo, hi));
        core::mem::transmute::<V, u128>(super::reduce32(
            xor(lo, _mm_slli_si128::<8>(mid)),
            xor(hi, _mm_srli_si128::<8>(mid)),
        ))
    }
}
