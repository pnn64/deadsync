//! Platform-specific arithmetic. The accumulator order matches Rubato 5.1.0.
//! See THIRD_PARTY_LICENSES.txt for attribution.

use super::{AlignedRow, HISTORY, OUTPUT_FRAMES, OVERSAMPLING_FACTOR, Row, SINC_LEN};

#[derive(Clone, Copy, Debug)]
pub(super) enum Backend {
    #[cfg(target_arch = "x86_64")]
    Avx,
    #[cfg(target_arch = "x86_64")]
    Sse,
    #[cfg(target_arch = "aarch64")]
    Neon,
    Scalar,
}

impl Backend {
    pub(super) fn detect() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx")
                && std::arch::is_x86_feature_detected!("fma")
            {
                return Self::Avx;
            }
            if std::arch::is_x86_feature_detected!("sse3") {
                return Self::Sse;
            }
        }
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("neon") {
            return Self::Neon;
        }
        Self::Scalar
    }

    pub(super) fn process(
        self,
        index: f64,
        step: f64,
        increment: f64,
        sincs: &[AlignedRow],
        input: &[Vec<f32>],
        output: &mut [Vec<f32>],
    ) -> f64 {
        // SAFETY: this enum is constructed only by detect(), which checks CPU
        // and OS support for each selected instruction set.
        unsafe {
            match self {
                #[cfg(target_arch = "x86_64")]
                Self::Avx => x86::process_avx(index, step, increment, sincs, input, output),
                #[cfg(target_arch = "x86_64")]
                Self::Sse => x86::process_sse(index, step, increment, sincs, input, output),
                #[cfg(target_arch = "aarch64")]
                Self::Neon => neon::process(index, step, increment, sincs, input, output),
                Self::Scalar => {
                    process_frames::<Scalar>(index, step, increment, sincs, input, output)
                }
            }
        }
    }
}

trait Kernel {
    /// Caller must ensure the corresponding CPU target features are available.
    unsafe fn dot(wave: &Row, sinc: &Row) -> f32;
    #[inline(always)]
    unsafe fn dot_pair(
        wave: &[f32],
        base: usize,
        shift: usize,
        first: &Row,
        second: &Row,
    ) -> (f32, f32) {
        // SAFETY: caller establishes the backend features; both rows are checked.
        unsafe {
            (
                Self::dot(row_at(wave, base), first),
                Self::dot(row_at(wave, base + shift), second),
            )
        }
    }
    /// Both dots of each channel, as `[left, left, right, right]`.
    #[inline(always)]
    unsafe fn dot_stereo(
        left: &[f32],
        right: &[f32],
        base: usize,
        shift: usize,
        first: &Row,
        second: &Row,
    ) -> [f32; 4] {
        // SAFETY: forwarded from the caller.
        unsafe {
            let (a, b) = Self::dot_pair(left, base, shift, first, second);
            let (c, d) = Self::dot_pair(right, base, shift, first, second);
            [a, b, c, d]
        }
    }
    unsafe fn accumulate(out: &mut Row, scale: f32, sinc: &Row);
}

#[repr(align(32))]
struct Combined([f32; SINC_LEN + 1]);

#[inline(always)]
fn position(index: f64) -> (usize, usize, usize, usize, f32) {
    let floor = index.floor();
    let base = (floor as isize + HISTORY as isize) as usize;
    // The fraction lies in [0, 1), so the phase always fits.
    let phase = ((index - floor) * OVERSAMPLING_FACTOR as f64) as i32 as usize;
    let next_phase = (phase + 1) % OVERSAMPLING_FACTOR;
    let shift = usize::from(next_phase == 0);
    let scaled = index * OVERSAMPLING_FACTOR as f64;
    let fraction = (scaled - scaled.floor()) as f32;
    (base, phase, next_phase, shift, fraction)
}

#[inline(always)]
fn row_at(wave: &[f32], base: usize) -> &Row {
    wave[base..base + SINC_LEN].try_into().unwrap()
}

#[inline(always)]
fn row_at_mut(wave: &mut [f32], base: usize) -> &mut Row {
    (&mut wave[base..base + SINC_LEN]).try_into().unwrap()
}

#[inline(always)]
unsafe fn process_frames<K: Kernel>(
    mut index: f64,
    mut step: f64,
    increment: f64,
    sincs: &[AlignedRow],
    input: &[Vec<f32>],
    output: &mut [Vec<f32>],
) -> f64 {
    // Keep channel-count dispatch outside the loop. Linear interpolation uses
    // two independent dot products per channel for mono/stereo, and the combined
    // sinc (with a scalar spillover sample) for wider channel layouts.
    if let ([left, right], [left_out, right_out]) = (input, &mut *output) {
        let left_out = &mut left_out[..OUTPUT_FRAMES];
        let right_out = &mut right_out[..OUTPUT_FRAMES];
        for frame in 0..OUTPUT_FRAMES {
            step += increment;
            index += step;
            let (base, phase, next_phase, shift, fraction) = position(index);
            // SAFETY: backend selected at construction. row_at bounds checks
            // each full 256-sample window before entering SIMD.
            let [a, b, c, d] = unsafe {
                K::dot_stereo(
                    left,
                    right,
                    base,
                    shift,
                    &sincs[phase].0,
                    &sincs[next_phase].0,
                )
            };
            left_out[frame] = a + fraction * (b - a);
            right_out[frame] = c + fraction * (d - c);
        }
    } else if let ([wave], [out]) = (input, &mut *output) {
        for dst in &mut out[..OUTPUT_FRAMES] {
            step += increment;
            index += step;
            let (base, phase, next_phase, shift, fraction) = position(index);
            // SAFETY: as above.
            let (a, b) =
                unsafe { K::dot_pair(wave, base, shift, &sincs[phase].0, &sincs[next_phase].0) };
            *dst = a + fraction * (b - a);
        }
    } else {
        let mut combined = Combined([0.0; SINC_LEN + 1]);
        for frame in 0..OUTPUT_FRAMES {
            step += increment;
            index += step;
            let (base, phase, next_phase, shift, fraction) = position(index);
            combined.0.fill(0.0);
            // SAFETY: the CPU features are selected at construction and the
            // shifted slice contains exactly 256 elements.
            unsafe {
                K::accumulate(
                    row_at_mut(&mut combined.0, 0),
                    1.0 - fraction,
                    &sincs[phase].0,
                );
                K::accumulate(
                    row_at_mut(&mut combined.0, shift),
                    fraction,
                    &sincs[next_phase].0,
                );
            }
            let sinc = row_at(&combined.0, 0);
            let tail = combined.0[SINC_LEN];
            for (wave, dst) in input.iter().zip(output.iter_mut()) {
                // SAFETY: selected backend and a bounds-checked full window.
                let dot = unsafe { K::dot(row_at(wave, base), sinc) };
                dst[frame] = dot + tail * wave[base + SINC_LEN];
            }
        }
    }
    index
}

struct Scalar;

impl Kernel for Scalar {
    #[inline(always)]
    unsafe fn dot(wave: &Row, sinc: &Row) -> f32 {
        let mut acc = [0.0; 8];
        for (wave, sinc) in wave.as_chunks::<8>().0.iter().zip(sinc.as_chunks::<8>().0) {
            for k in 0..8 {
                acc[k] += wave[k] * sinc[k];
            }
        }
        // The scalar reference reduces left-to-right, unlike the SIMD paths.
        acc[0] + acc[1] + acc[2] + acc[3] + acc[4] + acc[5] + acc[6] + acc[7]
    }

    #[inline(always)]
    unsafe fn accumulate(out: &mut Row, scale: f32, sinc: &Row) {
        for (dst, &value) in out.iter_mut().zip(sinc) {
            *dst += scale * value;
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use std::arch::x86_64::*;

    pub(super) struct Avx;
    pub(super) struct Sse;

    impl Kernel for Avx {
        #[inline]
        #[target_feature(enable = "avx,fma")]
        unsafe fn dot(wave: &Row, sinc: &Row) -> f32 {
            let mut a = _mm256_setzero_ps();
            let mut b = a;
            let mut c = a;
            let mut d = a;
            // SAFETY: 8 iterations of 32 samples, all loads within the
            // fixed-size arrays. Unaligned loads allow any history offset.
            unsafe {
                for i in (0..SINC_LEN).step_by(32) {
                    a = _mm256_fmadd_ps(
                        _mm256_loadu_ps(wave.as_ptr().add(i)),
                        _mm256_loadu_ps(sinc.as_ptr().add(i)),
                        a,
                    );
                    b = _mm256_fmadd_ps(
                        _mm256_loadu_ps(wave.as_ptr().add(i + 8)),
                        _mm256_loadu_ps(sinc.as_ptr().add(i + 8)),
                        b,
                    );
                    c = _mm256_fmadd_ps(
                        _mm256_loadu_ps(wave.as_ptr().add(i + 16)),
                        _mm256_loadu_ps(sinc.as_ptr().add(i + 16)),
                        c,
                    );
                    d = _mm256_fmadd_ps(
                        _mm256_loadu_ps(wave.as_ptr().add(i + 24)),
                        _mm256_loadu_ps(sinc.as_ptr().add(i + 24)),
                        d,
                    );
                }
            }
            let sum = _mm256_add_ps(_mm256_add_ps(a, b), _mm256_add_ps(c, d));
            let sum = _mm_add_ps(_mm256_extractf128_ps::<1>(sum), _mm256_castps256_ps128(sum));
            let sum = _mm_hadd_ps(sum, sum);
            _mm_cvtss_f32(_mm_hadd_ps(sum, sum))
        }

        #[inline]
        #[target_feature(enable = "avx,fma")]
        unsafe fn dot_pair(
            wave: &[f32],
            base: usize,
            shift: usize,
            first: &Row,
            second: &Row,
        ) -> (f32, f32) {
            let wave_row = row_at(wave, base);
            // Adjacent phases normally address the same 256 input samples.
            // Across the last phase, the next phase advances by one sample.
            // SAFETY: CPU features were established by the caller.
            unsafe {
                if shift == 0 {
                    dot_pair_same(wave_row, first, second)
                } else {
                    (
                        Self::dot(wave_row, first),
                        Self::dot(row_at(wave, base + shift), second),
                    )
                }
            }
        }

        #[inline]
        #[target_feature(enable = "avx,fma")]
        unsafe fn dot_stereo(
            left: &[f32],
            right: &[f32],
            base: usize,
            shift: usize,
            first: &Row,
            second: &Row,
        ) -> [f32; 4] {
            // SAFETY: CPU features were established by the caller.
            unsafe {
                if shift == 0 {
                    dot_stereo_same(row_at(left, base), row_at(right, base), first, second)
                } else {
                    let (a, b) = Self::dot_pair(left, base, shift, first, second);
                    let (c, d) = Self::dot_pair(right, base, shift, first, second);
                    [a, b, c, d]
                }
            }
        }

        #[inline]
        #[target_feature(enable = "avx,fma")]
        unsafe fn accumulate(out: &mut Row, scale: f32, sinc: &Row) {
            let scale = _mm256_set1_ps(scale);
            // SAFETY: both arrays have SINC_LEN elements, a multiple of eight.
            unsafe {
                for i in (0..SINC_LEN).step_by(8) {
                    let x = _mm256_loadu_ps(sinc.as_ptr().add(i));
                    let y = _mm256_loadu_ps(out.as_ptr().add(i));
                    _mm256_storeu_ps(out.as_mut_ptr().add(i), _mm256_fmadd_ps(scale, x, y));
                }
            }
        }
    }

    #[inline]
    #[target_feature(enable = "avx,fma")]
    unsafe fn dot_pair_same(wave: &Row, first: &Row, second: &Row) -> (f32, f32) {
        let z = _mm256_setzero_ps();
        let (mut a0, mut a1, mut a2, mut a3) = (z, z, z, z);
        let (mut b0, mut b1, mut b2, mut b3) = (z, z, z, z);
        // Both dots preserve the four original accumulation streams, sharing
        // the input loads. Even a zero fraction must evaluate both dots.
        // SAFETY: all three rows contain exactly SINC_LEN floats.
        unsafe {
            // LLVM otherwise fully unrolls and groups the two dot products,
            // spilling their shared input vectors. Keep the eight accumulators
            // live over a short loop. The bound is still exactly SINC_LEN.
            for i in (0..std::hint::black_box(SINC_LEN)).step_by(32) {
                let w0 = _mm256_loadu_ps(wave.as_ptr().add(i));
                a0 = _mm256_fmadd_ps(w0, _mm256_loadu_ps(first.as_ptr().add(i)), a0);
                b0 = _mm256_fmadd_ps(w0, _mm256_loadu_ps(second.as_ptr().add(i)), b0);
                let w1 = _mm256_loadu_ps(wave.as_ptr().add(i + 8));
                a1 = _mm256_fmadd_ps(w1, _mm256_loadu_ps(first.as_ptr().add(i + 8)), a1);
                b1 = _mm256_fmadd_ps(w1, _mm256_loadu_ps(second.as_ptr().add(i + 8)), b1);
                let w2 = _mm256_loadu_ps(wave.as_ptr().add(i + 16));
                a2 = _mm256_fmadd_ps(w2, _mm256_loadu_ps(first.as_ptr().add(i + 16)), a2);
                b2 = _mm256_fmadd_ps(w2, _mm256_loadu_ps(second.as_ptr().add(i + 16)), b2);
                let w3 = _mm256_loadu_ps(wave.as_ptr().add(i + 24));
                a3 = _mm256_fmadd_ps(w3, _mm256_loadu_ps(first.as_ptr().add(i + 24)), a3);
                b3 = _mm256_fmadd_ps(w3, _mm256_loadu_ps(second.as_ptr().add(i + 24)), b3);
            }
        }
        let a = _mm256_add_ps(_mm256_add_ps(a0, a1), _mm256_add_ps(a2, a3));
        let b = _mm256_add_ps(_mm256_add_ps(b0, b1), _mm256_add_ps(b2, b3));
        let a = _mm_add_ps(_mm256_extractf128_ps::<1>(a), _mm256_castps256_ps128(a));
        let b = _mm_add_ps(_mm256_extractf128_ps::<1>(b), _mm256_castps256_ps128(b));
        // Horizontal sums use the original pairwise reduction, packing the
        // two dots in adjacent lanes without mixing their arithmetic.
        let ab = _mm_hadd_ps(a, b);
        let ab = _mm_hadd_ps(ab, ab);
        (
            _mm_cvtss_f32(ab),
            _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(ab, ab)),
        )
    }

    /// Four dots over one window of both channels, so that each sinc vector is
    /// loaded once for the two channels rather than once per channel.
    #[inline]
    #[target_feature(enable = "avx,fma")]
    unsafe fn dot_stereo_same(left: &Row, right: &Row, first: &Row, second: &Row) -> [f32; 4] {
        // All sixteen accumulation streams do not fit in the registers beside
        // the inputs. The streams are independent, so take two of each dot's
        // four streams at a time and add them in the original order.
        // SAFETY: OFFSET is 0 or 16; every load ends within SINC_LEN floats.
        unsafe {
            let ab = stereo_streams::<0>(left, right, first, second);
            let cd = stereo_streams::<16>(left, right, first, second);
            let fold = |k: usize| {
                let sum = _mm256_add_ps(ab[k], cd[k]);
                _mm_add_ps(_mm256_extractf128_ps::<1>(sum), _mm256_castps256_ps128(sum))
            };
            let left = _mm_hadd_ps(fold(0), fold(1));
            let right = _mm_hadd_ps(fold(2), fold(3));
            let mut dots = [0.0; 4];
            _mm_storeu_ps(dots.as_mut_ptr(), _mm_hadd_ps(left, right));
            dots
        }
    }

    #[inline]
    #[target_feature(enable = "avx,fma")]
    unsafe fn stereo_streams<const OFFSET: usize>(
        left: &Row,
        right: &Row,
        first: &Row,
        second: &Row,
    ) -> [__m256; 4] {
        let z = _mm256_setzero_ps();
        let (mut la0, mut la1, mut lb0, mut lb1) = (z, z, z, z);
        let (mut ra0, mut ra1, mut rb0, mut rb1) = (z, z, z, z);
        // SAFETY: the largest load starts at SINC_LEN - 32 + OFFSET + 8.
        unsafe {
            // As in dot_pair_same, an opaque bound keeps LLVM from unrolling the
            // loop and regrouping it by stream, which leaves only four
            // accumulators in flight. The bound is still exactly SINC_LEN.
            for i in (OFFSET..std::hint::black_box(SINC_LEN)).step_by(32) {
                let l = _mm256_loadu_ps(left.as_ptr().add(i));
                let r = _mm256_loadu_ps(right.as_ptr().add(i));
                let a = _mm256_loadu_ps(first.as_ptr().add(i));
                let b = _mm256_loadu_ps(second.as_ptr().add(i));
                la0 = _mm256_fmadd_ps(l, a, la0);
                lb0 = _mm256_fmadd_ps(l, b, lb0);
                ra0 = _mm256_fmadd_ps(r, a, ra0);
                rb0 = _mm256_fmadd_ps(r, b, rb0);
                let l = _mm256_loadu_ps(left.as_ptr().add(i + 8));
                let r = _mm256_loadu_ps(right.as_ptr().add(i + 8));
                let a = _mm256_loadu_ps(first.as_ptr().add(i + 8));
                let b = _mm256_loadu_ps(second.as_ptr().add(i + 8));
                la1 = _mm256_fmadd_ps(l, a, la1);
                lb1 = _mm256_fmadd_ps(l, b, lb1);
                ra1 = _mm256_fmadd_ps(r, a, ra1);
                rb1 = _mm256_fmadd_ps(r, b, rb1);
            }
        }
        [
            _mm256_add_ps(la0, la1),
            _mm256_add_ps(lb0, lb1),
            _mm256_add_ps(ra0, ra1),
            _mm256_add_ps(rb0, rb1),
        ]
    }

    impl Kernel for Sse {
        #[inline]
        #[target_feature(enable = "sse3")]
        unsafe fn dot(wave: &Row, sinc: &Row) -> f32 {
            let mut a = _mm_setzero_ps();
            let mut b = a;
            let mut c = a;
            let mut d = a;
            // SAFETY: 16 iterations of 16 samples within both arrays.
            unsafe {
                for i in (0..SINC_LEN).step_by(16) {
                    a = _mm_add_ps(
                        a,
                        _mm_mul_ps(
                            _mm_loadu_ps(wave.as_ptr().add(i)),
                            _mm_loadu_ps(sinc.as_ptr().add(i)),
                        ),
                    );
                    b = _mm_add_ps(
                        b,
                        _mm_mul_ps(
                            _mm_loadu_ps(wave.as_ptr().add(i + 4)),
                            _mm_loadu_ps(sinc.as_ptr().add(i + 4)),
                        ),
                    );
                    c = _mm_add_ps(
                        c,
                        _mm_mul_ps(
                            _mm_loadu_ps(wave.as_ptr().add(i + 8)),
                            _mm_loadu_ps(sinc.as_ptr().add(i + 8)),
                        ),
                    );
                    d = _mm_add_ps(
                        d,
                        _mm_mul_ps(
                            _mm_loadu_ps(wave.as_ptr().add(i + 12)),
                            _mm_loadu_ps(sinc.as_ptr().add(i + 12)),
                        ),
                    );
                }
            }
            let sum = _mm_add_ps(_mm_add_ps(a, b), _mm_add_ps(c, d));
            let sum = _mm_hadd_ps(sum, sum);
            _mm_cvtss_f32(_mm_hadd_ps(sum, sum))
        }

        #[inline]
        #[target_feature(enable = "sse3")]
        unsafe fn accumulate(out: &mut Row, scale: f32, sinc: &Row) {
            let scale = _mm_set1_ps(scale);
            // SAFETY: each load and store lies within its array.
            unsafe {
                for i in (0..SINC_LEN).step_by(4) {
                    let x = _mm_loadu_ps(sinc.as_ptr().add(i));
                    let y = _mm_loadu_ps(out.as_ptr().add(i));
                    _mm_storeu_ps(out.as_mut_ptr().add(i), _mm_add_ps(y, _mm_mul_ps(scale, x)));
                }
            }
        }
    }

    #[target_feature(enable = "avx,fma")]
    pub(super) unsafe fn process_avx(
        index: f64,
        step: f64,
        increment: f64,
        sincs: &[AlignedRow],
        input: &[Vec<f32>],
        output: &mut [Vec<f32>],
    ) -> f64 {
        // SAFETY: called only after AVX and FMA detection.
        unsafe { process_frames::<Avx>(index, step, increment, sincs, input, output) }
    }

    #[target_feature(enable = "sse3")]
    pub(super) unsafe fn process_sse(
        index: f64,
        step: f64,
        increment: f64,
        sincs: &[AlignedRow],
        input: &[Vec<f32>],
        output: &mut [Vec<f32>],
    ) -> f64 {
        // SAFETY: called only after SSE3 detection.
        unsafe { process_frames::<Sse>(index, step, increment, sincs, input, output) }
    }
}

#[cfg(target_arch = "aarch64")]
mod neon {
    use super::*;
    use std::arch::aarch64::*;

    struct Neon;

    impl Kernel for Neon {
        #[inline]
        #[target_feature(enable = "neon")]
        unsafe fn dot(wave: &Row, sinc: &Row) -> f32 {
            let mut a = vmovq_n_f32(0.0);
            let mut b = a;
            let mut c = a;
            let mut d = a;
            // SAFETY: each four-element load lies within its array.
            unsafe {
                for i in (0..SINC_LEN).step_by(16) {
                    a = vfmaq_f32(
                        a,
                        vld1q_f32(wave.as_ptr().add(i)),
                        vld1q_f32(sinc.as_ptr().add(i)),
                    );
                    b = vfmaq_f32(
                        b,
                        vld1q_f32(wave.as_ptr().add(i + 4)),
                        vld1q_f32(sinc.as_ptr().add(i + 4)),
                    );
                    c = vfmaq_f32(
                        c,
                        vld1q_f32(wave.as_ptr().add(i + 8)),
                        vld1q_f32(sinc.as_ptr().add(i + 8)),
                    );
                    d = vfmaq_f32(
                        d,
                        vld1q_f32(wave.as_ptr().add(i + 12)),
                        vld1q_f32(sinc.as_ptr().add(i + 12)),
                    );
                }
            }
            let sum = vaddq_f32(vaddq_f32(a, b), vaddq_f32(c, d));
            let sum = vadd_f32(vget_high_f32(sum), vget_low_f32(sum));
            vget_lane_f32::<0>(sum) + vget_lane_f32::<1>(sum)
        }

        #[inline]
        #[target_feature(enable = "neon")]
        unsafe fn accumulate(out: &mut Row, scale: f32, sinc: &Row) {
            let scale = vmovq_n_f32(scale);
            // SAFETY: each load and store lies within its array.
            unsafe {
                for i in (0..SINC_LEN).step_by(4) {
                    let x = vld1q_f32(sinc.as_ptr().add(i));
                    let y = vld1q_f32(out.as_ptr().add(i));
                    vst1q_f32(out.as_mut_ptr().add(i), vfmaq_f32(y, scale, x));
                }
            }
        }
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn process(
        index: f64,
        step: f64,
        increment: f64,
        sincs: &[AlignedRow],
        input: &[Vec<f32>],
        output: &mut [Vec<f32>],
    ) -> f64 {
        // SAFETY: called only after NEON detection.
        unsafe { process_frames::<Neon>(index, step, increment, sincs, input, output) }
    }
}
