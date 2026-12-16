use super::*;
use std::hint::black_box;

#[path = "../../../../tests/support/allocations.rs"]
pub(super) mod allocations;
#[path = "silence_perf_tests.rs"]
mod silence;

fn samples(frames: usize, channels: usize) -> Vec<i16> {
    (0..frames * channels)
        .map(|i| ((i as u32).wrapping_mul(104729) >> 3) as i16)
        .collect()
}

#[test]
fn warmed_music_tail_needs_no_allocator_work() {
    for channels in [1, 2, 8] {
        let mut stages = processing::MusicStages::new(channels, 44_100, 48_000);
        stages.set_rate(1.0, false).unwrap();
        stages.push(&samples(731, channels));
        let mut out = Vec::with_capacity(OUT_FRAMES_PER_CALL * channels);
        while stages.pull(&mut out, channels).unwrap().is_some() {}
        allocations::assert_no_churn(|| {
            stages.finish();
            while stages.pull(&mut out, channels).unwrap().is_some() {
                black_box(&out);
            }
        });
    }
}

#[test]
fn warmed_stretch_stream_needs_no_allocator_work() {
    let input = samples(48_000, 2);
    let mut stretch = stretch::SolaStretcher::new(2, 48_000);
    stretch.set_speed_ratio(1.25);
    let mut output = vec![Vec::with_capacity(256); 2];
    let mut run = || {
        stretch.reset();
        let mut drain = |stretch: &mut stretch::SolaStretcher| {
            loop {
                for channel in &mut output {
                    channel.clear();
                }
                if stretch.pull(&mut output, 256) == 0 {
                    break;
                }
                black_box(&output);
            }
        };
        for packet in input.chunks(1152) {
            stretch.push_interleaved_i16(packet);
            drain(&mut stretch);
        }
        stretch.finish();
        drain(&mut stretch);
    };
    run();
    allocations::assert_no_churn(run);
}

#[test]
fn cold_stretch_stream_avoids_growth_reallocations() {
    for (channels, rate) in [(2usize, 0.5f32), (2, 0.75), (2, 1.25), (2, 1.5), (8, 1.25)] {
        let input = samples(48_000, channels);
        let mut output: Vec<Vec<f32>> = (0..channels).map(|_| Vec::with_capacity(256)).collect();
        let packet_samples = 576 * channels;
        let (_, counts) = allocations::measure(|| {
            let mut stretch = stretch::SolaStretcher::new(channels, 48_000);
            stretch.set_speed_ratio(rate);
            let mut drain = |stretch: &mut stretch::SolaStretcher| {
                loop {
                    for channel in &mut output {
                        channel.clear();
                    }
                    if stretch.pull(&mut output, 256) == 0 {
                        break;
                    }
                    black_box(&output);
                }
            };
            for packet in input.chunks(packet_samples) {
                stretch.push_interleaved_i16(packet);
                drain(&mut stretch);
            }
            stretch.finish();
            drain(&mut stretch);
        });
        assert_eq!(
            counts.reallocs, 0,
            "cold {channels}ch {rate}x stream reallocated channel buffers: {counts:?}"
        );
        assert_eq!(
            counts.allocs,
            2 + channels,
            "cold {channels}ch {rate}x expected only fade_weights, state vec, and one buffer per channel: {counts:?}"
        );
    }
}
