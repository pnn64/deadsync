use deadlib_audio_loudness::{Analyzer, Error};
use ebur128::{EbuR128, Mode};

fn reference(channels: u32, rate: u32) -> EbuR128 {
    EbuR128::new(channels, rate, Mode::I | Mode::TRUE_PEAK).unwrap()
}

// Check the public f64 output as well as the exact f32 values stored by
// DeadSync's ReplayGain cache. Preserve infinities and NaNs.
fn same(actual: f64, expected: f64, what: &str, context: &str) {
    assert!(
        actual.to_bits() == expected.to_bits() || (actual.is_nan() && expected.is_nan()),
        "{context} {what}: f64 actual={actual:.17e} expected={expected:.17e}"
    );
    let a = actual as f32;
    let b = expected as f32;
    assert!(
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
        "{context} {what}: actual={actual:.17e} expected={expected:.17e} (f32 {a:?} vs {b:?})"
    );
}

fn compare(a: &Analyzer, b: &EbuR128, channels: u32, context: &str) {
    same(
        a.loudness_global().unwrap(),
        b.loudness_global().unwrap(),
        "LUFS",
        context,
    );
    for ch in 0..channels {
        same(
            a.true_peak(ch).unwrap(),
            b.true_peak(ch).unwrap(),
            &format!("peak[{ch}]"),
            context,
        );
    }
}

fn next_random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn pcm(rate: u32, channels: usize, frames: usize, kind: usize) -> Vec<i16> {
    let mut random = 0xc063_28b9_1cde_4f83u64;
    let step = (rate as usize + 5) / 10;
    let mut data = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        for ch in 0..channels {
            let r = next_random(&mut random) as i16;
            let x = match kind {
                0 => 0,
                1 => r,
                2 => {
                    // Quiet, loud, silent, and near-absolute-gate intervals.
                    let scale = [0.0, 0.0001, 0.002, 0.6, 0.03, 1.0, 0.001, 0.0][(i / step) % 8];
                    (f64::from(r) * scale) as i16
                }
                3 => {
                    // Off-phase, high-frequency, near-full-scale tones.
                    let phase = i as f64 * (0.25 + 0.013 * ch as f64) * std::f64::consts::TAU + 0.4;
                    (phase.sin() * (32767.0 - ch as f64 * 1901.0)) as i16
                }
                4 => {
                    // Isolated impulses, final partial block, min/max endpoints.
                    if i % (step + 1) == ch || i + 1 == frames {
                        if (i + ch) % 2 == 0 {
                            i16::MIN
                        } else {
                            i16::MAX
                        }
                    } else {
                        0
                    }
                }
                5 => {
                    // Independent channels with DC and channel-specific bursts.
                    if (i / step) % channels == ch {
                        r / (ch as i16 + 1)
                    } else {
                        (ch as i16 * 97) - 331
                    }
                }
                _ => unreachable!(),
            };
            data.push(x);
        }
    }
    data
}

fn check_stream(rate: u32, channels: u32, data: &[i16], chunks: &[usize], label: &str) {
    let c = channels as usize;
    let mut a = Analyzer::new(channels, rate).unwrap();
    let mut b = reference(channels, rate);
    compare(&a, &b, channels, label);
    let mut start = 0;
    let mut chunk = 0;
    while start < data.len() {
        let end = (start + chunks[chunk % chunks.len()] * c).min(data.len());
        a.add_frames_i16(&data[start..end]).unwrap();
        b.add_frames_i16(&data[start..end]).unwrap();
        start = end;
        chunk += 1;
        if chunk <= 4 || chunk.is_multiple_of(11) || start == data.len() {
            compare(&a, &b, channels, &format!("{label}, frame={}", start / c));
        }
        a.add_frames_i16(&[]).unwrap();
        b.add_frames_i16(&[]).unwrap();
    }
    compare(&a, &b, channels, label);
    // Independent whole-buffer oracle detects dependence on caller packet sizes.
    let mut whole = reference(channels, rate);
    whole.add_frames_i16(data).unwrap();
    compare(
        &a,
        &whole,
        channels,
        &format!("{label}, whole-buffer oracle"),
    );
}

#[test]
fn all_channel_layouts_and_signal_families() {
    for channels in 1..=8 {
        for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
            for kind in 0..6 {
                let frames = ((rate + 5) / 10 * 9 + 17) as usize;
                let data = pcm(rate, channels as usize, frames, kind);
                let label = format!("{channels}ch {rate}Hz signal={kind}");
                check_stream(
                    rate,
                    channels,
                    &data,
                    &[1, 17, 127, 4096, 511, 8209],
                    &label,
                );
            }
        }
    }
}

#[test]
fn rounding_and_oversampling_boundaries() {
    for rate in [
        7999, 8004, 8005, 11025, 22050, 47999, 48001, 88200, 95999, 96001, 176400, 191999, 192001,
        384000,
    ] {
        for channels in [1, 2, 6, 8] {
            let step = ((rate + 5) / 10) as usize;
            let data = pcm(rate, channels as usize, step * 6 + 3, 5);
            check_stream(
                rate,
                channels,
                &data,
                &[1, step - 1, step, step + 1, 4096],
                &format!("boundary rate {rate} ch {channels}"),
            );
        }
    }
}

#[test]
fn gating_boundaries_and_partial_frames() {
    for channels in [1, 2, 5, 6, 8] {
        let rate = 11025;
        let step = ((rate + 5) / 10) as usize;
        for frames in [
            1,
            11,
            step * 4 - 1,
            step * 4,
            step * 4 + 1,
            step * 5 - 1,
            step * 5,
            step * 5 + 1,
            step * 11 + 3,
        ] {
            let data = pcm(rate, channels as usize, frames, 4);
            check_stream(
                rate,
                channels,
                &data,
                &[1, 2, 5, 31, 257, 1024],
                &format!("gate boundary {frames} frames {channels}ch"),
            );
        }
    }
}

#[test]
fn invalid_input_preserves_state() {
    assert!(matches!(Analyzer::new(0, 48000), Err(Error::NoMem)));
    assert!(matches!(Analyzer::new(9, 48000), Err(Error::NoMem)));
    for rate in [0, 15, 2_822_401, u32::MAX] {
        assert!(matches!(Analyzer::new(2, rate), Err(Error::NoMem)));
        assert!(reference_error(2, rate));
    }
    let mut a = Analyzer::new(2, 48000).unwrap();
    let mut b = reference(2, 48000);
    assert_eq!(a.add_frames_i16(&[1, 2, 3]), Err(Error::NoMem));
    assert!(b.add_frames_i16(&[1, 2, 3]).is_err());
    assert_eq!(a.true_peak(2), Err(Error::InvalidChannelIndex));
    assert!(b.true_peak(2).is_err());
    compare(&a, &b, 2, "invalid initial input");
    let data = pcm(48000, 2, 24001, 3);
    a.add_frames_i16(&data).unwrap();
    b.add_frames_i16(&data).unwrap();
    assert_eq!(a.add_frames_i16(&[32767]), Err(Error::NoMem));
    assert!(b.add_frames_i16(&[32767]).is_err());
    compare(&a, &b, 2, "invalid midstream input");
}

fn reference_error(channels: u32, rate: u32) -> bool {
    EbuR128::new(channels, rate, Mode::I | Mode::TRUE_PEAK).is_err()
}

#[test]
fn long_dynamic_track_and_silence_tail() {
    let rate = 48000;
    let mut data = pcm(rate, 2, rate as usize * 45, 2);
    data.extend(std::iter::repeat_n(0, rate as usize * 2 * 8));
    check_stream(
        rate,
        2,
        &data,
        &[4096, 1152, 960, 1, 8192],
        "long dynamic track",
    );
}

#[test]
fn history_growth_past_reference_initial_capacity() {
    let rate = 8000;
    // More than 5000 accepted 100 ms gates; forces the history to grow.
    let data = pcm(rate, 1, rate as usize * 510, 1);
    check_stream(rate, 1, &data, &[4096, 8192, 1152], "510-second history");
}

#[test]
fn low_rate_reference_buffer_rounding_corner() {
    for rate in [16, 17] {
        // The reference allocates just six frames at these artificial
        // rates but needs eight for the first gate, so it panics on a
        // complete gate. Compare its valid prefix; ensure we can continue.
        let mut a = Analyzer::new(1, rate).unwrap();
        let mut b = reference(1, rate);
        let prefix = [0, -32768, 32767, 1, -1, 1000];
        a.add_frames_i16(&prefix).unwrap();
        b.add_frames_i16(&prefix).unwrap();
        compare(&a, &b, 1, "low-rate prefix");
        a.add_frames_i16(&[1000; 16]).unwrap();
        assert!(a.true_peak(0).unwrap() >= 1.0);
    }
}
