#[cfg(target_arch = "x86")]
#[path = "product32.rs"]
mod product32;
#[cfg(target_arch = "x86_64")]
pub(super) use super::super::super::field::mul;
use super::V;
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;
#[cfg(target_arch = "x86")]
pub(super) use product32::mul;

// The 16 possible low and high nibbles each select a polynomial
// multiple of H. Transpose these multiples so a single byte shuffle
// can look up one output coefficient for all 16 input bytes. Indices
// never participate in a memory address.
pub(super) type Rows = [[V; 2]; 17];

#[inline(always)]
pub(super) unsafe fn rows(h: V) -> Rows {
    // SAFETY: SSSE3 enabled by caller.
    unsafe {
        // Form the low four basis multiples, including their overflow.
        let mut basis = [h; 4];
        for i in 1..4 {
            let prev = basis[i - 1];
            basis[i] = _mm_or_si128(
                _mm_slli_epi64::<1>(prev),
                _mm_slli_si128::<8>(_mm_srli_epi64::<63>(prev)),
            );
        }
        let mut m = [_mm_setzero_si128(); 16];
        for (i, b) in basis.into_iter().rev().enumerate() {
            for j in 0..1 << i {
                m[(1 << i) + j] = _mm_xor_si128(m[j], b);
            }
        }
        macro_rules! stage {
            ($lo:ident,$hi:ident) => {
                let prev = m;
                for i in 0..8 {
                    m[2 * i] = $lo(prev[i], prev[i + 8]);
                    m[2 * i + 1] = $hi(prev[i], prev[i + 8]);
                }
            };
        }
        stage!(_mm_unpacklo_epi8, _mm_unpackhi_epi8);
        stage!(_mm_unpacklo_epi16, _mm_unpackhi_epi16);
        stage!(_mm_unpacklo_epi32, _mm_unpackhi_epi32);
        stage!(_mm_unpacklo_epi64, _mm_unpackhi_epi64);
        // Each overflowing top bit contributes a different triangular
        // pattern across nibble multiples. Compute these three columns.
        let top = _mm_cvtsi128_si32(_mm_srli_si128::<12>(h)) as u32;
        let digits = _mm_setr_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
        let mut extra = _mm_setzero_si128();
        for i in 1..=3 {
            let mask = _mm_set1_epi8(0i8.wrapping_sub(((top >> (32 - i)) & 1) as i8));
            let column = _mm_and_si128(
                _mm_srl_epi16(digits, _mm_cvtsi32_si128(i)),
                _mm_set1_epi8(15 >> i),
            );
            extra = _mm_xor_si128(extra, _mm_and_si128(mask, column));
        }
        // Unroll to keep the rows in registers as they leave the
        // transpose. Each high-nibble row includes four carry bits
        // from the preceding byte.
        let pair = |v, prev| {
            let top = _mm_and_si128(_mm_slli_epi16::<4>(v), _mm_set1_epi8(-16));
            let carry = _mm_and_si128(_mm_srli_epi16::<4>(prev), _mm_set1_epi8(15));
            [v, _mm_or_si128(top, carry)]
        };
        macro_rules! rows {
            ($($i:literal),*) => {
                [pair(m[0],_mm_setzero_si128()),$(pair(m[$i],m[$i-1]),)*pair(extra,m[15])]
            }
        }
        rows!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)
    }
}

#[inline(always)]
pub(super) unsafe fn shuffled(t: &Rows, x: u128) -> u128 {
    // SAFETY: SSSE3 enabled by caller. Two 16-byte vectors cover
    // the entire polynomial product.
    unsafe {
        let v = core::mem::transmute::<u128, V>(x);
        let a = _mm_and_si128(v, _mm_set1_epi8(15));
        let b = _mm_and_si128(_mm_srli_epi16::<4>(v), _mm_set1_epi8(15));
        let cross = |[p, q]: [V; 2]| _mm_xor_si128(_mm_shuffle_epi8(p, a), _mm_shuffle_epi8(q, b));
        let mut lo = cross(t[0]);
        let mut hi = cross(t[16]);
        macro_rules! byte {
            ($i:literal) => {{
                let c = cross(t[$i]);
                lo = _mm_xor_si128(lo, _mm_slli_si128::<$i>(c));
                hi = _mm_xor_si128(hi, _mm_srli_si128::<{ 16 - $i }>(c));
            }};
        }
        byte!(1);
        byte!(2);
        byte!(3);
        byte!(4);
        byte!(5);
        byte!(6);
        byte!(7);
        byte!(8);
        byte!(9);
        byte!(10);
        byte!(11);
        byte!(12);
        byte!(13);
        byte!(14);
        byte!(15);
        #[cfg(target_arch = "x86")]
        {
            core::mem::transmute::<V, u128>(reduce32(lo, hi))
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut low = core::mem::transmute::<V, u128>(lo);
            for _ in 0..2 {
                let t = low as u64 as u128;
                low = low.rotate_left(64) ^ (t << 63) ^ (t << 62) ^ (t << 57);
            }
            low ^ core::mem::transmute::<V, u128>(hi)
        }
    }
}

// Cancel both low words of the reflected product with shifts in parallel.
// The low half of the first polynomial multiple feeds the second step.
#[cfg(target_arch = "x86")]
#[inline(always)]
fn reduce32(lo: V, hi: V) -> V {
    // SAFETY: this module requires SSE2.
    unsafe {
        let xor = |x, y| _mm_xor_si128(x, y);
        let left = |v| {
            xor(
                _mm_slli_epi64::<63>(v),
                xor(_mm_slli_epi64::<62>(v), _mm_slli_epi64::<57>(v)),
            )
        };
        let t = xor(lo, _mm_slli_si128::<8>(left(lo)));
        let right = xor(
            _mm_srli_epi64::<1>(t),
            xor(_mm_srli_epi64::<2>(t), _mm_srli_epi64::<7>(t)),
        );
        xor(xor(hi, t), xor(right, _mm_srli_si128::<8>(left(t))))
    }
}
