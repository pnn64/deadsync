//! PCM16 true peak measurement, adapted from ebur128 0.1.11's MIT-licensed
//! `interp.rs` and `true_peak.rs` (Jan Kokemüller, Sebastian Dröge).
//! See THIRD_PARTY_LICENSES.txt for the copyright and license notice.

use std::f64::consts::PI;
use std::sync::OnceLock;

const BLOCK: usize = 256;
const HISTORY: usize = 23;
const SCALE: f32 = 1.0 / 32768.0;

type Coefficients<const N: usize, const F: usize> = [[f32; F]; N];

#[derive(Clone, Copy)]
enum Filter {
    None,
    Two(&'static Coefficients<24, 2>),
    Four(&'static Coefficients<12, 4>),
}

static TWO: OnceLock<Coefficients<24, 2>> = OnceLock::new();
static FOUR: OnceLock<Coefficients<12, 4>> = OnceLock::new();

fn coefficients<const N: usize, const F: usize>() -> Coefficients<N, F> {
    debug_assert_eq!(N * F, 48);
    let mut filter = [[0.0; F]; N];
    for (j, coeff) in filter.iter_mut().flatten().enumerate() {
        // Keep the original f64 expression and f32 rounding, including the
        // very small nonzero coefficients at the nominal sinc zeroes.
        let j = j as f64;
        let window = 48.0;
        let w = 0.5 * (1.0 - (2.0 * PI * j / window).cos());
        let m = j - window / 2.0;
        *coeff = if m.abs() > 0.000001 {
            w * (m * PI / F as f64).sin() / (m * PI / F as f64)
        } else {
            w
        } as f32;
    }
    filter
}

#[derive(Clone, Copy)]
enum Kernel {
    Scalar,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    Sse2,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    Avx,
}

impl Kernel {
    fn detect() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            if std::is_x86_feature_detected!("avx") {
                return Self::Avx;
            }
            if std::is_x86_feature_detected!("sse2") {
                return Self::Sse2;
            }
        }
        Self::Scalar
    }

    #[inline]
    fn scan<const N: usize, const F: usize>(
        self,
        data: &[f32],
        filter: &Coefficients<N, F>,
        peak: f32,
    ) -> f32 {
        match self {
            Self::Scalar => scan_scalar(data, filter, peak),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            // SAFETY: the variant is selected only after runtime detection.
            Self::Sse2 => unsafe { scan_sse2(data, filter, peak) },
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            // SAFETY: the variant is selected only after runtime detection.
            Self::Avx => unsafe { scan_avx(data, filter, peak) },
        }
    }
}

pub(crate) struct TruePeak {
    channels: usize,
    filter: Filter,
    kernel: Kernel,
    // Chronological history: the first N-1 entries hold the previous samples
    // for an N-tap polyphase FIR. All channels advance independently.
    history: [[f32; HISTORY]; 8],
    peaks: [f32; 8],
}

impl TruePeak {
    pub(crate) fn new(channels: usize, rate: u32) -> Self {
        debug_assert!((1..=8).contains(&channels));
        let filter = if rate < 96_000 {
            Filter::Four(FOUR.get_or_init(coefficients))
        } else if rate < 192_000 {
            Filter::Two(TWO.get_or_init(coefficients))
        } else {
            Filter::None
        };
        Self {
            channels,
            filter,
            kernel: Kernel::detect(),
            history: [[0.0; HISTORY]; 8],
            peaks: [0.0; 8],
        }
    }

    pub(crate) fn add(&mut self, pcm: &[i16]) {
        debug_assert_eq!(pcm.len() % self.channels, 0);
        match self.channels {
            1 => self.add_channels::<1>(pcm),
            2 => self.add_channels::<2>(pcm),
            3 => self.add_channels::<3>(pcm),
            4 => self.add_channels::<4>(pcm),
            5 => self.add_channels::<5>(pcm),
            6 => self.add_channels::<6>(pcm),
            7 => self.add_channels::<7>(pcm),
            8 => self.add_channels::<8>(pcm),
            _ => unreachable!(),
        }
    }

    #[inline]
    pub(crate) fn peak(&self, channel: usize) -> f64 {
        // PCM16's normalized sample peak is exactly representable in f32, as
        // are the reference interpolator's output peaks before widening.
        self.peaks[channel] as f64
    }

    fn add_channels<const C: usize>(&mut self, pcm: &[i16]) {
        match self.filter {
            Filter::None => {
                for channel in 0..C {
                    // PCM16 magnitudes fit u16 even at -32768. Reduce in
                    // integer space and normalize once, exactly.
                    let magnitude = pcm
                        .as_chunks::<C>()
                        .0
                        .iter()
                        .map(|frame| frame[channel].unsigned_abs())
                        .max()
                        .unwrap_or(0);
                    self.peaks[channel] = self.peaks[channel].max(magnitude as f32 * SCALE);
                }
            }
            Filter::Two(filter) => self.add_filtered::<C, 24, 2>(pcm, filter),
            Filter::Four(filter) => self.add_filtered::<C, 12, 4>(pcm, filter),
        }
    }

    fn add_filtered<const C: usize, const N: usize, const F: usize>(
        &mut self,
        pcm: &[i16],
        filter: &Coefficients<N, F>,
    ) {
        // Block-local channel deinterleaving enables adjacent output times to
        // occupy SIMD lanes without changing the order of each dot product.
        // No heap allocations, per-frame rolling writes or output buffer.
        let mut data = [0.0; HISTORY + BLOCK];
        for block in pcm.chunks(BLOCK * C) {
            let frames = block.len() / C;
            let len = N - 1 + frames;
            for channel in 0..C {
                let history = &mut self.history[channel][..N - 1];
                data[..N - 1].copy_from_slice(history);
                for (dst, frame) in data[N - 1..len].iter_mut().zip(block.as_chunks::<C>().0) {
                    *dst = frame[channel] as f32 * SCALE;
                }
                self.peaks[channel] = self.kernel.scan(&data[..len], filter, self.peaks[channel]);
                history.copy_from_slice(&data[frames..len]);
            }
        }
    }
}

#[inline]
fn scan_scalar<const N: usize, const F: usize>(
    data: &[f32],
    filter: &Coefficients<N, F>,
    mut peak: f32,
) -> f32 {
    for window in data.windows(N) {
        peak = peak.max(window[N - 1].abs());
        let mut sums = [0.0; F];
        // The reference scans the newest sample first, and accumulates with
        // separate f32 multiplication and addition (never fused/reassociated).
        for (&sample, coefficients) in window.iter().rev().zip(filter) {
            for (sum, &coeff) in sums.iter_mut().zip(coefficients) {
                *sum += sample * coeff;
            }
        }
        for sum in sums {
            peak = peak.max(sum.abs());
        }
    }
    peak
}

#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
macro_rules! simd_scan {
    ($name:ident, $feature:literal, $lanes:expr, $setzero:ident, $set1:ident,
     $load:ident, $store:ident, $add:ident, $mul:ident, $max:ident, $andnot:ident) => {
        #[target_feature(enable = $feature)]
        unsafe fn $name<const N: usize, const F: usize>(
            data: &[f32],
            filter: &Coefficients<N, F>,
            peak: f32,
        ) -> f32 {
            let frames = data.len() - (N - 1);
            let mut offset = 0;
            let sign = $set1(-0.0);
            let mut peaks = $set1(peak);
            while offset + $lanes <= frames {
                let mut sums = [$setzero(); F];
                // SAFETY: offset + lanes <= frames guarantees that every
                // lane, including the newest tap, is within data; the
                // oldest tap starts at offset. Unaligned loads are allowed.
                unsafe {
                    let newest = data.as_ptr().add(offset + N - 1);
                    peaks = $max(peaks, $andnot(sign, $load(newest)));
                    for (tap, coefficients) in filter.iter().enumerate() {
                        let samples = $load(newest.sub(tap));
                        for (sum, &coeff) in sums.iter_mut().zip(coefficients) {
                            *sum = $add(*sum, $mul(samples, $set1(coeff)));
                        }
                    }
                }
                for sum in sums {
                    // PCM16 inputs and the FIR coefficients are finite, so
                    // the SIMD maximum has the same semantics as scalar max.
                    peaks = $max(peaks, $andnot(sign, sum));
                }
                offset += $lanes;
            }
            let mut lanes = [0.0; $lanes];
            // SAFETY: the destination contains exactly the required lanes.
            unsafe { $store(lanes.as_mut_ptr(), peaks) };
            let peak = lanes.into_iter().fold(peak, f32::max);
            // The remaining data includes the preceding N-1 samples, so
            // scalar tail processing uses exactly the same history and taps.
            scan_scalar(&data[offset..], filter, peak)
        }
    };
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
simd_scan!(
    scan_sse2,
    "sse2",
    4,
    _mm_setzero_ps,
    _mm_set1_ps,
    _mm_loadu_ps,
    _mm_storeu_ps,
    _mm_add_ps,
    _mm_mul_ps,
    _mm_max_ps,
    _mm_andnot_ps
);

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
simd_scan!(
    scan_avx,
    "avx",
    8,
    _mm256_setzero_ps,
    _mm256_set1_ps,
    _mm256_loadu_ps,
    _mm256_storeu_ps,
    _mm256_add_ps,
    _mm256_mul_ps,
    _mm256_max_ps,
    _mm256_andnot_ps
);

#[cfg(test)]
mod tests {
    use super::*;
    use ebur128::{EbuR128, Mode};

    fn check_kernel(kernel: Kernel) {
        for channels in 1..=8 {
            for rate in [44_100, 95_999, 96_000, 191_999, 192_000] {
                let mut analyzer = TruePeak::new(channels, rate);
                analyzer.kernel = kernel;
                let mut reference = EbuR128::new(channels as u32, rate, Mode::TRUE_PEAK).unwrap();
                let mut state = 0xb5ab_a23e_901f_327du64;
                let mut pcm = Vec::new();
                for frames in [1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 255, 256, 257, 513] {
                    pcm.clear();
                    for i in 0..frames * channels {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        // Ramp up from small amplitudes so early peaks do
                        // not mask a later error. Include exact PCM endpoints.
                        let sample = if frames == 513 && i % 29 == 0 {
                            i16::MIN
                        } else if frames == 513 && i % 31 == 0 {
                            i16::MAX
                        } else {
                            (state as i16) / (514 / frames) as i16
                        };
                        pcm.push(sample);
                    }
                    analyzer.add(&pcm);
                    reference.add_frames_i16(&pcm).unwrap();
                    for ch in 0..channels {
                        assert_eq!(
                            analyzer.peak(ch).to_bits(),
                            reference.true_peak(ch as u32).unwrap().to_bits(),
                            "rate={rate} channels={channels} ch={ch} packet={frames}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn scalar_matches_reference() {
        check_kernel(Kernel::Scalar);
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn sse2_matches_reference() {
        if std::is_x86_feature_detected!("sse2") {
            check_kernel(Kernel::Sse2);
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn avx_matches_reference() {
        if std::is_x86_feature_detected!("avx") {
            check_kernel(Kernel::Avx);
        }
    }
}
