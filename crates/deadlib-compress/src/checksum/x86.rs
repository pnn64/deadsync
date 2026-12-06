use std::arch::x86_64::*;

const IEEE_POLYNOMIAL: u64 = 0x104c11db7;

// Reflect the remainder of x^power modulo the forward IEEE polynomial.
const fn factor(power: usize) -> i64 {
    let mut remainder = 1u64;
    let mut n = 0;
    while n < power {
        remainder <<= 1;
        if remainder & (1 << 32) != 0 {
            remainder ^= IEEE_POLYNOMIAL;
        }
        n += 1;
    }
    (remainder.reverse_bits() >> 31) as i64
}
const K512: (i64, i64) = (factor(544), factor(480));
const K384: (i64, i64) = (factor(416), factor(352));
const K256: (i64, i64) = (factor(288), factor(224));
const K128: (i64, i64) = (factor(160), factor(96));

const fn quotient() -> i64 {
    let mut dividend = 1u128 << 95;
    let mut result = 0u64;
    let mut shift = 64;
    while shift != 0 {
        shift -= 1;
        if dividend & (1u128 << (32 + shift)) != 0 {
            dividend ^= (IEEE_POLYNOMIAL as u128) << shift;
            result |= 1 << shift;
        }
    }
    result.reverse_bits() as i64
}

const BARRETT_QUOTIENT: i64 = quotient();
const REFLECTED_IEEE: i64 = (IEEE_POLYNOMIAL.reverse_bits() >> 31) as i64;

// Powers for complete 16-byte blocks preceding the final eight bytes.
const fn short_fold_keys() -> [[i64; 2]; 17] {
    let mut keys = [[0; 2]; 17];
    let mut n = 1;
    while n < keys.len() {
        let distance = n * 128;
        keys[n] = [factor(distance + 32), factor(distance - 32)];
        n += 1;
    }
    keys
}

const SHORT_FOLD_KEYS: [[i64; 2]; 17] = short_fold_keys();

#[repr(C)]
struct ShortPrefix {
    mask: [u8; 16],
    keys: [i64; 2],
}

const fn short_prefixes() -> [ShortPrefix; 241] {
    let mut prefixes = [const {
        ShortPrefix {
            mask: [0; 16],
            keys: [0; 2],
        }
    }; 241];
    let mut n = 16;
    while n <= 256 {
        // Align complete blocks to the end of the input, leaving the
        // final eight bytes as a standalone remainder.
        let r = ((n - 9) & 15) + 1;
        let mut i = 0;
        while i < r {
            prefixes[n - 16].mask[i] = 0xff;
            i += 1;
        }
        let distance = (n - 8) * 8;
        prefixes[n - 16].keys = [factor(distance + 32), factor(distance - 32)];
        n += 1;
    }
    prefixes
}

const SHORT_PREFIXES: [ShortPrefix; 241] = short_prefixes();

#[target_feature(enable = "pclmulqdq,sse2")]
#[inline]
unsafe fn hash_short_aligned<const N: usize>(bytes: &[u8]) -> u32 {
    // SAFETY: the caller matches bytes.len() == (N + 1) * 16.
    // The first and last eight bytes and the N intervening blocks
    // are all disjoint, in-bounds loads.
    unsafe {
        let ptr = bytes.as_ptr();
        let end = ptr.add(N * 16 + 8);
        let first = _mm_xor_si128(_mm_loadl_epi64(ptr.cast()), _mm_cvtsi32_si128(-1));
        const { assert!(N < 16) };
        let mut a =
            _mm_clmulepi64_si128::<0x00>(first, _mm_set_epi64x(0, const { factor(N * 128 + 96) }));
        let mut b = _mm_loadl_epi64(end.cast());
        for i in 0..N {
            let block = _mm_loadu_si128(end.sub((i + 1) * 16).cast());
            let key = SHORT_FOLD_KEYS[i + 1];
            let value = step(block, _mm_setzero_si128(), _mm_set_epi64x(key[1], key[0]));
            if i & 1 == 0 {
                a = _mm_xor_si128(a, value);
            } else {
                b = _mm_xor_si128(b, value);
            }
        }
        reduce_fold(_mm_xor_si128(a, b))
    }
}

#[inline(always)]
pub(super) fn hash(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 16 || !std::is_x86_feature_detected!("pclmulqdq") {
        return None;
    }
    // SAFETY: the caller supplies at least 16 bytes; PCLMULQDQ is
    // checked and SSE2 is baseline on x86-64. Array loads are bounded.
    if bytes.len() <= 256 {
        Some(unsafe { hash_short(bytes) })
    } else {
        Some(unsafe { fold(!0, bytes) })
    }
}

#[target_feature(enable = "pclmulqdq,sse2")]
unsafe fn hash_short(bytes: &[u8]) -> u32 {
    let len = bytes.len();
    // SAFETY: hash() restricts len to 16..=256. The first load is
    // therefore complete, the table index is 0..=240, the final load
    // reads the last eight bytes, and every preceding full block is
    // within those two endpoints. No bytes outside the input are read.
    unsafe {
        if len <= 192 && len & 15 == 0 {
            macro_rules! aligned {
                ($($n:literal),*) => {
                    match len / 16 - 1 {
                        $($n => hash_short_aligned::<$n>(bytes),)*
                        _ => unreachable!(),
                    }
                };
            }
            return aligned!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
        }
        let ptr = bytes.as_ptr();
        let end = ptr.add(len - 8);
        let last = _mm_loadl_epi64(end.cast());
        let prefix = SHORT_PREFIXES.get_unchecked(len - 16);
        let initial = _mm_xor_si128(
            _mm_and_si128(
                _mm_loadu_si128(ptr.cast()),
                _mm_loadu_si128(prefix.mask.as_ptr().cast()),
            ),
            _mm_cvtsi32_si128(-1),
        );
        // Each partial or full block is multiplied by the polynomial power
        // corresponding to its byte distance from the final eight bytes.
        // Even for prefixes shorter than four bytes the full initial
        // state belongs in the first four lanes; CRC is linear.
        let mut residue = step(
            initial,
            _mm_setzero_si128(),
            _mm_loadu_si128(prefix.keys.as_ptr().cast()),
        );
        let count = (len - 9) / 16;
        let mut p = end;
        let keys = SHORT_FOLD_KEYS.get_unchecked(1..1 + count);
        let mut other = last;
        let (pairs, tail) = keys.as_chunks::<2>();
        for pair in pairs {
            p = p.sub(32);
            residue = _mm_xor_si128(
                residue,
                step(
                    _mm_loadu_si128(p.add(16).cast()),
                    _mm_setzero_si128(),
                    _mm_loadu_si128(pair[0].as_ptr().cast()),
                ),
            );
            other = _mm_xor_si128(
                other,
                step(
                    _mm_loadu_si128(p.cast()),
                    _mm_setzero_si128(),
                    _mm_loadu_si128(pair[1].as_ptr().cast()),
                ),
            );
        }
        if let Some(key) = tail.first() {
            residue = _mm_xor_si128(
                residue,
                step(
                    _mm_loadu_si128(p.sub(16).cast()),
                    _mm_setzero_si128(),
                    _mm_loadu_si128(key.as_ptr().cast()),
                ),
            );
        }
        reduce_fold(_mm_xor_si128(residue, other))
    }
}

#[inline]
pub(super) fn update(state: u32, bytes: &[u8]) -> Option<u32> {
    if bytes.len() >= 16 && std::is_x86_feature_detected!("pclmulqdq") {
        // SAFETY: PCLMULQDQ is checked above; SSE2 is baseline on x86-64.
        // All byte reads are through checked, fixed-size arrays.
        Some(unsafe { fold(state, bytes) })
    } else {
        None
    }
}

#[target_feature(enable = "pclmulqdq,sse2")]
unsafe fn fold(state: u32, bytes: &[u8]) -> u32 {
    let k128 = _mm_set_epi64x(K128.1, K128.0);
    if bytes.len() < 64 {
        let (first, rest) = bytes.split_first_chunk::<16>().unwrap();
        let mut residue = _mm_xor_si128(load(first), _mm_cvtsi32_si128(state as i32));
        let (blocks, tail) = rest.as_chunks::<16>();
        for block in blocks {
            residue = step(residue, load(block), k128);
        }
        return finish_fold(residue, tail, k128);
    }
    let k512 = _mm_set_epi64x(K512.1, K512.0);
    let (first, rest) = bytes.split_first_chunk::<64>().unwrap();
    let first = first.as_chunks::<16>().0;
    let mut a = _mm_xor_si128(load(&first[0]), _mm_cvtsi32_si128(state as i32));
    let mut b = load(&first[1]);
    let mut c = load(&first[2]);
    let mut d = load(&first[3]);
    let (blocks, rest) = rest.as_chunks::<64>();
    for block in blocks {
        let block = block.as_chunks::<16>().0;
        a = step(a, load(&block[0]), k512);
        b = step(b, load(&block[1]), k512);
        c = step(c, load(&block[2]), k512);
        d = step(d, load(&block[3]), k512);
    }
    let a = step(a, d, _mm_set_epi64x(K384.1, K384.0));
    let b = step(b, _mm_setzero_si128(), _mm_set_epi64x(K256.1, K256.0));
    let mut a = _mm_xor_si128(a, step(c, b, k128));
    let (blocks, tail) = rest.as_chunks::<16>();
    for block in blocks {
        a = step(a, load(block), k128);
    }
    finish_fold(a, tail, k128)
}

#[inline]
#[target_feature(enable = "pclmulqdq,sse2")]
fn finish_fold(residue: __m128i, tail: &[u8], k128: __m128i) -> u32 {
    // Fold to a 96-bit polynomial. Barrett reduction uses the reflected
    // quotient floor(x^95 / G) to eliminate the high-degree terms.
    let left = _mm_clmulepi64_si128::<0x10>(residue, k128);
    let folded = _mm_xor_si128(left, _mm_srli_si128::<8>(residue));
    super::update_tail(reduce_fold(folded), tail)
}

#[inline]
#[target_feature(enable = "pclmulqdq,sse2")]
fn reduce_fold(folded: __m128i) -> u32 {
    let constants = _mm_set_epi64x(REFLECTED_IEEE, BARRETT_QUOTIENT);
    let quotient = _mm_clmulepi64_si128::<0x00>(folded, constants);
    let multiple = _mm_clmulepi64_si128::<0x10>(quotient, constants);
    let remaining = _mm_xor_si128(folded, multiple);
    _mm_cvtsi128_si32(_mm_srli_si128::<8>(remaining)) as u32
}

#[inline]
#[target_feature(enable = "sse2")]
fn load(bytes: &[u8; 16]) -> __m128i {
    // Byte lanes compile to one unaligned load; 64-bit halves added a
    // redundant reload and unpack of the upper half.
    let b = bytes.map(|byte| byte as i8);
    _mm_setr_epi8(
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13],
        b[14], b[15],
    )
}

#[target_feature(enable = "pclmulqdq,sse2")]
#[inline]
fn step(old: __m128i, next: __m128i, factors: __m128i) -> __m128i {
    _mm_xor_si128(
        next,
        _mm_xor_si128(
            _mm_clmulepi64_si128::<0x00>(old, factors),
            _mm_clmulepi64_si128::<0x11>(old, factors),
        ),
    )
}

#[cfg(test)]
#[test]
fn polynomial_folding_matches_scalar_for_offsets_lengths_and_initial_states() {
    if !std::is_x86_feature_detected!("pclmulqdq") {
        return;
    }
    let bytes: Vec<u8> = (0..4608)
        .map(|n| ((n * 137 + n * n * 17) ^ (n >> 3)) as u8)
        .collect();
    for offset in 0..32 {
        for length in (128..400).chain([511, 512, 513, 1023, 1024, 1025, 4095, 4096, 4097]) {
            let input = &bytes[offset..offset + length];
            for state in [0, !0, 0x12345678]
                .into_iter()
                .chain((0..32).map(|bit| 1u32 << bit))
            {
                assert_eq!(
                    update(state, input),
                    Some(super::update_scalar(state, input)),
                    "offset={offset} length={length} state={state:08x}"
                );
            }
        }
    }
}

#[inline]
pub(super) fn adler_update(state: &mut super::Adler32, input: &[u8]) -> bool {
    if input.len() >= 256 && std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support is checked, and each load reads a complete group.
        unsafe { adler_avx2(state, input) };
        return true;
    }
    if input.len() >= 128 && std::is_x86_feature_detected!("ssse3") {
        // SAFETY: SSSE3 support is checked, and every load uses a checked array.
        unsafe {
            adler(state, input);
        }
        true
    } else {
        false
    }
}

#[target_feature(enable = "ssse3")]
unsafe fn adler(state: &mut super::Adler32, input: &[u8]) {
    // Each 32-byte group adds its byte sum, from SAD against zero, and its
    // bytes weighted 32..1. A pair of weighted bytes is at most
    // (32 + 31) * 255 and the two halves' pairs together at most 23970, so
    // the i16 multiply-adds cannot saturate. In a 16 KiB block of G = 512
    // groups, the prefix total is at most 32 * 255 * G * (G - 1) / 2 < 2^31
    // and every other lane total is smaller, so u32 lanes cannot overflow;
    // the block's contribution to `b` is combined in u64.
    let zero = _mm_setzero_si128();
    let ones = _mm_set1_epi16(1);
    let high = _mm_setr_epi8(
        32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17,
    );
    let low = _mm_setr_epi8(16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1);
    for block in input.chunks(16384) {
        let (groups, tail) = block.as_chunks::<32>();
        let mut sums = zero;
        let mut prefixes = zero;
        let mut weighted = zero;
        for bytes in groups {
            let (first, second) = bytes.split_at(16);
            let first = load(first.try_into().unwrap());
            let second = load(second.try_into().unwrap());
            prefixes = _mm_add_epi32(prefixes, sums);
            let sad = _mm_add_epi32(_mm_sad_epu8(first, zero), _mm_sad_epu8(second, zero));
            sums = _mm_add_epi32(sums, sad);
            let pairs = _mm_add_epi16(
                _mm_maddubs_epi16(first, high),
                _mm_maddubs_epi16(second, low),
            );
            weighted = _mm_add_epi32(weighted, _mm_madd_epi16(pairs, ones));
        }
        // Each prior group adds another 32 to every byte's weight.
        let b = u64::from(state.b)
            + u64::from(state.a) * (groups.len() * 32) as u64
            + 32 * u64::from(total(prefixes))
            + u64::from(total(weighted));
        finish_adler_block(state, state.a + total(sums), b, tail);
    }
}

#[target_feature(enable = "avx2")]
unsafe fn adler_avx2(state: &mut super::Adler32, input: &[u8]) {
    const fn weights(top: i8) -> [i8; 32] {
        let mut result = [0; 32];
        let mut index = 0;
        while index < 32 {
            result[index] = top - index as i8;
            index += 1;
        }
        result
    }
    // SAFETY: A 32-byte array holds every byte of a vector.
    let high: __m256i = unsafe { core::mem::transmute(weights(64)) };
    let low: __m256i = unsafe { core::mem::transmute(weights(32)) };
    let ones = _mm256_set1_epi16(1);
    let zero = _mm256_setzero_si256();
    for block in input.chunks(16384) {
        let (groups, tail) = block.as_chunks::<64>();
        let mut sums = zero;
        let mut prefixes = zero;
        let mut weighted = zero;
        for bytes in groups {
            let [first, second] = bytes.as_chunks::<32>().0 else {
                unreachable!()
            };
            // SAFETY: Each array contains 32 initialized bytes. No alignment
            // is required. The largest sum of two weighted pairs is
            // (64 + 63 + 32 + 31) * 255, so widen the pairs separately.
            let (first, second) = unsafe {
                (
                    _mm256_loadu_si256(first.as_ptr().cast()),
                    _mm256_loadu_si256(second.as_ptr().cast()),
                )
            };
            prefixes = _mm256_add_epi32(prefixes, sums);
            sums = _mm256_add_epi32(
                sums,
                _mm256_add_epi32(_mm256_sad_epu8(first, zero), _mm256_sad_epu8(second, zero)),
            );
            let a = _mm256_madd_epi16(_mm256_maddubs_epi16(first, high), ones);
            let b = _mm256_madd_epi16(_mm256_maddubs_epi16(second, low), ones);
            weighted = _mm256_add_epi32(weighted, _mm256_add_epi32(a, b));
        }
        let sum = |v| {
            total(_mm_add_epi32(
                _mm256_castsi256_si128(v),
                _mm256_extracti128_si256::<1>(v),
            ))
        };
        let b = u64::from(state.b)
            + u64::from(state.a) * (groups.len() * 64) as u64
            + 64 * u64::from(sum(prefixes))
            + u64::from(sum(weighted));
        finish_adler_block(state, state.a + sum(sums), b, tail);
    }
}

#[inline]
fn finish_adler_block(state: &mut super::Adler32, mut a: u32, mut b: u64, tail: &[u8]) {
    for &byte in tail {
        a += u32::from(byte);
        b += u64::from(a);
    }
    state.a = a % 65521;
    state.b = (b % 65521) as u32;
}
#[inline]
#[target_feature(enable = "sse2")]
fn total(v: __m128i) -> u32 {
    let v = _mm_add_epi32(v, _mm_srli_si128::<8>(v));
    let v = _mm_add_epi32(v, _mm_srli_si128::<4>(v));
    _mm_cvtsi128_si32(v) as u32
}

#[cfg(test)]
#[test]
fn vector_adler_matches_byte_oracle_for_states_splits_and_modulus_boundaries() {
    if !std::is_x86_feature_detected!("ssse3") {
        return;
    }
    for constant in [false, true] {
        let bytes: Vec<u8> = (0u64..65600)
            .map(|n| {
                if constant {
                    255
                } else {
                    ((n * 137 + n * n * 17) ^ (n >> 3)) as u8
                }
            })
            .collect();
        for offset in 0..32 {
            let blocks = [5552, 16383, 16384, 16385, 32768, 65535, 65536, 65537];
            for len in (0..140).chain([255, 256, 257]).chain(blocks) {
                let input = &bytes[offset..offset + len];
                for (a, b) in [(0, 0), (1, 0), (65520, 65520), (65520, 0), (0, 65520)] {
                    let (mut x, mut y) = (a, b);
                    for &byte in input {
                        x = (x + u32::from(byte)) % 65521;
                        y = (y + x) % 65521;
                    }
                    let mut actual = super::Adler32 { a, b };
                    // SAFETY: SSSE3 availability was established above.
                    unsafe {
                        adler(&mut actual, input);
                    }
                    assert_eq!(
                        (actual.a, actual.b),
                        (x, y),
                        "offset={offset} len={len} a={a} b={b} constant={constant}"
                    );
                    if std::is_x86_feature_detected!("avx2") {
                        let mut wide = super::Adler32 { a, b };
                        // SAFETY: AVX2 support was established above.
                        unsafe { adler_avx2(&mut wide, input) };
                        assert_eq!((wide.a, wide.b), (x, y), "AVX2 offset={offset} len={len}");
                    }
                    let mut split = super::Adler32 { a, b };
                    for bytes in input.chunks(193) {
                        split.update(bytes);
                    }
                    assert_eq!(
                        (split.a, split.b),
                        (x, y),
                        "split offset={offset} len={len} a={a} b={b}"
                    );
                }
            }
        }
    }
}
