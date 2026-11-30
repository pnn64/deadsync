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
