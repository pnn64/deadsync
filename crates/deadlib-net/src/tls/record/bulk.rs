use super::{Key, V, reduce, reverse};
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

#[cfg(target_arch = "x86_64")]
#[path = "bulk64.rs"]
mod x64;
#[cfg(target_arch = "x86_64")]
pub(super) use x64::groups;

#[cfg(target_arch = "x86")]
#[path = "bulk32.rs"]
mod x32;
#[cfg(target_arch = "x86")]
pub(super) use x32::groups;

#[inline]
#[target_feature(enable = "pclmulqdq,ssse3")]
pub(super) fn fold<const K: usize, const N: usize>(key: &Key<K>, acc: V, cipher: [V; N]) -> V {
    let mut lo = _mm_setzero_si128();
    let mut mid = lo;
    let mut hi = lo;
    for (i, c) in cipher.into_iter().enumerate() {
        let mut v = reverse(c);
        if i == 0 {
            v = _mm_xor_si128(v, acc);
        }
        let p = key.powers[N - 1 - i];
        lo = _mm_xor_si128(lo, _mm_clmulepi64_si128::<0>(v, p));
        hi = _mm_xor_si128(hi, _mm_clmulepi64_si128::<17>(v, p));
        let x = _mm_xor_si128(
            _mm_clmulepi64_si128::<1>(v, p),
            _mm_clmulepi64_si128::<16>(v, p),
        );
        mid = _mm_xor_si128(mid, x);
    }
    reduce(lo, mid, hi)
}
