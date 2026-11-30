#[cfg(target_arch = "aarch64")]
use crate::silk::define::MAX_LPC_ORDER;
use crate::silk::macros::*;

pub fn silk_sum_sqr_shift(energy: &mut i32, shift: &mut i32, x: &[i16], len: usize) {
    let mut i: usize;
    let mut shft: i32;
    let mut nrg_tmp: u32;
    let mut nrg: i32;

    shft = 31 - silk_clz32(len as i32);

    nrg = len as i32;
    i = 0;
    while i < len - 1 {
        nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
        nrg_tmp = nrg_tmp.wrapping_add(silk_smulbb(x[i + 1] as i32, x[i + 1] as i32) as u32);
        nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
        i += 2;
    }
    if i < len {
        nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
        nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
    }

    shft = (shft + 3 - silk_clz32(nrg)).max(0);

    #[cfg(target_arch = "aarch64")]
    {
        nrg = unsafe { silk_sum_sqr_shift_neon(x, len, shft) };
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        nrg = unsafe { silk_sum_sqr_shift_avx2(x, len, shft) };
    } else {
        nrg = 0;
        i = 0;
        while i < len - 1 {
            nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
            nrg_tmp = nrg_tmp.wrapping_add(silk_smulbb(x[i + 1] as i32, x[i + 1] as i32) as u32);
            nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
            i += 2;
        }
        if i < len {
            nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
            nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        nrg = 0;
        i = 0;
        while i < len - 1 {
            nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
            nrg_tmp = nrg_tmp.wrapping_add(silk_smulbb(x[i + 1] as i32, x[i + 1] as i32) as u32);
            nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
            i += 2;
        }
        if i < len {
            nrg_tmp = silk_smulbb(x[i] as i32, x[i] as i32) as u32;
            nrg = nrg.wrapping_add((nrg_tmp >> shft) as i32);
        }
    }

    *shift = shft;
    *energy = nrg;
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn silk_sum_sqr_shift_neon(x: &[i16], len: usize, shft: i32) -> i32 {
    use std::arch::aarch64::*;

    // The loads below walk `len` samples; trimming to `len` here is what puts
    // them in bounds.
    let x = &x[..len];

    // The reference shifts each *pair* sum, not each square, so the truncation
    // lands once per pair. Shifting the squares individually — as this kernel
    // used to — truncates once per sample and drifts low by roughly half an
    // LSB per extra sample. SILK is fixed point: that difference reaches the
    // bitstream.
    let mut acc = vdupq_n_s64(0i64);
    let shift_vec = vdupq_n_s64(-shft as i64);
    let mut i = 0;

    while i + 8 <= len {
        let v = vld1q_s16(x.as_ptr().add(i));

        let lo = vget_low_s16(v);
        let hi = vget_high_s16(v);
        let sq_lo = vmull_s16(lo, lo);
        let sq_hi = vmull_s16(hi, hi);

        // Pairwise-widen first: each lane holds x[2k]^2 + x[2k+1]^2, which is
        // what the reference shifts. Two squares of i16 fit an i64 exactly.
        acc = vaddq_s64(acc, vshlq_s64(vpaddlq_s32(sq_lo), shift_vec));
        acc = vaddq_s64(acc, vshlq_s64(vpaddlq_s32(sq_hi), shift_vec));
        i += 8;
    }

    let mut nrg = vaddvq_s64(acc) as i32;

    while i + 1 < len {
        let a = x[i] as i32;
        let b = x[i + 1] as i32;
        let sq = ((a * a) as u32).wrapping_add((b * b) as u32);
        nrg = nrg.wrapping_add((sq >> shft) as i32);
        i += 2;
    }
    if i < len {
        let v = x[i] as i32;
        let sq = (v * v) as u32;
        nrg = nrg.wrapping_add((sq >> shft) as i32);
    }
    nrg
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn silk_inner_prod_aligned_neon(ptr1: &[i16], ptr2: &[i16], len: usize) -> i32 {
    use std::arch::aarch64::*;

    // The loads below walk `len` elements of each input; trimming to `len`
    // here is what puts them in bounds.
    let ptr1 = &ptr1[..len];
    let ptr2 = &ptr2[..len];

    let mut acc0 = vdupq_n_s32(0i32);
    let mut acc1 = vdupq_n_s32(0i32);
    let mut acc2 = vdupq_n_s32(0i32);
    let mut acc3 = vdupq_n_s32(0i32);

    let mut i = 0;

    while i + 32 <= len {
        let a0 = vld1q_s16(ptr1.as_ptr().add(i));
        let b0 = vld1q_s16(ptr2.as_ptr().add(i));
        let a1 = vld1q_s16(ptr1.as_ptr().add(i + 8));
        let b1 = vld1q_s16(ptr2.as_ptr().add(i + 8));
        let a2 = vld1q_s16(ptr1.as_ptr().add(i + 16));
        let b2 = vld1q_s16(ptr2.as_ptr().add(i + 16));
        let a3 = vld1q_s16(ptr1.as_ptr().add(i + 24));
        let b3 = vld1q_s16(ptr2.as_ptr().add(i + 24));

        acc0 = vmlal_s16(acc0, vget_low_s16(a0), vget_low_s16(b0));
        acc0 = vmlal_high_s16(acc0, a0, b0);
        acc1 = vmlal_s16(acc1, vget_low_s16(a1), vget_low_s16(b1));
        acc1 = vmlal_high_s16(acc1, a1, b1);
        acc2 = vmlal_s16(acc2, vget_low_s16(a2), vget_low_s16(b2));
        acc2 = vmlal_high_s16(acc2, a2, b2);
        acc3 = vmlal_s16(acc3, vget_low_s16(a3), vget_low_s16(b3));
        acc3 = vmlal_high_s16(acc3, a3, b3);

        i += 32;
    }

    while i + 8 <= len {
        let a0 = vld1q_s16(ptr1.as_ptr().add(i));
        let b0 = vld1q_s16(ptr2.as_ptr().add(i));
        acc0 = vmlal_s16(acc0, vget_low_s16(a0), vget_low_s16(b0));
        acc0 = vmlal_high_s16(acc0, a0, b0);
        i += 8;
    }

    let sum01 = vpaddq_s32(acc0, acc1);
    let sum23 = vpaddq_s32(acc2, acc3);
    let sum = vpaddq_s32(sum01, sum23);
    let wide = vpaddlq_s32(sum);
    let mut result = vaddvq_s64(wide);

    while i < len {
        result += (ptr1[i] as i64) * (ptr2[i] as i64);
        i += 1;
    }

    result as i32
}

pub fn silk_bwexpander(ar: &mut [i16], d: usize, mut chirp_q16: i32) {
    let chirp_minus_one_q16 = chirp_q16 - 65536;

    for ar_val in ar[..d - 1].iter_mut() {
        *ar_val = silk_rshift_round((*ar_val as i32).wrapping_mul(chirp_q16), 16) as i16;
        chirp_q16 += silk_rshift_round(chirp_q16.wrapping_mul(chirp_minus_one_q16), 16);
    }
    ar[d - 1] = silk_rshift_round((ar[d - 1] as i32).wrapping_mul(chirp_q16), 16) as i16;
}

pub fn silk_lpc_analysis_filter(
    out: &mut [i16],
    input: &[i16],
    b: &[i16],
    len: usize,
    d: usize,
    _arch: i32,
) {
    assert!(d >= 6);
    assert!((d & 1) == 0);
    assert!(d <= len);

    #[cfg(target_arch = "x86_64")]
    if d <= 16 && is_x86_feature_detected!("avx2") {
        unsafe {
            silk_lpc_analysis_filter_avx2(out, input, b, len, d);
        }
        return;
    }

    #[cfg(target_arch = "aarch64")]
    {
        // NEON-backed inner-product path helps most for larger orders (e.g. d=16)
        // and can regress small orders due to setup overhead.
        if d >= 16 {
            silk_lpc_analysis_filter_aarch64(out, input, b, len, d);
        } else {
            silk_lpc_analysis_filter_scalar(out, input, b, len, d);
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    {
        silk_lpc_analysis_filter_scalar(out, input, b, len, d);
    }
}

#[inline(always)]
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn silk_lpc_analysis_filter_scalar(
    out: &mut [i16],
    input: &[i16],
    b: &[i16],
    len: usize,
    d: usize,
) {
    for out_val in out[..d].iter_mut() {
        *out_val = 0;
    }

    // The filter reads `input[ix - d ..= ix]` and writes `out[ix]`. Trimming
    // both to `len` and the taps to `d` up front states every bound once, so
    // the loop below indexes slices whose lengths the compiler already knows.
    let input = &input[..len];
    let out = &mut out[..len];
    let b = &b[..d];

    for ix in d..len {
        // `hist[d - 1 - j]` is `input[ix - j - 1]`, so pairing the taps with
        // the history in reverse walks the same products as the reference.
        let hist = &input[ix - d..ix];
        let mut out32_q12 = 0i32;
        for (&bj, &xj) in b.iter().zip(hist.iter().rev()) {
            out32_q12 = out32_q12.wrapping_add(silk_smulbb(xj as i32, bj as i32));
        }

        out32_q12 = ((input[ix] as i32) << 12).wrapping_sub(out32_q12);

        let out32 = silk_rshift_round(out32_q12, 12);

        out[ix] = silk_sat16(out32) as i16;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn silk_lpc_analysis_filter_aarch64(
    out: &mut [i16],
    input: &[i16],
    b: &[i16],
    len: usize,
    d: usize,
) {
    for out_val in out[..d].iter_mut() {
        *out_val = 0;
    }

    let mut b_rev = [0i16; MAX_LPC_ORDER];
    for k in 0..d {
        b_rev[d - 1 - k] = b[k];
    }

    for ix in d..len {
        // Both slices hold the requested d samples, and this function runs
        // only on AArch64.
        let s = unsafe { silk_inner_prod_aligned_neon(&input[ix - d..ix], &b_rev[..d], d) };
        let out32_q12 = ((input[ix] as i32) << 12).wrapping_sub(s);
        out[ix] = silk_sat16(silk_rshift_round(out32_q12, 12)) as i16;
    }
}

#[cfg(target_arch = "x86_64")]
use crate::x86_intrinsics::*;

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn silk_sum_sqr_shift_avx2(x: &[i16], len: usize, shft: i32) -> i32 {
    // The loads below walk `len` samples; trimming to `len` here is what puts
    // them in bounds.
    let x = &x[..len];

    let mut acc = _mm256_setzero_si256();
    let mut i = 0;

    while i + 16 <= len {
        let v = _mm256_loadu_si256(x.as_ptr().add(i) as *const __m256i);

        let sq = _mm256_madd_epi16(v, v);

        let vshift = _mm256_set1_epi32(shft);
        let shifted = if shft > 0 {
            _mm256_srlv_epi32(sq, vshift)
        } else {
            sq
        };
        acc = _mm256_add_epi32(acc, shifted);
        i += 16;
    }

    let hi = _mm256_extracti128_si256(acc, 1);
    let lo = _mm256_castsi256_si128(acc);
    let sum4 = _mm_add_epi32(lo, hi);
    let sum2 = _mm_add_epi32(sum4, _mm_srli_si128(sum4, 8));
    let sum1 = _mm_add_epi32(sum2, _mm_srli_si128(sum2, 4));
    let mut nrg = _mm_cvtsi128_si32(sum1);

    // `_mm256_madd_epi16` above already sums each pair before the shift, which
    // is what the reference does; the tail has to keep that pairing. Walking it
    // one sample at a time — as this kernel used to — truncates once per sample
    // instead of once per pair and drifts low by roughly half an LSB per extra
    // sample. SILK is fixed point: that difference reaches the bitstream. The
    // vector loop consumes 16 at a time, so `i` is even here and these pairs
    // line up with the reference's.
    while i + 1 < len {
        let a = x[i] as i32;
        let b = x[i + 1] as i32;
        let sq = ((a * a) as u32).wrapping_add((b * b) as u32);
        nrg = nrg.wrapping_add((sq >> shft) as i32);
        i += 2;
    }
    if i < len {
        let v = x[i] as i32;
        let sq = (v * v) as u32;
        nrg = nrg.wrapping_add((sq >> shft) as i32);
    }

    nrg
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn silk_lpc_analysis_filter_avx2(
    out: &mut [i16],
    input: &[i16],
    b: &[i16],
    len: usize,
    d: usize,
) {
    // The filter reads `input[ix - d ..= ix]` and writes `out[ix]` for
    // `ix < len`, against `d` taps; trimming all three here is what puts the
    // loads below in bounds.
    let input = &input[..len];
    let out = &mut out[..len];
    let b = &b[..d];

    debug_assert!(d >= 6 && (d & 1) == 0 && d <= 16);

    let mut b_rev_pad = [0i16; 16];
    for k in 0..d {
        b_rev_pad[15 - k] = b[k];
    }

    for v in out[..d].iter_mut() {
        *v = 0;
    }

    let avx_start = 16usize.max(d);
    for ix in d..avx_start.min(len) {
        let mut s: i32 = 0;
        for k in 0..d {
            s = s.wrapping_add((input[ix - 1 - k] as i32).wrapping_mul(b[k] as i32));
        }
        let out32_q12 = ((input[ix] as i32) << 12).wrapping_sub(s);
        out[ix] = silk_sat16(silk_rshift_round(out32_q12, 12)) as i16;
    }

    if avx_start >= len {
        return;
    }

    let b_lo = _mm256_cvtepi16_epi32(_mm_loadu_si128(b_rev_pad.as_ptr() as *const __m128i));
    let b_hi = _mm256_cvtepi16_epi32(_mm_loadu_si128(b_rev_pad.as_ptr().add(8) as *const __m128i));

    for ix in avx_start..len {
        let base = input.as_ptr().add(ix - 16);
        let inp_lo = _mm256_cvtepi16_epi32(_mm_loadu_si128(base as *const __m128i));
        let inp_hi = _mm256_cvtepi16_epi32(_mm_loadu_si128(base.add(8) as *const __m128i));

        let prod_lo = _mm256_mullo_epi32(inp_lo, b_lo);
        let prod_hi = _mm256_mullo_epi32(inp_hi, b_hi);

        let sum256 = _mm256_add_epi32(prod_lo, prod_hi);
        let hi128 = _mm256_extracti128_si256(sum256, 1);
        let lo128 = _mm256_castsi256_si128(sum256);
        let sum128 = _mm_add_epi32(lo128, hi128);
        let sum64 = _mm_add_epi32(sum128, _mm_srli_si128(sum128, 8));
        let sum32 = _mm_add_epi32(sum64, _mm_srli_si128(sum64, 4));
        let s = _mm_cvtsi128_si32(sum32);

        let out32_q12 = ((input[ix] as i32) << 12).wrapping_sub(s);
        out[ix] = silk_sat16(silk_rshift_round(out32_q12, 12)) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lpc_analysis_filter_ref(out: &mut [i16], input: &[i16], b: &[i16], len: usize, d: usize) {
        out[..d].fill(0);
        for ix in d..len {
            let mut s = 0i32;
            for k in 0..d {
                s = s.wrapping_add((input[ix - 1 - k] as i32).wrapping_mul(b[k] as i32));
            }
            let out32_q12 = ((input[ix] as i32) << 12).wrapping_sub(s);
            out[ix] = silk_sat16(silk_rshift_round(out32_q12, 12)) as i16;
        }
    }

    fn make_signal(len: usize, seed: u32) -> Vec<i16> {
        let mut s = seed;
        let mut out = vec![0i16; len];
        for v in &mut out {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (s >> 16) as i16;
        }
        out
    }

    #[test]
    fn test_silk_lpc_analysis_filter_matches_reference() {
        for d in (6usize..=16).step_by(2) {
            for &len in &[d + 8, d + 31, 160, 320] {
                let input = make_signal(len, (d as u32) * 17 + len as u32);
                let b = make_signal(d, 0x1234_5678 ^ d as u32);

                let mut out_opt = vec![0i16; len];
                let mut out_ref = vec![0i16; len];

                silk_lpc_analysis_filter(&mut out_opt, &input, &b, len, d, 0);
                lpc_analysis_filter_ref(&mut out_ref, &input, &b, len, d);

                assert_eq!(out_opt, out_ref, "mismatch for d={d}, len={len}");
            }
        }
    }
}

/// The SILK kernels are fixed-point, so unlike the CELT ones they must agree
/// with their scalar definitions *exactly* — a single-LSB difference changes
/// the bitstream. The AVX2 twins already have tests; these cover the NEON ones
/// and the dispatchers on every target.
#[cfg(test)]
mod simd_tests {
    use super::*;

    fn i16_noise(n: usize, seed: u32) -> Vec<i16> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((s >> 12) as i32 % 65536 - 32768) as i16
            })
            .collect()
    }

    #[test]
    fn simd_sum_sqr_shift_matches_the_scalar_definition() {
        for &len in &[1usize, 3, 4, 8, 15, 16, 31, 64, 480] {
            for &amp in &[1i32, 100, 10_000, 32_767] {
                let x: Vec<i16> = i16_noise(len, 0xC1 ^ len as u32)
                    .iter()
                    .map(|v| ((*v as i32 * amp) / 32_768) as i16)
                    .collect();

                let (mut energy, mut shift) = (0i32, 0i32);
                silk_sum_sqr_shift(&mut energy, &mut shift, &x, len);

                // libopus `silk_sum_sqr_shift` shifts each *pair* sum rather
                // than the total, so the truncation accumulates per pair. The
                // scalar branch of the function above is the definition; a
                // vectorised path that accumulates in wider precision and
                // shifts once at the end would be more accurate but would not
                // be the same number, and the bitstream depends on it.
                let mut want = 0i32;
                let mut i = 0usize;
                while i + 1 < len {
                    let t = (x[i] as i32 * x[i] as i32) as u32;
                    let t = t.wrapping_add((x[i + 1] as i32 * x[i + 1] as i32) as u32);
                    want = want.wrapping_add((t >> shift) as i32);
                    i += 2;
                }
                if i < len {
                    let t = (x[i] as i32 * x[i] as i32) as u32;
                    want = want.wrapping_add((t >> shift) as i32);
                }
                assert_eq!(
                    energy, want,
                    "silk_sum_sqr_shift len={len} amp={amp} shift={shift}"
                );
            }
        }
    }

    #[test]
    fn simd_lpc_analysis_filter_matches_the_scalar_definition() {
        for &order in &[8usize, 10, 12, 16] {
            for &len in &[order + 1, 32, 97, 480] {
                let x = i16_noise(len, 0x1A ^ len as u32);
                let b: Vec<i16> = i16_noise(order, 0x2A ^ order as u32)
                    .iter()
                    .map(|v| (*v as i32 / 8) as i16)
                    .collect();

                let mut got = vec![0i16; len];
                silk_lpc_analysis_filter(&mut got, &x, &b, len, order, 0);
                let mut want = vec![0i16; len];
                silk_lpc_analysis_filter_scalar(&mut want, &x, &b, len, order);
                assert_eq!(
                    got, want,
                    "silk_lpc_analysis_filter order={order} len={len}"
                );
            }
        }
    }
}
