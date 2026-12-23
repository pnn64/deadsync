//! Single-precision inverse MDCT with the libvorbis 1.3.7 operation order.
//!
//! The butterfly and rotation schedule is adapted from Xiph.Org's mdct.c
//! (Copyright 1994–2009 Xiph.Org Foundation). See COPYING.Xiph.

use crate::{Error, reserve};
use core::ops::{Add, Mul, Neg, Sub};

#[cfg(target_arch = "x86_64")]
#[path = "transform_wide.rs"]
mod wide;
#[cfg(target_arch = "x86_64")]
pub(crate) use wide::WideImdct;

const COS_PI_8: f32 = 0.923_879_5;
const COS_PI_4: f32 = core::f32::consts::FRAC_1_SQRT_2;
const SIN_PI_8: f32 = 0.382_683_43;

/// One sample, or several that take part in separate butterflies.
trait Sample:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Neg<Output = Self>
{
    fn splat(value: f32) -> Self;
}
impl Sample for f32 {
    #[inline(always)]
    fn splat(value: f32) -> Self {
        value
    }
}

pub(crate) struct ReferenceImdct {
    size: usize,
    twiddle: Vec<[f32; 2]>,
    butterfly_twiddle: Vec<[f32; 2]>,
    final_rotations: FinalRotations,
}

enum FinalRotations {
    Scalar(Vec<FinalRotation>),
    #[cfg(target_arch = "x86_64")]
    Vector(Vec<FinalRotationBatch>),
}

#[derive(Clone, Copy)]
struct FinalRotation {
    pairs: [u16; 2],
    reverse: [f32; 2],
    forward: [f32; 2],
    backward: [f32; 2],
}

impl FinalRotation {
    fn new(n: usize, i: usize) -> Self {
        let reversed = i.reverse_bits() >> (usize::BITS - (n / 2).trailing_zeros());
        let complement = (n / 2 - 1) ^ reversed;
        let angle = reference_angle(n, 4 * i + 2);
        let first = reference_angle(2 * n, 2 * i + 1);
        let last = reference_angle(2 * n, 2 * (n / 4 - 1 - i) + 1);
        Self {
            pairs: [((complement - 1) / 2) as u16, (reversed / 2) as u16],
            reverse: [(angle.cos() * 0.5) as f32, (-angle.sin() * 0.5) as f32],
            forward: [first.cos() as f32, first.sin() as f32],
            backward: [last.cos() as f32, last.sin() as f32],
        }
    }
}

impl FinalRotations {
    fn new(n: usize) -> Result<Self, Error> {
        let rotations = (0..n / 8).map(|i| FinalRotation::new(n, i));
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            let mut rotations = rotations;
            let mut batches = Vec::new();
            reserve(&mut batches, n / 32)?;
            for _ in 0..n / 32 {
                let lanes: [FinalRotation; 4] = std::array::from_fn(|_| rotations.next().unwrap());
                batches.push(FinalRotationBatch {
                    left: lanes.map(|p| p.pairs[0]),
                    right: lanes.map(|p| p.pairs[1]),
                    reverse: lanes.map(|p| p.reverse),
                    forward: lanes.map(|p| p.forward),
                    backward: lanes.map(|p| p.backward),
                });
            }
            return Ok(Self::Vector(batches));
        }
        let mut weights = Vec::new();
        reserve(&mut weights, n / 8)?;
        weights.extend(rotations);
        Ok(Self::Scalar(weights))
    }

    #[allow(unsafe_code)]
    fn apply(&self, pairs: &[[f32; 2]], start: &mut [f32], right_scratch: &mut [f32]) {
        match self {
            Self::Scalar(weights) => apply_scalar_rotations(weights, pairs, start, right_scratch),
            #[cfg(target_arch = "x86_64")]
            Self::Vector(batches) => {
                assert_eq!(pairs.len(), batches.len() * 8);
                // SAFETY: new() constructs this variant only on AVX2 and
                // creates pair indices for exactly eight pairs per batch.
                // The length check above makes every gathered pair readable.
                unsafe { rotation_avx2::apply(batches, pairs, start, right_scratch) };
            }
        }
    }
}

fn apply_scalar_rotations(
    weights: &[FinalRotation],
    pairs: &[[f32; 2]],
    start: &mut [f32],
    right_scratch: &mut [f32],
) {
    let quarter = start.len();
    let (low_start, high_start) = start.split_at_mut(quarter / 2);
    let (low_right, high_right) = right_scratch.split_at_mut(quarter / 2);
    let starts = low_start.iter_mut().zip(high_start.iter_mut().rev());
    let rights = low_right.iter_mut().zip(high_right.iter_mut().rev());
    for (((low_start, high_start), (low_right, high_right)), weights) in
        starts.zip(rights).zip(weights)
    {
        let [left, right] = weights.pairs.map(usize::from);
        // Only two quarters are independent, so mirror those once all
        // butterflies are read.
        [*high_start, *low_right, *low_start, *high_right] = rotate_pair(
            pairs[left],
            pairs[right],
            weights.reverse,
            weights.forward,
            weights.backward,
        );
    }
}

/// Combine two mirrored pairs and rotate the results for the outer quarters.
#[inline(always)]
fn rotate_pair<T: Sample>(
    [left_real, left_imag]: [T; 2],
    [right_real, right_imag]: [T; 2],
    reverse: [T; 2],
    forward: [T; 2],
    backward: [T; 2],
) -> [T; 4] {
    let half = T::splat(0.5);
    let [cos, sin] = reverse;
    let real = left_real + right_real;
    let imag = left_imag - right_imag;
    let even = real * cos + imag * sin;
    let odd = real * sin - imag * cos;
    let real = (left_imag + right_imag) * half;
    let imag = (left_real - right_real) * half;

    let (a, b) = (real + even, imag + odd);
    let [cos, sin] = forward;
    let first = a * sin - b * cos;
    let second = -(a * cos + b * sin);
    let (a, b) = (real - even, odd - imag);
    let [cos, sin] = backward;
    [first, second, a * sin - b * cos, -(a * cos + b * sin)]
}

#[cfg(target_arch = "x86_64")]
struct FinalRotationBatch {
    left: [u16; 4],
    right: [u16; 4],
    reverse: [[f32; 2]; 4],
    forward: [[f32; 2]; 4],
    backward: [[f32; 2]; 4],
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod rotation_avx2 {
    use super::FinalRotationBatch;
    use core::arch::x86_64::*;

    #[target_feature(enable = "avx2")]
    #[inline]
    fn load_pairs(pairs: &[[f32; 2]], offsets: [u16; 4]) -> __m256 {
        // SAFETY: FinalRotations validates the block length for the generated
        // offsets. Each packed pair is eight bytes and gather allows unaligned
        // access. The cast keeps both sample bit patterns intact.
        unsafe {
            let indices = _mm_cvtepu16_epi32(_mm_loadl_epi64(offsets.as_ptr().cast()));
            _mm256_castsi256_ps(_mm256_i32gather_epi64::<8>(pairs.as_ptr().cast(), indices))
        }
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn products(values: __m256, weights: &[[f32; 2]; 4]) -> [__m256; 2] {
        // SAFETY: the weights contain eight contiguous f32 values.
        let weights = unsafe { _mm256_loadu_ps(weights.as_ptr().cast()) };
        [
            _mm256_mul_ps(_mm256_moveldup_ps(values), weights),
            _mm256_mul_ps(
                _mm256_movehdup_ps(values),
                _mm256_permute_ps::<0xb1>(weights),
            ),
        ]
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn rotate(values: __m256, weights: &[[f32; 2]; 4]) -> (__m128, __m128) {
        let [a, b] = products(values, weights);
        let negated_sum = _mm256_xor_ps(_mm256_add_ps(a, b), _mm256_set1_ps(-0.0));
        let rotated = _mm256_blend_ps::<0xaa>(negated_sum, _mm256_sub_ps(a, b));
        let lo = _mm256_castps256_ps128(rotated);
        let hi = _mm256_extractf128_ps::<1>(rotated);
        (
            _mm_shuffle_ps::<0xdd>(lo, hi),
            _mm_shuffle_ps::<0x88>(lo, hi),
        )
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn apply(
        batches: &[FinalRotationBatch],
        pairs: &[[f32; 2]],
        start: &mut [f32],
        right: &mut [f32],
    ) {
        let (low_start, high_start) = start.split_at_mut(start.len() / 2);
        let (low_right, high_right) = right.split_at_mut(right.len() / 2);
        let starts = low_start
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(high_start.as_chunks_mut::<4>().0.iter_mut().rev());
        let rights = low_right
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(high_right.as_chunks_mut::<4>().0.iter_mut().rev());
        for (((low_start, high_start), (low_right, high_right)), batch) in
            starts.zip(rights).zip(batches)
        {
            let left = load_pairs(pairs, batch.left);
            let right = load_pairs(pairs, batch.right);
            let add = _mm256_add_ps(left, right);
            let sub = _mm256_sub_ps(left, right);
            let values = _mm256_blend_ps::<0xaa>(add, sub);
            let [a, b] = products(values, &batch.reverse);
            let rotation = _mm256_blend_ps::<0xaa>(_mm256_add_ps(a, b), _mm256_sub_ps(a, b));
            let midpoint = _mm256_mul_ps(
                _mm256_permute_ps::<0xb1>(_mm256_blend_ps::<0xaa>(sub, add)),
                _mm256_set1_ps(0.5),
            );
            let forward = _mm256_add_ps(midpoint, rotation);
            let backward = _mm256_blend_ps::<0xaa>(
                _mm256_sub_ps(midpoint, rotation),
                _mm256_sub_ps(rotation, midpoint),
            );
            let (first, second) = rotate(forward, &batch.forward);
            let (third, fourth) = rotate(backward, &batch.backward);
            // SAFETY: each store writes exactly one unaligned four-float group.
            unsafe {
                _mm_storeu_ps(low_start.as_mut_ptr(), third);
                _mm_storeu_ps(
                    high_start.as_mut_ptr(),
                    _mm_shuffle_ps::<0x1b>(first, first),
                );
                _mm_storeu_ps(low_right.as_mut_ptr(), second);
                _mm_storeu_ps(
                    high_right.as_mut_ptr(),
                    _mm_shuffle_ps::<0x1b>(fourth, fourth),
                );
            }
        }
    }
}

impl ReferenceImdct {
    pub(crate) fn new(n: usize) -> Result<Self, Error> {
        if !(64..=8192).contains(&n) || !n.is_power_of_two() {
            return Err(Error::Invalid("MDCT block size"));
        }
        let mut twiddle = Vec::new();
        let mut butterfly_twiddle = Vec::new();
        reserve(&mut twiddle, n / 4)?;
        reserve(&mut butterfly_twiddle, n / 4)?;
        for i in 0..n / 4 {
            let angle = reference_angle(n, 4 * i);
            twiddle.push([angle.cos() as f32, -angle.sin() as f32]);
        }
        let final_rotations = FinalRotations::new(n)?;
        let mut width = n / 2;
        let mut step = 2;
        while width > 32 {
            butterfly_twiddle.extend(twiddle.iter().step_by(step).rev().copied());
            width /= 2;
            step *= 2;
        }
        Ok(Self {
            size: n,
            twiddle,
            butterfly_twiddle,
            final_rotations,
        })
    }

    pub(crate) fn inverse(&self, spectrum: &[f32], output: &mut [f32]) -> Result<(), Error> {
        let half = self.size / 2;
        let quarter = self.size / 4;
        if spectrum.len() != half || output.len() != self.size {
            return Err(Error::Invalid("MDCT buffer length"));
        }

        // Use the middle quarters as butterfly scratch so the rotations can
        // write their independent samples directly to the outer quarters.
        let (start, rest) = output.split_at_mut(quarter);
        let (transform, right) = rest.split_at_mut(half);
        let (odd, even) = transform.split_at_mut(quarter);
        let (even_weights, odd_weights) = self.twiddle.split_at(quarter / 2);
        let odd = odd.as_chunks_mut::<4>().0.iter_mut().rev();
        let even = even.as_chunks_mut::<4>().0;
        let weights = odd_weights
            .as_chunks::<2>()
            .0
            .iter()
            .zip(even_weights.as_chunks::<2>().0.iter().rev());
        for (((bins, odd), even), (odd_weights, even_weights)) in spectrum
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(odd)
            .zip(even)
            .zip(weights)
        {
            let [[a, b], [c, d]] = *odd_weights;
            *odd = [
                -bins[3] * d - bins[1] * c,
                bins[1] * d - bins[3] * c,
                -bins[7] * b - bins[5] * a,
                bins[5] * b - bins[7] * a,
            ];
            let [[a, b], [c, d]] = *even_weights;
            *even = [
                bins[4] * d + bins[6] * c,
                bins[4] * c - bins[6] * d,
                bins[0] * b + bins[2] * a,
                bins[0] * a - bins[2] * b,
            ];
        }

        self.butterflies(transform);

        self.final_rotations
            .apply(transform.as_chunks::<2>().0, start, right);
        let (left, center) = transform.split_at_mut(quarter);
        for (destination, &value) in left.iter_mut().zip(start.iter().rev()) {
            *destination = -value;
        }
        for (destination, &value) in center.iter_mut().zip(right.iter().rev()) {
            *destination = value;
        }
        Ok(())
    }
    #[allow(unsafe_code)]
    fn butterflies(&self, transform: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: runtime detection includes OS support for the SIMD state.
            unsafe { self.butterflies_avx(transform) };
            return;
        }
        self.butterflies_portable(transform);
    }

    #[inline]
    fn butterflies_portable(&self, transform: &mut [f32]) {
        let mut width = transform.len();
        let mut stages = self.butterfly_twiddle.as_slice();
        while width > 32 {
            let (twiddles, remaining) = stages.split_at(width / 4);
            for group in transform.chunks_exact_mut(width) {
                let (first, second) = group.split_at_mut(width / 2);
                for ((a, b), &[cos, sin]) in first
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(second.as_chunks_mut::<2>().0)
                    .zip(twiddles)
                {
                    let real = b[0] - a[0];
                    let imag = b[1] - a[1];
                    b[0] += a[0];
                    b[1] += a[1];
                    *a = [imag * sin + real * cos, imag * cos - real * sin];
                }
            }
            width /= 2;
            stages = remaining;
        }
        for block in transform.as_chunks_mut::<32>().0 {
            butterfly32(block);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[target_feature(enable = "avx")]
    fn butterflies_avx(&self, transform: &mut [f32]) {
        use core::arch::x86_64::*;
        let mut width = transform.len();
        let mut stages = self.butterfly_twiddle.as_slice();
        while width > 32 {
            let (twiddles, remaining) = stages.split_at(width / 4);
            let twiddles = twiddles.as_chunks::<4>().0;
            for group in transform.chunks_exact_mut(width) {
                let (first, second) = group.split_at_mut(width / 2);
                for ((first, second), weights) in first
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip(second.as_chunks_mut::<8>().0)
                    .zip(twiddles)
                {
                    // SAFETY: both input groups and four pairs of weights
                    // contain eight floats. The load/store allow unaligned data.
                    // Keep separate multiplies and adds to match libvorbis.
                    unsafe {
                        let a = _mm256_loadu_ps(first.as_ptr());
                        let b = _mm256_loadu_ps(second.as_ptr());
                        let w = _mm256_loadu_ps(weights.as_ptr().cast::<f32>());
                        let delta = _mm256_sub_ps(b, a);
                        let real = _mm256_mul_ps(_mm256_moveldup_ps(delta), w);
                        let imag =
                            _mm256_mul_ps(_mm256_movehdup_ps(delta), _mm256_permute_ps::<0xb1>(w));
                        let even = _mm256_add_ps(imag, real);
                        let odd = _mm256_sub_ps(imag, real);
                        _mm256_storeu_ps(first.as_mut_ptr(), _mm256_blend_ps::<0xaa>(even, odd));
                        _mm256_storeu_ps(second.as_mut_ptr(), _mm256_add_ps(b, a));
                    }
                }
            }
            width /= 2;
            stages = remaining;
        }
        for block in transform.as_chunks_mut::<32>().0 {
            butterfly32_avx(block);
        }
    }
}

#[cfg(target_env = "msvc")]
fn reference_angle(divisor: usize, multiple: usize) -> f64 {
    // The pinned MSVC build uses os.h's float-valued M_PI fallback.
    f64::from((core::f32::consts::PI / divisor as f32) * multiple as f32)
}

#[cfg(not(target_env = "msvc"))]
fn reference_angle(divisor: usize, multiple: usize) -> f64 {
    (core::f64::consts::PI / divisor as f64) * multiple as f64
}

#[inline(always)]
fn butterfly8<T: Sample>(values: &mut [T; 8]) {
    let [a, b, c, d, e, f, g, h] = *values;
    let even_sum = g + c;
    let even_delta = g - c;
    let other_sum = e + a;
    let other_delta = e - a;
    let odd_delta = f - b;
    let last_delta = h - d;
    let odd_sum = f + b;
    let last_sum = h + d;
    *values = [
        even_delta + odd_delta,
        last_delta - other_delta,
        even_delta - odd_delta,
        last_delta + other_delta,
        even_sum - other_sum,
        last_sum - odd_sum,
        even_sum + other_sum,
        last_sum + odd_sum,
    ];
}

#[inline(always)]
fn butterfly16<T: Sample>(values: &mut [T; 16]) {
    let cos_pi_4 = T::splat(COS_PI_4);
    let (low, high) = values.split_at_mut(8);
    for (index, (a, b)) in low
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(high.as_chunks_mut::<2>().0)
        .enumerate()
    {
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let (reverse_x, reverse_y) = (a[0] - b[0], a[1] - b[1]);
        b[0] = b[0] + a[0];
        b[1] = b[1] + a[1];
        *a = match index {
            0 => [
                (reverse_y + reverse_x) * cos_pi_4,
                (reverse_y - reverse_x) * cos_pi_4,
            ],
            1 => [reverse_y, x],
            2 => [(x - y) * cos_pi_4, (x + y) * cos_pi_4],
            _ => [x, y],
        };
    }
    butterfly8(low.try_into().unwrap());
    butterfly8(high.try_into().unwrap());
}

#[inline(always)]
fn butterfly32<T: Sample>(values: &mut [T; 32]) {
    let cos_pi_4 = T::splat(COS_PI_4);
    let cos_pi_8 = T::splat(COS_PI_8);
    let sin_pi_8 = T::splat(SIN_PI_8);
    let (low, high) = values.split_at_mut(16);
    for (i, (a, b)) in low
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(high.as_chunks_mut::<2>().0)
        .enumerate()
    {
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let (reverse_x, reverse_y) = (a[0] - b[0], a[1] - b[1]);
        b[0] = b[0] + a[0];
        b[1] = b[1] + a[1];
        *a = match i {
            0 => [
                reverse_y * sin_pi_8 + reverse_x * cos_pi_8,
                reverse_y * cos_pi_8 - reverse_x * sin_pi_8,
            ],
            1 => [
                (reverse_y + reverse_x) * cos_pi_4,
                (reverse_y - reverse_x) * cos_pi_4,
            ],
            2 => [
                reverse_y * cos_pi_8 + reverse_x * sin_pi_8,
                reverse_y * sin_pi_8 - reverse_x * cos_pi_8,
            ],
            3 => [reverse_y, x],
            4 => [x * sin_pi_8 - y * cos_pi_8, y * sin_pi_8 + x * cos_pi_8],
            5 => [(x - y) * cos_pi_4, (x + y) * cos_pi_4],
            6 => [x * cos_pi_8 - y * sin_pi_8, x * sin_pi_8 + y * cos_pi_8],
            _ => [x, y],
        };
    }
    butterfly16(low.try_into().unwrap());
    butterfly16(high.try_into().unwrap());
}

// SIMD stays within each pair of FFT-8/FFT-16 butterflies and uses the
// same operands and separate multiply/add instructions as the scalar path.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
#[allow(unsafe_code)]
fn butterfly32_avx(values: &mut [f32; 32]) {
    use core::arch::x86_64::*;

    #[target_feature(enable = "avx")]
    fn butterfly8_pair(a: __m256, b: __m256) -> (__m256, __m256) {
        // Process two independent eight-sample blocks, one in each AVX half.
        let low = _mm256_permute2f128_ps::<0x20>(a, b);
        let high = _mm256_permute2f128_ps::<0x31>(a, b);
        let delta = _mm256_permute_ps::<0x4e>(_mm256_sub_ps(high, low));
        let sum = _mm256_permute_ps::<0x4e>(_mm256_add_ps(high, low));
        let a = _mm256_permute_ps::<0x44>(delta);
        let b = _mm256_permute_ps::<0xbb>(delta);
        let lower = _mm256_blend_ps::<0x66>(_mm256_add_ps(a, b), _mm256_sub_ps(a, b));
        let a = _mm256_permute_ps::<0x44>(sum);
        let b = _mm256_permute_ps::<0xee>(sum);
        let upper = _mm256_blend_ps::<0x33>(_mm256_add_ps(a, b), _mm256_sub_ps(a, b));
        (
            _mm256_permute2f128_ps::<0x20>(lower, upper),
            _mm256_permute2f128_ps::<0x31>(lower, upper),
        )
    }

    #[target_feature(enable = "avx")]
    fn butterfly16(a: __m256, b: __m256) -> (__m256, __m256) {
        let fwd = _mm256_sub_ps(b, a);
        let rev = _mm256_sub_ps(a, b);
        // Pairs 0 and 2 combine before multiplying by sqrt(1/2).
        // Pair 1 takes one subtraction in each direction to preserve zero signs.
        let delta = _mm256_blend_ps::<0x03>(fwd, rev);
        let x = _mm256_moveldup_ps(delta);
        let y = _mm256_movehdup_ps(delta);
        let even = _mm256_blend_ps::<0x10>(_mm256_add_ps(y, x), _mm256_sub_ps(x, y));
        let quarter = _mm256_mul_ps(
            _mm256_blend_ps::<0x02>(even, _mm256_sub_ps(y, x)),
            _mm256_set1_ps(COS_PI_4),
        );
        let swapped = _mm256_permute_ps::<0xb1>(_mm256_blend_ps::<0x08>(fwd, rev));
        let rotated = _mm256_blend_ps::<0x33>(fwd, quarter);
        let rotated = _mm256_blend_ps::<0x0c>(rotated, swapped);
        butterfly8_pair(rotated, _mm256_add_ps(b, a))
    }

    #[target_feature(enable = "avx")]
    fn rotate_low(a: __m256, b: __m256) -> __m256 {
        let reverse = _mm256_sub_ps(a, b);
        let x = _mm256_moveldup_ps(reverse);
        let y = _mm256_movehdup_ps(reverse);
        // Pairs 0 and 2 multiply before combining. Pair 1 combines first.
        let (c, s) = (COS_PI_8, SIN_PI_8);
        let xp = _mm256_mul_ps(x, _mm256_setr_ps(c, s, 0.0, 0.0, s, c, 0.0, 0.0));
        let yp = _mm256_mul_ps(y, _mm256_setr_ps(s, c, 0.0, 0.0, c, s, 0.0, 0.0));
        let eighth = _mm256_blend_ps::<0x22>(_mm256_add_ps(yp, xp), _mm256_sub_ps(yp, xp));
        let quarter = _mm256_mul_ps(
            _mm256_blend_ps::<0x08>(_mm256_add_ps(y, x), _mm256_sub_ps(y, x)),
            _mm256_set1_ps(COS_PI_4),
        );
        let diff = _mm256_sub_ps(b, a);
        let swapped = _mm256_permute_ps::<0xb1>(_mm256_blend_ps::<0x80>(diff, reverse));
        _mm256_blend_ps::<0xc0>(_mm256_blend_ps::<0x0c>(eighth, quarter), swapped)
    }

    #[target_feature(enable = "avx")]
    fn rotate_high(a: __m256, b: __m256) -> __m256 {
        let diff = _mm256_sub_ps(b, a);
        let x = _mm256_moveldup_ps(diff);
        let y = _mm256_movehdup_ps(diff);
        let (c, s) = (COS_PI_8, SIN_PI_8);
        let xp = _mm256_mul_ps(x, _mm256_setr_ps(s, c, 0.0, 0.0, c, s, 0.0, 0.0));
        let yp = _mm256_mul_ps(y, _mm256_setr_ps(c, s, 0.0, 0.0, s, c, 0.0, 0.0));
        let sum = _mm256_blend_ps::<0x02>(_mm256_add_ps(xp, yp), _mm256_add_ps(yp, xp));
        let eighth = _mm256_blend_ps::<0x11>(sum, _mm256_sub_ps(xp, yp));
        let quarter = _mm256_mul_ps(
            _mm256_blend_ps::<0x04>(_mm256_add_ps(x, y), _mm256_sub_ps(x, y)),
            _mm256_set1_ps(COS_PI_4),
        );
        _mm256_blend_ps::<0xc0>(_mm256_blend_ps::<0x0c>(eighth, quarter), diff)
    }

    // SAFETY: four eight-float loads/stores cover the entire fixed array.
    unsafe {
        let base = values.as_mut_ptr();
        let a0 = _mm256_loadu_ps(base);
        let a1 = _mm256_loadu_ps(base.add(8));
        let b0 = _mm256_loadu_ps(base.add(16));
        let b1 = _mm256_loadu_ps(base.add(24));
        let (a0_new, a1_new) = butterfly16(rotate_low(a0, b0), rotate_high(a1, b1));
        let (b0_new, b1_new) = butterfly16(_mm256_add_ps(b0, a0), _mm256_add_ps(b1, a1));
        _mm256_storeu_ps(base, a0_new);
        _mm256_storeu_ps(base.add(8), a1_new);
        _mm256_storeu_ps(base.add(16), b0_new);
        _mm256_storeu_ps(base.add(24), b1_new);
    }
}

#[cfg(test)]
mod tests {
    use super::ReferenceImdct;

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx_butterflies_match_the_portable_path_bit_for_bit() {
        if !std::arch::is_x86_feature_detected!("avx") {
            return;
        }
        for size in [64, 128, 256, 512, 1024, 2048, 4096, 8192] {
            let transform = ReferenceImdct::new(size).unwrap();
            let samples: Vec<_> = (0..size / 2)
                .map(|i| ((i as f64 * 0.734).sin() + (i as f64 * 0.307).cos()) as f32)
                .collect();
            let signed_zeros: Vec<_> = (0..size / 2)
                .map(|i| if (i ^ (i >> 3)) & 1 == 0 { 0.0 } else { -0.0 })
                .collect();
            for mut expected in [samples, signed_zeros] {
                let mut actual = expected.clone();
                transform.butterflies_portable(&mut expected);
                transform.butterflies(&mut actual);
                for (&expected, &actual) in expected.iter().zip(&actual) {
                    assert_eq!(expected.to_bits(), actual.to_bits(), "block size {size}");
                }
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_final_rotations_match_the_portable_path_bit_for_bit() {
        use super::{FinalRotation, FinalRotations};
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        for size in [64, 128, 256, 512, 1024, 2048, 4096, 8192] {
            let quarter = size / 4;
            let vector = FinalRotations::new(size).unwrap();
            let scalar = FinalRotations::Scalar(
                (0..size / 8).map(|i| FinalRotation::new(size, i)).collect(),
            );
            let pairs: Vec<_> = (0..quarter)
                .map(|i| match i % 5 {
                    0 => [-0.0, 0.0],
                    1 => [0.0, -0.0],
                    _ => [(i as f32 * 0.734).sin(), (i as f32 * 0.307).cos()],
                })
                .collect();
            let mut expected = vec![0.0; 2 * quarter];
            let mut actual = expected.clone();
            let (start, right) = expected.split_at_mut(quarter);
            scalar.apply(&pairs, start, right);
            let (start, right) = actual.split_at_mut(quarter);
            vector.apply(&pairs, start, right);
            for (&expected, &actual) in expected.iter().zip(&actual) {
                assert_eq!(expected.to_bits(), actual.to_bits(), "block size {size}");
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn wide_transform_matches_the_stepwise_one_bit_for_bit() {
        use super::WideImdct;
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        assert!(WideImdct::new(512).unwrap().is_none());
        for size in [1024, 2048, 4096, 8192] {
            let reference = ReferenceImdct::new(size).unwrap();
            let wide = WideImdct::new(size).unwrap().unwrap();
            let bins = size / 2;
            let zero = |negative| if negative { -0.0f32 } else { 0.0 };
            let mut spectra = vec![
                (0..bins)
                    .map(|i| ((i as f64 * 0.734).sin() + (i as f64 * 0.307).cos()) as f32)
                    .collect::<Vec<_>>(),
                (0..bins).map(|i| zero((i ^ (i >> 3)) & 1 == 0)).collect(),
                (0..bins).map(|i| zero(i % 3 == 0)).collect(),
                vec![0.0; bins],
                vec![-0.0; bins],
                // Equal magnitudes cancel to zero all over the butterflies.
                (0..bins).map(|i| 1.0 - (i / 2 % 2 * 2) as f32).collect(),
                (0..bins)
                    .map(|i| f32::from_bits(1 + i as u32 * 77))
                    .collect(),
            ];
            for i in [0, 1, 2, 3, 6, 7, bins / 2 - 1, bins / 2, bins - 8, bins - 1] {
                let mut impulse = vec![0.0; bins];
                impulse[i] = 0.75;
                spectra.push(impulse);
            }
            for (case, spectrum) in spectra.iter().enumerate() {
                let mut expected = vec![0.0; size];
                let mut actual = vec![f32::NAN; size];
                reference.inverse(spectrum, &mut expected).unwrap();
                wide.inverse(spectrum, &mut actual).unwrap();
                for (i, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
                    assert_eq!(
                        expected.to_bits(),
                        actual.to_bits(),
                        "block size {size}, spectrum {case}, sample {i}"
                    );
                }
            }
            assert!(
                wide.inverse(&spectra[0][1..], &mut vec![0.0; size])
                    .is_err()
            );
        }
    }

    #[test]
    #[ignore = "requires the pinned DEADLIB_LIBVORBIS_ORACLE executable"]
    fn inverse_matches_libvorbis_arithmetic_bit_for_bit() {
        let sizes = [64, 128, 256, 512, 1024, 2048, 4096, 8192];
        let mut input = (sizes.len() as u64).to_le_bytes().to_vec();
        let mut native = Vec::new();
        for size in sizes {
            let spectrum: Vec<_> = (0..size / 2)
                .map(|sample| {
                    let sample = f64::from(sample);
                    ((sample * 0.734).sin() + (sample * 0.307).cos()) as f32
                })
                .collect();
            let mut pcm = vec![0.0; size as usize];
            ReferenceImdct::new(size as usize)
                .unwrap()
                .inverse(&spectrum, &mut pcm)
                .unwrap();
            native.extend(pcm.iter().flat_map(|value| value.to_le_bytes()));
            input.extend((4 + spectrum.len() as u64 * 4).to_le_bytes());
            input.extend((size as u32).to_le_bytes());
            input.extend(spectrum.iter().flat_map(|value| value.to_le_bytes()));
        }
        let path = std::env::temp_dir().join(format!(
            "deadlib-vorbis-reference-imdct-{}.bin",
            std::process::id()
        ));
        std::fs::write(&path, input).unwrap();
        let oracle = std::env::var_os("DEADLIB_LIBVORBIS_ORACLE").expect("set oracle path");
        let reference = std::process::Command::new(oracle)
            .arg("mdct-cases")
            .arg(&path)
            .output()
            .unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(reference.status.success(), "{:?}", reference.stderr);
        assert_eq!(native.len(), reference.stdout.len());
        let difference = native
            .chunks_exact(4)
            .zip(reference.stdout.chunks_exact(4))
            .position(|(actual, expected)| actual != expected);
        if let Some(i) = difference {
            let sample = |bytes: &[u8]| f32::from_le_bytes(bytes[i * 4..][..4].try_into().unwrap());
            panic!(
                "first mismatch at sample {i}: native {} reference {}",
                sample(&native),
                sample(&reference.stdout)
            );
        }
    }
}
