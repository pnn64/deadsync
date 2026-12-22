//! Fixed-output f32 planar sinc resampler.
//!
//! The interpolation, window, and block scheduling are adapted from Rubato 5.1.0.
//! See THIRD_PARTY_LICENSES.txt for the MIT notices.

mod kernel;

use std::fmt;
use std::sync::LazyLock;

pub const SINC_LEN: usize = 256;
pub const OVERSAMPLING_FACTOR: usize = 128;
pub const OUTPUT_FRAMES: usize = 256;
const HISTORY: usize = 2 * SINC_LEN;
const INITIAL_INDEX: f64 = -(SINC_LEN as f64 - 1.0);
const CUTOFF: f32 = 0.95;

type Row = [f32; SINC_LEN];

#[repr(align(32))]
struct AlignedRow(Row);

/// Invalid construction parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConstructionError {
    InvalidRatio(f64),
    InvalidRelativeRatio(f64),
}

impl fmt::Display for ConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidRatio(ratio) => write!(
                f,
                "Invalid resample ratio {ratio}: must be finite and positive"
            ),
            Self::InvalidRelativeRatio(ratio) => write!(
                f,
                "Invalid maximum relative ratio {ratio}: must be finite and at least one"
            ),
        }
    }
}

impl std::error::Error for ConstructionError {}

/// Invalid ratio adjustment or planar buffer dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResampleError {
    RatioOutOfBounds {
        provided: f64,
        original: f64,
        max_relative_ratio: f64,
    },
    WrongNumberOfInputChannels {
        expected: usize,
        actual: usize,
    },
    WrongNumberOfOutputChannels {
        expected: usize,
        actual: usize,
    },
    InsufficientInputBufferSize {
        expected: usize,
        actual: usize,
    },
    InsufficientOutputBufferSize {
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for ResampleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::RatioOutOfBounds {
                provided,
                original,
                max_relative_ratio,
            } => write!(
                f,
                "Resample ratio {provided} is outside the allowed range {} to {}",
                original / max_relative_ratio,
                original * max_relative_ratio,
            ),
            Self::WrongNumberOfInputChannels { expected, actual } => write!(
                f,
                "Wrong number of input channels {actual}, expected {expected}"
            ),
            Self::WrongNumberOfOutputChannels { expected, actual } => write!(
                f,
                "Wrong number of output channels {actual}, expected {expected}"
            ),
            Self::InsufficientInputBufferSize { expected, actual } => write!(
                f,
                "Insufficient input buffer size {actual}, expected {expected} frames"
            ),
            Self::InsufficientOutputBufferSize { expected, actual } => write!(
                f,
                "Insufficient output buffer size {actual}, expected {expected} frames"
            ),
        }
    }
}

impl std::error::Error for ResampleError {}

/// A 256-frame fixed-output sinc resampler with a reusable planar input history.
/// The filter is designed for the initial ratio and does not change during
/// ratio adjustments.
pub struct Resampler {
    original_ratio: f64,
    max_relative_ratio: f64,
    ratio: f64,
    target_ratio: f64,
    last_index: f64,
    needed_input: usize,
    current_buffer_fill: usize,
    buffer: Vec<Vec<f32>>,
    sincs: Sincs,
    backend: kernel::Backend,
}

impl fmt::Debug for Resampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resampler")
            .field("original_ratio", &self.original_ratio)
            .field("ratio", &self.ratio)
            .field("target_ratio", &self.target_ratio)
            .field("max_relative_ratio", &self.max_relative_ratio)
            .field("last_index", &self.last_index)
            .field("needed_input", &self.needed_input)
            .field("channels", &self.buffer.len())
            .field("backend", &self.backend)
            .finish()
    }
}

impl Resampler {
    pub fn new(
        ratio: f64,
        max_relative_ratio: f64,
        channels: usize,
    ) -> Result<Self, ConstructionError> {
        if !ratio.is_finite() || ratio <= 0.0 {
            return Err(ConstructionError::InvalidRatio(ratio));
        }
        if !max_relative_ratio.is_finite() || max_relative_ratio < 1.0 {
            return Err(ConstructionError::InvalidRelativeRatio(max_relative_ratio));
        }
        let needed_input = input_size(ratio, ratio, INITIAL_INDEX);
        let max_input = size_as_usize(
            (OUTPUT_FRAMES as f64 / ratio * max_relative_ratio).ceil()
                + 2.0
                + (SINC_LEN / 2) as f64,
        );
        let buffer_len = max_input.saturating_add(HISTORY);
        let buffer = (0..channels).map(|_| vec![0.0; buffer_len]).collect();
        Ok(Self {
            original_ratio: ratio,
            max_relative_ratio,
            ratio,
            target_ratio: ratio,
            last_index: INITIAL_INDEX,
            needed_input,
            current_buffer_fill: needed_input,
            buffer,
            sincs: Sincs::new(ratio),
            backend: kernel::Backend::detect(),
        })
    }

    #[inline]
    pub fn input_frames_next(&self) -> usize {
        self.needed_input
    }

    #[inline]
    pub const fn output_frames_max(&self) -> usize {
        OUTPUT_FRAMES
    }

    #[inline]
    pub fn nbr_channels(&self) -> usize {
        self.buffer.len()
    }

    pub fn reset(&mut self) {
        for channel in &mut self.buffer {
            channel.fill(0.0);
        }
        self.last_index = INITIAL_INDEX;
        self.ratio = self.original_ratio;
        self.target_ratio = self.original_ratio;
        self.needed_input = input_size(self.ratio, self.target_ratio, self.last_index);
    }

    pub fn set_resample_ratio(&mut self, ratio: f64, ramp: bool) -> Result<(), ResampleError> {
        let relative = ratio / self.original_ratio;
        if !(relative >= 1.0 / self.max_relative_ratio && relative <= self.max_relative_ratio) {
            return Err(ResampleError::RatioOutOfBounds {
                provided: ratio,
                original: self.original_ratio,
                max_relative_ratio: self.max_relative_ratio,
            });
        }
        if !ramp {
            self.ratio = ratio;
        }
        self.target_ratio = ratio;
        self.needed_input = input_size(self.ratio, self.target_ratio, self.last_index);
        Ok(())
    }

    /// Process one full block, consuming the requested frames starting at
    /// `input_offset` in each input plane. Output always starts at frame zero.
    /// Validation takes place before any history or output is modified.
    pub fn process(
        &mut self,
        input: &[Vec<f32>],
        input_offset: usize,
        output: &mut [Vec<f32>],
    ) -> Result<(usize, usize), ResampleError> {
        let channels = self.buffer.len();
        let frames = self.needed_input;
        if input.len() != channels {
            return Err(ResampleError::WrongNumberOfInputChannels {
                expected: channels,
                actual: input.len(),
            });
        }
        let input_end = input_offset.saturating_add(frames);
        let input_len = input.iter().map(Vec::len).min().unwrap_or(0);
        if input_len < input_end {
            return Err(ResampleError::InsufficientInputBufferSize {
                expected: input_end,
                actual: input_len,
            });
        }
        if output.len() != channels {
            return Err(ResampleError::WrongNumberOfOutputChannels {
                expected: channels,
                actual: output.len(),
            });
        }
        let output_len = output.iter().map(Vec::len).min().unwrap_or(0);
        if output_len < OUTPUT_FRAMES {
            return Err(ResampleError::InsufficientOutputBufferSize {
                expected: OUTPUT_FRAMES,
                actual: output_len,
            });
        }

        for (history, source) in self.buffer.iter_mut().zip(input) {
            history.copy_within(
                self.current_buffer_fill..self.current_buffer_fill + HISTORY,
                0,
            );
            history[HISTORY..HISTORY + frames].copy_from_slice(&source[input_offset..input_end]);
        }
        self.current_buffer_fill = frames;
        let step = 1.0 / self.ratio;
        let increment = (1.0 / self.target_ratio - step) / OUTPUT_FRAMES as f64;
        let end = self.backend.process(
            self.last_index,
            step,
            increment,
            self.sincs.rows(),
            &self.buffer,
            output,
        );
        self.last_index = end - frames as f64;
        self.ratio = self.target_ratio;
        self.needed_input = input_size(self.ratio, self.target_ratio, self.last_index);
        Ok((frames, OUTPUT_FRAMES))
    }
}

#[inline]
fn size_as_usize(size: f64) -> usize {
    let frames = size as i128;
    assert!(
        !size.is_nan() && frames <= usize::MAX as i128,
        "resampling frame count does not fit usize"
    );
    frames.max(0) as usize
}

#[inline]
fn input_size(ratio: f64, target: f64, last_index: f64) -> usize {
    let average = 0.5 * (1.0 / ratio + 1.0 / target);
    let overshoot = 0.5 * (1.0 / target - 1.0 / ratio);
    size_as_usize(
        (last_index + OUTPUT_FRAMES as f64 * average + overshoot + SINC_LEN as f64).ceil(),
    )
}

/// Every ratio of at least one uses the same cutoff, and so the same filter.
/// It is built on first use and shared by all of those resamplers.
static UPSAMPLING_SINCS: LazyLock<Vec<AlignedRow>> = LazyLock::new(|| make_sincs(CUTOFF));

enum Sincs {
    Shared(&'static [AlignedRow]),
    Owned(Vec<AlignedRow>),
}

impl Sincs {
    fn new(ratio: f64) -> Self {
        if ratio >= 1.0 {
            Self::Shared(&UPSAMPLING_SINCS)
        } else {
            Self::Owned(make_sincs(CUTOFF * ratio as f32))
        }
    }

    #[inline]
    fn rows(&self) -> &[AlignedRow] {
        match self {
            Self::Shared(rows) => rows,
            Self::Owned(rows) => rows,
        }
    }
}

fn make_sincs(cutoff: f32) -> Vec<AlignedRow> {
    const TOTAL: usize = SINC_LEN * OVERSAMPLING_FACTOR;
    const HALF: usize = SINC_LEN / 2;
    const LAST: usize = OVERSAMPLING_FACTOR - 1;
    const STEP: f64 = 2.0 * std::f64::consts::PI / TOTAL as f64;
    // The reference squares a periodic Blackman-Harris window, evaluated in f64
    // and rounded to f32:
    //   0.35875 - 0.48829 cos(t) + 0.14128 cos(2t) - 0.01168 cos(3t)
    // As a cubic in cos(t) it needs one cosine per sample, which comes from the
    // angle-addition identity. The f64 rounding differs, but at every index the
    // exact value is further from an f32 rounding boundary than the error of
    // either form, so the f32 window is identical and exactly symmetric.
    const C0: f64 = 0.35875 - 0.14128;
    const C1: f64 = 3.0 * 0.01168 - 0.48829;
    const C2: f64 = 2.0 * 0.14128;
    const C3: f64 = -4.0 * 0.01168;
    let fine: [(f64, f64); OVERSAMPLING_FACTOR] =
        std::array::from_fn(|phase| (phase as f64 * STEP).sin_cos());

    let mut rows: Vec<AlignedRow> = (0..OVERSAMPLING_FACTOR)
        .map(|_| AlignedRow([0.0; SINC_LEN]))
        .collect();
    let sample = |x: usize, sin: f64, cos: f64| {
        let (fine_sin, fine_cos) = fine[x % OVERSAMPLING_FACTOR];
        let c = cos * fine_cos - sin * fine_sin;
        let window = (C0 + c * (C1 + c * (C2 + c * C3))) as f32;
        let pos = (x as f32 - (TOTAL / 2) as f32) * cutoff / OVERSAMPLING_FACTOR as f32;
        let sinc = if pos == 0.0 {
            1.0
        } else {
            let radians = pos * std::f32::consts::PI;
            radians.sin() / radians
        };
        (window * window) * sinc
    };
    // The window and the sinc are both even around TOTAL / 2, so each sample
    // also provides the one at TOTAL - x.
    let mut sum = 0.0f32;
    for tap in 0..HALF {
        let (sin, cos) = ((tap * OVERSAMPLING_FACTOR) as f64 * STEP).sin_cos();
        for phase in 0..OVERSAMPLING_FACTOR {
            let value = sample(tap * OVERSAMPLING_FACTOR + phase, sin, cos);
            sum += value;
            rows[LAST - phase].0[tap] = value;
            if phase != 0 {
                rows[phase - 1].0[SINC_LEN - 1 - tap] = value;
            } else if tap != 0 {
                rows[LAST].0[SINC_LEN - tap] = value;
            }
        }
    }
    rows[LAST].0[HALF] = sample(TOTAL / 2, 0.0, -1.0);
    // The f32 sum depends on its order: continue through the mirrored half.
    for tap in HALF..SINC_LEN {
        for row in rows.iter().rev() {
            sum += row.0[tap];
        }
    }
    sum /= OVERSAMPLING_FACTOR as f32;
    for row in &mut rows {
        for value in &mut row.0 {
            *value /= sum;
        }
    }
    rows
}

#[cfg(all(test, feature = "reference-tests"))]
mod backend_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference filter as Rubato computes it, one sample at a time.
    fn direct_sincs(cutoff: f32) -> Vec<Row> {
        const TOTAL: usize = SINC_LEN * OVERSAMPLING_FACTOR;
        const PI: f64 = std::f64::consts::PI;
        let mut rows = vec![[0.0; SINC_LEN]; OVERSAMPLING_FACTOR];
        let mut sum = 0.0f32;
        for x in 0..TOTAL {
            let t = x as f64;
            let window = (0.35875 - 0.48829 * (2.0 * PI * t / TOTAL as f64).cos()
                + 0.14128 * (4.0 * PI * t / TOTAL as f64).cos()
                - 0.01168 * (6.0 * PI * t / TOTAL as f64).cos()) as f32;
            let pos = (x as f32 - (TOTAL / 2) as f32) * cutoff / OVERSAMPLING_FACTOR as f32;
            let radians = pos * std::f32::consts::PI;
            let sinc = if pos == 0.0 {
                1.0
            } else {
                radians.sin() / radians
            };
            let value = (window * window) * sinc;
            sum += value;
            rows[OVERSAMPLING_FACTOR - 1 - x % OVERSAMPLING_FACTOR][x / OVERSAMPLING_FACTOR] =
                value;
        }
        sum /= OVERSAMPLING_FACTOR as f32;
        for value in rows.iter_mut().flatten() {
            *value /= sum;
        }
        rows
    }

    #[test]
    fn filter_matches_the_direct_formula_bit_for_bit() {
        for ratio in [
            0.02,
            0.125,
            1.0 / 3.0,
            0.5,
            2.0 / 3.0,
            44100.0 / 48000.0,
            0.999,
            1.0,
            6.0,
        ] {
            let cutoff = if ratio >= 1.0 {
                CUTOFF
            } else {
                CUTOFF * ratio as f32
            };
            let sincs = Sincs::new(ratio);
            let expected = direct_sincs(cutoff);
            assert_eq!(sincs.rows().len(), expected.len());
            for (phase, (actual, expected)) in sincs.rows().iter().zip(&expected).enumerate() {
                assert_eq!(
                    actual.0.map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "ratio {ratio}, phase {phase}"
                );
            }
        }
    }

    #[test]
    fn stereo_matches_two_mono_streams_bit_for_bit() {
        let input: Vec<Vec<f32>> = [0.047f32, 0.331]
            .iter()
            .map(|step| (0..65536).map(|i| (i as f32 * step).sin()).collect())
            .collect();
        for ratio in [0.5, 44100.0 / 48000.0, 1.0, 48000.0 / 44100.0, 6.0] {
            let mut stereo = Resampler::new(ratio, 64.0, 2).unwrap();
            let mut mono = [(); 2].map(|()| Resampler::new(ratio, 64.0, 1).unwrap());
            let mut actual = vec![vec![0.0; OUTPUT_FRAMES]; 2];
            let mut offset = 0;
            for _ in 0..64 {
                let used = stereo.process(&input, offset, &mut actual).unwrap();
                for (channel, resampler) in mono.iter_mut().enumerate() {
                    let mut expected = vec![vec![0.0; OUTPUT_FRAMES]];
                    let source = std::slice::from_ref(&input[channel]);
                    assert_eq!(resampler.process(source, offset, &mut expected), Ok(used));
                    assert!(
                        actual[channel]
                            .iter()
                            .zip(&expected[0])
                            .all(|(a, b)| a.to_bits() == b.to_bits()),
                        "ratio {ratio}, channel {channel}"
                    );
                }
                offset += used.0;
            }
        }
    }
}
