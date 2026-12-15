//! Four independent SHAKE128 streams in AVX2 lanes for ExpandA.
//! The caller checks AVX2 once before entering these routines.
use super::{Poly, Q, matrix, sponge::four};
use core::arch::x86_64::*;

#[target_feature(enable = "avx2")]
pub(super) fn expand<const L: usize>(rho: &[u8], start: usize, out: &mut [Poly; 4]) {
    let mut buf = [[0u8; 840]; 4];
    four::expand::<L, 840>(rho, start, &mut buf);
    for (lane, (p, b)) in out.iter_mut().zip(&buf).enumerate() {
        if !decode(p, b) {
            // Extremely unlikely, but the XOF has no fixed rejection limit.
            *p = matrix(rho, (start + lane) / L, (start + lane) % L);
        }
    }
}

#[target_feature(enable = "avx2")]
fn decode(p: &mut Poly, b: &[u8; 840]) -> bool {
    let shuffle = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1,
    ));
    let mut off = 0;
    for dst in p.as_chunks_mut::<8>().0 {
        if off > 812 {
            return false;
        }
        // SAFETY: two 16-byte reads, 12 bytes apart, fit in the
        // checked 28-byte window. Shuffle drops the extra four bytes.
        let v = unsafe {
            let ptr = b.as_ptr().add(off);
            _mm256_set_m128i(
                _mm_loadu_si128(ptr.add(12).cast()),
                _mm_loadu_si128(ptr.cast()),
            )
        };
        let x = _mm256_and_si256(_mm256_shuffle_epi8(v, shuffle), _mm256_set1_epi32(0x7fffff));
        if _mm256_movemask_epi8(_mm256_cmpgt_epi32(x, _mm256_set1_epi32(Q - 1))) == 0 {
            // SAFETY: dst is one complete 256-bit chunk.
            unsafe { _mm256_storeu_si256(dst.as_mut_ptr().cast(), x) };
            off += 24;
        } else {
            for y in dst {
                loop {
                    if off > 837 {
                        return false;
                    }
                    let r = i32::from_le_bytes([b[off], b[off + 1], b[off + 2] & 127, 0]);
                    off += 3;
                    if r < Q {
                        *y = r;
                        break;
                    }
                }
            }
        }
    }
    true
}

use super::poly::ROOT;
type V = __m256i;
const INV: i32 = 58_728_449;

// In the last three levels we transpose two adjacent vectors into
// eight independent butterflies. Pack the roots in the same order.
const fn roots<const BACK: bool, const SCALED: bool>() -> [[i32; 8]; 128] {
    let mut tab = [[0; 8]; 128];
    let mut w = 1;
    while w <= 128 {
        let mut j = 0;
        while j < 16 {
            let mut k = 0;
            while k < 8 {
                let pos = if w == 1 || w == 2 {
                    [0, 1, 4, 5, 2, 3, 6, 7][k]
                } else {
                    k
                };
                let index = (j * 8 + pos) / w;
                let n = 128 / w;
                tab[w.trailing_zeros() as usize * 16 + j][k] = if BACK {
                    -ROOT[2 * n - 1 - index]
                } else {
                    ROOT[n + index]
                };
                if SCALED {
                    let e = &mut tab[w.trailing_zeros() as usize * 16 + j][k];
                    *e = e.wrapping_mul(INV);
                }
                k += 1;
            }
            j += 1;
        }
        w *= 2;
    }
    tab
}
static FORWARD: [[i32; 8]; 128] = roots::<false, false>();
static F_SCALED: [[i32; 8]; 128] = roots::<false, true>();
static REVERSE: [[i32; 8]; 128] = roots::<true, false>();
static R_SCALED: [[i32; 8]; 128] = roots::<true, true>();

// Multiply eight signed lanes by known twiddle factors. For each
// 64-bit product, the low half cancels exactly, so subtract the high
// halves directly. z*INV is independent of the butterfly data.
#[target_feature(enable = "avx2")]
#[inline]
fn product(x: V, z: V, scaled: V) -> V {
    let q = _mm256_set1_epi32(Q);
    let m = _mm256_mullo_epi32(x, scaled);
    let odd = |a| _mm256_shuffle_epi32::<0xf5>(a);
    let ev = _mm256_sub_epi32(_mm256_mul_epi32(x, z), _mm256_mul_epi32(m, q));
    let od = _mm256_sub_epi32(
        _mm256_mul_epi32(odd(x), odd(z)),
        _mm256_mul_epi32(odd(m), q),
    );
    _mm256_blend_epi32::<0xaa>(_mm256_srli_epi64::<32>(ev), od)
}

#[target_feature(enable = "avx2")]
#[inline]
fn level<const W: usize, const BACK: bool>(p: &mut Poly) {
    let pre = if BACK { &R_SCALED } else { &F_SCALED };
    let table = if BACK { &REVERSE } else { &FORWARD };
    let slot = W.trailing_zeros() as usize * 16;
    for j in 0..16 {
        let i = if W < 8 {
            16 * j
        } else {
            (8 * j / W) * 2 * W + 8 * j % W
        };
        let k = i + W.max(8);
        // SAFETY: W is a power of two in 1..=128. Both offsets
        // access distinct eight-coefficient chunks within the polynomial.
        unsafe {
            let ptr = p.as_mut_ptr();
            let x = _mm256_loadu_si256(ptr.add(i).cast());
            let y = _mm256_loadu_si256(ptr.add(k).cast());
            let scaled = _mm256_loadu_si256(pre[slot + j].as_ptr().cast());
            let z = _mm256_loadu_si256(table[slot + j].as_ptr().cast());
            let (a, b) = match W {
                1 => {
                    let a = _mm256_castsi256_ps(x);
                    let b = _mm256_castsi256_ps(y);
                    (
                        _mm256_castps_si256(_mm256_shuffle_ps::<0x88>(a, b)),
                        _mm256_castps_si256(_mm256_shuffle_ps::<0xdd>(a, b)),
                    )
                }
                2 => (_mm256_unpacklo_epi64(x, y), _mm256_unpackhi_epi64(x, y)),
                4 => (
                    _mm256_permute2x128_si256::<0x20>(x, y),
                    _mm256_permute2x128_si256::<0x31>(x, y),
                ),
                _ => (x, y),
            };
            let (l, r) = if BACK {
                (
                    _mm256_add_epi32(a, b),
                    product(_mm256_sub_epi32(a, b), z, scaled),
                )
            } else {
                let t = product(b, z, scaled);
                (_mm256_add_epi32(a, t), _mm256_sub_epi32(a, t))
            };
            let (x, y) = match W {
                1 => (_mm256_unpacklo_epi32(l, r), _mm256_unpackhi_epi32(l, r)),
                2 => (_mm256_unpacklo_epi64(l, r), _mm256_unpackhi_epi64(l, r)),
                4 => (
                    _mm256_permute2x128_si256::<0x20>(l, r),
                    _mm256_permute2x128_si256::<0x31>(l, r),
                ),
                _ => (l, r),
            };
            _mm256_storeu_si256(ptr.add(i).cast(), x);
            _mm256_storeu_si256(ptr.add(k).cast(), y);
        }
    }
}

#[target_feature(enable = "avx2")]
pub(super) fn transform(p: &mut Poly) {
    level::<128, false>(p);
    level::<64, false>(p);
    level::<32, false>(p);
    level::<16, false>(p);
    level::<8, false>(p);
    level::<4, false>(p);
    level::<2, false>(p);
    level::<1, false>(p);
}

#[target_feature(enable = "avx2")]
pub(super) fn inverse(sum: &super::Sum, c: &Poly, t: &mut Poly) {
    for i in 0..256 {
        t[i] = super::poly::reduce(sum[i] - c[i] as i64 * t[i] as i64);
    }
    level::<1, true>(t);
    level::<2, true>(t);
    level::<4, true>(t);
    level::<8, true>(t);
    level::<16, true>(t);
    level::<32, true>(t);
    level::<64, true>(t);
    level::<128, true>(t);
    for chunk in t.as_chunks_mut::<8>().0 {
        // SAFETY: the chunk contains exactly eight i32 values.
        unsafe {
            let x = _mm256_loadu_si256(chunk.as_ptr().cast());
            let v = product(
                x,
                _mm256_set1_epi32(41978),
                _mm256_set1_epi32(41978i32.wrapping_mul(INV)),
            );
            _mm256_storeu_si256(
                chunk.as_mut_ptr().cast(),
                _mm256_add_epi32(
                    v,
                    _mm256_and_si256(_mm256_srai_epi32::<31>(v), _mm256_set1_epi32(Q)),
                ),
            );
        }
    }
}
