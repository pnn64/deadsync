#![cfg(windows)]
//! Opt-in silent playback against a real endpoint. Exclusive mode briefly owns the device.

use deadlib_audio_backend_wasapi::{WasapiAccessMode, enumerate_output_devices, prepare, start};
use deadlib_audio_core::{
    MixControls, RenderState, get_output_timing_snapshot, load_device_clock_now, music_transport,
    sfx_transport,
};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn start_default(mode: WasapiAccessMode) -> (deadlib_audio_backend_wasapi::WasapiOutputStream, u32) {
    let devices = enumerate_output_devices().expect("enumerate endpoints");
    let device = devices
        .iter()
        .find(|device| device.is_default)
        .expect("default endpoint");
    let prep =
        prepare(Some(device.id.clone()), device.name.clone(), None, mode).expect("prepare output");
    let ready = prep.ready();
    let (_transport, render_handle) =
        music_transport(ready.device_sample_rate, ready.device_channels);
    let renderer = RenderState::new(
        render_handle,
        Arc::new(MixControls::new()),
        ready.device_channels,
    );
    let (_sender, receiver) = sfx_transport(16);
    let stream = start(prep, renderer, receiver).expect("start output");
    (stream, ready.device_sample_rate)
}

#[test]
#[ignore = "requires a Windows audio endpoint with exclusive access enabled"]
fn shared_and_exclusive_render_and_release_endpoint() {
    // Reopen shared after exclusive to verify that shutdown releases the device.
    for mode in [
        WasapiAccessMode::Shared,
        WasapiAccessMode::Exclusive,
        WasapiAccessMode::Shared,
    ] {
        let (stream, sample_rate_hz) = start_default(mode);
        // Require progress throughout playback; mere Start success misses the
        // partial-exclusive-packet failure that used to occur on the first event.
        for _ in 0..5 {
            let before = load_device_clock_now(|_, _| None).3;
            thread::sleep(Duration::from_millis(100));
            let after = load_device_clock_now(|_, _| None).3;
            assert!(
                after.total_frames > before.total_frames,
                "render stalled in {mode:?}"
            );
            let after_line = after.line.expect("device clock line");
            assert!(
                after_line.nanos > before.line.map_or(0, |line| line.nanos),
                "clock stalled in {mode:?}"
            );
            if mode == WasapiAccessMode::Exclusive {
                // Every exclusive event submits one complete buffer.
                let buffer_frames = u64::from(get_output_timing_snapshot().buffer_frames);
                assert_eq!((after.total_frames - before.total_frames) % buffer_frames, 0);
            }
        }
        let timing = get_output_timing_snapshot();
        eprintln!(
            "{mode:?}: {sample_rate_hz} Hz, {} frames, period {:.3} ms, output delay {:.3} ms",
            timing.buffer_frames,
            timing.device_period_ns as f64 / 1_000_000.0,
            timing.estimated_output_delay_ns as f64 / 1_000_000.0,
        );
        let stop = Instant::now();
        drop(stream);
        assert!(stop.elapsed() < Duration::from_secs(1), "shutdown stalled");
    }
}

/// Consecutive fitted lines must agree where both apply. A per-callback anchor
/// clock disagreed by the callback wake-up jitter (hundreds of microseconds).
#[test]
#[ignore = "requires a Windows audio endpoint"]
fn shared_clock_line_is_stable_between_callbacks() {
    let (stream, sample_rate_hz) = start_default(WasapiAccessMode::Shared);
    // Let the fit settle past its nominal-rate warm-up.
    thread::sleep(Duration::from_secs(2));
    let mut previous = load_device_clock_now(|_, _| None).3.line.expect("device clock line");
    let mut steps_us = Vec::new();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let line = load_device_clock_now(|_, _| None).3.line.expect("device clock line");
        if line != previous {
            // Evaluate both lines at the newer line's anchor time.
            let step_frames = previous.frame_at(line.nanos) - line.frame as f64;
            steps_us.push(step_frames * 1e6 / f64::from(sample_rate_hz));
            previous = line;
        }
        thread::yield_now();
    }
    drop(stream);
    assert!(steps_us.len() > 100, "too few callbacks: {}", steps_us.len());
    let rms = (steps_us.iter().map(|s| s * s).sum::<f64>() / steps_us.len() as f64).sqrt();
    let max = steps_us.iter().fold(0.0f64, |m, s| m.max(s.abs()));
    eprintln!(
        "{} refits: line step rms {rms:.2} us, max {max:.2} us",
        steps_us.len()
    );
    assert!(max < 50.0, "line moved {max} us between callbacks");
}
