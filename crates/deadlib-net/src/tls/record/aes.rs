//! Experimental AES-GCM for TLS records only. One AAD block, 96-bit
//! nonce, full tags. The constructor checks every instruction set used.
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;
#[path = "bulk.rs"]
mod bulk;
#[path = "software/mod.rs"]
mod software;

type V = __m128i;

#[test]
fn zero_key() {
    use super::Cipher;
    let k = Key::new(&[0; 32]).unwrap();
    let mut nonce = [0; 16];
    nonce[15] = 1;
    let mut bytes = [0; 16];
    let tag = k.seal(nonce, [0; 16], 0, &[0; 16], &mut bytes);
    assert_eq!(
        u128::from_be_bytes(bytes),
        0xcea7403d4d606b6e074ec5d3baf39d18
    );
    assert_eq!(u128::from_be_bytes(tag), 0xd0d1c8a799996bf0265b98b5d48ab919);
}

pub struct Key<const K: usize> {
    rounds: [V; 15],
    powers: [V; 6],
}

impl<const K: usize> Drop for Key<K> {
    fn drop(&mut self) {
        for word in self.rounds.iter_mut().chain(&mut self.powers) {
            // SAFETY: word points to a live, aligned vector.
            unsafe { core::ptr::write_volatile(word, _mm_setzero_si128()) };
        }
    }
}

impl<const K: usize> Key<K> {
    const LAST: usize = if K == 16 { 10 } else { 14 };
    pub(super) fn accelerated() -> bool {
        is_x86_feature_detected!("aes")
            && is_x86_feature_detected!("pclmulqdq")
            && is_x86_feature_detected!("ssse3")
    }

    pub(super) fn new(bytes: &[u8; K]) -> Option<Self> {
        if !matches!(K, 16 | 32) {
            return None;
        }
        if is_x86_feature_detected!("aes") && is_x86_feature_detected!("ssse3") {
            // SAFETY: both key expansion features checked above.
            Some(unsafe { Self::expand(bytes) })
        } else {
            Some(software::expand(bytes))
        }
    }

    #[target_feature(enable = "aes,ssse3")]
    fn expand(bytes: &[u8; K]) -> Self {
        let mut rounds = [_mm_setzero_si128(); 15];
        rounds[0] = load(bytes.first_chunk().unwrap());
        let stride = K / 16;
        if stride == 2 {
            rounds[1] = load(bytes.last_chunk().unwrap());
        }
        const RCON: [i32; 10] = [1, 2, 4, 8, 16, 32, 64, 128, 0x1b, 0x36];
        // AESENCLAST performs SubWord on four copies of the previous
        // word. Identical columns make ShiftRows a no-op.
        let rot = _mm_setr_epi8(
            13, 14, 15, 12, 13, 14, 15, 12, 13, 14, 15, 12, 13, 14, 15, 12,
        );
        for i in stride..=Self::LAST {
            let prev = rounds[i - 1];
            let sub = if i % stride == 0 {
                _mm_aesenclast_si128(
                    _mm_shuffle_epi8(prev, rot),
                    _mm_set1_epi32(RCON[i / stride - 1]),
                )
            } else {
                _mm_aesenclast_si128(_mm_shuffle_epi32::<255>(prev), _mm_setzero_si128())
            };
            let mut t = rounds[i - stride];
            t = _mm_xor_si128(t, _mm_slli_si128::<4>(t));
            t = _mm_xor_si128(t, _mm_slli_si128::<8>(t));
            rounds[i] = _mm_xor_si128(t, sub);
        }
        let mut powers = [_mm_setzero_si128(); 6];
        let h = reverse(encrypt::<K>(&rounds, _mm_setzero_si128()));
        // GHASH numbers the high bit first. Reversing bytes reflects the
        // polynomial. Multiply H by x modulo x^128 + x^127 + x^126 + x^121 + 1
        // to compensate for the extra bit in the Montgomery reduction.
        let carry = _mm_shuffle_epi32::<255>(_mm_srai_epi32::<31>(h));
        let shifted = _mm_or_si128(
            _mm_slli_epi64::<1>(h),
            _mm_slli_si128::<8>(_mm_srli_epi64::<63>(h)),
        );
        powers[0] = _mm_xor_si128(shifted, _mm_and_si128(carry, _mm_set_epi64x(POLY, 1)));
        let mut key = Self { rounds, powers };
        key.fill_powers();
        key
    }

    fn fill_powers(&mut self) {
        if is_x86_feature_detected!("pclmulqdq") {
            // SAFETY: runtime detection above.
            unsafe { self.extend() }
        }
    }

    #[target_feature(enable = "pclmulqdq")]
    fn extend(&mut self) {
        for i in 1..6 {
            self.powers[i] = mul(self.powers[i - 1], self.powers[0]);
        }
    }
}
impl<const K: usize> super::Cipher for Key<K> {
    const EXPLICIT_NONCE: bool = true;
    const MAX_RECORDS: u64 = 1 << 24;
    fn new(key: &[u8]) -> Option<Self> {
        Self::new(key.try_into().ok()?)
    }

    fn seal(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> [u8; 16] {
        let mut tag = [0; 16];
        store(
            &mut tag,
            self.apply::<false>(nonce, aad, aad_len, input, data),
        );
        tag
    }

    fn open(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
        tag: &[u8; 16],
    ) -> bool {
        // SAFETY: Key::new checked the features. Compare all 16 bytes
        // before branching. No unauthenticated output escapes on failure.
        let valid = unsafe {
            let actual = self.apply::<true>(nonce, aad, aad_len, &[], data);
            _mm_movemask_epi8(_mm_cmpeq_epi8(actual, load(tag))) == 0xffff
        };
        if !valid {
            data.fill(0);
        }
        valid
    }
}
impl<const K: usize> Key<K> {
    // Keep dispatch in the caller so the AVX path needs only one call.
    #[inline(always)]
    fn apply<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> V {
        if !Self::accelerated() {
            return software::apply::<K, OPEN>(self, nonce, aad, aad_len, input, data);
        }
        if is_x86_feature_detected!("avx") {
            // SAFETY: the OS and processor support AVX, including VEX.128.
            unsafe { self.avx::<OPEN>(nonce, aad, aad_len, input, data) }
        } else {
            // SAFETY: construction verified AES, PCLMULQDQ and SSSE3.
            unsafe { self.crypt::<OPEN, false>(nonce, aad, aad_len, input, data) }
        }
    }

    #[target_feature(enable = "avx,aes,pclmulqdq,ssse3")]
    fn avx<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> V {
        self.crypt::<OPEN, true>(nonce, aad, aad_len, input, data)
    }

    #[inline]
    #[target_feature(enable = "aes,pclmulqdq,ssse3")]
    fn crypt<const OPEN: bool, const AVX: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> V {
        let base = load(&nonce);
        let mask = encrypt::<K>(&self.rounds, base);
        let h = self.powers[0];
        let mut acc = mul(reverse(load(&aad)), h);
        let lengths = _mm_set_epi64x(aad_len as i64 * 8, data.len() as i64 * 8);
        let (groups, rest, src) = if OPEN {
            let (groups, rest) = data.as_chunks_mut::<96>();
            (groups, rest, None)
        } else {
            let (src, tail) = input.as_chunks::<96>();
            let (groups, rest) = data.split_at_mut(src.len() * 96);
            rest[..tail.len()].copy_from_slice(tail);
            (groups.as_chunks_mut::<96>().0, rest, Some(src))
        };
        let mut next = 2 + groups.len() as u32 * 6;
        // SAFETY: only avx() instantiates the VEX-encoded loop.
        acc = unsafe { bulk::groups::<K, AVX>(self, base, acc, groups, src) };
        // Small messages and the last 64 bytes of a full-sized TLS
        // fragment can run four independent counter chains together.
        let rest = if let Some((head, rest)) = rest.split_first_chunk_mut::<64>() {
            let b = base_nonce(base);
            let mut pads: [V; 4] = core::array::from_fn(|i| {
                _mm_xor_si128(
                    self.rounds[0],
                    _mm_or_si128(
                        b,
                        _mm_set_epi32((next + i as u32).swap_bytes() as i32, 0, 0, 0),
                    ),
                )
            });
            next += 4;
            for k in &self.rounds[1..Self::LAST] {
                for lane in &mut pads {
                    *lane = _mm_aesenc_si128(*lane, *k);
                }
            }
            let mut cipher = [_mm_setzero_si128(); 4];
            for (i, dst) in head.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                let x = load(dst);
                let out = _mm_aesenclast_si128(pads[i], _mm_xor_si128(x, self.rounds[Self::LAST]));
                store(dst, out);
                cipher[i] = if OPEN { x } else { out };
            }
            // Fold the final length block in the same reduction. TLS 1.3
            // commonly has one more byte for the inner content type.
            let [c0, c1, c2, c3] = cipher;
            if rest.is_empty() {
                let tag = bulk::fold(self, acc, [c0, c1, c2, c3, reverse(lengths)]);
                return _mm_xor_si128(mask, reverse(tag));
            }
            if let [byte] = rest {
                let block = _mm_or_si128(b, _mm_set_epi32(next.swap_bytes() as i32, 0, 0, 0));
                let old = *byte;
                *byte ^= _mm_cvtsi128_si32(encrypt::<K>(&self.rounds, block)) as u8;
                let c4 = _mm_cvtsi32_si128(i32::from(if OPEN { old } else { *byte }));
                let tag = bulk::fold(self, acc, [c0, c1, c2, c3, c4, reverse(lengths)]);
                return _mm_xor_si128(mask, reverse(tag));
            }
            acc = bulk::fold(self, acc, cipher);
            rest
        } else {
            rest
        };
        for (counter, chunk) in (next..).zip(rest.chunks_mut(16)) {
            let block = _mm_or_si128(
                base_nonce(base),
                _mm_set_epi32(counter.swap_bytes() as i32, 0, 0, 0),
            );
            let mut buf = [0; 16];
            buf[..chunk.len()].copy_from_slice(chunk);
            let input = load(&buf);
            let output = _mm_xor_si128(input, encrypt::<K>(&self.rounds, block));
            store(&mut buf, output);
            chunk.copy_from_slice(&buf[..chunk.len()]);
            buf[chunk.len()..].fill(0);
            let c = if OPEN { input } else { load(&buf) };
            acc = mul(_mm_xor_si128(acc, reverse(c)), h);
        }
        _mm_xor_si128(mask, reverse(mul(_mm_xor_si128(acc, lengths), h)))
    }
}

#[inline]
fn load(input: &[u8; 16]) -> V {
    // SAFETY: the array spans exactly one unaligned vector.
    unsafe { _mm_loadu_si128(input.as_ptr().cast()) }
}

#[inline]
fn store(output: &mut [u8; 16], value: V) {
    // SAFETY: the array spans exactly one writable vector.
    unsafe { _mm_storeu_si128(output.as_mut_ptr().cast(), value) }
}

#[inline]
fn base_nonce(j0: V) -> V {
    // The last four bytes of J0 are 00 00 00 01.
    unsafe { _mm_xor_si128(j0, _mm_set_epi32(1 << 24, 0, 0, 0)) }
}

#[inline]
#[target_feature(enable = "aes")]
fn encrypt<const K: usize>(keys: &[V; 15], block: V) -> V {
    let mut b = _mm_xor_si128(block, keys[0]);
    for k in &keys[1..Key::<K>::LAST] {
        b = _mm_aesenc_si128(b, *k);
    }
    _mm_aesenclast_si128(b, keys[Key::<K>::LAST])
}

#[inline]
#[target_feature(enable = "ssse3")]
fn reverse(v: V) -> V {
    _mm_shuffle_epi8(
        v,
        _mm_setr_epi8(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0),
    )
}

const POLY: i64 = 0xc200000000000000u64 as i64;

#[inline]
#[target_feature(enable = "pclmulqdq")]
fn reduce(lo: V, mid: V, hi: V) -> V {
    let mut low = _mm_xor_si128(lo, _mm_slli_si128::<8>(mid));
    let high = _mm_xor_si128(hi, _mm_srli_si128::<8>(mid));
    // Cancel the bottom 64 bits twice, dividing by x^128 modulo P.
    let p = _mm_set_epi64x(0, POLY);
    for _ in 0..2 {
        low = _mm_xor_si128(
            _mm_shuffle_epi32::<78>(low),
            _mm_clmulepi64_si128::<0>(low, p),
        );
    }
    _mm_xor_si128(low, high)
}

#[inline]
#[target_feature(enable = "pclmulqdq")]
fn mul(a: V, b: V) -> V {
    reduce(
        _mm_clmulepi64_si128::<0>(a, b),
        _mm_xor_si128(
            _mm_clmulepi64_si128::<1>(a, b),
            _mm_clmulepi64_si128::<16>(a, b),
        ),
        _mm_clmulepi64_si128::<17>(a, b),
    )
}

#[test]
fn pre_avx_matches_default() {
    use super::Cipher;
    fn check<const K: usize>() {
        if !Key::<K>::accelerated() {
            return;
        }
        let key = Key::<K>::new(&[0x76; K]).unwrap();
        let input: [u8; 16385] = core::array::from_fn(|i| (i ^ (i >> 7)) as u8);
        for n in (0..=289).chain([16319, 16320, 16321, 16384, 16385]) {
            let nonce = ((n as u128) << 32 | 1).to_be_bytes();
            let aad = (n as u128).to_le_bytes();
            let mut reference = [0; 16385];
            let mut output = [0; 16385];
            let tag = key.seal(nonce, aad, 5, &input[..n], &mut reference[..n]);
            let mut actual = [0; 16];
            // SAFETY: construction verified AES, PCLMULQDQ and SSSE3.
            unsafe {
                store(
                    &mut actual,
                    key.crypt::<false, false>(nonce, aad, 5, &input[..n], &mut output[..n]),
                );
                assert_eq!(actual, tag);
                assert_eq!(output[..n], reference[..n]);
                store(
                    &mut actual,
                    key.crypt::<true, false>(nonce, aad, 5, &[], &mut output[..n]),
                );
                assert_eq!(actual, tag);
                assert_eq!(output[..n], input[..n]);
            }
        }
    }
    check::<16>();
    check::<32>();
}
