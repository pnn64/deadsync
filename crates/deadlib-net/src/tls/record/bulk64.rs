//! Interleave six independent AES chains with six GHASH products.
//! LLVM separated these into two long runs with spills on Broadwell.
//! Registers 0..5 hold counters, 6..7 initialize even/odd pairs,
//! 8..10 accumulate low/cross/high products,
//! 11..13 are scratch, 14 reverses bytes, 15 carries GHASH between groups.
use super::super::{Key, V, load};
use super::fold;
use core::arch::{asm, x86_64::*};

macro_rules! round {
    ($i:literal) => {
        concat!(
            "vmovdqa xmm11, [{keys} + 16 * ",
            $i,
            "]\n",
            "vaesenc xmm0, xmm0, xmm11\nvaesenc xmm1, xmm1, xmm11\n",
            "vaesenc xmm2, xmm2, xmm11\nvaesenc xmm3, xmm3, xmm11\n",
            "vaesenc xmm4, xmm4, xmm11\nvaesenc xmm5, xmm5, xmm11\n",
        )
    };
}

// Form the cross term with two independent carryless multiplications.
// This avoids per-block lane shuffles and extra power loads in the hot
// loop. Seed all three accumulators directly on the first input.
macro_rules! first_hash {
    () => {
        concat!(
            "vmovdqu xmm12, [{src}]\n",
            "vpshufb xmm12, xmm12, xmm14\n",
            "vpxor xmm12, xmm12, xmm15\n",
            "vmovdqa xmm11, [{powers} + 16 * 5]\n",
            "vpclmulqdq xmm8, xmm12, xmm11, 0\n",
            "vpclmulqdq xmm10, xmm12, xmm11, 17\n",
            "vpclmulqdq xmm9, xmm12, xmm11, 1\n",
            "vpclmulqdq xmm13, xmm12, xmm11, 16\nvpxor xmm9,xmm9,xmm13\n"
        )
    };
}

macro_rules! hash {
    ($i:literal) => {
        concat!(
            "vmovdqu xmm12, [{src} + 16 * ",
            $i,
            "]\n",
            "vpshufb xmm12, xmm12, xmm14\n",
            "vmovdqa xmm11, [{powers} + 16 * (5 - ",
            $i,
            ")]\n",
            "vpclmulqdq xmm13, xmm12, xmm11, 0\nvpxor xmm8, xmm8, xmm13\n",
            "vpclmulqdq xmm13, xmm12, xmm11, 17\nvpxor xmm10, xmm10, xmm13\n",
            "vpclmulqdq xmm13, xmm12, xmm11, 1\nvpxor xmm9, xmm9, xmm13\n",
            "vpclmulqdq xmm13, xmm12, xmm11, 16\nvpxor xmm9, xmm9, xmm13\n"
        )
    };
}

// Each pair begins at an even public GCM counter. Precompute only
// the even values, then toggle the last bit to get the odd partner.
// This read-only table is shared by all connections.
// Include complete 96-byte groups for bounded ciphertexts that still
// have to be authenticated before the plaintext size check.
const MASKS: usize = super::super::super::MAX_PAYLOAD / 96 * 3;
static MASK: [[u8; 16]; MASKS] = {
    let mut t = [[0; 16]; MASKS];
    let mut i = 0;
    while i < MASKS {
        t[i] = (2 * i as u128 + 2).to_be_bytes();
        i += 1;
    }
    t
};
macro_rules! pair {
    ($i:literal,$j:literal) => {
        concat!(
            "vpxor xmm",
            $i,
            ", xmm6, [{mask} + ",
            $i,
            "*8]\n",
            "vpxor xmm",
            $j,
            ", xmm",
            $i,
            ", xmm7\n"
        )
    };
}
macro_rules! finish {
    ($i:literal) => {
        concat!(
            "vpxor xmm12, xmm11, [{input} + 16 * ",
            $i,
            "]\n",
            "vaesenclast xmm",
            $i,
            ", xmm",
            $i,
            ", xmm12\n",
            "vmovdqu [{dst} + 16 * ",
            $i,
            "], xmm",
            $i,
            "\n"
        )
    };
}

// SAFETY: for AVX=true the caller must additionally enable AVX.
#[inline]
#[target_feature(enable = "aes,pclmulqdq,ssse3")]
pub(in super::super) unsafe fn groups<const K: usize, const AVX: bool>(
    key: &Key<K>,
    base: V,
    mut acc: V,
    blocks: &mut [[u8; 96]],
    input: Option<&[[u8; 96]]>,
) -> V {
    if blocks.is_empty() {
        return acc;
    }
    if let Some(input) = input {
        assert_eq!(input.len(), blocks.len());
    }
    let initial = acc;
    let init = _mm_xor_si128(super::super::base_nonce(base), key.rounds[0]);
    assert!(blocks.len() <= MASK.len() / 3);
    // On seal, hash the preceding ciphertext while encrypting the
    // next group. Discard the first iteration's dummy hash and finish
    // the last group below. On open, hash before overwriting each group.
    let delay = usize::from(input.is_some());
    let ptr = blocks.as_mut_ptr();
    let input_ptr = input.map_or(ptr.cast_const(), |src| src.as_ptr());
    for i in 0..blocks.len() {
        // SAFETY: i and i.saturating_sub(delay) index full 96-byte groups.
        // The input is equally long. In-place opening loads each block
        // before storing it, after hashing the entire group. The key
        // arrays are 16-byte aligned, indices 0..=14 and 0..=5 respectively.
        // Each group reads three masks within the checked bound. Mask and reduction
        // operands support unaligned loads.
        // VEX.128 AES and CLMUL use the AVX, AES and PCLMULQDQ features.
        unsafe {
            macro_rules! pipeline {
                ($($line:expr),+ $(,)?) => {
                    asm!($($line,)+
                        dst=in(reg) ptr.add(i), src=in(reg) ptr.add(i.saturating_sub(delay)),
                        input=in(reg) input_ptr.add(i),
                        last=const Key::<K>::LAST, keys=in(reg) key.rounds.as_ptr(), powers=in(reg) key.powers.as_ptr(),
                        poly=in(reg) &[super::super::POLY,0i64],
                        in("xmm14") _mm_setr_epi8(15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0),
                        inout("xmm15") acc,
                        out("xmm13") _, out("xmm12") _,mask=in(reg) MASK.as_ptr().add(3*i),
                        out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                        out("xmm4") _, out("xmm5") _, in("xmm6") init, in("xmm7") _mm_set_epi32(1<<24,0,0,0),
                        out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                        options(nostack,preserves_flags),
                    )
                };
            }
            if AVX {
                pipeline!(
                    pair!(0, 1),
                    pair!(2, 3),
                    pair!(4, 5),
                    round!(1),
                    first_hash!(),
                    round!(2),
                    hash!(1),
                    round!(3),
                    hash!(2),
                    round!(4),
                    hash!(3),
                    round!(5),
                    hash!(4),
                    round!(6),
                    hash!(5),
                    round!(7),
                    "vpslldq xmm12,xmm9,8",
                    "vpsrldq xmm13,xmm9,8",
                    "vpxor xmm8,xmm8,xmm12",
                    "vpxor xmm10,xmm10,xmm13",
                    round!(8),
                    "vpclmulqdq xmm12,xmm8,[{poly}],0",
                    "vpshufd xmm8,xmm8,78",
                    round!(9),
                    "vpxor xmm8,xmm8,xmm12",
                    "vpclmulqdq xmm12,xmm8,[{poly}],0",
                    "vpshufd xmm8,xmm8,78",
                    ".if {last} == 14",
                    round!(10),
                    round!(11),
                    ".endif",
                    "vpxor xmm8,xmm8,xmm12",
                    "vpxor xmm15,xmm8,xmm10",
                    ".if {last} == 14",
                    round!(12),
                    round!(13),
                    ".endif",
                    "vmovdqa xmm11, [{keys} + 16 * {last}]",
                    finish!(0),
                    finish!(1),
                    finish!(2),
                    finish!(3),
                    finish!(4),
                    finish!(5),
                );
            } else {
                pipeline!(include_str!("legacy.s"));
            }
        }
        if i < delay {
            acc = initial;
        }
    }
    if input.is_some() {
        let last = blocks.last().unwrap().as_chunks::<16>().0;
        acc = fold(
            key,
            acc,
            core::array::from_fn::<_, 6, _>(|i| load(&last[i])),
        );
    }
    acc
}
