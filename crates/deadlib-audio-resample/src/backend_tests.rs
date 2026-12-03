//! Compare each available backend with the corresponding Rubato interpolator.
//! CPU detection remains mandatory even when a test bypasses normal dispatch.

use super::*;
use crate::kernel::Backend;
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::sinc_interpolator::{AnyInterpolator, ScalarInterpolator};
use rubato::{
    Adjustable, Async, FixedAsync, Indexing, Resampler as _, SincInterpolationType, WindowFunction,
};

fn reference(backend: Backend, ratio: f64, channels: usize) -> Async<f32> {
    let cutoff = if ratio >= 1.0 {
        CUTOFF
    } else {
        CUTOFF * ratio as f32
    };
    let window = WindowFunction::BlackmanHarris2;
    let interpolator = match backend {
        Backend::Scalar => AnyInterpolator::Scalar(ScalarInterpolator::new(
            SINC_LEN,
            OVERSAMPLING_FACTOR,
            cutoff,
            window,
        )),
        #[cfg(target_arch = "x86_64")]
        Backend::Avx => AnyInterpolator::Avx(
            rubato::sinc_interpolator::sinc_interpolator_avx::AvxInterpolator::new(
                SINC_LEN,
                OVERSAMPLING_FACTOR,
                cutoff,
                window,
            )
            .unwrap(),
        ),
        #[cfg(target_arch = "x86_64")]
        Backend::Sse => AnyInterpolator::Sse(
            rubato::sinc_interpolator::sinc_interpolator_sse::SseInterpolator::new(
                SINC_LEN,
                OVERSAMPLING_FACTOR,
                cutoff,
                window,
            )
            .unwrap(),
        ),
        #[cfg(target_arch = "aarch64")]
        Backend::Neon => AnyInterpolator::Neon(
            rubato::sinc_interpolator::sinc_interpolator_neon::NeonInterpolator::new(
                SINC_LEN,
                OVERSAMPLING_FACTOR,
                cutoff,
                window,
            )
            .unwrap(),
        ),
    };
    Async::new_with_sinc_interpolator(
        ratio,
        64.0,
        SincInterpolationType::Linear,
        interpolator,
        cutoff,
        OUTPUT_FRAMES,
        channels,
        FixedAsync::Output,
    )
    .unwrap()
}

fn compare(backend: Backend) {
    for channels in [1, 2, 3, 6, 8] {
        for ratio in [0.125, 0.5, 0.75, 1.0, 48000.0 / 44100.0, 4.0, 20.0] {
            let mut candidate = Resampler::new(ratio, 64.0, channels).unwrap();
            candidate.backend = backend;
            let mut oracle = reference(backend, ratio, channels);
            let mut actual = vec![vec![0.0; OUTPUT_FRAMES]; channels];
            let mut expected = actual.clone();
            let mut position = 0usize;
            for block in 0..64 {
                match block {
                    16 | 32 => {
                        let new_ratio = ratio * if block == 16 { 0.75 } else { 1.25 };
                        let ramp = block == 32;
                        oracle.set_resample_ratio(new_ratio, ramp).unwrap();
                        candidate.set_resample_ratio(new_ratio, ramp).unwrap();
                    }
                    48 => {
                        oracle.reset();
                        candidate.reset();
                    }
                    _ => {}
                }
                let frames = oracle.input_frames_next();
                assert_eq!(candidate.input_frames_next(), frames);
                let offset = block % 9;
                let input: Vec<Vec<f32>> = (0..channels)
                    .map(|channel| {
                        (0..frames + offset)
                            .map(|frame| {
                                if frame < offset {
                                    return -123.25;
                                }
                                let index = position + frame - offset;
                                match block % 8 {
                                    0 => -0.0,
                                    1 => {
                                        if index.is_multiple_of(129) {
                                            1.0
                                        } else {
                                            0.0
                                        }
                                    }
                                    _ => {
                                        let mut hash = (index as u32).wrapping_add(
                                            (channel as u32).wrapping_mul(0x9e37_79b9),
                                        );
                                        hash ^= hash >> 16;
                                        hash = hash.wrapping_mul(0x21f0_aaad);
                                        hash ^= hash >> 15;
                                        f32::from(hash as i16) / 32768.0
                                    }
                                }
                            })
                            .collect()
                    })
                    .collect();
                let input_view =
                    SequentialSliceOfVecs::new(&input, channels, frames + offset).unwrap();
                let mut output_view =
                    SequentialSliceOfVecs::new_mut(&mut expected, channels, OUTPUT_FRAMES).unwrap();
                let indexing = Indexing {
                    input_offset: offset,
                    ..Indexing::default()
                };
                let counts = oracle
                    .process_into_buffer(&input_view, &mut output_view, Some(&indexing))
                    .unwrap();
                assert_eq!(
                    candidate.process(&input, offset, &mut actual).unwrap(),
                    counts
                );
                for (ch, (a, b)) in actual.iter().zip(&expected).enumerate() {
                    for (sample, (&a, &b)) in a.iter().zip(b).enumerate() {
                        assert_eq!(
                            a.to_bits(),
                            b.to_bits(),
                            "{backend:?}: ratio {ratio}, channel {ch}, block {block}, sample {sample}"
                        );
                    }
                }
                position += frames;
            }
        }
    }
}

#[test]
fn scalar_backend_bit_exact() {
    compare(Backend::Scalar);
}

#[cfg(target_arch = "x86_64")]
#[test]
fn sse3_backend_bit_exact() {
    if std::arch::is_x86_feature_detected!("sse3") {
        compare(Backend::Sse);
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn avx_fma_backend_bit_exact() {
    if std::arch::is_x86_feature_detected!("avx") && std::arch::is_x86_feature_detected!("fma") {
        compare(Backend::Avx);
    }
}

#[cfg(target_arch = "aarch64")]
#[test]
fn neon_backend_bit_exact() {
    if std::arch::is_aarch64_feature_detected!("neon") {
        compare(Backend::Neon);
    }
}
