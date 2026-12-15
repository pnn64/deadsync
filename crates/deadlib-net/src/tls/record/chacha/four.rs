//! Four independent SSE2 lanes. Overlap the first eight double rounds
//! with the sixteen Poly1305 blocks belonging to a 256-byte segment.
use super::{Poly, narrow::V};
use core::arch::{asm, x86_64::*};

// SAFETY: SHUFFLE=true requires SSSE3.
#[target_feature(enable = "sse2")]
pub(super) unsafe fn run<const OPEN: bool, const SHUFFLE: bool>(
    state: &[V; 4],
    mac: &mut Poly,
    blocks: &mut [[u8; 256]],
) {
    let mut work = [
        _mm_setr_epi8(2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13),
        _mm_setr_epi8(3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14),
        _mm_setzero_si128(),
        _mm_set1_epi64x(mac.r1 as i64),
    ];
    let mut initial = [_mm_setzero_si128(); 16];
    for (row, &v) in initial.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        row[0] = _mm_shuffle_epi32::<0>(v);
        row[1] = _mm_shuffle_epi32::<85>(v);
        row[2] = _mm_shuffle_epi32::<170>(v);
        row[3] = _mm_shuffle_epi32::<255>(v);
    }
    initial[12] = _mm_setr_epi32(3, 4, 5, 6);
    for i in 0..blocks.len() {
        // On seal the previous ciphertext is ready. Ignore the first
        // dummy MAC and authenticate the last segment after the loop.
        let src = if OPEN { i } else { i.saturating_sub(1) };
        let mut v = initial;
        let mut lo = mac.h as u64;
        let mut hi = (mac.h >> 64) as u64;
        let mut top = mac.high;
        // SAFETY: the loop reads sixteen unaligned
        // 16-byte blocks at auth. work is aligned and only work[2] is
        // a spill slot. All modified registers are outputs.
        unsafe {
            asm!(include_str!("four.s"),
                shuffle=const SHUFFLE as u8,
                h0=inout(reg) lo, h1=inout(reg) hi, h2=inout(reg) top,
                auth=inout(reg) blocks[src].as_ptr()=>_,
                work=in(reg) work.as_mut_ptr(),count=inout(reg) 8u32=>_,
                r0=in(reg) mac.r0, fold=in(reg) mac.folded,
                high=out(reg) _, low=out(reg) _, mid=out(reg) _,
                out("rax") _, out("rdx") _,
                inout("xmm0") v[0],
                inout("xmm1") v[1],
                inout("xmm2") v[2],
                inout("xmm3") v[3],
                inout("xmm4") v[4],
                inout("xmm5") v[5],
                inout("xmm6") v[6],
                inout("xmm7") v[7],
                inout("xmm8") v[8],
                inout("xmm9") v[9],
                inout("xmm10") v[10],
                inout("xmm11") v[11],
                inout("xmm12") v[12],
                inout("xmm13") v[13],
                inout("xmm14") v[14],
                inout("xmm15") v[15],

                options(nostack));
        }
        if OPEN || i > 0 {
            mac.h = lo as u128 | ((hi as u128) << 64);
            mac.high = top;
        }
        for j in 0..16 {
            v[j] = _mm_add_epi32(v[j], initial[j]);
        }
        for j in 0..4 {
            let k = 4 * j;
            let a = _mm_unpacklo_epi32(v[k], v[k + 1]);
            let b = _mm_unpackhi_epi32(v[k], v[k + 1]);
            let c = _mm_unpacklo_epi32(v[k + 2], v[k + 3]);
            let d = _mm_unpackhi_epi32(v[k + 2], v[k + 3]);
            let rows = [
                _mm_unpacklo_epi64(a, c),
                _mm_unpackhi_epi64(a, c),
                _mm_unpacklo_epi64(b, d),
                _mm_unpackhi_epi64(b, d),
            ];
            for (lane, row) in rows.into_iter().enumerate() {
                // SAFETY: 4 blocks of 4 rows, each 16 bytes in bounds.
                unsafe {
                    let p = blocks[i].as_mut_ptr().cast::<V>().add(lane * 4 + j);
                    _mm_storeu_si128(p, _mm_xor_si128(_mm_loadu_si128(p), row));
                }
            }
        }
        initial[12] = _mm_add_epi32(initial[12], _mm_set1_epi32(4));
    }
    if !OPEN {
        mac.update(blocks.last().unwrap());
    }
}
