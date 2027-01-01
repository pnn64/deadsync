use super::{KissCpx, MAXFACTORS};
use crate::x86_intrinsics::*;

pub(super) fn stage_twiddles(
    factors: &[i16; 2 * MAXFACTORS],
    twiddles: &[KissCpx],
    shift: usize,
) -> [Vec<KissCpx>; MAXFACTORS] {
    let mut stride = 1 << shift;
    std::array::from_fn(|stage| {
        let radix = factors[2 * stage] as usize;
        let width = factors[2 * stage + 1] as usize;
        let step = stride;
        stride *= radix;
        if !(3..=5).contains(&radix) || width < 4 || !width.is_multiple_of(4) {
            return Vec::new();
        }
        (1..radix)
            .flat_map(|branch| (0..width).map(move |i| twiddles[i * step * branch]))
            .collect()
    })
}

#[inline]
#[target_feature(enable = "avx")]
fn complex_mul(a: __m256, b: __m256) -> __m256 {
    let real = _mm256_mul_ps(a, _mm256_moveldup_ps(b));
    let imag = _mm256_mul_ps(_mm256_permute_ps::<0xb1>(a), _mm256_movehdup_ps(b));
    _mm256_addsub_ps(real, imag)
}

#[inline]
#[target_feature(enable = "avx")]
fn rotate_right_angle(a: __m256) -> __m256 {
    let negate_imag = _mm256_setr_ps(0.0, -0.0, 0.0, -0.0, 0.0, -0.0, 0.0, -0.0);
    _mm256_xor_ps(_mm256_permute_ps::<0xb1>(a), negate_imag)
}

#[target_feature(enable = "avx")]
pub(super) fn butterfly<const RADIX: usize>(
    output: &mut [KissCpx],
    twiddles: &[KissCpx],
    roots: [KissCpx; 2],
    width: usize,
    groups: usize,
    group_stride: usize,
) {
    debug_assert!((3..=5).contains(&RADIX) && width.is_multiple_of(4));
    let output = &mut output[..(groups - 1) * group_stride + RADIX * width];
    let twiddles = &twiddles[..(RADIX - 1) * width];

    let half = _mm256_set1_ps(0.5);
    let ar = _mm256_set1_ps(roots[0].r);
    let ai = _mm256_set1_ps(roots[0].i);
    let br = _mm256_set1_ps(roots[1].r);
    let bi = _mm256_set1_ps(roots[1].i);
    for group in 0..groups {
        for i in (0..width).step_by(4) {
            // Each load spans four complex values inside one branch. The
            // packed twiddles have the same width as the output branches.
            let base = unsafe { output.as_mut_ptr().add(group * group_stride + i) };
            let load = |branch| unsafe { _mm256_loadu_ps(base.add(branch * width).cast()) };
            let store = |branch, value| unsafe {
                _mm256_storeu_ps(base.add(branch * width).cast(), value);
            };
            let twiddle = |branch: usize| unsafe {
                _mm256_loadu_ps(twiddles.as_ptr().add((branch - 1) * width + i).cast())
            };

            let a = load(0);
            let b = complex_mul(load(1), twiddle(1));
            let c = complex_mul(load(2), twiddle(2));
            if RADIX == 3 {
                let sum = _mm256_add_ps(b, c);
                let mid = _mm256_sub_ps(a, _mm256_mul_ps(half, sum));
                let side = rotate_right_angle(_mm256_mul_ps(_mm256_sub_ps(b, c), ai));
                store(0, _mm256_add_ps(a, sum));
                store(1, _mm256_sub_ps(mid, side));
                store(2, _mm256_add_ps(mid, side));
            } else if RADIX == 4 {
                let d = complex_mul(load(3), twiddle(3));
                let sum_ac = _mm256_add_ps(a, c);
                let diff_ac = _mm256_sub_ps(a, c);
                let sum_bd = _mm256_add_ps(b, d);
                let side = rotate_right_angle(_mm256_sub_ps(b, d));
                store(0, _mm256_add_ps(sum_ac, sum_bd));
                store(1, _mm256_add_ps(diff_ac, side));
                store(2, _mm256_sub_ps(sum_ac, sum_bd));
                store(3, _mm256_sub_ps(diff_ac, side));
            } else {
                let d = complex_mul(load(3), twiddle(3));
                let e = complex_mul(load(4), twiddle(4));
                let sum_be = _mm256_add_ps(b, e);
                let diff_be = _mm256_sub_ps(b, e);
                let sum_cd = _mm256_add_ps(c, d);
                let diff_cd = _mm256_sub_ps(c, d);
                store(0, _mm256_add_ps(a, _mm256_add_ps(sum_be, sum_cd)));

                let mid = _mm256_add_ps(
                    a,
                    _mm256_add_ps(_mm256_mul_ps(sum_be, ar), _mm256_mul_ps(sum_cd, br)),
                );
                let side = rotate_right_angle(_mm256_add_ps(
                    _mm256_mul_ps(diff_be, ai),
                    _mm256_mul_ps(diff_cd, bi),
                ));
                store(1, _mm256_sub_ps(mid, side));
                store(4, _mm256_add_ps(mid, side));

                let mid = _mm256_add_ps(
                    a,
                    _mm256_add_ps(_mm256_mul_ps(sum_be, br), _mm256_mul_ps(sum_cd, ar)),
                );
                let be = _mm256_permute_ps::<0xb1>(_mm256_mul_ps(diff_be, bi));
                let cd = _mm256_permute_ps::<0xb1>(_mm256_mul_ps(diff_cd, ai));
                let side = _mm256_sub_ps(
                    _mm256_blend_ps::<0xaa>(cd, be),
                    _mm256_blend_ps::<0xaa>(be, cd),
                );
                store(2, _mm256_add_ps(mid, side));
                store(3, _mm256_sub_ps(mid, side));
            }
        }
    }
}

/// Bit-exact AVX `m == 1` radix-4 butterfly (processes 2 butterflies = 8 complex points per iteration).
#[target_feature(enable = "avx")]
pub(super) unsafe fn kf_bfly4_m1_avx(fout: &mut [KissCpx], n: usize) {
    let fout = &mut fout[..4 * n];
    let ptr = fout.as_mut_ptr() as *mut f32;
    let sign_mask = _mm256_setr_ps(0.0, 0.0, 0.0, -0.0, 0.0, 0.0, 0.0, -0.0);

    let mut i = 0;
    while i + 2 <= n {
        let p = ptr.add(i * 8);
        let g0 = _mm256_loadu_ps(p);
        let g1 = _mm256_loadu_ps(p.add(8));

        let even01 = _mm256_permute2f128_ps::<0x20>(g0, g1);
        let even23 = _mm256_permute2f128_ps::<0x31>(g0, g1);

        let s = _mm256_add_ps(even01, even23);
        let d = _mm256_sub_ps(even01, even23);

        let lo = _mm256_castpd_ps(_mm256_unpacklo_pd(_mm256_castps_pd(s), _mm256_castps_pd(d)));
        let hi = _mm256_castpd_ps(_mm256_unpackhi_pd(_mm256_castps_pd(s), _mm256_castps_pd(d)));
        let hi_rot = _mm256_xor_ps(_mm256_permute_ps::<0xb4>(hi), sign_mask);

        let out01 = _mm256_add_ps(lo, hi_rot);
        let out23 = _mm256_sub_ps(lo, hi_rot);

        _mm256_storeu_ps(p, _mm256_permute2f128_ps::<0x20>(out01, out23));
        _mm256_storeu_ps(p.add(8), _mm256_permute2f128_ps::<0x31>(out01, out23));
        i += 2;
    }

    if i < n {
        let base = i * 4;
        let a = fout[base];
        let b = fout[base + 1];
        let c = fout[base + 2];
        let d = fout[base + 3];
        let scratch0 = KissCpx::new(a.r - c.r, a.i - c.i);
        let sum02 = KissCpx::new(a.r + c.r, a.i + c.i);
        let scratch1 = KissCpx::new(b.r + d.r, b.i + d.i);
        let diff13 = KissCpx::new(b.r - d.r, b.i - d.i);
        fout[base] = KissCpx::new(sum02.r + scratch1.r, sum02.i + scratch1.i);
        fout[base + 2] = KissCpx::new(sum02.r - scratch1.r, sum02.i - scratch1.i);
        fout[base + 1] = KissCpx::new(scratch0.r + diff13.i, scratch0.i - diff13.r);
        fout[base + 3] = KissCpx::new(scratch0.r - diff13.i, scratch0.i + diff13.r);
    }
}

/// Bit-exact AVX `m == 1` radix-2 butterfly (processes 2 butterflies = 4 complex points per iteration).
#[target_feature(enable = "avx")]
pub(super) unsafe fn kf_bfly2_m1_avx(fout: &mut [KissCpx], n: usize) {
    let fout = &mut fout[..2 * n];
    let ptr = fout.as_mut_ptr() as *mut f32;
    let sign_mask = _mm256_setr_ps(0.0, 0.0, -0.0, -0.0, 0.0, 0.0, -0.0, -0.0);

    let mut i = 0;
    while i + 2 <= n {
        let p = ptr.add(i * 4);
        let v = _mm256_loadu_ps(p);
        let a = _mm256_castpd_ps(_mm256_unpacklo_pd(_mm256_castps_pd(v), _mm256_castps_pd(v)));
        let b = _mm256_castpd_ps(_mm256_unpackhi_pd(_mm256_castps_pd(v), _mm256_castps_pd(v)));
        let out = _mm256_add_ps(a, _mm256_xor_ps(b, sign_mask));
        _mm256_storeu_ps(p, out);
        i += 2;
    }

    if i < n {
        let idx = i * 2;
        let a = fout[idx];
        let b = fout[idx + 1];
        fout[idx] = KissCpx::new(a.r + b.r, a.i + b.i);
        fout[idx + 1] = KissCpx::new(a.r - b.r, a.i - b.i);
    }
}

/// AVX `m == 4` radix-2 butterfly (8 complex points per iteration).
#[target_feature(enable = "avx")]
pub(super) unsafe fn kf_bfly2_m4_avx(fout: &mut [KissCpx], n: usize) {
    let fout = &mut fout[..8 * n];
    let ptr = fout.as_mut_ptr() as *mut f32;
    let tw = std::f32::consts::FRAC_1_SQRT_2;
    let wr = _mm256_setr_ps(1.0, 1.0, tw, tw, 0.0, 0.0, -tw, -tw);
    let wi = _mm256_setr_ps(0.0, 0.0, -tw, -tw, -1.0, -1.0, -tw, -tw);

    for i in 0..n {
        let p = ptr.add(i * 16);
        let a = _mm256_loadu_ps(p);
        let b = _mm256_loadu_ps(p.add(8));
        let real = _mm256_mul_ps(b, wr);
        let imag = _mm256_mul_ps(_mm256_permute_ps::<0xb1>(b), wi);
        let t = _mm256_addsub_ps(real, imag);
        _mm256_storeu_ps(p, _mm256_add_ps(a, t));
        _mm256_storeu_ps(p.add(8), _mm256_sub_ps(a, t));
    }
}
