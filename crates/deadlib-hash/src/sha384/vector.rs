//! Expand two schedules in independent AVX2 lanes. Each vector holds
//! two adjacent 64-bit words per block. The eight-round integer kernel
//! can run while the vector instructions prepare the next eight words.
use super::{Block, K, State};
use core::arch::x86_64::*;
type V = __m256i;
#[target_feature(enable = "avx2,bmi2")]
#[inline]
fn next(w: &[V; 8], i: usize) -> V {
    let x = _mm256_alignr_epi8::<8>(w[(i + 1) & 7], w[i]);
    let y = w[(i + 7) & 7];
    let other = _mm256_alignr_epi8::<8>(w[(i + 5) & 7], w[(i + 4) & 7]);
    let a = _mm256_add_epi64(w[i], other);
    let r1 = _mm256_or_si256(_mm256_srli_epi64::<1>(x), _mm256_slli_epi64::<63>(x));
    let r8 = _mm256_shuffle_epi8(
        x,
        _mm256_setr_epi8(
            1, 2, 3, 4, 5, 6, 7, 0, 9, 10, 11, 12, 13, 14, 15, 8, 1, 2, 3, 4, 5, 6, 7, 0, 9, 10,
            11, 12, 13, 14, 15, 8,
        ),
    );
    let s0 = _mm256_xor_si256(_mm256_xor_si256(r1, r8), _mm256_srli_epi64::<7>(x));
    let r19 = _mm256_or_si256(_mm256_srli_epi64::<19>(y), _mm256_slli_epi64::<45>(y));
    let r61 = _mm256_or_si256(_mm256_srli_epi64::<61>(y), _mm256_slli_epi64::<3>(y));
    let s1 = _mm256_xor_si256(_mm256_xor_si256(r19, r61), _mm256_srli_epi64::<6>(y));
    _mm256_add_epi64(_mm256_add_epi64(a, s0), s1)
}
#[target_feature(enable = "avx2,bmi2")]
pub(super) fn compress(state: &mut State, blocks: &[Block]) {
    for pair in blocks.chunks(2) {
        let rev = _mm256_broadcastsi128_si256(_mm_setr_epi8(
            7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8,
        ));
        let p = pair[0].as_ptr().cast::<__m128i>();
        let q = pair.last().unwrap().as_ptr().cast::<__m128i>();
        // SAFETY: the eight 16-byte reads stay inside each complete
        // input block. For a lone block the second lane is ignored.
        let mut w: [V; 8] = core::array::from_fn(|i| unsafe {
            _mm256_shuffle_epi8(
                _mm256_set_m128i(_mm_loadu_si128(q.add(i)), _mm_loadu_si128(p.add(i))),
                rev,
            )
        });
        let mut wk = [[0u64; 80]; 2];
        macro_rules! sched {
            ($i:expr) => {{
                let i = $i;
                let j = i & 7;
                if i >= 8 {
                    w[j] = next(&w, j);
                }
                // SAFETY: indices 0..40 cover 80 words of K and both schedules.
                unsafe {
                    let k =
                        _mm256_broadcastsi128_si256(_mm_loadu_si128(K.as_ptr().add(2 * i).cast()));
                    let x = _mm256_add_epi64(w[j], k);
                    _mm_storeu_si128(
                        wk[0].as_mut_ptr().add(2 * i).cast(),
                        _mm256_castsi256_si128(x),
                    );
                    _mm_storeu_si128(
                        wk[1].as_mut_ptr().add(2 * i).cast(),
                        _mm256_extracti128_si256::<1>(x),
                    );
                }
            }};
        }

        let mut work = *state;

        sched!(0);
        sched!(1);
        sched!(2);
        sched!(3);
        // All calls to step64 below are under the BMI2 feature guard.
        macro_rules! batch {
            ($i:expr) => {{
                sched!($i / 2 + 4);
                sched!($i / 2 + 5);
                sched!($i / 2 + 6);
                sched!($i / 2 + 7);
                unsafe {
                    super::super::sha2_x86::step64::<8>(
                        &mut work,
                        wk[0][$i..].first_chunk().unwrap(),
                    )
                };
            }};
        }
        batch!(0);
        batch!(8);
        batch!(16);
        batch!(24);
        batch!(32);
        batch!(40);
        batch!(48);
        batch!(56);
        batch!(64);
        unsafe {
            super::super::sha2_x86::step64::<8>(&mut work, wk[0][72..].first_chunk().unwrap())
        };
        for (x, y) in state.iter_mut().zip(work) {
            *x = x.wrapping_add(y);
        }
        if pair.len() == 2 {
            work = *state;
            unsafe { super::super::sha2_x86::step64(&mut work, &wk[1]) };
            for (x, y) in state.iter_mut().zip(work) {
                *x = x.wrapping_add(y);
            }
        }
    }
}
