//! RFC 8439 AEAD specialized for TLS. The nonce takes the first twelve
//! bytes of the record nonce buffer. There is one padded AAD block.
use super::Cipher;
#[cfg(target_arch = "x86_64")]
mod eight;
#[cfg(target_arch = "x86_64")]
mod four;
mod narrow;
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

pub struct Key([u8; 32], Path);

enum Path {
    Wide,
    Shuffle,
    Baseline,
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: self owns the initialized array until drop returns.
        unsafe { core::ptr::write_volatile(&mut self.0, [0; 32]) };
    }
}

impl Cipher for Key {
    const EXPLICIT_NONCE: bool = false;
    const MAX_RECORDS: u64 = u64::MAX;

    fn new(key: &[u8]) -> Option<Self> {
        let path = if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("bmi2") {
            Path::Wide
        } else if is_x86_feature_detected!("ssse3") {
            Path::Shuffle
        } else {
            Path::Baseline
        };
        Some(Self(key.try_into().ok()?, path))
    }

    fn seal(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> [u8; 16] {
        data[..input.len()].copy_from_slice(input);
        self.apply::<false>(nonce, aad, aad_len, data)
    }
    fn open(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
        tag: &[u8; 16],
    ) -> bool {
        // SAFETY: SSE2 is enabled on these targets. Compare all bytes before
        // releasing plaintext, and clear the output on failure.
        let valid = unsafe {
            let actual = self.apply::<true>(nonce, aad, aad_len, data);
            _mm_movemask_epi8(_mm_cmpeq_epi8(
                core::mem::transmute::<[u8; 16], __m128i>(actual),
                _mm_loadu_si128(tag.as_ptr().cast()),
            )) == 0xffff
        };
        if !valid {
            data.fill(0);
        }
        valid
    }
}

use super::poly::Poly;
type V = __m256i;
struct State {
    a: V,
    b: V,
    c: V,
    d: V,
}

#[target_feature(enable = "avx2,bmi2")]
fn quarter(a: &mut V, b: &mut V, c: &mut V, d: &mut V) {
    *a = _mm256_add_epi32(*a, *b);
    *d = _mm256_shuffle_epi8(
        _mm256_xor_si256(*d, *a),
        _mm256_setr_epi8(
            2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13, 2, 3, 0, 1, 6, 7, 4, 5, 10, 11,
            8, 9, 14, 15, 12, 13,
        ),
    );
    *c = _mm256_add_epi32(*c, *d);
    *b = _mm256_xor_si256(*b, *c);
    *b = _mm256_or_si256(_mm256_slli_epi32::<12>(*b), _mm256_srli_epi32::<20>(*b));
    *a = _mm256_add_epi32(*a, *b);
    *d = _mm256_shuffle_epi8(
        _mm256_xor_si256(*d, *a),
        _mm256_setr_epi8(
            3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14, 3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9,
            10, 15, 12, 13, 14,
        ),
    );
    *c = _mm256_add_epi32(*c, *d);
    *b = _mm256_xor_si256(*b, *c);
    *b = _mm256_or_si256(_mm256_slli_epi32::<7>(*b), _mm256_srli_epi32::<25>(*b));
}

impl State {
    #[target_feature(enable = "avx2,bmi2")]
    fn generate<const N: usize>(&self, counter: i32) -> [[u8; 128]; N] {
        let mut a = [self.a; N];
        let mut b = [self.b; N];
        let mut c = [self.c; N];
        let first: [V; N] = core::array::from_fn(|i| {
            let k = counter + 2 * i as i32;
            _mm256_add_epi32(self.d, _mm256_setr_epi32(k, 0, 0, 0, k + 1, 0, 0, 0))
        });
        let mut d = first;
        for _ in 0..10 {
            for i in 0..N {
                quarter(&mut a[i], &mut b[i], &mut c[i], &mut d[i]);
                a[i] = _mm256_shuffle_epi32::<0x93>(a[i]);
                c[i] = _mm256_shuffle_epi32::<0x39>(c[i]);
                d[i] = _mm256_shuffle_epi32::<0x4e>(d[i]);
            }
            for i in 0..N {
                quarter(&mut a[i], &mut b[i], &mut c[i], &mut d[i]);
                a[i] = _mm256_shuffle_epi32::<0x39>(a[i]);
                c[i] = _mm256_shuffle_epi32::<0x93>(c[i]);
                d[i] = _mm256_shuffle_epi32::<0x4e>(d[i]);
            }
        }
        core::array::from_fn(|i| {
            let a = _mm256_add_epi32(a[i], self.a);
            let b = _mm256_add_epi32(b[i], self.b);
            let c = _mm256_add_epi32(c[i], self.c);
            let d = _mm256_add_epi32(d[i], first[i]);
            let rows = [
                _mm256_permute2x128_si256::<0x20>(a, b),
                _mm256_permute2x128_si256::<0x20>(c, d),
                _mm256_permute2x128_si256::<0x31>(a, b),
                _mm256_permute2x128_si256::<0x31>(c, d),
            ];
            // SAFETY: two consecutive 64-byte keystream blocks.
            unsafe { core::mem::transmute::<[V; 4], [u8; 128]>(rows) }
        })
    }
}

impl Key {
    #[inline(always)]
    fn apply<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        // SAFETY: new() checks the required CPU features for each path.
        unsafe {
            match self.1 {
                Path::Wide => self.wide::<OPEN>(nonce, aad, aad_len, data),
                Path::Shuffle => self.shuffle::<OPEN>(nonce, aad, aad_len, data),
                Path::Baseline => self.narrow::<OPEN, false>(nonce, aad, aad_len, data),
            }
        }
    }

    #[target_feature(enable = "avx2,bmi2")]
    fn wide<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        // SAFETY: each load spans one full 16-byte row.
        let state = unsafe {
            let iv = _mm_slli_si128::<4>(_mm_loadu_si128(nonce.as_ptr().cast()));
            State {
                a: _mm256_broadcastsi128_si256(_mm_setr_epi32(
                    0x61707865, 0x3320646e, 0x79622d32, 0x6b206574,
                )),
                b: _mm256_broadcastsi128_si256(_mm_loadu_si128(self.0.as_ptr().cast())),
                c: _mm256_broadcastsi128_si256(_mm_loadu_si128(self.0.as_ptr().add(16).cast())),
                d: _mm256_broadcastsi128_si256(iv),
            }
        };
        // Block zero supplies the one-time authenticator key. Blocks
        // 1..=3 cover small records without a matrix transpose. Every
        // non-final segment is a multiple of the MAC block size.
        let first = state.generate::<2>(0);
        let mut mac = Poly::new(first[0].first_chunk().unwrap());
        mac.block(&aad);
        let start = data.len().min(192);
        if OPEN {
            mac.update(&data[..start]);
        }
        xor(&mut data[..start], &first.as_flattened()[64..]);
        if !OPEN {
            mac.update(&data[..start]);
        }
        #[cfg(target_arch = "x86_64")]
        let (tail, k) = {
            let (blocks, tail) = data[start..].as_chunks_mut::<512>();
            if !blocks.is_empty() {
                eight::run::<OPEN>(&state, &mut mac, blocks);
            }
            let k = 4 + blocks.len() as i32 * 8;
            (tail, k)
        };
        #[cfg(target_arch = "x86")]
        let (tail, k) = {
            let (blocks, tail) = data[start..].as_chunks_mut::<256>();
            for (i, dst) in blocks.iter_mut().enumerate() {
                if OPEN {
                    mac.update(dst);
                }
                xor(dst, state.generate::<2>(4 + i as i32 * 4).as_flattened());
                if !OPEN {
                    mac.update(dst);
                }
            }
            (tail, 4 + blocks.len() as i32 * 4)
        };
        if OPEN {
            mac.update(tail);
        }
        match tail.len() {
            0 => (),
            1..=128 => xor(tail, &state.generate::<1>(k)[0]),
            129..=256 => xor(tail, state.generate::<2>(k).as_flattened()),
            257..=384 => xor(tail, state.generate::<3>(k).as_flattened()),
            _ => {
                let (head, end) = tail.split_at_mut(256);
                xor(head, state.generate::<2>(k).as_flattened());
                xor(end, state.generate::<2>(k + 4).as_flattened());
            }
        }
        if !OPEN {
            mac.update(tail);
        }
        mac.finish(aad_len, data.len())
    }
}

#[inline(always)]
fn xor(data: &mut [u8], stream: &[u8]) {
    for (x, y) in data.iter_mut().zip(stream) {
        *x ^= *y;
    }
}

#[test]
fn narrow_paths_match_default() {
    let bytes = core::array::from_fn(|i| (i * 7) as u8);
    let default = Key::new(&bytes).unwrap();
    let input: [u8; 16385] = core::array::from_fn(|i| (i ^ (i >> 7)) as u8);
    for path in [Path::Baseline, Path::Shuffle] {
        if matches!(path, Path::Shuffle) && !is_x86_feature_detected!("ssse3") {
            continue;
        }
        let key = Key(bytes, path);
        for n in (0..=641).chain([895, 896, 897, 16255, 16256, 16257, 16384, 16385]) {
            let nonce = (n as u128).to_le_bytes();
            let aad = (n as u128).to_le_bytes();
            let mut reference = [0; 16385];
            let mut output = [0; 16385];
            let tag = default.seal(nonce, aad, 5, &input[..n], &mut reference[..n]);
            assert_eq!(key.seal(nonce, aad, 5, &input[..n], &mut output[..n]), tag);
            assert_eq!(output[..n], reference[..n]);
            assert!(key.open(nonce, aad, 5, &mut output[..n], &tag));
            assert_eq!(output[..n], input[..n]);
            let mut bad = tag;
            bad[n % 16] ^= 1;
            assert!(!key.open(nonce, aad, 5, &mut reference[..n], &bad));
            assert!(reference[..n].iter().all(|&x| x == 0));
        }
    }
}
