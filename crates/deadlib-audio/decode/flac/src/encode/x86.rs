use super::{Model, Partition, part_lower_bound, part_lower_bound_pow2};
#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// Computes `(combined_or, all_equal, max_abs)` over `samples` in one AVX2 pass.
pub(super) fn plane_stats_i32_avx2(samples: &[i32]) -> (u32, bool, u64) {
    assert!(std::is_x86_feature_detected!("avx2"));
    // SAFETY: AVX2 support verified above.
    unsafe { plane_stats_i32_avx2_inner(samples) }
}

#[target_feature(enable = "avx2")]
unsafe fn plane_stats_i32_avx2_inner(samples: &[i32]) -> (u32, bool, u64) {
    let n = samples.len();
    let first = samples[0];
    let first_v = _mm256_set1_epi32(first);
    let mut or_v = _mm256_setzero_si256();
    let mut diff_v = _mm256_setzero_si256();
    let mut min_v = first_v;
    let mut max_v = first_v;
    let ptr = samples.as_ptr();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(ptr.add(i).cast());
            or_v = _mm256_or_si256(or_v, v);
            diff_v = _mm256_or_si256(diff_v, _mm256_xor_si256(v, first_v));
            min_v = _mm256_min_epi32(min_v, v);
            max_v = _mm256_max_epi32(max_v, v);
            i += 8;
        }
    }
    let or128 = _mm_or_si128(
        _mm256_castsi256_si128(or_v),
        _mm256_extracti128_si256::<1>(or_v),
    );
    let or64 = _mm_or_si128(or128, _mm_srli_si128::<8>(or128));
    let or32 = _mm_or_si128(or64, _mm_srli_si128::<4>(or64));
    let mut combined = _mm_cvtsi128_si32(or32) as u32;
    let mut all_equal = _mm256_testz_si256(diff_v, diff_v) != 0;

    let min128 = _mm_min_epi32(
        _mm256_castsi256_si128(min_v),
        _mm256_extracti128_si256::<1>(min_v),
    );
    let min64 = _mm_min_epi32(min128, _mm_srli_si128::<8>(min128));
    let min32 = _mm_min_epi32(min64, _mm_srli_si128::<4>(min64));
    let mut min_val = _mm_cvtsi128_si32(min32);

    let max128 = _mm_max_epi32(
        _mm256_castsi256_si128(max_v),
        _mm256_extracti128_si256::<1>(max_v),
    );
    let max64 = _mm_max_epi32(max128, _mm_srli_si128::<8>(max128));
    let max32 = _mm_max_epi32(max64, _mm_srli_si128::<4>(max64));
    let mut max_val = _mm_cvtsi128_si32(max32);

    while i < n {
        let x = samples[i];
        combined |= x as u32;
        if x != first {
            all_equal = false;
        }
        if x < min_val {
            min_val = x;
        }
        if x > max_val {
            max_val = x;
        }
        i += 1;
    }
    let max_abs = i64::from(min_val)
        .unsigned_abs()
        .max(i64::from(max_val).unsigned_abs());
    (combined, all_equal, max_abs)
}

/// Bit-exact AVX autocorrelation without FMA, preserving each lag's exact
/// left-to-right IEEE-754 summation order.
pub(super) fn autocorrelate_avx(window: &[f64], corr: &mut [f64]) {
    assert!(std::is_x86_feature_detected!("avx"));
    // SAFETY: AVX support was verified above.
    unsafe { autocorrelate_avx_inner(window, corr) };
}

#[target_feature(enable = "avx")]
unsafe fn autocorrelate_avx_inner(window: &[f64], corr: &mut [f64]) {
    let n = window.len();
    let total = corr.len().min(n);
    let mut lag = 0usize;
    let wptr = window.as_ptr();

    // Process 8 lags per sweep so each broadcast sample serves 2 AVX accumulators.
    while lag + 8 <= total {
        let common = n - (lag + 7);
        let mut s0 = _mm256_setzero_pd();
        let mut s1 = _mm256_setzero_pd();
        let mut i = 0usize;
        // SAFETY: for i < common, i + lag + 7 < n, so both 4-f64 loads at
        // i + lag and i + lag + 4 lie strictly inside `window`.
        unsafe {
            while i < common {
                let sample = _mm256_broadcast_sd(&*wptr.add(i));
                let a = _mm256_loadu_pd(wptr.add(i + lag));
                let b = _mm256_loadu_pd(wptr.add(i + lag + 4));
                s0 = _mm256_add_pd(s0, _mm256_mul_pd(a, sample));
                s1 = _mm256_add_pd(s1, _mm256_mul_pd(b, sample));
                i += 1;
            }
            let mut sums0 = [0f64; 4];
            let mut sums1 = [0f64; 4];
            _mm256_storeu_pd(sums0.as_mut_ptr(), s0);
            _mm256_storeu_pd(sums1.as_mut_ptr(), s1);
            for (lane, &initial) in sums0.iter().enumerate() {
                let mut sum = initial;
                let l = lag + lane;
                for k in common..(n - l) {
                    sum += *wptr.add(k + l) * *wptr.add(k);
                }
                corr[l] = sum;
            }
            for (lane, &initial) in sums1.iter().enumerate() {
                let mut sum = initial;
                let l = lag + 4 + lane;
                for k in common..(n - l) {
                    sum += *wptr.add(k + l) * *wptr.add(k);
                }
                corr[l] = sum;
            }
        }
        lag += 8;
    }

    while lag + 4 <= total {
        let common = n - (lag + 3);
        let mut s0 = _mm256_setzero_pd();
        let mut i = 0usize;
        // SAFETY: for i < common, i + lag + 3 < n.
        unsafe {
            while i < common {
                let sample = _mm256_broadcast_sd(&*wptr.add(i));
                let a = _mm256_loadu_pd(wptr.add(i + lag));
                s0 = _mm256_add_pd(s0, _mm256_mul_pd(a, sample));
                i += 1;
            }
            let mut sums0 = [0f64; 4];
            _mm256_storeu_pd(sums0.as_mut_ptr(), s0);
            for (lane, &initial) in sums0.iter().enumerate() {
                let mut sum = initial;
                let l = lag + lane;
                for k in common..(n - l) {
                    sum += *wptr.add(k + l) * *wptr.add(k);
                }
                corr[l] = sum;
            }
        }
        lag += 4;
    }

    while lag < total {
        let mut sum = 0.0f64;
        for i in lag..n {
            sum += window[i] * window[i - lag];
        }
        corr[lag] = sum;
        lag += 1;
    }
}

pub(super) fn window_i32_avx(samples: &[i32], weights: &[f64], out: &mut [f64]) {
    assert!(std::is_x86_feature_detected!("avx"));
    assert_eq!(samples.len(), weights.len());
    assert_eq!(samples.len(), out.len());
    // SAFETY: AVX support and equal slice lengths were verified above.
    unsafe { window_i32_avx_inner(samples, weights, out) };
}

#[target_feature(enable = "avx")]
unsafe fn window_i32_avx_inner(samples: &[i32], weights: &[f64], out: &mut [f64]) {
    let n = samples.len();
    let sptr = samples.as_ptr();
    let wptr = weights.as_ptr();
    let optr = out.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: slices have equal length `n` and `i + 4 <= n`.
    unsafe {
        while i + 4 <= n {
            let s = _mm256_cvtepi32_pd(_mm_loadu_si128(sptr.add(i).cast()));
            let w = _mm256_loadu_pd(wptr.add(i));
            _mm256_storeu_pd(optr.add(i), _mm256_mul_pd(s, w));
            i += 4;
        }
    }
    while i < n {
        out[i] = f64::from(samples[i]) * weights[i];
        i += 1;
    }
}

pub(super) fn check_range_i32_avx2(samples: &[i32], bits: u8) -> bool {
    if bits >= 32 {
        return true;
    }
    assert!(std::is_x86_feature_detected!("avx2"));
    // SAFETY: AVX2 support was verified above and bits < 32.
    unsafe { check_range_i32_avx2_inner(samples, bits) }
}

#[target_feature(enable = "avx2")]
unsafe fn check_range_i32_avx2_inner(samples: &[i32], bits: u8) -> bool {
    let min = -(1i32 << (bits - 1));
    let min_v = _mm256_set1_epi32(min);
    let sh = _mm_cvtsi32_si128(i32::from(bits));
    let mut bad = _mm256_setzero_si256();
    let n = samples.len();
    let ptr = samples.as_ptr();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(ptr.add(i).cast());
            bad = _mm256_or_si256(bad, _mm256_srl_epi32(_mm256_sub_epi32(v, min_v), sh));
            i += 8;
        }
    }
    if _mm256_testz_si256(bad, bad) == 0 {
        return false;
    }
    let shift = u32::from(bits);
    while i < n {
        if (samples[i].wrapping_sub(min) as u32) >> shift != 0 {
            return false;
        }
        i += 1;
    }
    true
}

/// Fused range check + stereo L/R/Mid/Side preparation for bits_per_sample <= 30.
pub(super) fn prepare_stereo_i32_avx2(
    left: &[i32],
    right: &[i32],
    dst_l: &mut [i32],
    dst_r: &mut [i32],
    dst_m: &mut [i32],
    dst_s: &mut [i32],
    bits: u8,
) -> bool {
    assert!(std::is_x86_feature_detected!("avx2"));
    assert!(bits <= 30);
    let n = left.len();
    assert_eq!(right.len(), n);
    assert_eq!(dst_l.len(), n);
    assert_eq!(dst_r.len(), n);
    assert_eq!(dst_m.len(), n);
    assert_eq!(dst_s.len(), n);
    // SAFETY: AVX2 support and equal slice lengths were verified above.
    unsafe { prepare_stereo_i32_avx2_inner(left, right, dst_l, dst_r, dst_m, dst_s, bits) }
}

#[target_feature(enable = "avx2")]
unsafe fn prepare_stereo_i32_avx2_inner(
    left: &[i32],
    right: &[i32],
    dst_l: &mut [i32],
    dst_r: &mut [i32],
    dst_m: &mut [i32],
    dst_s: &mut [i32],
    bits: u8,
) -> bool {
    let n = left.len();
    let min = -(1i32 << (bits - 1));
    let min_v = _mm256_set1_epi32(min);
    let sh = _mm_cvtsi32_si128(i32::from(bits));
    let mut bad = _mm256_setzero_si256();
    let lptr = left.as_ptr();
    let rptr = right.as_ptr();
    let dl = dst_l.as_mut_ptr();
    let dr = dst_r.as_mut_ptr();
    let dm = dst_m.as_mut_ptr();
    let ds = dst_s.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: all 6 slices have length `n` and `i + 8 <= n`.
    // For bits <= 30, valid l, r in [-2^29, 2^29 - 1], so l + r and l - r
    // fit in signed i32 without overflow (invalid inputs are rejected via `bad`).
    unsafe {
        while i + 8 <= n {
            let l = _mm256_loadu_si256(lptr.add(i).cast());
            let r = _mm256_loadu_si256(rptr.add(i).cast());
            bad = _mm256_or_si256(bad, _mm256_srl_epi32(_mm256_sub_epi32(l, min_v), sh));
            bad = _mm256_or_si256(bad, _mm256_srl_epi32(_mm256_sub_epi32(r, min_v), sh));
            let m = _mm256_srai_epi32::<1>(_mm256_add_epi32(l, r));
            let s = _mm256_sub_epi32(l, r);
            _mm256_storeu_si256(dl.add(i).cast(), l);
            _mm256_storeu_si256(dr.add(i).cast(), r);
            _mm256_storeu_si256(dm.add(i).cast(), m);
            _mm256_storeu_si256(ds.add(i).cast(), s);
            i += 8;
        }
    }
    if _mm256_testz_si256(bad, bad) == 0 {
        return false;
    }
    let shift = u32::from(bits);
    while i < n {
        let l = left[i];
        let r = right[i];
        if ((l.wrapping_sub(min) as u32) | (r.wrapping_sub(min) as u32)) >> shift != 0 {
            return false;
        }
        dst_l[i] = l;
        dst_r[i] = r;
        dst_m[i] = (l + r) >> 1;
        dst_s[i] = l - r;
        i += 1;
    }
    true
}

/// Computes `output[order..] = samples[order..] - (pred >> shift)` for `width <= 32`
/// using AVX2, returning false iff any residual lies outside `-i32::MAX..=i32::MAX`.
pub(super) fn make_residual_i32_avx2(
    samples: &[i32],
    model: &Model,
    width: u32,
    max_abs: u64,
    output: &mut [i32],
) -> bool {
    assert!(std::is_x86_feature_detected!("avx2"));
    assert_eq!(samples.len(), output.len());
    assert!((1..=32).contains(&width));
    let order = model.order as usize;
    assert!(order <= 32 && order <= samples.len());
    if order == 0 {
        if width <= 31 || max_abs < (1u64 << 31) {
            output.copy_from_slice(samples);
            return true;
        }
        // SAFETY: AVX2 support and equal slice lengths were verified above.
        return unsafe { copy_checked_no_i32_min_avx2(samples, output) };
    }
    // Fast overflow-free AVX2 fixed predictors (orders 1..=4).
    if model.kind >= 8 && model.kind <= 12 && (max_abs << model.order) < i32::MAX as u64 {
        // SAFETY: AVX2 support, equal lengths, and overflow-free bound verified.
        unsafe {
            match order {
                1 => fixed1_avx2(samples, output),
                2 => fixed2_avx2(samples, output),
                3 => fixed3_avx2(samples, output),
                4 => fixed4_avx2(samples, output),
                _ => unreachable!(),
            }
        }
        return true;
    }
    // Fast 8-wide i32 LPC path when prediction and residual cannot overflow i32.
    let coeff_sum: u64 = model.coeff[..order]
        .iter()
        .map(|&c| i64::from(c).unsigned_abs())
        .sum();
    if let Some(max_pred) = max_abs.checked_mul(coeff_sum)
        && max_pred < i32::MAX as u64
        && max_abs + (max_pred >> model.shift) < i32::MAX as u64
    {
        // SAFETY: AVX2 support, equal lengths, order in 1..=32, and overflow-free bound verified.
        unsafe { lpc_i32_avx2(samples, model, output) };
        return true;
    }
    // Exact 8-output i64 LPC path via `_mm256_mul_epi32` (covers 24-bit audio and all width <= 32).
    // SAFETY: AVX2 support, equal lengths, order in 1..=32, and shift <= 15 verified.
    unsafe { lpc_i64_avx2(samples, model, output) }
}

#[target_feature(enable = "avx2")]
unsafe fn copy_checked_no_i32_min_avx2(samples: &[i32], output: &mut [i32]) -> bool {
    let n = samples.len();
    let sptr = samples.as_ptr();
    let optr = output.as_mut_ptr();
    let min_v = _mm256_set1_epi32(i32::MIN);
    let mut bad = _mm256_setzero_si256();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(sptr.add(i).cast());
            bad = _mm256_or_si256(bad, _mm256_cmpeq_epi32(v, min_v));
            _mm256_storeu_si256(optr.add(i).cast(), v);
            i += 8;
        }
    }
    if _mm256_testz_si256(bad, bad) == 0 {
        return false;
    }
    while i < n {
        let v = samples[i];
        if v == i32::MIN {
            return false;
        }
        output[i] = v;
        i += 1;
    }
    true
}

#[target_feature(enable = "avx2")]
unsafe fn fixed1_avx2(samples: &[i32], output: &mut [i32]) {
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let mut i = 1usize;
    // SAFETY: `1 <= i` and `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let x0 = _mm256_loadu_si256(s.add(i).cast());
            let x1 = _mm256_loadu_si256(s.add(i - 1).cast());
            _mm256_storeu_si256(o.add(i).cast(), _mm256_sub_epi32(x0, x1));
            i += 8;
        }
    }
    while i < n {
        output[i] = samples[i] - samples[i - 1];
        i += 1;
    }
}

#[target_feature(enable = "avx2")]
unsafe fn fixed2_avx2(samples: &[i32], output: &mut [i32]) {
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let mut i = 2usize;
    // SAFETY: `2 <= i` and `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let x0 = _mm256_loadu_si256(s.add(i).cast());
            let x1 = _mm256_loadu_si256(s.add(i - 1).cast());
            let x2 = _mm256_loadu_si256(s.add(i - 2).cast());
            let d0 = _mm256_sub_epi32(x0, x1);
            let d1 = _mm256_sub_epi32(x1, x2);
            _mm256_storeu_si256(o.add(i).cast(), _mm256_sub_epi32(d0, d1));
            i += 8;
        }
    }
    while i < n {
        output[i] = samples[i] - 2 * samples[i - 1] + samples[i - 2];
        i += 1;
    }
}

#[target_feature(enable = "avx2")]
unsafe fn fixed3_avx2(samples: &[i32], output: &mut [i32]) {
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let mut i = 3usize;
    // SAFETY: `3 <= i` and `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let x0 = _mm256_loadu_si256(s.add(i).cast());
            let x1 = _mm256_loadu_si256(s.add(i - 1).cast());
            let x2 = _mm256_loadu_si256(s.add(i - 2).cast());
            let x3 = _mm256_loadu_si256(s.add(i - 3).cast());
            // x0 - 3*x1 + 3*x2 - x3 = (x0 - x3) - 3*(x1 - x2)
            let t = _mm256_sub_epi32(x1, x2);
            let three_t = _mm256_add_epi32(t, _mm256_slli_epi32::<1>(t));
            let res = _mm256_sub_epi32(_mm256_sub_epi32(x0, x3), three_t);
            _mm256_storeu_si256(o.add(i).cast(), res);
            i += 8;
        }
    }
    while i < n {
        output[i] = samples[i] - 3 * samples[i - 1] + 3 * samples[i - 2] - samples[i - 3];
        i += 1;
    }
}

#[target_feature(enable = "avx2")]
unsafe fn fixed4_avx2(samples: &[i32], output: &mut [i32]) {
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let mut i = 4usize;
    // SAFETY: `4 <= i` and `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let x0 = _mm256_loadu_si256(s.add(i).cast());
            let x1 = _mm256_loadu_si256(s.add(i - 1).cast());
            let x2 = _mm256_loadu_si256(s.add(i - 2).cast());
            let x3 = _mm256_loadu_si256(s.add(i - 3).cast());
            let x4 = _mm256_loadu_si256(s.add(i - 4).cast());
            // x0 - 4*(x1 + x3) + 6*x2 + x4
            let ends = _mm256_add_epi32(x0, x4);
            let mid4 = _mm256_slli_epi32::<2>(_mm256_add_epi32(x1, x3));
            let x2_2 = _mm256_slli_epi32::<1>(x2);
            let x2_6 = _mm256_add_epi32(x2_2, _mm256_slli_epi32::<2>(x2));
            let res = _mm256_sub_epi32(_mm256_add_epi32(ends, x2_6), mid4);
            _mm256_storeu_si256(o.add(i).cast(), res);
            i += 8;
        }
    }
    while i < n {
        output[i] = samples[i] - 4 * samples[i - 1] + 6 * samples[i - 2] - 4 * samples[i - 3]
            + samples[i - 4];
        i += 1;
    }
}

#[target_feature(enable = "avx2")]
unsafe fn lpc_i32_avx2(samples: &[i32], model: &Model, output: &mut [i32]) {
    let order = model.order as usize;
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let sh = _mm_cvtsi32_si128(i32::from(model.shift));
    let mut cvec = [_mm256_setzero_si256(); 32];
    for j in 0..order {
        cvec[j] = _mm256_set1_epi32(i32::from(model.coeff[j]));
    }
    let mut i = order;
    // SAFETY: `order <= i` and `i + 8 <= n`, so `i - j - 1 + 8 <= n` for all `j < order`.
    unsafe {
        while i + 8 <= n {
            let mut acc0 = _mm256_setzero_si256();
            let mut acc1 = _mm256_setzero_si256();
            let mut j = 0usize;
            while j + 2 <= order {
                let s0 = _mm256_loadu_si256(s.add(i - j - 1).cast());
                let s1 = _mm256_loadu_si256(s.add(i - j - 2).cast());
                acc0 = _mm256_add_epi32(acc0, _mm256_mullo_epi32(s0, cvec[j]));
                acc1 = _mm256_add_epi32(acc1, _mm256_mullo_epi32(s1, cvec[j + 1]));
                j += 2;
            }
            if j < order {
                let s0 = _mm256_loadu_si256(s.add(i - j - 1).cast());
                acc0 = _mm256_add_epi32(acc0, _mm256_mullo_epi32(s0, cvec[j]));
            }
            let pred = _mm256_sra_epi32(_mm256_add_epi32(acc0, acc1), sh);
            let cur = _mm256_loadu_si256(s.add(i).cast());
            _mm256_storeu_si256(o.add(i).cast(), _mm256_sub_epi32(cur, pred));
            i += 8;
        }
    }
    while i < n {
        let mut pred = 0i32;
        for j in 0..order {
            pred += i32::from(model.coeff[j]) * samples[i - j - 1];
        }
        output[i] = samples[i] - (pred >> model.shift);
        i += 1;
    }
}

#[target_feature(enable = "avx2")]
unsafe fn lpc_i64_avx2(samples: &[i32], model: &Model, output: &mut [i32]) -> bool {
    macro_rules! dispatch {
        ($($n:literal),*) => {
            match model.order {
                $($n => unsafe { lpc_i64_fixed::<$n>(samples, &model.coeff, model.shift, output) },)*
                _ => unsafe { lpc_i64_dynamic(samples, model, output) },
            }
        };
    }
    dispatch!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12)
}

#[target_feature(enable = "avx2")]
unsafe fn lpc_i64_fixed<const N: usize>(
    samples: &[i32],
    coeff: &[i16; 32],
    shift: u8,
    output: &mut [i32],
) -> bool {
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let cvec: [__m256i; N] = std::array::from_fn(|j| _mm256_set1_epi32(i32::from(coeff[j])));
    let sh = _mm_cvtsi32_si128(i32::from(shift));
    let bias = _mm256_set1_epi64x(1i64 << 62);
    let shifted_bias = _mm256_set1_epi64x((1i64 << 62) >> shift);
    let max_valid = _mm256_set1_epi64x(i64::from(i32::MAX));
    let min_valid = _mm256_set1_epi64x(-i64::from(i32::MAX));
    let mut overflow = _mm256_setzero_si256();

    let mut i = N;
    // Reuse each 256-bit sample load + 32-bit shift across adjacent tap pairs
    // `(2k, 2k+1)`, cutting unaligned loads and shifts nearly in half:
    //   u(k) = load(i - 2k - 1):
    //     u(k)_ev -> ev[2k], od[2k+1]
    //     u(k)_od -> od[2k], ev[2k-1]
    //   For even N, final ev[N-1] is simply load(i - N)_ev (zero shift).
    // SAFETY: `N <= i` and `i + 8 <= n`, so every load offset in `[i - N, i]`
    // covers 8 valid elements inside `samples`.
    unsafe {
        while i + 8 <= n {
            let u0 = _mm256_loadu_si256(s.add(i - 1).cast());
            let u0_od = _mm256_srli_epi64::<32>(u0);
            let mut ev0 = _mm256_mul_epi32(u0, cvec[0]);
            let mut od0 = _mm256_mul_epi32(u0_od, cvec[0]);
            let mut ev1 = _mm256_setzero_si256();
            let mut od1 = if N >= 2 {
                _mm256_mul_epi32(u0, cvec[1])
            } else {
                _mm256_setzero_si256()
            };
            let mut k = 1usize;
            while 2 * k < N {
                let uk = _mm256_loadu_si256(s.add(i - 2 * k - 1).cast());
                let uk_od = _mm256_srli_epi64::<32>(uk);
                ev1 = _mm256_add_epi64(ev1, _mm256_mul_epi32(uk_od, cvec[2 * k - 1]));
                ev0 = _mm256_add_epi64(ev0, _mm256_mul_epi32(uk, cvec[2 * k]));
                od0 = _mm256_add_epi64(od0, _mm256_mul_epi32(uk_od, cvec[2 * k]));
                if 2 * k + 1 < N {
                    od1 = _mm256_add_epi64(od1, _mm256_mul_epi32(uk, cvec[2 * k + 1]));
                }
                k += 1;
            }
            if N.is_multiple_of(2) {
                let last = _mm256_loadu_si256(s.add(i - N).cast());
                ev1 = _mm256_add_epi64(ev1, _mm256_mul_epi32(last, cvec[N - 1]));
            }
            let acc_ev = _mm256_add_epi64(ev0, ev1);
            let acc_od = _mm256_add_epi64(od0, od1);
            let pred_ev = _mm256_sub_epi64(
                _mm256_srl_epi64(_mm256_add_epi64(acc_ev, bias), sh),
                shifted_bias,
            );
            let pred_od = _mm256_sub_epi64(
                _mm256_srl_epi64(_mm256_add_epi64(acc_od, bias), sh),
                shifted_bias,
            );

            let cur = _mm256_loadu_si256(s.add(i).cast());
            let sign_cur = _mm256_srai_epi32::<31>(cur);
            let cur_ev = _mm256_blend_epi32::<0xaa>(cur, _mm256_slli_epi64::<32>(sign_cur));
            let cur_od = _mm256_blend_epi32::<0xaa>(_mm256_srli_epi64::<32>(cur), sign_cur);

            let res_ev = _mm256_sub_epi64(cur_ev, pred_ev);
            let res_od = _mm256_sub_epi64(cur_od, pred_od);
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(res_ev, max_valid));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(min_valid, res_ev));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(res_od, max_valid));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(min_valid, res_od));

            let packed = _mm256_blend_epi32::<0xaa>(res_ev, _mm256_slli_epi64::<32>(res_od));
            _mm256_storeu_si256(o.add(i).cast(), packed);
            i += 8;
        }
    }
    if _mm256_testz_si256(overflow, overflow) == 0 {
        return false;
    }
    while i < n {
        let mut pred = 0i64;
        for j in 0..N {
            pred += i64::from(coeff[j]) * i64::from(samples[i - j - 1]);
        }
        let value = i64::from(samples[i]) - (pred >> shift);
        if value < -i64::from(i32::MAX) || value > i64::from(i32::MAX) {
            return false;
        }
        output[i] = value as i32;
        i += 1;
    }
    true
}

#[target_feature(enable = "avx2")]
unsafe fn lpc_i64_dynamic(samples: &[i32], model: &Model, output: &mut [i32]) -> bool {
    let order = model.order as usize;
    let shift = model.shift;
    let n = samples.len();
    let s = samples.as_ptr();
    let o = output.as_mut_ptr();
    let mut cvec = [_mm256_setzero_si256(); 32];
    for j in 0..order {
        cvec[j] = _mm256_set1_epi32(i32::from(model.coeff[j]));
    }
    let sh = _mm_cvtsi32_si128(i32::from(shift));
    let bias = _mm256_set1_epi64x(1i64 << 62);
    let shifted_bias = _mm256_set1_epi64x((1i64 << 62) >> shift);
    let max_valid = _mm256_set1_epi64x(i64::from(i32::MAX));
    let min_valid = _mm256_set1_epi64x(-i64::from(i32::MAX));
    let mut overflow = _mm256_setzero_si256();

    let mut i = order;
    // SAFETY: `order <= i` and `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let u0 = _mm256_loadu_si256(s.add(i - 1).cast());
            let u0_od = _mm256_srli_epi64::<32>(u0);
            let mut ev0 = _mm256_mul_epi32(u0, cvec[0]);
            let mut od0 = _mm256_mul_epi32(u0_od, cvec[0]);
            let mut ev1 = _mm256_setzero_si256();
            let mut od1 = _mm256_mul_epi32(u0, cvec[1]);
            let mut k = 1usize;
            while 2 * k + 1 < order {
                let uk = _mm256_loadu_si256(s.add(i - 2 * k - 1).cast());
                let uk_od = _mm256_srli_epi64::<32>(uk);
                ev1 = _mm256_add_epi64(ev1, _mm256_mul_epi32(uk_od, cvec[2 * k - 1]));
                ev0 = _mm256_add_epi64(ev0, _mm256_mul_epi32(uk, cvec[2 * k]));
                od0 = _mm256_add_epi64(od0, _mm256_mul_epi32(uk_od, cvec[2 * k]));
                od1 = _mm256_add_epi64(od1, _mm256_mul_epi32(uk, cvec[2 * k + 1]));
                k += 1;
            }
            if 2 * k < order {
                let uk = _mm256_loadu_si256(s.add(i - 2 * k - 1).cast());
                let uk_od = _mm256_srli_epi64::<32>(uk);
                ev1 = _mm256_add_epi64(ev1, _mm256_mul_epi32(uk_od, cvec[2 * k - 1]));
                ev0 = _mm256_add_epi64(ev0, _mm256_mul_epi32(uk, cvec[2 * k]));
                od0 = _mm256_add_epi64(od0, _mm256_mul_epi32(uk_od, cvec[2 * k]));
            } else {
                let last = _mm256_loadu_si256(s.add(i - order).cast());
                ev1 = _mm256_add_epi64(ev1, _mm256_mul_epi32(last, cvec[order - 1]));
            }
            let acc_ev = _mm256_add_epi64(ev0, ev1);
            let acc_od = _mm256_add_epi64(od0, od1);
            let pred_ev = _mm256_sub_epi64(
                _mm256_srl_epi64(_mm256_add_epi64(acc_ev, bias), sh),
                shifted_bias,
            );
            let pred_od = _mm256_sub_epi64(
                _mm256_srl_epi64(_mm256_add_epi64(acc_od, bias), sh),
                shifted_bias,
            );

            let cur = _mm256_loadu_si256(s.add(i).cast());
            let sign_cur = _mm256_srai_epi32::<31>(cur);
            let cur_ev = _mm256_blend_epi32::<0xaa>(cur, _mm256_slli_epi64::<32>(sign_cur));
            let cur_od = _mm256_blend_epi32::<0xaa>(_mm256_srli_epi64::<32>(cur), sign_cur);

            let res_ev = _mm256_sub_epi64(cur_ev, pred_ev);
            let res_od = _mm256_sub_epi64(cur_od, pred_od);
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(res_ev, max_valid));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(min_valid, res_ev));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(res_od, max_valid));
            overflow = _mm256_or_si256(overflow, _mm256_cmpgt_epi64(min_valid, res_od));

            let packed = _mm256_blend_epi32::<0xaa>(res_ev, _mm256_slli_epi64::<32>(res_od));
            _mm256_storeu_si256(o.add(i).cast(), packed);
            i += 8;
        }
    }
    if _mm256_testz_si256(overflow, overflow) == 0 {
        return false;
    }
    while i < n {
        let mut pred = 0i64;
        for j in 0..order {
            pred += i64::from(model.coeff[j]) * i64::from(samples[i - j - 1]);
        }
        let value = i64::from(samples[i]) - (pred >> shift);
        if value < -i64::from(i32::MAX) || value > i64::from(i32::MAX) {
            return false;
        }
        output[i] = value as i32;
        i += 1;
    }
    true
}

/// Converts signed residuals `buf[predictor..]` into zigzag-folded `u32` bit
/// patterns in-place, and computes `(sum, or)` for each finest-level partition
/// of width `base_size` in a single AVX2 sweep.
pub(super) fn fold_in_place_and_stats_avx2(
    buf: &mut [i32],
    predictor: usize,
    base_size: usize,
    leaf_sums: &mut [u64],
    leaf_ors: &mut [u32],
) {
    assert!(std::is_x86_feature_detected!("avx2"));
    assert_eq!(leaf_sums.len(), leaf_ors.len());
    assert_eq!(leaf_sums.len() * base_size, buf.len());
    assert!(predictor < base_size);
    // SAFETY: AVX2 support and exact partition geometry verified above.
    unsafe {
        fold_in_place_and_stats_avx2_inner(buf, predictor, base_size, leaf_sums, leaf_ors);
    }
}

#[target_feature(enable = "avx2")]
unsafe fn fold_in_place_and_stats_avx2_inner(
    buf: &mut [i32],
    predictor: usize,
    base_size: usize,
    leaf_sums: &mut [u64],
    leaf_ors: &mut [u32],
) {
    let ptr = buf.as_mut_ptr();
    let zero = _mm256_setzero_si256();
    let count = leaf_sums.len();
    for p in 0..count {
        let start = if p == 0 { predictor } else { p * base_size };
        let end = (p + 1) * base_size;
        let mut i = start;
        let mut or_v = _mm256_setzero_si256();
        let mut sum_lo = _mm256_setzero_si256();
        let mut sum_hi = _mm256_setzero_si256();
        // SAFETY: `start <= i` and `i + 8 <= end <= buf.len()`.
        unsafe {
            while i + 8 <= end {
                let r = _mm256_loadu_si256(ptr.add(i).cast());
                let f = _mm256_xor_si256(_mm256_slli_epi32::<1>(r), _mm256_srai_epi32::<31>(r));
                _mm256_storeu_si256(ptr.add(i).cast(), f);
                or_v = _mm256_or_si256(or_v, f);
                sum_lo = _mm256_add_epi64(sum_lo, _mm256_unpacklo_epi32(f, zero));
                sum_hi = _mm256_add_epi64(sum_hi, _mm256_unpackhi_epi32(f, zero));
                i += 8;
            }
        }
        let sum_v = _mm256_add_epi64(sum_lo, sum_hi);
        let sum128 = _mm_add_epi64(
            _mm256_castsi256_si128(sum_v),
            _mm256_extracti128_si256::<1>(sum_v),
        );
        let mut sum = (_mm_cvtsi128_si64(sum128) as u64)
            + (_mm_cvtsi128_si64(_mm_srli_si128::<8>(sum128)) as u64);
        let or128 = _mm_or_si128(
            _mm256_castsi256_si128(or_v),
            _mm256_extracti128_si256::<1>(or_v),
        );
        let or64 = _mm_or_si128(or128, _mm_srli_si128::<8>(or128));
        let or32 = _mm_or_si128(or64, _mm_srli_si128::<4>(or64));
        let mut combined = _mm_cvtsi128_si32(or32) as u32;
        while i < end {
            let r = buf[i];
            let f = ((r as u32) << 1) ^ ((r >> 31) as u32);
            buf[i] = f as i32;
            sum += u64::from(f);
            combined |= f;
            i += 1;
        }
        leaf_sums[p] = sum;
        leaf_ors[p] = combined;
    }
}

/// Evaluates all partitions of a single `(order, method)` inside one AVX2
/// region so per-partition calls inline directly with zero `vzeroupper` or
/// feature-detection overhead, and avoids `sum / len` division on power-of-2 sizes.
#[allow(clippy::too_many_arguments)]
pub(super) fn eval_order_avx2(
    folded: &[i32],
    predictor: usize,
    order: u8,
    method: u8,
    sums: &[u64],
    ors: &[u32],
    lb: u64,
    best_bits: u64,
    beats_if_equal: bool,
    trial: &mut [Partition],
) -> Option<u64> {
    assert!(std::is_x86_feature_detected!("avx2"));
    let count = 1usize << order;
    assert_eq!(sums.len(), count);
    assert_eq!(ors.len(), count);
    assert_eq!(trial.len(), count);
    assert_eq!(folded.len() & (count - 1), 0);
    // SAFETY: AVX2 support and exact partition geometry verified above.
    unsafe {
        eval_order_avx2_inner(
            folded,
            predictor,
            order,
            method,
            sums,
            ors,
            lb,
            best_bits,
            beats_if_equal,
            trial,
        )
    }
}

#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn eval_order_avx2_inner(
    folded: &[i32],
    predictor: usize,
    order: u8,
    method: u8,
    sums: &[u64],
    ors: &[u32],
    lb: u64,
    best_bits: u64,
    beats_if_equal: bool,
    trial: &mut [Partition],
) -> Option<u64> {
    let n = folded.len();
    let count = 1usize << order;
    let size = n >> order;
    let pow2 = size.is_power_of_two();
    let size_shift = size.trailing_zeros();
    let size_u64 = size as u64;
    let max_k = if method == 0 { 14u8 } else { 30u8 };
    let param_bits = 4 + u64::from(method);

    let mut remaining_lb = lb;
    let mut bits = 0u64;

    for p in 0..count {
        let start = if p == 0 { predictor } else { p * size };
        let end = (p + 1) * size;
        let len = (end - start) as u64;
        let s = sums[p];
        let c = ors[p];
        let p_lb = if p == 0 || !pow2 {
            part_lower_bound(s, c, len, max_k)
        } else {
            part_lower_bound_pow2(s, c, size_u64, size_shift, max_k)
        } + param_bits;
        remaining_lb -= p_lb;

        let part = &folded[start..end];
        let (cost, param) = if c == 0 {
            if 5 < len {
                (5, Partition { k: 255, width: 0 })
            } else {
                (len, Partition { k: 0, width: 0 })
            }
        } else {
            let mean = if p != 0 && pow2 {
                s >> size_shift
            } else {
                s / len
            };
            let k0 = (63 - mean.max(1).leading_zeros()).min(u32::from(max_k)) as u8;
            let k_lo = k0.saturating_sub(1);
            let k_hi = (k0 + 1).min(max_k);
            let (s_lo, s_mid, s_hi) = if k0 == 0 {
                let s1 = unsafe { sum_shifted_1_inline(part, c, 1) };
                (s, s, s1)
            } else if k_lo == 0 {
                let (_, s1, s2) = unsafe { sum_shifted_3_inline(part, c, 0, k0, k_hi) };
                (s, s1, s2)
            } else {
                unsafe { sum_shifted_3_inline(part, c, k_lo, k0, k_hi) }
            };
            let c_lo = s_lo + len * (u64::from(k_lo) + 1);
            let c_mid = s_mid + len * (u64::from(k0) + 1);
            let c_hi = s_hi + len * (u64::from(k_hi) + 1);

            let (k, best) = if k_lo < k0 && c_lo <= c_mid {
                let mut k = k_lo;
                let mut best = c_lo;
                while k > 0 {
                    let next_s = if k == 1 {
                        s
                    } else {
                        unsafe { sum_shifted_1_inline(part, c, k - 1) }
                    };
                    let next = next_s + len * u64::from(k);
                    if next > best {
                        break;
                    }
                    k -= 1;
                    best = next;
                }
                (k, best)
            } else if k_hi > k0 && c_hi < c_mid {
                let mut k = k_hi;
                let mut best = c_hi;
                while k < max_k {
                    let next =
                        unsafe { sum_shifted_1_inline(part, c, k + 1) } + len * (u64::from(k) + 2);
                    if next >= best {
                        break;
                    }
                    k += 1;
                    best = next;
                }
                (k, best)
            } else {
                (k0, c_mid)
            };
            let width = (32 - c.leading_zeros()) as u8;
            let escape = 5 + len * u64::from(width);
            if width <= 31 && escape < best {
                (escape, Partition { k: 255, width })
            } else {
                (best, Partition { k, width: 0 })
            }
        };

        bits += cost + param_bits;
        trial[p] = param;
        let total_lb = bits + remaining_lb;
        if total_lb > best_bits || (total_lb == best_bits && !beats_if_equal) {
            return None;
        }
    }
    if bits < best_bits || (bits == best_bits && beats_if_equal) {
        Some(bits)
    } else {
        None
    }
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_3_inline(
    folded: &[i32],
    combined: u32,
    k0: u8,
    k1: u8,
    k2: u8,
) -> (u64, u64, u64) {
    let max_per_lane = u64::from(combined >> k0) * (folded.len().div_ceil(8) as u64);
    if max_per_lane <= u64::from(u32::MAX) {
        unsafe { sum_shifted_3_u32_avx2(folded, k0, k1, k2) }
    } else {
        unsafe { sum_shifted_3_u64_avx2(folded, k0, k1, k2) }
    }
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_1_inline(folded: &[i32], combined: u32, k: u8) -> u64 {
    let max_per_lane = u64::from(combined >> k) * (folded.len().div_ceil(8) as u64);
    if max_per_lane <= u64::from(u32::MAX) {
        unsafe { sum_shifted_1_u32_avx2(folded, k) }
    } else {
        unsafe { sum_shifted_1_u64_avx2(folded, k) }
    }
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn hsum_u32x8(v: __m256i) -> u64 {
    let zero = _mm256_setzero_si256();
    let s = _mm256_add_epi64(
        _mm256_unpacklo_epi32(v, zero),
        _mm256_unpackhi_epi32(v, zero),
    );
    let s128 = _mm_add_epi64(_mm256_castsi256_si128(s), _mm256_extracti128_si256::<1>(s));
    (_mm_cvtsi128_si64(s128) as u64) + (_mm_cvtsi128_si64(_mm_srli_si128::<8>(s128)) as u64)
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_3_u32_avx2(folded: &[i32], k0: u8, k1: u8, k2: u8) -> (u64, u64, u64) {
    let n = folded.len();
    let ptr = folded.as_ptr();
    let sh0 = _mm_cvtsi32_si128(i32::from(k0));
    let sh1 = _mm_cvtsi32_si128(i32::from(k1));
    let sh2 = _mm_cvtsi32_si128(i32::from(k2));
    let mut a0 = _mm256_setzero_si256();
    let mut a1 = _mm256_setzero_si256();
    let mut a2 = _mm256_setzero_si256();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(ptr.add(i).cast());
            a0 = _mm256_add_epi32(a0, _mm256_srl_epi32(v, sh0));
            a1 = _mm256_add_epi32(a1, _mm256_srl_epi32(v, sh1));
            a2 = _mm256_add_epi32(a2, _mm256_srl_epi32(v, sh2));
            i += 8;
        }
    }
    let mut s0 = unsafe { hsum_u32x8(a0) };
    let mut s1 = unsafe { hsum_u32x8(a1) };
    let mut s2 = unsafe { hsum_u32x8(a2) };
    while i < n {
        let v = folded[i] as u32;
        s0 += u64::from(v >> k0);
        s1 += u64::from(v >> k1);
        s2 += u64::from(v >> k2);
        i += 1;
    }
    (s0, s1, s2)
}

#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_3_u64_avx2(folded: &[i32], k0: u8, k1: u8, k2: u8) -> (u64, u64, u64) {
    let n = folded.len();
    let ptr = folded.as_ptr();
    let zero = _mm256_setzero_si256();
    let sh0 = _mm_cvtsi32_si128(i32::from(k0));
    let sh1 = _mm_cvtsi32_si128(i32::from(k1));
    let sh2 = _mm_cvtsi32_si128(i32::from(k2));
    let mut a0 = _mm256_setzero_si256();
    let mut a1 = _mm256_setzero_si256();
    let mut a2 = _mm256_setzero_si256();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(ptr.add(i).cast());
            let v0 = _mm256_srl_epi32(v, sh0);
            let v1 = _mm256_srl_epi32(v, sh1);
            let v2 = _mm256_srl_epi32(v, sh2);
            a0 = _mm256_add_epi64(
                a0,
                _mm256_add_epi64(
                    _mm256_unpacklo_epi32(v0, zero),
                    _mm256_unpackhi_epi32(v0, zero),
                ),
            );
            a1 = _mm256_add_epi64(
                a1,
                _mm256_add_epi64(
                    _mm256_unpacklo_epi32(v1, zero),
                    _mm256_unpackhi_epi32(v1, zero),
                ),
            );
            a2 = _mm256_add_epi64(
                a2,
                _mm256_add_epi64(
                    _mm256_unpacklo_epi32(v2, zero),
                    _mm256_unpackhi_epi32(v2, zero),
                ),
            );
            i += 8;
        }
    }
    let hsum64 = |v: __m256i| -> u64 {
        let s128 = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        (_mm_cvtsi128_si64(s128) as u64) + (_mm_cvtsi128_si64(_mm_srli_si128::<8>(s128)) as u64)
    };
    let mut s0 = hsum64(a0);
    let mut s1 = hsum64(a1);
    let mut s2 = hsum64(a2);
    while i < n {
        let v = folded[i] as u32;
        s0 += u64::from(v >> k0);
        s1 += u64::from(v >> k1);
        s2 += u64::from(v >> k2);
        i += 1;
    }
    (s0, s1, s2)
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_1_u32_avx2(folded: &[i32], k: u8) -> u64 {
    let n = folded.len();
    let ptr = folded.as_ptr();
    let sh = _mm_cvtsi32_si128(i32::from(k));
    let mut a0 = _mm256_setzero_si256();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_loadu_si256(ptr.add(i).cast());
            a0 = _mm256_add_epi32(a0, _mm256_srl_epi32(v, sh));
            i += 8;
        }
    }
    let mut s = unsafe { hsum_u32x8(a0) };
    while i < n {
        s += u64::from((folded[i] as u32) >> k);
        i += 1;
    }
    s
}

#[target_feature(enable = "avx2")]
unsafe fn sum_shifted_1_u64_avx2(folded: &[i32], k: u8) -> u64 {
    let n = folded.len();
    let ptr = folded.as_ptr();
    let zero = _mm256_setzero_si256();
    let sh = _mm_cvtsi32_si128(i32::from(k));
    let mut a0 = _mm256_setzero_si256();
    let mut i = 0usize;
    // SAFETY: `i + 8 <= n`.
    unsafe {
        while i + 8 <= n {
            let v = _mm256_srl_epi32(_mm256_loadu_si256(ptr.add(i).cast()), sh);
            a0 = _mm256_add_epi64(
                a0,
                _mm256_add_epi64(
                    _mm256_unpacklo_epi32(v, zero),
                    _mm256_unpackhi_epi32(v, zero),
                ),
            );
            i += 8;
        }
    }
    let s128 = _mm_add_epi64(
        _mm256_castsi256_si128(a0),
        _mm256_extracti128_si256::<1>(a0),
    );
    let mut s =
        (_mm_cvtsi128_si64(s128) as u64) + (_mm_cvtsi128_si64(_mm_srli_si128::<8>(s128)) as u64);
    while i < n {
        s += u64::from((folded[i] as u32) >> k);
        i += 1;
    }
    s
}
