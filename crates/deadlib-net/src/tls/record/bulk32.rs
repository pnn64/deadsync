//! Six AES-NI counters fit alongside one round key on 32-bit x86.
//! Authenticate ciphertext before overwriting it on open.
use super::super::{Key, V, base_nonce, load, store};
use core::arch::x86::*;

#[inline]
#[target_feature(enable = "aes,pclmulqdq,ssse3")]
pub(in super::super) unsafe fn groups<const K: usize, const AVX: bool>(
    key: &Key<K>,
    base: V,
    mut acc: V,
    blocks: &mut [[u8; 96]],
    input: Option<&[[u8; 96]]>,
) -> V {
    let init = _mm_xor_si128(base_nonce(base), key.rounds[0]);
    for (i, dst) in blocks.iter_mut().enumerate() {
        let mut pads: [V; 6] = core::array::from_fn(|j| {
            let ctr = (2 + i * 6 + j) as u32;
            _mm_xor_si128(init, _mm_set_epi32(ctr.swap_bytes() as i32, 0, 0, 0))
        });
        for k in &key.rounds[1..Key::<K>::LAST] {
            for pad in &mut pads {
                *pad = _mm_aesenc_si128(*pad, *k);
            }
        }
        let src = input.map_or(&*dst, |v| &v[i]).as_chunks::<16>().0;
        let mut ct = core::array::from_fn::<_, 6, _>(|j| load(&src[j]));
        for (j, out) in dst.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            let value =
                _mm_aesenclast_si128(pads[j], _mm_xor_si128(ct[j], key.rounds[Key::<K>::LAST]));
            store(out, value);
            if input.is_some() {
                ct[j] = value;
            }
        }
        acc = super::fold(key, acc, ct);
    }
    acc
}
