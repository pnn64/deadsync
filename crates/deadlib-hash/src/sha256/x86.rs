use super::{Block, K, State, scalar};
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

pub(super) fn backend() -> u8 {
    let max = __cpuid(0).eax;
    if max < 7 {
        return 1;
    }
    let leaf1 = __cpuid(1);
    let leaf7 = __cpuid_count(7, 0);
    let has_ssse3 = leaf1.ecx & (1 << 9) != 0;
    let has_sse41 = leaf1.ecx & (1 << 19) != 0;
    if leaf7.ebx & (1 << 29) != 0 && has_ssse3 && has_sse41 {
        return 2;
    }
    if leaf7.ebx & (1 << 8) == 0 {
        return 1;
    }
    // AVX additionally needs OS support for saving the YMM registers.
    if leaf7.ebx & (1 << 5) != 0
        && leaf1.ecx & (0b111 << 26) == (0b111 << 26)
        && unsafe { _xgetbv(0) } & 6 == 6
    {
        return 3;
    }
    4
}

// BMI2 permits the compiler to use non-destructive RORX for SHA's rotations.
#[target_feature(enable = "bmi2")]
pub(super) fn bmi2(state: &mut State, blocks: &[Block]) {
    for input in blocks {
        scalar::block(state, input);
    }
}

#[target_feature(enable = "sha,ssse3,sse4.1")]
pub(super) fn sha(state: &mut State, blocks: &[Block]) {
    // SHA256RNDS2 works on ABEF/CDGH (low lanes F,E and H,G).
    // Unaligned loads/stores cover the two halves of the eight-word state.
    let lo = unsafe { _mm_loadu_si128(state.as_ptr().cast()) };
    let hi = unsafe { _mm_loadu_si128(state.as_ptr().add(4).cast()) };
    let t = _mm_shuffle_epi32::<0xb1>(lo);
    let hi = _mm_shuffle_epi32::<0x1b>(hi);
    let mut abef = _mm_alignr_epi8::<8>(t, hi);
    let mut cdgh = _mm_blend_epi16::<0xf0>(hi, t);
    let reverse = _mm_setr_epi8(3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12);

    for block in blocks {
        let save_abef = abef;
        let save_cdgh = cdgh;
        // Four non-overlapping 16-byte reads of the entire 64-byte block.
        let mut words: [__m128i; 4] = core::array::from_fn(|i| {
            _mm_shuffle_epi8(
                unsafe { _mm_loadu_si128(block.as_ptr().add(i * 16).cast()) },
                reverse,
            )
        });
        macro_rules! rounds {
            ($i:expr, $w:expr) => {{
                // Every invocation uses a constant multiple of four <= 60.
                let wk = _mm_add_epi32($w, unsafe { _mm_loadu_si128(K.as_ptr().add($i).cast()) });
                cdgh = _mm_sha256rnds2_epu32(cdgh, abef, wk);
                abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32::<0x0e>(wk));
            }};
        }
        macro_rules! expand {
            ($i:expr, $j:expr) => {{
                let next = _mm_sha256msg1_epu32(words[$j], words[($j + 1) & 3]);
                let middle = _mm_alignr_epi8::<4>(words[($j + 3) & 3], words[($j + 2) & 3]);
                words[$j] = _mm_sha256msg2_epu32(_mm_add_epi32(next, middle), words[($j + 3) & 3]);
                rounds!($i, words[$j]);
            }};
        }
        rounds!(0, words[0]);
        rounds!(4, words[1]);
        rounds!(8, words[2]);
        rounds!(12, words[3]);
        expand!(16, 0);
        expand!(20, 1);
        expand!(24, 2);
        expand!(28, 3);
        expand!(32, 0);
        expand!(36, 1);
        expand!(40, 2);
        expand!(44, 3);
        expand!(48, 0);
        expand!(52, 1);
        expand!(56, 2);
        expand!(60, 3);
        abef = _mm_add_epi32(abef, save_abef);
        cdgh = _mm_add_epi32(cdgh, save_cdgh);
    }
    let t = _mm_shuffle_epi32::<0x1b>(abef);
    let cdgh = _mm_shuffle_epi32::<0xb1>(cdgh);
    unsafe {
        _mm_storeu_si128(state.as_mut_ptr().cast(), _mm_blend_epi16::<0xf0>(t, cdgh));
        _mm_storeu_si128(
            state.as_mut_ptr().add(4).cast(),
            _mm_alignr_epi8::<8>(cdgh, t),
        );
    }
}

// Two independent message schedules in the two 128-bit AVX2 lanes. SHA-256
// chaining itself remains strictly sequential. For W[t..t+4], first compute
// the contributions from W[t-16], W[t-15], W[t-7], then add sigma1 of the
// previous two words and finally sigma1 of the newly calculated two words.
#[inline]
#[target_feature(enable = "avx2")]
fn sig0(x: __m256i) -> __m256i {
    let r7 = _mm256_or_si256(_mm256_srli_epi32::<7>(x), _mm256_slli_epi32::<25>(x));
    let r18 = _mm256_or_si256(_mm256_srli_epi32::<18>(x), _mm256_slli_epi32::<14>(x));
    _mm256_xor_si256(_mm256_xor_si256(r7, r18), _mm256_srli_epi32::<3>(x))
}

#[inline]
#[target_feature(enable = "avx2")]
fn sig1(x: __m256i) -> __m256i {
    let r17 = _mm256_or_si256(_mm256_srli_epi32::<17>(x), _mm256_slli_epi32::<15>(x));
    let r19 = _mm256_or_si256(_mm256_srli_epi32::<19>(x), _mm256_slli_epi32::<13>(x));
    _mm256_xor_si256(_mm256_xor_si256(r17, r19), _mm256_srli_epi32::<10>(x))
}

#[inline]
#[target_feature(enable = "avx2")]
fn schedule(a: __m256i, b: __m256i, c: __m256i, d: __m256i) -> __m256i {
    let t = _mm256_add_epi32(a, sig0(_mm256_alignr_epi8::<4>(b, a)));
    let t = _mm256_add_epi32(t, _mm256_alignr_epi8::<4>(d, c));
    let t = _mm256_add_epi32(t, sig1(_mm256_srli_si256::<8>(d)));
    _mm256_add_epi32(t, sig1(_mm256_slli_si256::<8>(t)))
}

#[target_feature(enable = "avx2,bmi2")]
pub(super) fn avx2(state: &mut State, blocks: &[Block]) {
    let reverse = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12,
    ));
    #[cfg(target_arch = "x86_64")]
    let blocks = {
        let (batches, tail) = blocks.as_chunks::<4>();
        for batch in batches {
            four(state, batch, reverse);
        }
        tail
    };
    for pair in blocks.chunks(2) {
        // Each lane's four loads stay inside its own complete block.
        let mut words: [__m256i; 4] = core::array::from_fn(|i| {
            let lo = unsafe { _mm_loadu_si128(pair[0].as_ptr().add(i * 16).cast()) };
            let hi = unsafe { _mm_loadu_si128(pair.last().unwrap().as_ptr().add(i * 16).cast()) };
            _mm256_shuffle_epi8(_mm256_set_m128i(hi, lo), reverse)
        });
        let mut wk = [[0u32; 64]; 2];
        macro_rules! save {
            ($i:expr,$w:expr) => {{
                // Store four words at a time into each 64-word schedule.
                // i ranges from 0 to 60 inclusive, in steps of four.
                let k = _mm256_broadcastsi128_si256(unsafe {
                    _mm_loadu_si128(K.as_ptr().add($i).cast())
                });
                let sum = _mm256_add_epi32($w, k);
                unsafe {
                    _mm_storeu_si128(
                        wk[0].as_mut_ptr().add($i).cast(),
                        _mm256_castsi256_si128(sum),
                    );
                    _mm_storeu_si128(
                        wk[1].as_mut_ptr().add($i).cast(),
                        _mm256_extracti128_si256::<1>(sum),
                    );
                }
            }};
        }
        macro_rules! expand {
            ($i:expr,$j:expr) => {{
                words[$j] = schedule(
                    words[$j],
                    words[($j + 1) & 3],
                    words[($j + 2) & 3],
                    words[($j + 3) & 3],
                );
                save!($i, words[$j]);
            }};
        }
        #[cfg(target_arch = "x86_64")]
        let mut work = *state;
        // Interleave expansion with integer rounds. The upper lane
        // duplicates the last block for odd lengths and is then ignored.
        macro_rules! step {
            ($i:expr) => {
                #[cfg(target_arch = "x86_64")]
                // SAFETY: avx2() requires BMI2.
                unsafe {
                    super::super::sha2_x86::step32::<8>(
                        &mut work,
                        wk[0][$i..].first_chunk().unwrap(),
                    )
                }
            };
        }
        save!(0, words[0]);
        save!(4, words[1]);
        save!(8, words[2]);
        save!(12, words[3]);
        expand!(16, 0);
        expand!(20, 1);
        step!(0);
        expand!(24, 2);
        expand!(28, 3);
        step!(8);
        expand!(32, 0);
        expand!(36, 1);
        step!(16);
        expand!(40, 2);
        expand!(44, 3);
        step!(24);
        expand!(48, 0);
        expand!(52, 1);
        step!(32);
        expand!(56, 2);
        expand!(60, 3);
        step!(40);
        step!(48);
        step!(56);
        #[cfg(target_arch = "x86_64")]
        {
            for (x, y) in state.iter_mut().zip(work) {
                *x = x.wrapping_add(y);
            }
            if pair.len() == 2 {
                finish(state, &wk[1]);
            }
        }
        #[cfg(target_arch = "x86")]
        for schedule in &wk[..pair.len()] {
            scalar::scheduled(state, schedule);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi2")]
#[inline]
fn finish(state: &mut State, schedule: &[u32; 64]) {
    let mut work = *state;
    // SAFETY: this function requires BMI2.
    unsafe { super::super::sha2_x86::step32(&mut work, schedule) };
    for (x, y) in state.iter_mut().zip(work) {
        *x = x.wrapping_add(y);
    }
}

#[cfg(target_arch = "x86_64")]
type V = __m256i;
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi2")]
#[inline]
fn transpose(v: [V; 4]) -> [V; 4] {
    let ab0 = _mm256_unpacklo_epi64(v[0], v[1]);
    let ab1 = _mm256_unpackhi_epi64(v[0], v[1]);
    let cd0 = _mm256_unpacklo_epi64(v[2], v[3]);
    let cd1 = _mm256_unpackhi_epi64(v[2], v[3]);
    [
        _mm256_permute2x128_si256::<0x20>(ab0, cd0),
        _mm256_permute2x128_si256::<0x20>(ab1, cd1),
        _mm256_permute2x128_si256::<0x31>(ab0, cd0),
        _mm256_permute2x128_si256::<0x31>(ab1, cd1),
    ]
}
// Each 64-bit lane carries two consecutive words of one block.
// Transpose before expansion and again before feeding sequential rounds.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi2")]
fn four(state: &mut State, blocks: &[Block; 4], reverse: V) {
    let mut w = [_mm256_setzero_si256(); 8];
    for i in [0, 1] {
        // SAFETY: each of the four blocks has two complete 32-byte halves.
        let rows = core::array::from_fn(|j| unsafe {
            _mm256_shuffle_epi8(
                _mm256_loadu_si256(blocks[j].as_ptr().cast::<V>().add(i)),
                reverse,
            )
        });
        w[i * 4..][..4].copy_from_slice(&transpose(rows));
    }
    let mut wk = [[0u32; 64]; 4];
    let mut work = *state;
    macro_rules! sched {
        ($base:expr) => {{
            let start = $base;
            let mut group = [_mm256_setzero_si256(); 4];
            macro_rules! word {
                ($k:expr) => {{
                    let j = (start / 2 + $k) & 7;
                    if start >= 16 {
                        let x = _mm256_shuffle_epi32::<0xb1>(_mm256_blend_epi32::<0x55>(
                            w[j],
                            w[(j + 1) & 7],
                        ));
                        let y = _mm256_shuffle_epi32::<0xb1>(_mm256_blend_epi32::<0x55>(
                            w[(j + 4) & 7],
                            w[(j + 5) & 7],
                        ));
                        w[j] = _mm256_add_epi32(
                            _mm256_add_epi32(w[j], y),
                            _mm256_add_epi32(sig0(x), sig1(w[(j + 7) & 7])),
                        );
                    }
                    let k = K[start + 2 * $k] as u64 | ((K[start + 2 * $k + 1] as u64) << 32);
                    group[$k] = _mm256_add_epi32(w[j], _mm256_set1_epi64x(k as i64));
                }};
            }
            word!(0);
            word!(1);
            word!(2);
            word!(3);
            let rows = transpose(group);
            for i in 0..4 {
                // SAFETY: start ranges from 0 to 56 inclusive in steps of eight.
                unsafe {
                    _mm256_storeu_si256(wk[i].as_mut_ptr().add(start).cast(), rows[i]);
                }
            }
            // SAFETY: four() requires BMI2.
            unsafe {
                super::super::sha2_x86::step32::<8>(
                    &mut work,
                    wk[0][start..].first_chunk().unwrap(),
                )
            };
        }};
    }
    sched!(0);
    sched!(8);
    sched!(16);
    sched!(24);
    sched!(32);
    sched!(40);
    sched!(48);
    sched!(56);
    for (x, y) in state.iter_mut().zip(work) {
        *x = x.wrapping_add(y);
    }
    for schedule in &wk[1..] {
        finish(state, schedule);
    }
}
