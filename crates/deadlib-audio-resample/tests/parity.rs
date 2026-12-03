//! Differential tests for the exact fixed-output configuration used by DeadSync.
//! Rubato is an oracle only; the library itself has no runtime dependencies.

use deadlib_audio_resample::{ConstructionError, ResampleError, Resampler};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{
    Adjustable, Async, FixedAsync, Indexing, Resampler as _, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};

const BLOCK: usize = 256;
const MAX_RELATIVE_RATIO: f64 = 64.0;
const SENTINEL: f32 = -123.25;

fn oracle(ratio: f64, max_relative_ratio: f64, channels: usize) -> Async<f32> {
    oracle_result(ratio, max_relative_ratio, channels).unwrap()
}

fn oracle_result(
    ratio: f64,
    max_relative_ratio: f64,
    channels: usize,
) -> Result<Async<f32>, rubato::ResamplerConstructionError> {
    Async::new_sinc(
        ratio,
        max_relative_ratio,
        &SincInterpolationParameters {
            sinc_len: 256,
            f_cutoff: Some(0.95),
            oversampling_factor: 128,
            interpolation: SincInterpolationType::Linear,
            window: WindowFunction::BlackmanHarris2,
        },
        BLOCK,
        channels,
        FixedAsync::Output,
    )
}

// Use the logical extents of the supplied buffers, including short/ragged
// buffers, so the oracle performs its own validation of the requested call.
fn oracle_process(
    resampler: &mut Async<f32>,
    input: &[Vec<f32>],
    offset: usize,
    output: &mut [Vec<f32>],
    partial: Option<usize>,
) -> Result<(usize, usize), rubato::ResampleError> {
    let in_frames = input.iter().map(Vec::len).min().unwrap_or(0);
    let out_frames = output.iter().map(Vec::len).min().unwrap_or(0);
    let in_view = SequentialSliceOfVecs::new(input, input.len(), in_frames).unwrap();
    let out_channels = output.len();
    let mut out_view = SequentialSliceOfVecs::new_mut(output, out_channels, out_frames).unwrap();
    let indexing = Indexing {
        input_offset: offset,
        partial_len: partial,
        ..Indexing::default()
    };
    resampler.process_into_buffer(&in_view, &mut out_view, Some(&indexing))
}

#[derive(Clone, Copy, Debug)]
enum Signal {
    Silence,
    Impulse,
    Pcm,
    Sines,
    Noise,
    NearRounding,
    Mixed,
}

const SIGNALS: [Signal; 7] = [
    Signal::Silence,
    Signal::Impulse,
    Signal::Pcm,
    Signal::Sines,
    Signal::Noise,
    Signal::NearRounding,
    Signal::Mixed,
];

fn hash_sample(frame: usize, channel: usize) -> u32 {
    let mut value =
        (frame as u64).wrapping_add((channel as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (value ^ (value >> 31)) as u32
}

fn sample(signal: Signal, frame: usize, channel: usize) -> f32 {
    match signal {
        Signal::Silence => {
            if frame & 1 == 0 {
                0.0
            } else {
                -0.0
            }
        }
        Signal::Impulse => match (frame + channel * 17) % 1021 {
            0 | 127 | 256 | 511 => 1.0,
            1 | 128 | 255 | 512 => -1.0,
            _ => 0.0,
        },
        Signal::Pcm => f32::from(hash_sample(frame, channel) as i16) / 32768.0,
        Signal::Sines => {
            let time = frame as f64;
            let phase = channel as f64 * 0.43;
            (0.53 * (time * 0.061_259 + phase).sin()
                + 0.31 * (time * 1.037_119 - phase).sin()
                + 0.13 * (time * 2.931_007 + phase * 2.0).sin()) as f32
        }
        Signal::Noise => {
            // Deliberately include amplitudes above unity to exercise PCM
            // saturation after the sinc's ringing/overshoot.
            (hash_sample(frame, channel) >> 8) as f32 * (2.5 / 16_777_216.0) - 1.25
        }
        Signal::NearRounding => {
            let block = frame / 513 + channel * 11;
            let level = [0.0, 1.0, 127.0, 1023.0, 16383.0, 32766.0][block % 6];
            let base = ((level + 0.5) / 32767.0) as f32;
            let bits = base.to_bits();
            let nearby = f32::from_bits(match block % 3 {
                0 => bits - 1,
                1 => bits,
                _ => bits + 1,
            });
            if block & 1 == 0 { nearby } else { -nearby }
        }
        Signal::Mixed => sample(
            SIGNALS[(frame / 521 + channel) % (SIGNALS.len() - 1)],
            frame,
            channel,
        ),
    }
}

fn input_block(
    channels: usize,
    offset: usize,
    frames: usize,
    position: usize,
    signal: Signal,
) -> Vec<Vec<f32>> {
    (0..channels)
        .map(|ch| {
            // A poisoned prefix and a varying poisoned suffix catch incorrect
            // offset calculation and reads outside the requested frame range.
            let mut plane = vec![SENTINEL; offset + frames + 13 + ch];
            for (i, dst) in plane[offset..offset + frames].iter_mut().enumerate() {
                *dst = sample(signal, position + i, ch);
            }
            plane
        })
        .collect()
}

fn pcm(sample: f32) -> i16 {
    // Equivalent to the production conversion from the normalized f32 output
    // to saturated, nearest i16 with ties away from zero.
    (sample * 32767.0).round() as i16
}

// Compare the structured error and its payload; NaNs need bit equality rather
// than PartialEq. Keeping this independent of Display avoids coupling the
// contract to diagnostic wording.
fn assert_resample_error(actual: ResampleError, expected: rubato::ResampleError) {
    use rubato::ResampleError as OracleError;
    match (actual, expected) {
        (
            ResampleError::RatioOutOfBounds {
                provided: a,
                original: b,
                max_relative_ratio: c,
            },
            OracleError::RatioOutOfBounds {
                provided: x,
                original: y,
                max_relative_ratio: z,
            },
        ) => {
            assert_eq!(a.to_bits(), x.to_bits());
            assert_eq!(b.to_bits(), y.to_bits());
            assert_eq!(c.to_bits(), z.to_bits());
        }
        (
            ResampleError::WrongNumberOfInputChannels {
                expected: a,
                actual: b,
            },
            OracleError::WrongNumberOfInputChannels {
                expected: x,
                actual: y,
            },
        )
        | (
            ResampleError::WrongNumberOfOutputChannels {
                expected: a,
                actual: b,
            },
            OracleError::WrongNumberOfOutputChannels {
                expected: x,
                actual: y,
            },
        )
        | (
            ResampleError::InsufficientInputBufferSize {
                expected: a,
                actual: b,
            },
            OracleError::InsufficientInputBufferSize {
                expected: x,
                actual: y,
            },
        )
        | (
            ResampleError::InsufficientOutputBufferSize {
                expected: a,
                actual: b,
            },
            OracleError::InsufficientOutputBufferSize {
                expected: x,
                actual: y,
            },
        ) => assert_eq!((a, b), (x, y)),
        (actual, expected) => panic!("error mismatch: {actual:?} vs {expected:?}"),
    }
}

fn assert_construction_error(
    actual: ConstructionError,
    expected: rubato::ResamplerConstructionError,
) {
    use rubato::ResamplerConstructionError as OracleError;
    match (actual, expected) {
        (ConstructionError::InvalidRatio(a), OracleError::InvalidRatio(b))
        | (ConstructionError::InvalidRelativeRatio(a), OracleError::InvalidRelativeRatio(b)) => {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        (actual, expected) => panic!("construction error mismatch: {actual:?} vs {expected:?}"),
    }
}

struct Pair {
    candidate: Resampler,
    oracle: Async<f32>,
    channels: usize,
    actual: Vec<Vec<f32>>,
    expected: Vec<Vec<f32>>,
}

impl Pair {
    fn new(ratio: f64, max_relative_ratio: f64, channels: usize) -> Self {
        let candidate = Resampler::new(ratio, max_relative_ratio, channels).unwrap();
        let oracle = oracle(ratio, max_relative_ratio, channels);
        let output: Vec<_> = (0..channels)
            .map(|ch| vec![SENTINEL; BLOCK + 17 + ch])
            .collect();
        let pair = Self {
            candidate,
            oracle,
            channels,
            actual: output.clone(),
            expected: output,
        };
        pair.assert_state("construction");
        pair
    }

    fn assert_state(&self, context: &str) {
        assert_eq!(
            self.candidate.nbr_channels(),
            self.oracle.nbr_channels(),
            "{context}: channels"
        );
        assert_eq!(
            self.candidate.output_frames_max(),
            self.oracle.output_frames_max(),
            "{context}: output maximum"
        );
        assert_eq!(
            self.candidate.input_frames_next(),
            self.oracle.input_frames_next(),
            "{context}: next input size"
        );
    }

    fn need(&self) -> usize {
        self.oracle.input_frames_next()
    }

    fn process(
        &mut self,
        input: &[Vec<f32>],
        offset: usize,
        partial: Option<usize>,
        context: &str,
    ) -> (usize, usize) {
        self.assert_state(context);
        let need = self.need();
        for plane in self.actual.iter_mut().chain(&mut self.expected) {
            plane.fill(SENTINEL);
        }
        let expected = oracle_process(&mut self.oracle, input, offset, &mut self.expected, partial)
            .unwrap_or_else(|error| panic!("{context}: oracle failed: {error:?}"));
        let actual = self
            .candidate
            .process(input, offset, &mut self.actual)
            .unwrap_or_else(|error| panic!("{context}: candidate failed: {error:?}"));
        assert_eq!(expected, (need, BLOCK), "{context}: oracle frame counts");
        assert_eq!(actual, expected, "{context}: frame counts");
        for (ch, (actual, expected)) in self.actual.iter().zip(&self.expected).enumerate() {
            assert_eq!(
                actual.len(),
                expected.len(),
                "{context}: output plane length"
            );
            for (i, (&a, &b)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "{context}, channel {ch}, frame {i}: got {a:?}, expected {b:?}"
                );
                if i < BLOCK {
                    assert_eq!(pcm(a), pcm(b), "{context}, PCM channel {ch}, frame {i}");
                } else {
                    assert_eq!(
                        a.to_bits(),
                        SENTINEL.to_bits(),
                        "{context}, channel {ch}: wrote past fixed output block"
                    );
                }
            }
        }
        self.assert_state(context);
        actual
    }

    fn step(&mut self, offset: usize, position: usize, signal: Signal, context: &str) -> usize {
        let input = input_block(self.channels, offset, self.need(), position, signal);
        self.process(&input, offset, None, context).0
    }

    fn ratio(&mut self, ratio: f64, ramp: bool, accepted: bool) {
        let expected = self.oracle.set_resample_ratio(ratio, ramp);
        let actual = self.candidate.set_resample_ratio(ratio, ramp);
        assert_eq!(
            expected.is_ok(),
            accepted,
            "oracle ratio {ratio}, ramp {ramp}"
        );
        assert_eq!(
            actual.is_ok(),
            accepted,
            "candidate ratio {ratio}, ramp {ramp}"
        );
        if !accepted {
            assert_resample_error(actual.unwrap_err(), expected.unwrap_err());
        }
        self.assert_state("after ratio request");
    }

    fn reset(&mut self) {
        self.oracle.reset();
        self.candidate.reset();
        self.assert_state("after reset");
    }
}

#[test]
fn fixed_rate_matrix_has_bit_exact_f32_and_pcm_output() {
    // Include native audio rates, pitch changes across the production range,
    // asymmetric channel layouts, and ratios larger than a full output block.
    let cases = [
        (8_000, 48_000, 1, 1.0),
        (11_025, 44_100, 2, 1.0),
        (22_050, 48_000, 2, 1.0),
        (32_000, 44_100, 3, 1.0),
        (44_100, 48_000, 2, 1.0),
        (48_000, 44_100, 2, 1.0),
        (48_000, 48_000, 1, 1.0),
        (48_000, 48_000, 4, 1.0),
        (44_100, 96_000, 6, 1.0),
        (96_000, 44_100, 8, 1.0),
        (192_000, 48_000, 2, 1.0),
        (48_000, 8_000, 2, 1.0),
        (48_000, 48_000, 9, 1.25),
        (44_100, 48_000, 2, 0.75),
        (48_000, 44_100, 2, 8.0),
        (48_000, 48_000, 2, 0.05),
        (8_000, 192_000, 1, 0.05),
        (192_000, 8_000, 1, 8.0),
    ];
    let offsets = [0, 1, 7, 31, 255, 513];
    for (source, destination, channels, speed) in cases {
        let ratio = f64::from(destination) / f64::from(source) / speed;
        let mut pair = Pair::new(ratio, MAX_RELATIVE_RATIO, channels);
        let mut position = 0;
        for block in 0..SIGNALS.len() * 5 {
            let signal = SIGNALS[block / 5];
            let context = format!(
                "{source} -> {destination}, channels {channels}, speed {speed}, \
                 block {block}, {signal:?}, source frame {position}"
            );
            position += pair.step(offsets[block % offsets.len()], position, signal, &context);
        }
    }
}

#[test]
fn long_stream_uses_growing_offsets_without_losing_history() {
    let mut pair = Pair::new(44_100.0 / 48_000.0, MAX_RELATIVE_RATIO, 2);
    let blocks = 1024;
    let input = input_block(2, 23, blocks * 300 + 512, 0, Signal::Mixed);
    let mut position = 23;
    let mut consumed = 0;
    let mut produced = 0;
    for block in 0..blocks {
        let context = format!("long stream block {block}, offset {position}");
        let (input_frames, output_frames) = pair.process(&input, position, None, &context);
        position += input_frames;
        consumed += input_frames;
        produced += output_frames;
    }
    assert_eq!(produced, blocks * BLOCK);
    assert_eq!(position, 23 + consumed);
    // Allow the initial sinc delay and integer frame rounding, but no
    // accumulated frame-count drift over the long steady-rate history.
    let expected_input = produced as f64 * 48_000.0 / 44_100.0;
    assert!((consumed as f64 - expected_input).abs() <= 256.0);
}

#[test]
fn zero_input_blocks_at_large_upsampling_ratios() {
    let mut pair = Pair::new(512.0, MAX_RELATIVE_RATIO, 2);
    let mut position = 0;
    let mut empty_blocks = 0;
    let mut nonzero_blocks = 0;
    // At 512x the initial sinc delay spans hundreds of output blocks.
    for block in 0..600 {
        let need = pair.need();
        let offset = if need == 0 { 0 } else { 5 };
        let input = if need == 0 {
            empty_blocks += 1;
            vec![Vec::new(); 2]
        } else {
            input_block(2, offset, need, position, Signal::Pcm)
        };
        position += pair
            .process(&input, offset, None, &format!("large ratio block {block}"))
            .0;
        if pair
            .actual
            .iter()
            .any(|plane| plane[..BLOCK].iter().any(|&value| value != 0.0))
        {
            nonzero_blocks += 1;
        }
    }
    assert!(empty_blocks > 0, "test must exercise zero-frame input");
    assert!(
        nonzero_blocks > 0,
        "test must reach real signal after initial delay"
    );
}

#[test]
fn initial_history_and_explicit_final_padding_match_oracle_partial_input() {
    for (ratio, channels) in [(0.23, 1), (44_100.0 / 48_000.0, 2), (1.0, 3), (2.7, 2)] {
        for tail_kind in 0..4 {
            let mut pair = Pair::new(ratio, MAX_RELATIVE_RATIO, channels);
            let mut position = 0;
            for block in 0..9 {
                position += pair.step(
                    11,
                    position,
                    Signal::Impulse,
                    &format!("initial/history ratio {ratio}, tail {tail_kind}, block {block}"),
                );
            }
            let need = pair.need();
            let valid = match tail_kind {
                0 => 0,
                1 => 1.min(need),
                2 => need / 2,
                _ => need.saturating_sub(1),
            };
            let offset = 37;
            let mut input = input_block(channels, offset, need, position, Signal::Pcm);
            for plane in &mut input {
                plane[offset + valid..offset + need].fill(0.0);
            }
            // Candidate accepts explicit zero padding, as the real caller
            // provides; Rubato separately uses its partial-input operation.
            pair.process(
                &input,
                offset,
                Some(valid),
                &format!("partial tail {ratio}/{valid}"),
            );
            for flush in 0..4 {
                let need = pair.need();
                let mut input = input_block(channels, offset, need, position, Signal::Silence);
                for plane in &mut input {
                    plane[offset..offset + need].fill(0.0);
                }
                pair.process(
                    &input,
                    offset,
                    Some(0),
                    &format!("flush {ratio}/{tail_kind}/{flush}"),
                );
            }
            for plane in &pair.actual {
                assert!(plane[..BLOCK].iter().all(|&value| value == 0.0));
            }
        }
    }
}

#[test]
fn abrupt_and_ramped_ratios_keep_exact_state_and_original_cutoff() {
    for (original, channels) in [(1.0, 2), (48_000.0 / 44_100.0, 1), (0.5, 3)] {
        let mut pair = Pair::new(original, MAX_RELATIVE_RATIO, channels);
        let mut position = 0;
        for block in 0..8 {
            position += pair.step(
                3,
                position,
                Signal::Pcm,
                &format!("warmup {original}/{block}"),
            );
        }
        // Down and up ramps including the sharp maximum-range transitions
        // that are particularly sensitive to reciprocal-step rounding.
        for (index, (factor, ramp)) in [
            (0.93, false),
            (1.17, true),
            (0.75, true),
            (1.001, false),
            (8.0, true),
            (1.0 / 8.0, true),
            (64.0, false),
            (1.0 / 64.0, true),
            (64.0, true),
            (1.0 / 64.0, false),
            (1.0, true),
        ]
        .into_iter()
        .enumerate()
        {
            pair.ratio(original * factor, ramp, true);
            for block in 0..4 {
                let context = format!(
                    "original {original}, change {index}, factor {factor}, ramp {ramp}, block {block}"
                );
                position += pair.step(index * 3, position, Signal::Mixed, &context);
            }
        }

        // Replacing an unprocessed pending ramp should start the next ramp
        // from the last actual ratio, not the discarded target ratio.
        pair.ratio(original * 3.0, true, true);
        pair.ratio(original * 0.37, true, true);
        pair.step(1, position, Signal::Noise, "replaced pending ramp");

        // A reset must discard history and the pending ramp and restore the
        // original ratio rather than the most recent target.
        pair.ratio(original * 2.3, true, true);
        pair.reset();
        let mut fresh = Pair::new(original, MAX_RELATIVE_RATIO, channels);
        let mut position = 0;
        for block in 0..12 {
            let offset = block % 4;
            let input = input_block(channels, offset, fresh.need(), position, Signal::Impulse);
            position += fresh.process(&input, offset, None, "fresh after reset").0;
            pair.process(&input, offset, None, "used after reset");
            for (actual, expected) in pair.actual.iter().zip(&fresh.actual) {
                for (&a, &b) in actual.iter().zip(expected) {
                    assert_eq!(a.to_bits(), b.to_bits(), "reset vs fresh block {block}");
                }
            }
        }
    }
}

#[test]
fn ratio_bounds_and_invalid_requests_do_not_mutate_stream() {
    // Powers of two make the inclusive endpoints and adjacent invalid f64
    // values unambiguous. A non-power-of-two original is covered above.
    for max in [1.0, 2.0, MAX_RELATIVE_RATIO] {
        let mut pair = Pair::new(1.0, max, 2);
        let mut position = pair.step(0, 0, Signal::Pcm, "before invalid ratio");
        let min = 1.0 / max;
        for ratio in [
            0.0,
            -0.0,
            -1.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::from_bits(min.to_bits() - 1),
            f64::from_bits(max.to_bits() + 1),
        ] {
            for ramp in [false, true] {
                pair.ratio(ratio, ramp, false);
                position += pair.step(9, position, Signal::Noise, "after invalid ratio");
            }
        }
        pair.ratio(min, true, true);
        position += pair.step(0, position, Signal::Pcm, "inclusive minimum");
        pair.ratio(max, true, true);
        pair.step(0, position, Signal::Pcm, "inclusive maximum");
    }
}

#[test]
fn invalid_constructor_ratios_match_oracle() {
    for ratio in [0.0, -0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_construction_error(
            Resampler::new(ratio, 64.0, 2).expect_err("invalid candidate ratio"),
            oracle_result(ratio, 64.0, 2).expect_err("invalid oracle ratio"),
        );
    }
    for max in [0.0, 0.999, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_construction_error(
            Resampler::new(1.0, max, 2).expect_err("invalid candidate max ratio"),
            oracle_result(1.0, max, 2).expect_err("invalid oracle max ratio"),
        );
    }
}

#[test]
fn malformed_buffers_leave_output_and_history_unchanged() {
    let mut pair = Pair::new(48_000.0 / 44_100.0, MAX_RELATIVE_RATIO, 2);
    let mut position = pair.step(0, 0, Signal::Pcm, "before buffer errors");
    // All errors are checked after a nonempty history, then followed by a
    // successful call to catch any accidental advancement or buffer mutation.
    for case in 0..8 {
        let offset = 11;
        let need = pair.need();
        let mut input = vec![vec![0.13; offset + need]; 2];
        let mut actual = vec![vec![SENTINEL; BLOCK]; 2];
        let effective_offset = match case {
            0 => {
                input.pop();
                offset
            }
            1 => {
                input.push(input[0].clone());
                offset
            }
            2 => {
                input[1].pop();
                offset
            }
            3 => offset + 1,
            4 => {
                actual.pop();
                offset
            }
            5 => {
                actual.push(actual[0].clone());
                offset
            }
            6 => {
                actual[0].pop();
                offset
            }
            _ => {
                actual[1].clear();
                offset
            }
        };
        let before = actual.clone();
        let mut expected = actual.clone();
        let expected_error = oracle_process(
            &mut pair.oracle,
            &input,
            effective_offset,
            &mut expected,
            None,
        )
        .expect_err("oracle accepted malformed buffers");
        let actual_error = pair
            .candidate
            .process(&input, effective_offset, &mut actual)
            .expect_err("candidate accepted malformed buffers");
        assert_resample_error(actual_error, expected_error);
        assert_eq!(actual, before, "candidate wrote output on error {case}");
        assert_eq!(expected, before, "oracle wrote output on error {case}");
        pair.assert_state("after buffer error");
        position += pair.step(
            17,
            position,
            Signal::Mixed,
            &format!("recovery case {case}"),
        );
    }
}
