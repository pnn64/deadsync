use crate::celt::kiss_fft::{KissCpx, KissFftState, opus_fft_impl};
use std::f32::consts::PI;

pub(super) const MAX_N4: usize = 480;

pub struct MdctLookup {
    pub n: usize,
    kfft: Vec<Option<KissFftState>>,
    trig: Vec<f32>,
}

impl MdctLookup {
    pub fn new(n: usize, max_lm: usize) -> Self {
        let mut kfft = Vec::new();
        let mut trig = Vec::new();
        let mut curr_n = n;

        for shift in 0..=max_lm {
            let n4 = curr_n / 4;

            if shift == 0 {
                kfft.push(KissFftState::new(n4));
            } else if let Some(base) = kfft.first().unwrap().as_ref() {
                kfft.push(KissFftState::new_sub(base, n4));
            } else {
                kfft.push(None);
            }

            if n != 1920 || max_lm != 3 {
                for i in 0..curr_n / 2 {
                    let angle = 2.0 * PI * (i as f32 + 0.125) / curr_n as f32;
                    trig.push(angle.cos());
                }
            }

            curr_n >>= 1;
        }

        if n == 1920 && max_lm == 3 {
            trig.extend_from_slice(&super::reference_tables::MDCT_TWIDDLES_1920);
        }
        Self { n, kfft, trig }
    }

    fn get_trig(&self, shift: usize) -> (&[f32], usize) {
        let mut offset = 0;
        let mut curr_n = self.n;
        for _ in 0..shift {
            offset += curr_n / 2;
            curr_n >>= 1;
        }
        (&self.trig[offset..offset + curr_n / 2], curr_n / 4)
    }

    #[inline]
    pub fn backward(
        &self,
        input: &[f32],
        output: &mut [f32],
        window: &[f32],
        overlap: usize,
        shift: usize,
        stride: usize,
        fft: &mut [KissCpx],
    ) {
        // A malformed frame can carry an out-of-range `shift` or a `stride`/size
        // inconsistent with the input buffer; bail gracefully rather than panic on
        // the FFT-state index or the (checked) pre/post-rotation reads. Inert for
        // valid streams (shift in range, buffers correctly sized).
        let Some(st) = self.kfft.get(shift).and_then(|s| s.as_ref()) else {
            return;
        };
        let n = self.n >> shift;
        let n2 = n / 2;
        let n4 = n / 4;
        let overlap2 = overlap / 2;
        if n4 == 0 || n4 > fft.len() || stride.saturating_mul(n2.saturating_sub(1)) >= input.len() {
            return;
        }

        let (trig, _) = self.get_trig(shift);

        // Pre-rotation initializes every slot through the bit-reversal
        // permutation before the FFT reads the workspace.
        let f2 = &mut fft[..n4];

        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        let avx = super::have_avx();
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if avx && stride == 1 && n4.is_multiple_of(4) {
            // The runtime gate covers AVX and the transform size covers
            // complete groups of four complex samples.
            unsafe { mdct_backward_pre_rotation_avx(input, f2, trig, &st.bitrev) };
        } else {
            mdct_backward_pre_rotation_scalar(input, f2, trig, &st.bitrev[..n4], n4, n2, stride);
        }
        #[cfg(target_arch = "aarch64")]
        mdct_backward_pre_rotation_neon(input, f2, trig, &st.bitrev[..n4], n4, n2, stride);
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86", target_arch = "x86_64")))]
        mdct_backward_pre_rotation_scalar(input, f2, trig, &st.bitrev[..n4], n4, n2, stride);

        opus_fft_impl(st, f2);

        let rotated = &mut output[overlap2..overlap2 + n2];

        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        unsafe {
            if avx {
                mdct_backward_post_rotation_avx(f2, trig, rotated);
                mdct_tdac_avx(output, window, overlap);
            } else {
                mdct_backward_post_rotation_scalar(f2, trig, rotated, 0);
                mdct_tdac_scalar(output, window, overlap);
            }
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        mdct_backward_post_rotation_scalar(f2, trig, rotated, 0);
        #[cfg(all(
            not(any(target_arch = "x86", target_arch = "x86_64")),
            target_arch = "aarch64"
        ))]
        mdct_tdac_neon(output, window, overlap);
        #[cfg(all(
            not(any(target_arch = "x86", target_arch = "x86_64")),
            not(target_arch = "aarch64")
        ))]
        mdct_tdac_scalar(output, window, overlap);
    }
}

/// Time-domain aliasing cancellation over the overlap region: the scalar
/// definition the AVX kernel above is pinned to, and the fallback everywhere
/// that kernel is unavailable.
#[cfg(not(target_arch = "aarch64"))]
fn mdct_tdac_scalar(output: &mut [f32], window: &[f32], overlap: usize) {
    for i in 0..overlap / 2 {
        let x1 = output[overlap - 1 - i];
        let x2 = output[i];
        let wp1 = window[i];
        let wp2 = window[overlap - 1 - i];

        output[i] = x2 * wp2 - x1 * wp1;
        output[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn mdct_backward_pre_rotation_scalar(
    input: &[f32],
    f2: &mut [KissCpx],
    trig: &[f32],
    bitrev: &[i16],
    n4: usize,
    n2: usize,
    stride: usize,
) {
    for i in 0..n4 {
        let rev = bitrev[i] as usize;
        let x1 = input[2 * i * stride];
        let x2 = input[stride * (n2 - 1 - 2 * i)];
        let t0 = trig[i];
        let t1 = trig[n4 + i];

        let yr = x2 * t0 + x1 * t1;
        let yi = x1 * t0 - x2 * t1;

        f2[rev] = KissCpx::new(yi, yr);
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
fn mdct_backward_pre_rotation_avx(input: &[f32], f2: &mut [KissCpx], trig: &[f32], bitrev: &[i16]) {
    use crate::x86_intrinsics::*;

    let n4 = f2.len();
    let n2 = 2 * n4;
    debug_assert!(n4.is_multiple_of(4));
    let input = &input[..n2];
    let trig = &trig[..n2];
    for (block, indices) in bitrev[..n4].chunks_exact(4).enumerate() {
        let i = 4 * block;
        // The forward group contains the even bins and the reverse group
        // contains the odd bins. Both loads stay inside the transform size.
        unsafe {
            let left = _mm256_loadu_ps(input.as_ptr().add(2 * i));
            let right = _mm256_loadu_ps(input.as_ptr().add(n2 - 2 * i - 8));
            let even = _mm_shuffle_ps::<0x88>(
                _mm256_castps256_ps128(left),
                _mm256_extractf128_ps::<1>(left),
            );
            let odd = _mm_shuffle_ps::<0xdd>(
                _mm256_castps256_ps128(right),
                _mm256_extractf128_ps::<1>(right),
            );
            let odd = _mm_shuffle_ps::<0x1b>(odd, odd);
            let t0 = _mm_loadu_ps(trig.as_ptr().add(i));
            let t1 = _mm_loadu_ps(trig.as_ptr().add(n4 + i));
            let real = _mm_sub_ps(_mm_mul_ps(even, t0), _mm_mul_ps(odd, t1));
            let imag = _mm_add_ps(_mm_mul_ps(odd, t0), _mm_mul_ps(even, t1));
            let low = _mm_castps_si128(_mm_unpacklo_ps(real, imag));
            let high = _mm_castps_si128(_mm_unpackhi_ps(real, imag));
            let dst = &mut f2[indices[0] as usize] as *mut KissCpx;
            _mm_storel_epi64(dst.cast(), low);
            let dst = &mut f2[indices[1] as usize] as *mut KissCpx;
            _mm_storel_epi64(dst.cast(), _mm_srli_si128::<8>(low));
            let dst = &mut f2[indices[2] as usize] as *mut KissCpx;
            _mm_storel_epi64(dst.cast(), high);
            let dst = &mut f2[indices[3] as usize] as *mut KissCpx;
            _mm_storel_epi64(dst.cast(), _mm_srli_si128::<8>(high));
        }
    }
}

fn mdct_backward_post_rotation_scalar(
    f2: &[KissCpx],
    trig: &[f32],
    output: &mut [f32],
    first: usize,
) {
    let n4 = f2.len();
    let n2 = 2 * n4;
    for i in first..((n4 + 1) >> 1) {
        let im0 = f2[i].r;
        let re0 = f2[i].i;
        let t0_0 = trig[i];
        let t1_0 = trig[n4 + i];

        let yr0 = re0 * t0_0 + im0 * t1_0;
        let yi0 = re0 * t1_0 - im0 * t0_0;

        let j = n4 - 1 - i;
        let im1 = f2[j].r;
        let re1 = f2[j].i;
        let t0_1 = trig[j];
        let t1_1 = trig[n4 + j];

        let yr1 = re1 * t0_1 + im1 * t1_1;
        let yi1 = re1 * t1_1 - im1 * t0_1;

        output[2 * i] = yr0;
        output[n2 - 1 - 2 * i] = yi0;
        output[n2 - 2 - 2 * i] = yr1;
        output[2 * i + 1] = yi1;
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
fn mdct_backward_post_rotation_avx(f2: &[KissCpx], trig: &[f32], output: &mut [f32]) {
    use crate::x86_intrinsics::*;

    let n4 = f2.len();
    let n2 = 2 * n4;
    let output = &mut output[..n2];
    let trig = &trig[..n2];
    let mut i = 0;
    while i + 4 <= n4 / 2 {
        let j = n4 - i - 4;
        // The forward and reverse groups stay inside distinct halves. Each
        // four-bin rotation generates eight interleaved output samples.
        unsafe {
            let rotate = |pos| {
                let pair = _mm256_loadu_ps(f2.as_ptr().add(pos).cast());
                let low = _mm256_castps256_ps128(pair);
                let high = _mm256_extractf128_ps::<1>(pair);
                let im = _mm_shuffle_ps::<0x88>(low, high);
                let re = _mm_shuffle_ps::<0xdd>(low, high);
                let t0 = _mm_loadu_ps(trig.as_ptr().add(pos));
                let t1 = _mm_loadu_ps(trig.as_ptr().add(n4 + pos));
                (
                    _mm_add_ps(_mm_mul_ps(re, t0), _mm_mul_ps(im, t1)),
                    _mm_sub_ps(_mm_mul_ps(re, t1), _mm_mul_ps(im, t0)),
                )
            };
            let (lo_r, lo_i) = rotate(i);
            let (hi_r, hi_i) = rotate(j);
            let lo_i = _mm_shuffle_ps::<0x1b>(lo_i, lo_i);
            let hi_i = _mm_shuffle_ps::<0x1b>(hi_i, hi_i);
            let lo = output.as_mut_ptr().add(2 * i);
            let hi = output.as_mut_ptr().add(2 * j);
            _mm_storeu_ps(lo, _mm_unpacklo_ps(lo_r, hi_i));
            _mm_storeu_ps(lo.add(4), _mm_unpackhi_ps(lo_r, hi_i));
            _mm_storeu_ps(hi, _mm_unpacklo_ps(hi_r, lo_i));
            _mm_storeu_ps(hi.add(4), _mm_unpackhi_ps(hi_r, lo_i));
        }
        i += 4;
    }
    mdct_backward_post_rotation_scalar(f2, trig, output, i);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
#[inline]
unsafe fn reverse_ps_avx(v: crate::x86_intrinsics::__m256) -> crate::x86_intrinsics::__m256 {
    use crate::x86_intrinsics::*;
    let swapped = _mm256_permute2f128_ps(v, v, 0x01);
    _mm256_shuffle_ps(swapped, swapped, 0b00_01_10_11)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx")]
unsafe fn mdct_tdac_avx(output: &mut [f32], window: &[f32], overlap: usize) {
    use crate::x86_intrinsics::*;

    // The fold pairs `output[i]` with `output[overlap - 1 - i]` across the
    // whole window, so both buffers are covered by their first `overlap`
    // entries. Trimming to that is what puts the loads below in bounds.
    let output = &mut output[..overlap];
    let window = &window[..overlap];

    let overlap2 = overlap / 2;
    let mut i = 0usize;

    while i + 8 <= overlap2 {
        let x2 = _mm256_loadu_ps(output.as_ptr().add(i));
        let rev_idx = overlap - 8 - i;

        let x1_direct = _mm256_loadu_ps(output.as_ptr().add(rev_idx));
        let x1 = reverse_ps_avx(x1_direct);

        let w1 = _mm256_loadu_ps(window.as_ptr().add(i));
        let w2_direct = _mm256_loadu_ps(window.as_ptr().add(rev_idx));
        let w2 = reverse_ps_avx(w2_direct);

        let out_fwd = _mm256_sub_ps(_mm256_mul_ps(x2, w2), _mm256_mul_ps(x1, w1));
        let out_rev = _mm256_add_ps(_mm256_mul_ps(x2, w1), _mm256_mul_ps(x1, w2));

        _mm256_storeu_ps(output.as_mut_ptr().add(i), out_fwd);

        let out_rev_stored = reverse_ps_avx(out_rev);
        _mm256_storeu_ps(output.as_mut_ptr().add(rev_idx), out_rev_stored);

        i += 8;
    }

    for i in i..overlap2 {
        let x1 = output[overlap - 1 - i];
        let x2 = output[i];
        let wp1 = window[i];
        let wp2 = window[overlap - 1 - i];
        output[i] = x2 * wp2 - x1 * wp1;
        output[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn mdct_backward_pre_rotation_neon(
    input: &[f32],
    f2: &mut [KissCpx],
    trig: &[f32],
    bitrev: &[i16],
    n4: usize,
    n2: usize,
    stride: usize,
) {
    use std::arch::aarch64::*;

    if stride != 1 {
        for i in 0..n4 {
            let rev = bitrev[i] as usize;
            let x1 = input[2 * i * stride];
            let x2 = input[stride * (n2 - 1 - 2 * i)];
            let t0 = trig[i];
            let t1 = trig[n4 + i];
            let yr = x2 * t0 + x1 * t1;
            let yi = x1 * t0 - x2 * t1;
            f2[rev] = KissCpx::new(yi, yr);
        }
        return;
    }

    unsafe {
        let in_ptr = input.as_ptr();
        let trig_ptr = trig.as_ptr();
        let bitrev_ptr = bitrev.as_ptr();
        let f2_ptr = f2.as_mut_ptr() as *mut f32;

        let n4_vec = n4 & !3;
        let mut i = 0;

        while i < n4_vec {
            let f0 = vld1q_f32(in_ptr.add(2 * i));
            let f1 = vld1q_f32(in_ptr.add(2 * i + 4));
            let deint_x1 = vuzpq_f32(f0, f1);
            let x1_v = deint_x1.0;

            let g0 = vld1q_f32(in_ptr.add(n2 - 7 - 2 * i));
            let g1 = vld1q_f32(in_ptr.add(n2 - 3 - 2 * i));
            let deint_x2 = vuzpq_f32(g0, g1);

            let x2_raw = deint_x2.0;
            let x2_v = vrev64q_f32(x2_raw);
            let x2_v = vextq_f32(x2_v, x2_v, 2);

            let t0 = vld1q_f32(trig_ptr.add(i));
            let t1 = vld1q_f32(trig_ptr.add(n4 + i));

            let yr = vaddq_f32(vmulq_f32(x2_v, t0), vmulq_f32(x1_v, t1));
            let yi = vsubq_f32(vmulq_f32(x1_v, t0), vmulq_f32(x2_v, t1));

            let yr_arr: [f32; 4] = std::mem::transmute(yr);
            let yi_arr: [f32; 4] = std::mem::transmute(yi);

            for j in 0..4 {
                let rev = *bitrev_ptr.add(i + j) as usize;
                *f2_ptr.add(2 * rev) = yi_arr[j];
                *f2_ptr.add(2 * rev + 1) = yr_arr[j];
            }

            i += 4;
        }

        for i in n4_vec..n4 {
            let rev = *bitrev_ptr.add(i) as usize;
            let x1 = *in_ptr.add(2 * i);
            let x2 = *in_ptr.add(n2 - 1 - 2 * i);
            let t0 = *trig_ptr.add(i);
            let t1 = *trig_ptr.add(n4 + i);
            let yr = x2 * t0 + x1 * t1;
            let yi = x1 * t0 - x2 * t1;
            *f2_ptr.add(2 * rev) = yi;
            *f2_ptr.add(2 * rev + 1) = yr;
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn mdct_tdac_neon(output: &mut [f32], window: &[f32], overlap: usize) {
    use std::arch::aarch64::*;

    let overlap2 = overlap / 2;
    if overlap2 < 4 {
        for i in 0..overlap2 {
            let x1 = output[overlap - 1 - i];
            let x2 = output[i];
            let wp1 = window[i];
            let wp2 = window[overlap - 1 - i];
            output[i] = x2 * wp2 - x1 * wp1;
            output[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
        }
        return;
    }

    unsafe {
        let out_ptr = output.as_mut_ptr();
        let win_ptr = window.as_ptr();
        let n4 = overlap2 & !3;
        let mut i = 0;

        while i < n4 {
            let x2_fwd = vld1q_f32(out_ptr.add(i));
            let x1_rev = vld1q_f32(out_ptr.add(overlap - 4 - i));

            let x1 = vrev64q_f32(x1_rev);
            let x1 = vextq_f32(x1, x1, 2);

            let wp1_fwd = vld1q_f32(win_ptr.add(i));
            let wp2_rev = vld1q_f32(win_ptr.add(overlap - 4 - i));
            let wp2 = vrev64q_f32(wp2_rev);
            let wp2 = vextq_f32(wp2, wp2, 2);
            let wp1 = wp1_fwd;

            let out_fwd = vsubq_f32(vmulq_f32(x2_fwd, wp2), vmulq_f32(x1, wp1));

            let out_rev = vaddq_f32(vmulq_f32(x2_fwd, wp1), vmulq_f32(x1, wp2));

            let out_rev = vrev64q_f32(out_rev);
            let out_rev = vextq_f32(out_rev, out_rev, 2);

            vst1q_f32(out_ptr.add(i), out_fwd);
            vst1q_f32(out_ptr.add(overlap - 4 - i), out_rev);

            i += 4;
        }

        for i in n4..overlap2 {
            let x1 = output[overlap - 1 - i];
            let x2 = output[i];
            output[i] = x2 * window[overlap - 1 - i] - x1 * window[i];
            output[overlap - 1 - i] = x2 * window[i] + x1 * window[overlap - 1 - i];
        }
    }
}

#[cfg(test)]
mod mdct_tests {
    use super::*;

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn avx_pre_rotation_matches_scalar_bits() {
        if !super::super::have_avx() {
            return;
        }
        let mode = super::super::modes::default_mode();
        for shift in 0..=3 {
            let (trig, n4) = mode.mdct.get_trig(shift);
            let input: Vec<_> = (0..2 * n4)
                .map(|i| (i as f32 / 3.0).sin() - (i as f32 / 7.0).cos())
                .collect();
            let bitrev = &mode.mdct.kfft[shift].as_ref().unwrap().bitrev;
            let mut expected = vec![KissCpx::default(); n4];
            let mut actual = expected.clone();
            mdct_backward_pre_rotation_scalar(&input, &mut expected, trig, bitrev, n4, 2 * n4, 1);
            // The runtime check above covers AVX.
            unsafe { mdct_backward_pre_rotation_avx(&input, &mut actual, trig, bitrev) };
            for (i, (got, want)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(
                    got.r.to_bits(),
                    want.r.to_bits(),
                    "real bin {i}, shift {shift}"
                );
                assert_eq!(
                    got.i.to_bits(),
                    want.i.to_bits(),
                    "imag bin {i}, shift {shift}"
                );
            }
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn avx_post_rotation_matches_scalar_bits() {
        if !super::super::have_avx() {
            return;
        }
        let mode = super::super::modes::default_mode();
        for shift in 0..=3 {
            let (trig, n4) = mode.mdct.get_trig(shift);
            let spectrum: Vec<_> = (0..n4)
                .map(|i| KissCpx::new((i as f32 / 3.0).sin(), (i as f32 / 7.0).cos()))
                .collect();
            let mut expected = vec![0.0; 2 * n4];
            let mut actual = expected.clone();
            mdct_backward_post_rotation_scalar(&spectrum, trig, &mut expected, 0);
            // The runtime check above covers AVX.
            unsafe { mdct_backward_post_rotation_avx(&spectrum, trig, &mut actual) };
            for (i, (got, want)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(got.to_bits(), want.to_bits(), "shift {shift}, sample {i}");
            }
        }
    }

    #[test]
    fn test_mdct_backward_transient_no_blowup() {
        let mode = crate::celt::modes::default_mode();
        let shift = 3;
        let n = mode.mdct.n >> shift; // 120
        let overlap = mode.overlap; // 120
        let stride = 8;

        let frame_size = 960usize;
        let mut freq = vec![0.0f32; frame_size];
        for i in 0..frame_size {
            freq[i] = ((i as f32) * 0.01).sin() * 10.0;
        }

        let out_len = n + overlap; // 240
        let mut output0 = vec![0.0f32; out_len];
        let mut output1 = vec![0.0f32; out_len];

        mode.mdct.backward(
            &freq[0..],
            &mut output0,
            mode.window,
            overlap,
            shift,
            stride,
            &mut [KissCpx::new(f32::NAN, f32::NAN); MAX_N4],
        );
        mode.mdct.backward(
            &freq[1..],
            &mut output1,
            mode.window,
            overlap,
            shift,
            stride,
            &mut [KissCpx::new(f32::NAN, f32::NAN); MAX_N4],
        );

        let max0 = output0.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let max1 = output1.iter().cloned().fold(f32::NEG_INFINITY, f32::max);

        assert!(max0.abs() < 500.0, "sub0 blowup: {}", max0);
        assert!(max1.abs() < 500.0, "sub1 blowup: {}", max1);
    }

    #[test]
    fn test_mdct_backward_stride1_neon_matches_scalar() {
        let mode = crate::celt::modes::default_mode();
        let shift = 0; // non-transient full-size MDCT
        let n = mode.mdct.n >> shift; // 1920
        let n2 = n / 2; // 960
        let n4 = n / 4; // 480
        let overlap = mode.overlap; // 120
        let overlap2 = overlap / 2; // 60
        let stride = 1;

        let freq_len = n2;
        let mut freq = vec![0.0f32; freq_len + 4];
        for i in 0..freq_len {
            freq[i] = ((i as f32) * 0.01).sin() * 4577.0;
        }

        let out_len = overlap2 + n2; // 60 + 960 = 1020
        let mut output_hw = vec![0.0f32; out_len + 100];
        mode.mdct.backward(
            &freq[..],
            &mut output_hw,
            mode.window,
            overlap,
            shift,
            stride,
            &mut [KissCpx::new(f32::NAN, f32::NAN); MAX_N4],
        );

        let st = mode.mdct.kfft[shift].as_ref().unwrap();
        let (trig, _) = mode.mdct.get_trig(shift);

        use crate::celt::kiss_fft::KissCpx;
        let mut f2 = vec![KissCpx::new(0.0, 0.0); n4];
        for i in 0..n4 {
            let rev = st.bitrev[i] as usize;
            let x1 = freq[2 * i * stride];
            let x2 = freq[stride * (n2 - 1 - 2 * i)];
            let t0 = trig[i];
            let t1 = trig[n4 + i];
            let yr = x2 * t0 + x1 * t1;
            let yi = x1 * t0 - x2 * t1;
            f2[rev] = KissCpx::new(yi, yr);
        }
        crate::celt::kiss_fft::opus_fft_impl(st, &mut f2);

        let mut output_scalar = vec![0.0f32; out_len + 100];
        for i in 0..((n4 + 1) >> 1) {
            let im0 = f2[i].r;
            let re0 = f2[i].i;
            let t0_0 = trig[i];
            let t1_0 = trig[n4 + i];
            let yr0 = re0 * t0_0 + im0 * t1_0;
            let yi0 = re0 * t1_0 - im0 * t0_0;
            let j = n4 - 1 - i;
            let im1 = f2[j].r;
            let re1 = f2[j].i;
            let t0_1 = trig[j];
            let t1_1 = trig[n4 + j];
            let yr1 = re1 * t0_1 + im1 * t1_1;
            let yi1 = re1 * t1_1 - im1 * t0_1;
            output_scalar[overlap2 + 2 * i] = yr0;
            output_scalar[overlap2 + n2 - 1 - 2 * i] = yi0;
            output_scalar[overlap2 + n2 - 2 - 2 * i] = yr1;
            output_scalar[overlap2 + 2 * i + 1] = yi1;
        }
        // TDAC
        for i in 0..overlap2 {
            let x1 = output_scalar[overlap - 1 - i];
            let x2 = output_scalar[i];
            let wp1 = mode.window[i];
            let wp2 = mode.window[overlap - 1 - i];
            output_scalar[i] = x2 * wp2 - x1 * wp1;
            output_scalar[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
        }

        let max_diff = output_hw[..out_len]
            .iter()
            .zip(output_scalar[..out_len].iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 0.5,
            "stride=1 NEON vs scalar mismatch: max_diff={}",
            max_diff
        );
    }

    #[test]
    fn test_mdct_backward_neon_matches_scalar() {
        let mode = crate::celt::modes::default_mode();
        let shift = 3;
        let n = mode.mdct.n >> shift; // 240
        let n2 = n / 2; // 120
        let n4 = n / 4; // 60
        let overlap = mode.overlap; // 120
        let overlap2 = overlap / 2; // 60
        let stride = 8;

        // Build a realistic freq vector (sine wave @ 440Hz)
        let frame_size = 960usize;
        let mut freq = vec![0.0f32; frame_size];
        for i in 0..frame_size {
            freq[i] = ((i as f32) * 0.01).sin() * 200.0;
        }

        let out_len = n + overlap; // 360
        let mut output_hw = vec![0.0f32; out_len];
        mode.mdct.backward(
            &freq[0..],
            &mut output_hw,
            mode.window,
            overlap,
            shift,
            stride,
            &mut [KissCpx::new(f32::NAN, f32::NAN); MAX_N4],
        );

        // Scalar reference
        let st = mode.mdct.kfft[shift].as_ref().unwrap();
        let (trig, _) = mode.mdct.get_trig(shift);

        use crate::celt::kiss_fft::KissCpx;
        let mut f2 = vec![KissCpx::new(0.0, 0.0); n4];
        for i in 0..n4 {
            let rev = st.bitrev[i] as usize;
            let x1 = freq[2 * i * stride];
            let x2 = freq[stride * (n2 - 1 - 2 * i)];
            let t0 = trig[i];
            let t1 = trig[n4 + i];
            let yr = x2 * t0 + x1 * t1;
            let yi = x1 * t0 - x2 * t1;
            f2[rev] = KissCpx::new(yi, yr);
        }
        crate::celt::kiss_fft::opus_fft_impl(st, &mut f2);

        let mut output_scalar = vec![0.0f32; out_len];
        for i in 0..((n4 + 1) >> 1) {
            let im0 = f2[i].r;
            let re0 = f2[i].i;
            let t0_0 = trig[i];
            let t1_0 = trig[n4 + i];
            let yr0 = re0 * t0_0 + im0 * t1_0;
            let yi0 = re0 * t1_0 - im0 * t0_0;
            let j = n4 - 1 - i;
            let im1 = f2[j].r;
            let re1 = f2[j].i;
            let t0_1 = trig[j];
            let t1_1 = trig[n4 + j];
            let yr1 = re1 * t0_1 + im1 * t1_1;
            let yi1 = re1 * t1_1 - im1 * t0_1;
            output_scalar[overlap2 + 2 * i] = yr0;
            output_scalar[overlap2 + n2 - 1 - 2 * i] = yi0;
            output_scalar[overlap2 + n2 - 2 - 2 * i] = yr1;
            output_scalar[overlap2 + 2 * i + 1] = yi1;
        }
        // TDAC
        for i in 0..overlap2 {
            let x1 = output_scalar[overlap - 1 - i];
            let x2 = output_scalar[i];
            let wp1 = mode.window[i];
            let wp2 = mode.window[overlap - 1 - i];
            output_scalar[i] = x2 * wp2 - x1 * wp1;
            output_scalar[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
        }

        for i in 0..out_len {
            let diff = (output_hw[i] - output_scalar[i]).abs();
            if diff > 1e-3 {
                eprintln!(
                    "Mismatch at output[{}]: hw={} scalar={} diff={}",
                    i, output_hw[i], output_scalar[i], diff
                );
            }
        }
        let max_diff = output_hw
            .iter()
            .zip(output_scalar.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 0.1,
            "NEON/HW vs scalar mismatch: max_diff={}",
            max_diff
        );
    }

    // ---- SIMD rotation kernels vs their scalar definitions ----------------
    //
    // Each rotation has a scalar form written inline in `forward`/`backward`
    // for targets with no kernel. These tests transcribe that form and hold
    // the host's kernel to it, so a NEON build checks NEON and an x86 build
    // checks AVX.

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / (1 << 23) as f32 - 1.0
            })
            .collect()
    }

    /// A bit-reversal permutation of 0..n4, as `KissFftState::bitrev` supplies.

    fn close(got: &[f32], want: &[f32], what: &str) {
        let scale = want.iter().fold(1.0f32, |m, v| m.max(v.abs()));
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(
                (g - w).abs() <= 1e-5 * scale,
                "{what}: element {i}: {g} vs {w}"
            );
        }
    }

    #[test]
    fn simd_mdct_tdac_matches_the_scalar_definition() {
        for &overlap in &[2usize, 4, 8, 15, 16, 30, 120] {
            let overlap2 = overlap / 2;
            let src = noise(overlap + 8, 0x7001 ^ overlap as u32);
            let window = noise(overlap, 0x7002 ^ overlap as u32);

            let mut want = src.clone();
            for i in 0..overlap2 {
                let x1 = want[overlap - 1 - i];
                let x2 = want[i];
                let wp1 = window[i];
                let wp2 = window[overlap - 1 - i];
                want[i] = x2 * wp2 - x1 * wp1;
                want[overlap - 1 - i] = x2 * wp1 + x1 * wp2;
            }

            #[allow(unused_mut)]
            let mut got = src.clone();
            #[cfg(target_arch = "aarch64")]
            mdct_tdac_neon(&mut got, &window, overlap);
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            unsafe {
                if std::arch::is_x86_feature_detected!("avx") {
                    mdct_tdac_avx(&mut got, &window, overlap);
                } else {
                    got.copy_from_slice(&want);
                }
            }
            close(&got, &want, &format!("mdct tdac overlap={overlap}"));
        }
    }
}
