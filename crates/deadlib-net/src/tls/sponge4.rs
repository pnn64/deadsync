//! Four SHAKE128 streams with the same 32-byte seed and consecutive
//! column/row suffixes. Shared by ML-KEM and ML-DSA matrix expansion.
use super::RC;
use core::arch::x86_64::*;

#[target_feature(enable = "avx2")]
fn permute(state: &mut [__m256i; 25]) {
    let mut a = *state;
    for rc in RC {
        let c: [_; 5] = core::array::from_fn(|i| {
            _mm256_xor_si256(
                a[i],
                _mm256_xor_si256(
                    _mm256_xor_si256(a[i + 5], a[i + 10]),
                    _mm256_xor_si256(a[i + 15], a[i + 20]),
                ),
            )
        });
        macro_rules! rot {
            ($v:expr,0) => {
                $v
            };
            ($v:expr,$r:tt) => {{
                let x = $v;
                _mm256_or_si256(
                    _mm256_slli_epi64::<$r>(x),
                    _mm256_srli_epi64::<{ 64 - $r }>(x),
                )
            }};
        }
        let d: [_; 5] =
            core::array::from_fn(|i| _mm256_xor_si256(c[(i + 4) % 5], rot!(c[(i + 1) % 5], 1)));
        macro_rules! row{
            ($($i:literal:$r:tt),*)=>{{
                let b=[$(rot!(_mm256_xor_si256(a[$i],d[$i%5]),$r)),*];
                core::array::from_fn::<_,5,_>(|j|_mm256_xor_si256(b[j],_mm256_andnot_si256(b[(j+1)%5],b[(j+2)%5])))
            }};
        }
        let rows = [
            row!(0:0,6:44,12:43,18:21,24:14),
            row!(3:28,9:20,10:3,16:45,22:61),
            row!(1:1,7:6,13:25,19:8,20:18),
            row!(4:27,5:36,11:10,17:15,23:56),
            row!(2:62,8:55,14:39,15:41,21:2),
        ];

        a.copy_from_slice(rows.as_flattened());
        a[0] = _mm256_xor_si256(a[0], _mm256_set1_epi64x(rc as i64));
    }
    *state = a;
}

#[target_feature(enable = "avx2")]
pub(crate) fn expand<const L: usize, const N: usize>(
    rho: &[u8],
    start: usize,
    buf: &mut [[u8; N]; 4],
) {
    const { assert!(N.is_multiple_of(168) && L != 0) };
    let mut state = [_mm256_setzero_si256(); 25];
    for (lane, bytes) in state.iter_mut().zip(rho.as_chunks::<8>().0) {
        *lane = _mm256_set1_epi64x(i64::from_le_bytes(*bytes));
    }
    let seed = |i: usize| (0x1f0000 | ((start + i) / L) << 8 | ((start + i) % L)) as i64;
    state[4] = _mm256_setr_epi64x(seed(0), seed(1), seed(2), seed(3));
    state[20] = _mm256_set1_epi64x(i64::MIN);
    for block in 0..N / 168 {
        permute(&mut state);
        for j in 0..5 {
            let i = j * 4;
            let a = _mm256_unpacklo_epi64(state[i], state[i + 1]);
            let b = _mm256_unpackhi_epi64(state[i], state[i + 1]);
            let c = _mm256_unpacklo_epi64(state[i + 2], state[i + 3]);
            let d = _mm256_unpackhi_epi64(state[i + 2], state[i + 3]);
            let cols = [
                _mm256_permute2x128_si256::<0x20>(a, c),
                _mm256_permute2x128_si256::<0x20>(b, d),
                _mm256_permute2x128_si256::<0x31>(a, c),
                _mm256_permute2x128_si256::<0x31>(b, d),
            ];
            for (dst, v) in buf.iter_mut().zip(cols) {
                // SAFETY: five 32-byte groups followed by one word per block.
                unsafe {
                    _mm256_storeu_si256(dst.as_mut_ptr().add(168 * block + 32 * j).cast(), v)
                };
            }
        }
        // SAFETY: the four contiguous words are the final lane of each stream.
        let tail: [u64; 4] = unsafe { core::mem::transmute(state[20]) };
        for (dst, v) in buf.iter_mut().zip(tail) {
            dst[168 * block + 160..168 * block + 168].copy_from_slice(&v.to_le_bytes());
        }
    }
}
