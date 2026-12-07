//! Baseline AArch64 NEON comparison mask.
use core::arch::aarch64::*;
#[inline(always)]
pub(super) fn mask16<const N: usize>(bytes: &[u8], at: usize, needles: [u8; N]) -> u16 {
    debug_assert!(at <= bytes.len() - 16);
    // SAFETY: NEON is enabled and the caller proves a complete in-bounds load.
    unsafe {
        let v = vld1q_u8(bytes.as_ptr().add(at));
        let mut mask = vdupq_n_u8(0);
        for needle in needles {
            mask = vorrq_u8(mask, vceqq_u8(v, vdupq_n_u8(needle)));
        }
        let lanes = vreinterpretq_u64_u8(mask);
        u16::from(super::compact8(vgetq_lane_u64::<0>(lanes)))
            | (u16::from(super::compact8(vgetq_lane_u64::<1>(lanes))) << 8)
    }
}
