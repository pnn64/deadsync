//! AVX2 inverse MDCT for the usual long blocks. It performs the operations of
//! `ReferenceImdct` in another order, so that every sample keeps its bits:
//! passes over the block are fused in pairs, and the last butterflies and
//! rotations take eight 32-sample blocks at a time, one in each lane. Like
//! that transform it derives from Xiph.Org's mdct.c. See COPYING.Xiph.

use super::{FinalRotation, Sample, butterfly32, reference_angle, rotate_pair};
use crate::{Error, reserve};
use core::{
    arch::x86_64::*,
    ops::{Add, Mul, Neg, Sub},
};

type Vector = [f32; 8];

pub(crate) struct WideImdct {
    size: usize,
    /// Weights in the order of their use, three vectors for each step. The
    /// first pass has weights for the odd bins, the even bins and the
    /// butterfly. Each fused pair of passes has two for the wider butterflies
    /// and one for the narrower ones.
    weights: Vec<[Vector; 3]>,
    /// The butterfly of width 64, when it has no other pass to fuse with.
    last_weights: Option<[Vector; 4]>,
    rotations: Vec<Rotations>,
}

/// Cosines and sines of `FinalRotation` for eight pairs.
struct Rotations {
    reverse: [Vector; 2],
    forward: [Vector; 2],
    backward: [Vector; 2],
}

impl WideImdct {
    /// None when the block is too short or the CPU lacks AVX2.
    pub(crate) fn new(n: usize) -> Result<Option<Self>, Error> {
        if !(1024..=8192).contains(&n)
            || !n.is_power_of_two()
            || !std::arch::is_x86_feature_detected!("avx2")
        {
            return Ok(None);
        }
        let quarter = n / 4;
        let mut twiddle = Vec::new();
        reserve(&mut twiddle, quarter)?;
        twiddle.extend((0..quarter).map(|i| {
            let angle = reference_angle(n, 4 * i);
            [angle.cos() as f32, -angle.sin() as f32]
        }));
        // Four butterfly weights of a pass, starting at the given pair.
        let butterfly = |width: usize, pair: usize| {
            pairs([0, 1, 2, 3].map(|i| {
                let [cos, sin] = twiddle[n / width * (width / 4 - 1 - pair - i)];
                [cos, -sin]
            }))
        };
        let mut weights = Vec::new();
        reserve(&mut weights, n / 32 + n / 64)?;
        for pair in (0..quarter / 2).step_by(4) {
            // `first_pass` sorts the bins of each vector in these orders.
            let odd = [0, 2, 1, 3].map(|i| twiddle[quarter - 1 - pair - i]);
            let even = [1, 3, 0, 2].map(|i| twiddle[quarter / 2 - 1 - pair - i]);
            weights.push([
                pairs(odd.map(|[cos, sin]| [-cos, sin])),
                pairs(even.map(|[cos, sin]| [cos, -sin])),
                butterfly(n / 2, pair),
            ]);
        }
        let mut width = n / 4;
        while width >= 128 {
            for pair in (0..width / 8).step_by(4) {
                weights.push([
                    butterfly(width, pair),
                    butterfly(width, width / 8 + pair),
                    butterfly(width / 2, pair),
                ]);
            }
            width /= 4;
        }
        let last_weights = (width == 64).then(|| [0, 4, 8, 12].map(|pair| butterfly(64, pair)));

        let blocks = n / 64;
        let mut rotations = Vec::new();
        reserve(&mut rotations, n / 64)?;
        for group in 0..blocks / 16 {
            for step in 0..8 {
                let first = step * blocks + group * 8;
                let last = (step + 1) * blocks - 1 - group * 8;
                rotations.push(Rotations::new(n, core::array::from_fn(|lane| first + lane)));
                rotations.push(Rotations::new(n, core::array::from_fn(|lane| last - lane)));
            }
        }
        Ok(Some(Self {
            size: n,
            weights,
            last_weights,
            rotations,
        }))
    }

    #[allow(unsafe_code)]
    pub(crate) fn inverse(&self, spectrum: &[f32], output: &mut [f32]) -> Result<(), Error> {
        if spectrum.len() != self.size / 2 || output.len() != self.size {
            return Err(Error::Invalid("MDCT buffer length"));
        }
        // SAFETY: new() returns a transform only when the CPU has AVX2.
        unsafe { self.inverse_avx2(spectrum, output) };
        Ok(())
    }

    #[target_feature(enable = "avx2")]
    fn inverse_avx2(&self, spectrum: &[f32], output: &mut [f32]) {
        // Use the middle quarters as butterfly scratch so the rotations can
        // write their independent samples directly to the outer quarters.
        let (start, rest) = output.as_chunks_mut::<8>().0.split_at_mut(self.size / 32);
        let (transform, right) = rest.split_at_mut(self.size / 16);

        let (first, mut weights) = self.weights.split_at(self.size / 32);
        first_pass(spectrum.as_chunks::<16>().0, first, transform);
        let mut width = self.size / 4;
        while width >= 128 {
            let (pass, rest) = weights.split_at(width / 32);
            for group in transform.chunks_exact_mut(width / 8) {
                fused_passes(group, pass);
            }
            weights = rest;
            width /= 4;
        }
        if let Some(weights) = &self.last_weights {
            for group in transform.as_chunks_mut::<8>().0 {
                let (first, second) = group.split_at_mut(4);
                for ((a, b), weights) in first.iter_mut().zip(second).zip(weights) {
                    let (x, y) = (load(a), load(b));
                    store(a, rotate(_mm256_sub_ps(y, x), weights));
                    store(b, _mm256_add_ps(y, x));
                }
            }
        }
        finish(transform.as_chunks::<4>().0, &self.rotations, start, right);

        // Only two quarters are independent. Mirror them into the scratch.
        let (left, center) = transform.split_at_mut(start.len());
        for (destination, value) in left.iter_mut().zip(start.iter().rev()) {
            store(destination, (-Lanes(reverse(load(value)))).0);
        }
        for (destination, value) in center.iter_mut().zip(right.iter().rev()) {
            store(destination, reverse(load(value)));
        }
    }
}

impl Rotations {
    fn new(n: usize, indices: [usize; 8]) -> Self {
        let lanes = indices.map(|i| FinalRotation::new(n, i));
        Self {
            reverse: [0, 1].map(|part| lanes.map(|lane| lane.reverse[part])),
            forward: [0, 1].map(|part| lanes.map(|lane| lane.forward[part])),
            backward: [0, 1].map(|part| lanes.map(|lane| lane.backward[part])),
        }
    }
}

fn pairs(values: [[f32; 2]; 4]) -> Vector {
    core::array::from_fn(|i| values[i / 2][i % 2])
}

#[inline]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn load(values: &Vector) -> __m256 {
    // SAFETY: the reference covers eight floats, and any alignment is allowed.
    unsafe { _mm256_loadu_ps(values.as_ptr()) }
}

#[inline]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn store(destination: &mut Vector, values: __m256) {
    // SAFETY: the reference covers eight floats, and any alignment is allowed.
    unsafe { _mm256_storeu_ps(destination.as_mut_ptr(), values) }
}

#[inline]
#[target_feature(enable = "avx2")]
fn reverse(values: __m256) -> __m256 {
    _mm256_permutevar8x32_ps(values, _mm256_setr_epi32(7, 6, 5, 4, 3, 2, 1, 0))
}

/// `[y * c - x * d, y * d + x * c]` for each weight `[c, d]`, where every pair
/// of lanes holds one value twice.
#[inline]
#[target_feature(enable = "avx2")]
fn combine(y: __m256, x: __m256, weights: &Vector) -> __m256 {
    let weights = load(weights);
    let swapped = _mm256_permute_ps::<0xb1>(weights);
    _mm256_addsub_ps(_mm256_mul_ps(y, weights), _mm256_mul_ps(x, swapped))
}

#[inline]
#[target_feature(enable = "avx2")]
fn rotate(values: __m256, weights: &Vector) -> __m256 {
    let real = _mm256_moveldup_ps(values);
    let imag = _mm256_movehdup_ps(values);
    combine(real, imag, weights)
}

/// Fold the bins onto a half-length complex transform, and perform its first
/// butterflies.
#[inline]
#[target_feature(enable = "avx2")]
fn first_pass(spectrum: &[[f32; 16]], weights: &[[Vector; 3]], transform: &mut [Vector]) {
    let (first, second) = transform.split_at_mut(weights.len());
    let bins = spectrum.iter().zip(spectrum.iter().rev());
    let outputs = first.iter_mut().zip(second);
    for (((low, high), (first, second)), [odd, even, butterfly]) in bins.zip(outputs).zip(weights) {
        let [x, y] = split(low);
        let (x, y) = (_mm256_movehdup_ps(x), _mm256_movehdup_ps(y));
        let odd = combine(low_pairs(x, y), high_pairs(x, y), odd);
        let odd = _mm256_castpd_ps(_mm256_permute4x64_pd::<0b11_01_10_00>(_mm256_castps_pd(
            odd,
        )));
        let [y, x] = split(high);
        let (x, y) = (_mm256_moveldup_ps(x), _mm256_moveldup_ps(y));
        let even = combine(high_pairs(x, y), low_pairs(x, y), even);
        let even = _mm256_castpd_ps(_mm256_permute4x64_pd::<0b01_11_00_10>(_mm256_castps_pd(
            even,
        )));
        store(first, rotate(_mm256_sub_ps(even, odd), butterfly));
        store(second, _mm256_add_ps(even, odd));
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn split(values: &[f32; 16]) -> [__m256; 2] {
    let (halves, _) = values.as_chunks::<8>();
    [load(&halves[0]), load(&halves[1])]
}

#[inline]
#[target_feature(enable = "avx2")]
fn low_pairs(a: __m256, b: __m256) -> __m256 {
    _mm256_castpd_ps(_mm256_unpacklo_pd(_mm256_castps_pd(a), _mm256_castps_pd(b)))
}

#[inline]
#[target_feature(enable = "avx2")]
fn high_pairs(a: __m256, b: __m256) -> __m256 {
    _mm256_castpd_ps(_mm256_unpackhi_pd(_mm256_castps_pd(a), _mm256_castps_pd(b)))
}

/// The butterflies of one group, and those of its two halves.
#[inline]
#[target_feature(enable = "avx2")]
fn fused_passes(group: &mut [Vector], weights: &[[Vector; 3]]) {
    let (first, second) = group.split_at_mut(weights.len() * 2);
    let (a, b) = first.split_at_mut(weights.len());
    let (c, d) = second.split_at_mut(weights.len());
    let quarters = a.iter_mut().zip(b).zip(c.iter_mut().zip(d));
    for (((a, b), (c, d)), [wide_low, wide_high, narrow]) in quarters.zip(weights) {
        let (v0, v1, v2, v3) = (load(a), load(b), load(c), load(d));
        let low = rotate(_mm256_sub_ps(v2, v0), wide_low);
        let high = rotate(_mm256_sub_ps(v3, v1), wide_high);
        store(a, rotate(_mm256_sub_ps(high, low), narrow));
        store(b, _mm256_add_ps(high, low));
        let low = _mm256_add_ps(v2, v0);
        let high = _mm256_add_ps(v3, v1);
        store(c, rotate(_mm256_sub_ps(high, low), narrow));
        store(d, _mm256_add_ps(high, low));
    }
}

/// Finish the butterflies and rotate the result. A rotation combines a pair of
/// one block with a pair of the block at the mirrored index, and consecutive
/// rotations visit the blocks in bit-reversed order.
#[inline]
#[target_feature(enable = "avx2")]
fn finish(
    blocks: &[[Vector; 4]],
    rotations: &[Rotations],
    start: &mut [Vector],
    right: &mut [Vector],
) {
    let shift = usize::BITS - blocks.len().trailing_zeros();
    let groups = blocks.len() / 8;
    let end = start.len() - 1;
    for (group, rotations) in rotations.as_chunks::<16>().0.iter().enumerate() {
        let indices: [usize; 8] =
            core::array::from_fn(|lane| (group * 8 + lane).reverse_bits() >> shift);
        let mut near = load_blocks(blocks, indices);
        butterfly32(&mut near);
        let mut far = load_blocks(blocks, indices.map(|block| blocks.len() - 1 - block));
        butterfly32(&mut far);
        for (step, [near_rotations, far_rotations]) in
            rotations.as_chunks::<2>().0.iter().enumerate()
        {
            let pair = [0, 4, 2, 6, 1, 5, 3, 7][step] * 4;
            let mirrored = 30 - pair;
            let i = step * groups + group;
            let [a, b, c, d] = rotate_lanes(
                [near[pair], near[pair + 1]],
                [far[mirrored], far[mirrored + 1]],
                near_rotations,
            );
            store(&mut start[i], c.0);
            store(&mut start[end - i], reverse(a.0));
            store(&mut right[i], b.0);
            store(&mut right[end - i], reverse(d.0));
            // The lanes of these blocks run backward.
            let i = (step + 1) * groups - 1 - group;
            let [a, b, c, d] = rotate_lanes(
                [far[pair], far[pair + 1]],
                [near[mirrored], near[mirrored + 1]],
                far_rotations,
            );
            store(&mut start[i], reverse(c.0));
            store(&mut start[end - i], a.0);
            store(&mut right[i], reverse(b.0));
            store(&mut right[end - i], d.0);
        }
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn rotate_lanes(right: [Lanes; 2], left: [Lanes; 2], weights: &Rotations) -> [Lanes; 4] {
    let [reverse, forward, backward] = [&weights.reverse, &weights.forward, &weights.backward];
    rotate_pair(
        left,
        right,
        [Lanes(load(&reverse[0])), Lanes(load(&reverse[1]))],
        [Lanes(load(&forward[0])), Lanes(load(&forward[1]))],
        [Lanes(load(&backward[0])), Lanes(load(&backward[1]))],
    )
}

/// Transpose eight blocks, giving each its own lane.
#[inline]
#[target_feature(enable = "avx2")]
fn load_blocks(blocks: &[[Vector; 4]], indices: [usize; 8]) -> [Lanes; 32] {
    let blocks = indices.map(|block| &blocks[block]);
    let mut lanes = [Lanes(_mm256_setzero_ps()); 32];
    for (part, lanes) in lanes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let row = |lane: usize| &blocks[lane][part];
        for (half, lanes) in lanes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let a = load_halves(row(0), row(4), half);
            let b = load_halves(row(1), row(5), half);
            let c = load_halves(row(2), row(6), half);
            let d = load_halves(row(3), row(7), half);
            let (ab, cd) = (_mm256_unpacklo_ps(a, b), _mm256_unpacklo_ps(c, d));
            lanes[0] = Lanes(low_pairs(ab, cd));
            lanes[1] = Lanes(high_pairs(ab, cd));
            let (ab, cd) = (_mm256_unpackhi_ps(a, b), _mm256_unpackhi_ps(c, d));
            lanes[2] = Lanes(low_pairs(ab, cd));
            lanes[3] = Lanes(high_pairs(ab, cd));
        }
    }
    lanes
}

/// The first or second half of two rows.
#[inline]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn load_halves(low: &Vector, high: &Vector, half: usize) -> __m256 {
    let (low, high) = (
        &low.as_chunks::<4>().0[half],
        &high.as_chunks::<4>().0[half],
    );
    // SAFETY: each reference covers four floats, and any alignment is allowed.
    unsafe { _mm256_loadu2_m128(high.as_ptr(), low.as_ptr()) }
}

/// Eight samples of different blocks. Only the AVX2 functions above use it.
#[derive(Clone, Copy)]
struct Lanes(__m256);

#[allow(unsafe_code)]
impl Sample for Lanes {
    #[inline(always)]
    fn splat(value: f32) -> Self {
        // SAFETY: the callers run with AVX2 enabled.
        Self(unsafe { _mm256_set1_ps(value) })
    }
}

#[allow(unsafe_code)]
impl Add for Lanes {
    type Output = Self;
    #[inline(always)]
    fn add(self, other: Self) -> Self {
        // SAFETY: the callers run with AVX2 enabled.
        Self(unsafe { _mm256_add_ps(self.0, other.0) })
    }
}

#[allow(unsafe_code)]
impl Sub for Lanes {
    type Output = Self;
    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        // SAFETY: the callers run with AVX2 enabled.
        Self(unsafe { _mm256_sub_ps(self.0, other.0) })
    }
}

#[allow(unsafe_code)]
impl Mul for Lanes {
    type Output = Self;
    #[inline(always)]
    fn mul(self, other: Self) -> Self {
        // SAFETY: the callers run with AVX2 enabled.
        Self(unsafe { _mm256_mul_ps(self.0, other.0) })
    }
}

#[allow(unsafe_code)]
impl Neg for Lanes {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        // SAFETY: the callers run with AVX2 enabled.
        Self(unsafe { _mm256_xor_ps(self.0, _mm256_set1_ps(-0.0)) })
    }
}
