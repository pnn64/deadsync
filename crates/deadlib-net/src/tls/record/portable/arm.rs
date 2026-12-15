//! ARMv8 AES and carryless multiplication. The caller verifies the
//! AES and PMULL feature pair before entering these routines.
use core::arch::aarch64::*;

#[target_feature(enable = "aes")]
#[inline]
fn product(a: u128, b: u128) -> (u128, u128, u128) {
    let (a0, a1) = (a as u64, (a >> 64) as u64);
    let (b0, b1) = (b as u64, (b >> 64) as u64);
    (
        vmull_p64(a0, b0),
        vmull_p64(a0 ^ a1, b0 ^ b1),
        vmull_p64(a1, b1),
    )
}

#[target_feature(enable = "aes")]
#[inline]
fn reduce((lo, cross, hi): (u128, u128, u128)) -> u128 {
    let mid = cross ^ lo ^ hi;
    let mut low = lo ^ (mid << 64);
    for _ in 0..2 {
        low = low.rotate_left(64) ^ vmull_p64(low as u64, 0xc200000000000000);
    }
    low ^ hi ^ (mid >> 64)
}

#[target_feature(enable = "aes")]
pub(super) fn powers(h: u128) -> [u128; 4] {
    let h2 = reduce(product(h, h));
    [h, h2, reduce(product(h, h2)), reduce(product(h2, h2))]
}

// AESE applies AddRoundKey before substitution and row shifting.
// AESMC is omitted in the final round. The last key is XORed separately.
#[target_feature(enable = "aes")]
#[inline]
fn encrypt<const K: usize, const N: usize>(
    rounds: &[u128; 15],
    base: u128,
    first: u128,
) -> [u128; N] {
    const fn vector(x: u128) -> uint8x16_t {
        // SAFETY: the two representations have the same size, with
        // little-endian lanes checked before dispatch.
        unsafe { core::mem::transmute::<u128, uint8x16_t>(x) }
    }
    let last = if K == 16 { 10 } else { 14 };
    let mut v: [uint8x16_t; N] =
        core::array::from_fn(|i| vector((base | (first + i as u128)).swap_bytes()));
    for &k in &rounds[..last - 1] {
        for lane in &mut v {
            *lane = vaesmcq_u8(vaeseq_u8(*lane, vector(k)));
        }
    }
    v.map(|x| {
        let out = veorq_u8(vaeseq_u8(x, vector(rounds[last - 1])), vector(rounds[last]));
        // SAFETY: the result is one full little-endian block.
        unsafe { core::mem::transmute::<uint8x16_t, u128>(out) }
    })
}

#[target_feature(enable = "aes")]
pub(super) fn hash_key<const K: usize>(rounds: &[u128; 15]) -> u128 {
    encrypt::<K, 1>(rounds, 0, 0)[0].swap_bytes()
}

#[target_feature(enable = "aes")]
pub(super) fn apply<const K: usize, const OPEN: bool>(
    rounds: &[u128; 15],
    h: [u128; 4],
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    data: &mut [u8],
) -> [u8; 16] {
    let base = u128::from_be_bytes(nonce) & !0xffff_ffff;
    let mask = encrypt::<K, 1>(rounds, base, 1)[0].swap_bytes();
    let mut acc = reduce(product(h[0], u128::from_be_bytes(aad)));
    let lengths = ((aad_len as u128) << 67) | ((data.len() as u128) << 3);
    let mut counter = 2;
    let (groups, tail) = data.as_chunks_mut::<64>();
    for group in groups {
        let pads = encrypt::<K, 4>(rounds, base, counter);
        counter += 4;
        // Fold four ciphertext blocks before the common reduction.
        let mut sum = (0, 0, 0);
        for (i, dst) in group.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            let c = super::aes::xor_block::<OPEN>(dst, pads[i]);
            let (lo, middle, hi) = product(h[3 - i], if i == 0 { c ^ acc } else { c });
            sum.0 ^= lo;
            sum.1 ^= middle;
            sum.2 ^= hi;
        }
        acc = reduce(sum);
    }
    if !tail.is_empty() {
        let pads = encrypt::<K, 4>(rounds, base, counter);
        for (block, pad) in tail.chunks_mut(16).zip(pads) {
            acc = reduce(product(
                h[0],
                acc ^ super::aes::xor_block::<OPEN>(block, pad),
            ));
        }
    }
    (mask ^ reduce(product(h[0], acc ^ lengths))).to_be_bytes()
}
