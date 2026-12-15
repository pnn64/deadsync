//! Process eight consecutive ChaCha blocks, one 32-bit word per AVX2 lane.
//! Each double round overlaps three scalar Poly1305 blocks. The last two
//! authentication blocks use the same arithmetic in Poly::block.
use super::{Poly, State, V};
use core::arch::{asm, x86_64::*};

#[target_feature(enable = "avx2,bmi2")]
fn transpose(v: [V; 8]) -> [V; 8] {
    let mut pairs = v;
    for i in [0, 2, 4, 6] {
        pairs[i] = _mm256_unpacklo_epi32(v[i], v[i + 1]);
        pairs[i + 1] = _mm256_unpackhi_epi32(v[i], v[i + 1]);
    }
    let mut rows = v;
    for i in [0, 4] {
        rows[i] = _mm256_unpacklo_epi64(pairs[i], pairs[i + 2]);
        rows[i + 1] = _mm256_unpackhi_epi64(pairs[i], pairs[i + 2]);
        rows[i + 2] = _mm256_unpacklo_epi64(pairs[i + 1], pairs[i + 3]);
        rows[i + 3] = _mm256_unpackhi_epi64(pairs[i + 1], pairs[i + 3]);
    }
    let mut out = v;
    for i in 0..4 {
        out[i] = _mm256_permute2x128_si256::<0x20>(rows[i], rows[i + 4]);
        out[i + 4] = _mm256_permute2x128_si256::<0x31>(rows[i], rows[i + 4]);
    }
    out
}

#[target_feature(enable = "avx2,bmi2")]
pub(super) fn run<const OPEN: bool>(state: &State, mac: &mut Poly, blocks: &mut [[u8; 512]]) {
    // 16-bit and 8-bit byte-shuffle masks, an aligned spill for word 0,
    // and the upper limb of r. Keeping r1 here frees a register in debug.
    let mut work = [
        _mm256_set1_epi32(0x01000302),
        _mm256_set1_epi32(0x02010003),
        _mm256_setzero_si256(),
        _mm256_set1_epi64x(mac.r1 as i64),
    ];
    let offsets = _mm256_setr_epi32(
        0, 0x04040404, 0x08080808, 0x0c0c0c0c, 0, 0x04040404, 0x08080808, 0x0c0c0c0c,
    );
    work[0] = _mm256_add_epi32(work[0], offsets);
    work[1] = _mm256_add_epi32(work[1], offsets);
    let mut initial = [_mm256_setzero_si256(); 16];
    for (i, row) in [state.a, state.b, state.c, state.d].into_iter().enumerate() {
        initial[4 * i] = _mm256_shuffle_epi32::<0>(row);
        initial[4 * i + 1] = _mm256_shuffle_epi32::<85>(row);
        initial[4 * i + 2] = _mm256_shuffle_epi32::<170>(row);
        initial[4 * i + 3] = _mm256_shuffle_epi32::<255>(row);
    }
    // The short path consumed counter 0 (Poly1305) and counters 1..=3.
    initial[12] = _mm256_setr_epi32(4, 5, 6, 7, 8, 9, 10, 11);
    for i in 0..blocks.len() {
        // Authenticate before overwriting on open. On seal authenticate
        // the previous ciphertext and discard the first dummy result.
        let src = if OPEN { i } else { i.saturating_sub(1) };
        let mut v = initial;
        let mut lo = mac.h as u64;
        let mut hi = (mac.h >> 64) as u64;
        let mut top = mac.high;
        // SAFETY: AVX2 and BMI2 checked by Key::new. Ten iterations each
        // read 48 bytes at auth, entirely inside blocks[src]. work spans
        // four aligned vectors, only work[2] is written. All registers
        // modified by the loop are declared below.
        unsafe {
            asm!(include_str!("eight.s"),
            inout("rdx") lo,
            h1=inout(reg) hi,h2=inout(reg) top,
            auth=inout(reg) blocks[src].as_ptr()=>_,
            work=in(reg) work.as_mut_ptr(),count=inout(reg) 10u32=>_,
            r0=in(reg) mac.r0,fold=in(reg) mac.folded,
            t1=out(reg) _,t2=out(reg) _,t3=out(reg) _,mid=out(reg) _,lo=out(reg) _,
            inout("ymm0") v[0],
            inout("ymm1") v[1],
            inout("ymm2") v[2],
            inout("ymm3") v[3],
            inout("ymm4") v[4],
            inout("ymm5") v[5],
            inout("ymm6") v[6],
            inout("ymm7") v[7],
            inout("ymm8") v[8],
            inout("ymm9") v[9],
            inout("ymm10") v[10],
            inout("ymm11") v[11],
            inout("ymm12") v[12],
            inout("ymm13") v[13],
            inout("ymm14") v[14],
            inout("ymm15") v[15],

            options(nostack));
        }
        if OPEN || i > 0 {
            mac.h = lo as u128 | ((hi as u128) << 64);
            mac.high = top;
            mac.update(&blocks[src][480..]);
        }
        for j in 0..16 {
            v[j] = _mm256_add_epi32(v[j], initial[j]);
        }
        let a = transpose(v[..8].try_into().unwrap());
        let b = transpose(v[8..].try_into().unwrap());
        let dst = blocks[i].as_mut_ptr().cast::<V>();
        for j in 0..8 {
            // SAFETY: 8 pairs of possibly unaligned 32-byte vectors
            // exactly cover this 512-byte block.
            unsafe {
                let p = dst.add(2 * j);
                _mm256_storeu_si256(p, _mm256_xor_si256(_mm256_loadu_si256(p), a[j]));
                _mm256_storeu_si256(
                    p.add(1),
                    _mm256_xor_si256(_mm256_loadu_si256(p.add(1)), b[j]),
                );
            }
        }
        initial[12] = _mm256_add_epi32(initial[12], _mm256_set1_epi32(8));
    }
    if !OPEN {
        mac.update(blocks.last().unwrap());
    }
}
