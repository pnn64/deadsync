//! One ChaCha block per four SSE2 registers. Process independent rows
//! from up to three blocks together to overlap the dependency chains.
use super::{Key, Poly, xor};
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

pub(super) type V = __m128i;

#[inline(always)]
unsafe fn quarter<const SHUFFLE: bool>(a: &mut V, b: &mut V, c: &mut V, d: &mut V) {
    // SAFETY: SSE2 is baseline. Only shuffle() enables the SSSE3 branch.
    unsafe {
        *a = _mm_add_epi32(*a, *b);
        *d = _mm_xor_si128(*d, *a);
        *d = if SHUFFLE {
            _mm_shuffle_epi8(
                *d,
                _mm_setr_epi8(2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13),
            )
        } else {
            _mm_shufflehi_epi16::<0xb1>(_mm_shufflelo_epi16::<0xb1>(*d))
        };
        *c = _mm_add_epi32(*c, *d);
        *b = _mm_xor_si128(*b, *c);
        *b = _mm_or_si128(_mm_slli_epi32::<12>(*b), _mm_srli_epi32::<20>(*b));
        *a = _mm_add_epi32(*a, *b);
        *d = _mm_xor_si128(*d, *a);
        *d = if SHUFFLE {
            _mm_shuffle_epi8(
                *d,
                _mm_setr_epi8(3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14),
            )
        } else {
            _mm_or_si128(_mm_slli_epi32::<8>(*d), _mm_srli_epi32::<24>(*d))
        };
        *c = _mm_add_epi32(*c, *d);
        *b = _mm_xor_si128(*b, *c);
        *b = _mm_or_si128(_mm_slli_epi32::<7>(*b), _mm_srli_epi32::<25>(*b));
    }
}

#[inline(always)]
unsafe fn generate<const SHUFFLE: bool, const N: usize>(
    state: &[V; 4],
    counter: i32,
) -> [[u8; 64]; N] {
    // SAFETY: same feature requirements as quarter. Four vector rows
    // are exactly one 64-byte block in little-endian word order.
    unsafe {
        let mut a = [state[0]; N];
        let mut b = [state[1]; N];
        let mut c = [state[2]; N];
        let first: [V; N] = core::array::from_fn(|i| {
            _mm_add_epi32(state[3], _mm_cvtsi32_si128(counter + i as i32))
        });
        let mut d = first;
        for _ in 0..10 {
            for i in 0..N {
                quarter::<SHUFFLE>(&mut a[i], &mut b[i], &mut c[i], &mut d[i]);
                a[i] = _mm_shuffle_epi32::<0x93>(a[i]);
                c[i] = _mm_shuffle_epi32::<0x39>(c[i]);
                d[i] = _mm_shuffle_epi32::<0x4e>(d[i]);
            }
            for i in 0..N {
                quarter::<SHUFFLE>(&mut a[i], &mut b[i], &mut c[i], &mut d[i]);
                a[i] = _mm_shuffle_epi32::<0x39>(a[i]);
                c[i] = _mm_shuffle_epi32::<0x93>(c[i]);
                d[i] = _mm_shuffle_epi32::<0x4e>(d[i]);
            }
        }
        core::array::from_fn(|i| {
            core::mem::transmute::<[V; 4], [u8; 64]>([
                _mm_add_epi32(a[i], state[0]),
                _mm_add_epi32(b[i], state[1]),
                _mm_add_epi32(c[i], state[2]),
                _mm_add_epi32(d[i], first[i]),
            ])
        })
    }
}

impl Key {
    #[target_feature(enable = "ssse3")]
    pub(super) fn shuffle<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        // SAFETY: SSSE3 enabled here.
        unsafe { self.narrow::<OPEN, true>(nonce, aad, aad_len, data) }
    }

    #[inline(always)]
    pub(super) unsafe fn narrow<const OPEN: bool, const SHUFFLE: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        // SAFETY: the two key halves and nonce are full 16-byte rows.
        // SHUFFLE requires SSSE3, checked when constructing the key.
        unsafe {
            let state = [
                _mm_setr_epi32(0x61707865, 0x3320646e, 0x79622d32, 0x6b206574),
                _mm_loadu_si128(self.0.as_ptr().cast()),
                _mm_loadu_si128(self.0.as_ptr().add(16).cast()),
                _mm_slli_si128::<4>(_mm_loadu_si128(nonce.as_ptr().cast())),
            ];
            let first = if data.len() <= 64 {
                let [a, b] = generate::<SHUFFLE, 2>(&state, 0);
                [a, b, [0; 64]]
            } else {
                generate::<SHUFFLE, 3>(&state, 0)
            };
            let mut mac = Poly::new(&first[0]);
            mac.block(&aad);
            let size = data.len();
            let (head, rest) = data.split_at_mut(size.min(128));
            if OPEN {
                mac.update(head);
            }
            xor(head, first[1..].as_flattened());
            if !OPEN {
                mac.update(head);
            }
            let mut k = 3;
            #[cfg(target_arch = "x86_64")]
            let rest = {
                let (blocks, rest) = rest.as_chunks_mut::<256>();
                if !blocks.is_empty() {
                    super::four::run::<OPEN, SHUFFLE>(&state, &mut mac, blocks);
                    k += 4 * blocks.len() as i32;
                }
                rest
            };
            for chunk in rest.chunks_mut(192) {
                if OPEN {
                    mac.update(chunk);
                }
                xor(chunk, generate::<SHUFFLE, 3>(&state, k).as_flattened());
                if !OPEN {
                    mac.update(chunk);
                }
                k += 3;
            }
            mac.finish(aad_len, size)
        }
    }
}
