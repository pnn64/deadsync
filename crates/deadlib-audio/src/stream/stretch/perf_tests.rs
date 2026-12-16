//! Production SOLA kernels, scalar oracle, and full-stream PCM fingerprints.
use super::*;

fn noise(len: usize, mut seed: u32) -> Vec<i16> {
    (0..len)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16
        })
        .collect()
}

pub(super) fn reference(buffer: &[i16], pattern: &[i16]) -> usize {
    let mut best = f32::INFINITY;
    let mut offset = 0;
    for (index, candidate) in buffer.windows(pattern.len()).enumerate() {
        let score = candidate
            .iter()
            .zip(pattern)
            .fold(0.0f32, |score, (&a, &b)| {
                score + (f32::from(a) * I16_SCALE - f32::from(b) * I16_SCALE).abs()
            });
        if score < best {
            best = score;
            offset = index;
        }
    }
    offset
}

#[test]
fn correlation_matches_scalar_oracle() {
    for len in [1, 7, 8, 9, 15, 16, 17, 31, 64, 127, 360, 720] {
        for seed in 0..24 {
            let mut left = noise(len + 97, seed);
            let mut right = noise(len + 97, seed + 100);
            let mut lp = noise(len, seed + 200);
            let mut rp = noise(len, seed + 300);
            match seed % 8 {
                0 => {
                    left.fill(0);
                    lp.fill(0);
                }
                1 => {
                    right.fill(0);
                    rp.fill(0);
                }
                2 => {
                    left.fill(i16::MIN);
                    lp.fill(0);
                }
                3 => {
                    left[3] = i16::MIN;
                    right[4] = i16::MAX;
                }
                4 => {
                    left[97..].copy_from_slice(&lp);
                    right[31..31 + len].copy_from_slice(&rp);
                }
                5 => {
                    right.clone_from(&left);
                    rp.clone_from(&lp);
                }
                6 => {
                    left.fill(8192);
                    right.fill(-8192);
                }
                _ => {}
            }
            let expected = (reference(&left, &lp), reference(&right, &rp));
            assert_eq!(find_closest_match(&left, &lp), expected.0);
            assert_eq!(
                find_closest_match_stereo(&left, &lp, &right, &rp),
                expected,
                "len={len} seed={seed}"
            );
        }
    }
}

#[test]
fn correlation_preserves_winners_at_the_exact_float_limit() {
    for len in [264, 272, 360, 720, 1440] {
        let pattern = vec![i16::MIN; len];
        for extra in [254, 255, 256, 257, 258] {
            // 256 full-scale differences plus 256 PCM quanta is exactly 512.
            // Exercise integer winners and float-rounded ties on either side.
            let mut input = vec![i16::MIN; len + 97];
            input[..256].fill(i16::MAX);
            input[256] = i16::MIN + extra;
            assert_eq!(
                find_closest_match(&input, &pattern),
                reference(&input, &pattern)
            );
        }
        for seed in 0..12 {
            let mut input = noise(len + 97, seed);
            let mut pattern = noise(len, seed + 12);
            if seed % 2 == 0 {
                input.iter_mut().for_each(|sample| *sample /= 128);
                pattern.iter_mut().for_each(|sample| *sample /= 128);
            }
            assert_eq!(
                find_closest_match(&input, &pattern),
                reference(&input, &pattern)
            );
        }
    }
}

#[test]
fn flat_correlation_preserves_exact_winners_and_float_boundary() {
    for len in [31, 32, 360, 720, 1440] {
        for sample in [i16::MIN, -17, 0, 123, i16::MAX] {
            let pattern = vec![sample; len];
            for seed in 0..8 {
                let mut buffer = noise(len + 97, seed);
                if seed % 2 == 0 {
                    buffer[97..].fill(sample);
                }
                assert_eq!(
                    find_closest_match(&buffer, &pattern),
                    reference(&buffer, &pattern),
                    "len={len} sample={sample} seed={seed}"
                );
            }
        }
    }
    // At 512 the float score can hide extra quanta; the rolling sum must
    // never start with this rounded score as if it were the true PCM sum.
    let pattern = vec![i16::MIN; 360];
    for extra in [255, 256, 257, 258, 259] {
        let mut buffer = vec![i16::MIN; 457];
        buffer[..256].fill(i16::MAX);
        buffer[256] = i16::MIN + extra;
        buffer[360] = i16::MAX;
        assert_eq!(
            find_closest_match(&buffer, &pattern),
            reference(&buffer, &pattern)
        );
    }
}

#[test]
fn correlation_enters_exact_range_after_first_offset() {
    for seed in 0..16 {
        let pattern: Vec<_> = noise(720, seed)
            .into_iter()
            .enumerate()
            .map(|(i, value)| {
                let amplitude = 20_000 + (value.unsigned_abs() / 4) as i16;
                if i % 2 == 0 { amplitude } else { -amplitude }
            })
            .collect();
        let mut buffer = noise(1440, seed + 100);
        for (dst, &src) in buffer[1..721].iter_mut().zip(&pattern) {
            *dst = src / 2;
        }
        assert!(correlation_score(&buffer[..720], &pattern, f32::INFINITY) > 512.0);
        assert!(correlation_score(&buffer[1..721], &pattern, f32::INFINITY) < 512.0);
        assert_eq!(
            find_closest_match(&buffer, &pattern),
            reference(&buffer, &pattern)
        );
    }
}

#[test]
fn tight_correlation_bound_keeps_ties_and_later_exact_matches() {
    for len in [1, 7, 32, 360, 720] {
        for seed in 0..8 {
            let pattern = noise(len, seed);
            let mut buffer = noise(3 * len + 30, seed + 200);
            let first = 7;
            let last = buffer.len() - len;
            buffer[first..first + len].copy_from_slice(&pattern);
            buffer[first] ^= 1;
            buffer[last..].copy_from_slice(&pattern);
            buffer[last] ^= 1;
            assert_eq!(
                find_closest_match(&buffer, &pattern),
                reference(&buffer, &pattern)
            );
            buffer[last] ^= 1;
            assert_eq!(
                find_closest_match(&buffer, &pattern),
                reference(&buffer, &pattern)
            );
        }
    }
}

#[test]
fn retiring_and_refilling_preserves_live_pcm_with_packet_size_changes() {
    for channels in [1, 2, 6, 16] {
        let mut stretch = SolaStretcher::new(channels, 48_000);
        let mut expected = vec![Vec::new(); channels];
        for (iteration, frames) in [65_536, 1, 137, 997, 4096, 32_768, 137, 997]
            .into_iter()
            .enumerate()
        {
            let retired = stretch.data_avail_frames.saturating_sub(73);
            for channel in &mut stretch.state {
                channel.correlated_pos = retired;
            }
            stretch.min_correlated_pos = retired;
            stretch.max_correlated_pos = retired;
            stretch.uncorrelated_pos = retired;
            stretch.erase_front(retired);
            for channel in &mut expected {
                channel.drain(..retired);
            }
            let input = noise(frames * channels, iteration as u32);
            stretch.push_interleaved_i16(&input);
            for (index, (channel, expected)) in stretch.state.iter().zip(&mut expected).enumerate()
            {
                expected.extend(input.iter().skip(index).step_by(channels).copied());
                assert_eq!(&channel.data[stretch.data_start..], expected);
            }
        }
    }
}

#[test]
fn grouped_pcm_scores_preserve_rounding_and_rejection() {
    for len in [
        0, 1, 7, 8, 9, 31, 255, 256, 257, 263, 264, 265, 271, 272, 273, 360, 720, 1440, 4097,
    ] {
        for seed in 0..18 {
            let mut frames = noise(len, seed);
            let mut pattern = noise(len, seed + 7);
            if seed == 0 {
                frames.fill(i16::MAX);
                pattern.fill(i16::MIN);
            }
            if seed == 1 {
                frames.fill(1);
                pattern.fill(i16::MIN);
            }
            if seed == 16 {
                // Exactly 496 normalized units after 256 samples, followed
                // by ordinary PCM that crosses into scalar float rounding.
                frames[..len.min(256)].fill(30_720);
                pattern[..len.min(256)].fill(i16::MIN);
            }
            if seed == 17 {
                frames.iter_mut().for_each(|v| *v /= 8192);
                pattern.iter_mut().for_each(|v| *v /= 8192);
            }
            for best in [
                0.0,
                I16_SCALE,
                7.0 * I16_SCALE,
                8.0 * I16_SCALE,
                1.0,
                8.0,
                128.0,
                496.0 - I16_SCALE,
                496.0,
                496.0 + I16_SCALE,
                512.0 - I16_SCALE,
                512.0,
                512.0 + 2.0 * I16_SCALE,
                1000.0,
                f32::MAX,
                f32::INFINITY,
            ] {
                let mut expected = 0.0f32;
                for (index, (&a, &b)) in frames.iter().zip(&pattern).enumerate() {
                    expected += (f32::from(a) * I16_SCALE - f32::from(b) * I16_SCALE).abs();
                    if (index + 1) % 8 == 0 && expected >= best {
                        break;
                    }
                }
                assert_eq!(
                    correlation_score(&frames, &pattern, best).to_bits(),
                    expected.to_bits(),
                    "len={len} seed={seed} best={best}"
                );
            }
        }
    }
}

#[test]
fn deinterleaving_preserves_every_i16_value_and_channel() {
    for channels in [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 16] {
        let input = (0..65_536 * channels)
            .map(|i| ((i / channels) as u16).wrapping_add((i % channels) as u16 * 97) as i16)
            .collect::<Vec<_>>();
        let mut stretch = SolaStretcher::new(channels, 48_000);
        stretch.push_interleaved_i16(&input);
        for (index, channel) in stretch.state.iter().enumerate() {
            assert_eq!(channel.data.len(), 65_536);
            for (frame, &sample) in channel.data.iter().enumerate() {
                assert_eq!(sample, input[frame * channels + index]);
            }
        }
    }
}

#[test]
fn fixed_layout_unpacking_handles_block_boundaries_and_reused_buffers() {
    for channels in [6, 8, 16] {
        let frames = 4096 / channels + 3;
        let input = (0..frames * channels)
            .map(|i| (i as u32).wrapping_mul(503).wrapping_add(65_500) as i16)
            .collect::<Vec<_>>();
        let mut stretch = SolaStretcher::new(channels, 48_000);
        for _ in 0..2 {
            stretch.push_interleaved_i16(&input);
            assert_eq!(stretch.buffered_source_frames(), frames);
            for (index, channel) in stretch.state.iter().enumerate() {
                assert_eq!(channel.data.len(), frames);
                for (frame, &sample) in channel.data.iter().enumerate() {
                    assert_eq!(sample, input[frame * channels + index]);
                }
            }
            stretch.reset();
        }
    }
}

#[test]
fn dispatched_crossfade_matches_scalar_bits() {
    for frames in [0, 1, 7, 8, 15, 31, 256, 1440] {
        let prev = noise(frames, 7);
        let current = noise(frames, 11);
        let weights = (0..frames)
            .map(|i| (i + 137) as f32 / 2048.0)
            .collect::<Vec<_>>();
        let expected = prev
            .iter()
            .zip(&current)
            .zip(&weights)
            .map(|((&a, &b), &t)| {
                let a = f32::from(a) * I16_SCALE;
                let b = f32::from(b) * I16_SCALE;
                (b - a).mul_add(t, a).to_bits()
            })
            .collect::<Vec<_>>();
        let mut actual = Vec::new();
        append_crossfade(&prev, &current, &weights, &mut actual);
        assert_eq!(
            actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            expected
        );
        actual.clear();
        append_crossfade(&prev, &prev, &weights, &mut actual);
        assert_eq!(
            actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            prev.iter()
                .map(|&v| (f32::from(v) * I16_SCALE).to_bits())
                .collect::<Vec<_>>()
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    println!(
        "FMA available: {}; AVX2 available: {}",
        std::arch::is_x86_feature_detected!("fma"),
        std::arch::is_x86_feature_detected!("avx2")
    );
}

#[test]
fn crossfade_preserves_original_float_formula_across_pcm_range() {
    let previous: Vec<_> = (0..=u16::MAX).map(|sample| sample as i16).collect();
    let current: Vec<_> = (0..=u16::MAX).map(|sample| !sample as i16).collect();
    let weights: Vec<_> = (0..previous.len())
        .map(|i| (i % 1440 + 137) as f32 / 2048.0)
        .collect();
    let mut output = Vec::new();
    append_crossfade(&previous, &current, &weights, &mut output);
    assert_eq!(output.len(), previous.len());
    for (((&a, &b), &weight), &actual) in previous.iter().zip(&current).zip(&weights).zip(&output) {
        let a = f32::from(a) * I16_SCALE;
        let b = f32::from(b) * I16_SCALE;
        assert_eq!(actual.to_bits(), (b - a).mul_add(weight, a).to_bits());
    }
}

#[test]
fn correlation_simd_and_scalar_backends_agree_across_amplitude_modes() {
    // Exercise all three AVX2 span modes (<= 8_191, 8_192..=32_767, > 32_767),
    // odd/boundary pattern lengths, exact ties, tight-bound filtering, and
    // the SSE2 and scalar exact-PCM backends directly.
    for len in [8usize, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 330, 360] {
        for (div, seed) in [(16i16, 1u32), (3, 2), (1, 3), (16, 4), (3, 5), (1, 6)] {
            let mut buffer: Vec<i16> = noise(len + 97, seed).into_iter().map(|v| v / div).collect();
            let pattern: Vec<i16> = noise(len, seed + 50).into_iter().map(|v| v / div).collect();
            if seed >= 4 {
                // Plant a near-match early and an exact match near the end to
                // test the tight-bound pre-filter across all amplitude modes.
                buffer[13..13 + len].copy_from_slice(&pattern);
                buffer[13] ^= 1;
                if seed == 6 {
                    buffer[89..89 + len].copy_from_slice(&pattern);
                }
            }
            let expected = reference(&buffer, &pattern);
            assert_eq!(
                find_closest_match_pcm_scalar(&buffer, &pattern),
                Some(expected),
                "scalar len={len} div={div} seed={seed}"
            );
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if std::arch::is_x86_feature_detected!("sse2") {
                // SAFETY: SSE2 detected and len >= 8.
                assert_eq!(
                    unsafe { find_closest_match_pcm_sse2(&buffer, &pattern) },
                    Some(expected),
                    "sse2 len={len} div={div} seed={seed}"
                );
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if len >= 16 && std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 detected and len >= 16.
                assert_eq!(
                    unsafe { find_closest_match_pcm_avx2(&buffer, &pattern) },
                    Some(expected),
                    "avx2 len={len} div={div} seed={seed}"
                );
            }
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[test]
fn deinterleave_sse2_fallback_matches_scalar() {
    if !std::arch::is_x86_feature_detected!("sse2") {
        return;
    }
    for frames in [0usize, 1, 7, 8, 9, 15, 16, 17, 65, 137] {
        // Stereo SSE2
        let stereo = noise(frames * 2, 101);
        let mut l = vec![0i16; frames];
        let mut r = vec![0i16; frames];
        // SAFETY: SSE2 detected; slices sized to `frames`.
        let done = unsafe {
            deinterleave_stereo_sse2(stereo.as_ptr(), l.as_mut_ptr(), r.as_mut_ptr(), frames)
        };
        for i in 0..done {
            assert_eq!(l[i], stereo[i * 2], "stereo L frames={frames} i={i}");
            assert_eq!(r[i], stereo[i * 2 + 1], "stereo R frames={frames} i={i}");
        }
        // 6ch / 8ch / 16ch SSE2
        fn check_fixed<const C: usize>(frames: usize) {
            let input = noise(frames * C, 200 + C as u32);
            let mut planes = vec![vec![0i16; frames]; C];
            let dsts: [*mut i16; C] = std::array::from_fn(|c| planes[c].as_mut_ptr());
            // SAFETY: SSE2 detected; pointers valid for `frames`.
            let done = unsafe { deinterleave_fixed_sse2::<C>(input.as_ptr(), &dsts, frames) };
            for f in 0..done {
                for c in 0..C {
                    assert_eq!(
                        planes[c][f],
                        input[f * C + c],
                        "{C}ch frames={frames} f={f} c={c}"
                    );
                }
            }
        }
        check_fixed::<6>(frames);
        check_fixed::<8>(frames);
        check_fixed::<16>(frames);
    }
}
