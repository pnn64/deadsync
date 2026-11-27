//! Opt-in: plays silence on the default output and measures the fitted device
//! clock. On Linux, `DEADSYNC_LINUX_BACKEND` picks the backend (pipewire, pulse,
//! jack, alsa); its server or device must be running.
//!
//! ```text
//! cargo test -p deadlib-audio --test output_clock -- --ignored --nocapture
//! ```

use deadlib_audio::{
    AudioOutputMode, InitConfig, MixControls, callback_clock_snapshot_now, prepare_output,
};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn init_config() -> InitConfig {
    InitConfig {
        output_device_index: None,
        output_mode: AudioOutputMode::Shared,
        #[cfg(target_os = "linux")]
        linux_backend: std::env::var("DEADSYNC_LINUX_BACKEND").map_or(
            deadlib_audio::LinuxAudioBackend::Auto,
            |name| {
                name.parse()
                    .expect("DEADSYNC_LINUX_BACKEND names a Linux backend")
            },
        ),
        sample_rate_hz: None,
    }
}

fn rms(values: &[f64]) -> f64 {
    (values.iter().map(|v| v * v).sum::<f64>() / values.len() as f64).sqrt()
}

fn max_abs(values: &[f64]) -> f64 {
    values.iter().fold(0.0f64, |m, v| m.max(v.abs()))
}

#[test]
#[ignore = "requires an audio output device"]
fn output_clock_line_is_stable() {
    let plan = prepare_output(&init_config(), Arc::new(MixControls::new()));
    let (session, ready, _sfx, _stream) = plan.open().expect("open output").into_parts();
    let rate = f64::from(ready.device_sample_rate);
    // Let the fit fill its 16 s anchor window.
    thread::sleep(Duration::from_secs(17));
    let mut previous = callback_clock_snapshot_now()
        .3
        .line
        .expect("device clock line");
    let mut steps_us = Vec::new();
    let mut ahead_ms = Vec::new();
    let mut jitter_us = Vec::new();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let (_, at_nanos, _, clock) = callback_clock_snapshot_now();
        let line = clock.line.expect("device clock line");
        // Rendered but not yet heard: the output delay that anchors include.
        ahead_ms.push((clock.total_frames as f64 - line.frame_at(at_nanos)) * 1e3 / rate);
        if line != previous {
            // Both lines evaluated at the newer anchor time.
            steps_us.push((previous.frame_at(line.nanos) - line.frame as f64) * 1e6 / rate);
            jitter_us.push(clock.anchor_jitter_ns / 1e3);
            previous = line;
        }
        thread::sleep(Duration::from_micros(250));
    }
    drop(session);
    let ahead_mean = ahead_ms.iter().sum::<f64>() / ahead_ms.len() as f64;
    let ahead_min = ahead_ms.iter().copied().fold(f64::INFINITY, f64::min);
    // Least squares leaves about 2 sigma / sqrt(N) at the newest anchor when
    // the jitter is white; N is the anchors in the 16 s window.
    let window_anchors = steps_us.len() as f64 / 5.0 * 16.0;
    let estimate_us = 2.0 * rms(&jitter_us) / window_anchors.sqrt();
    eprintln!(
        "{} at {} Hz: {} refits; anchor jitter {:.2} us; estimated clock error {:.2} us; line step rms {:.3} us, max {:.3} us; rendered ahead of heard {:.2} ms mean, {:.2} ms min",
        ready.backend_name,
        ready.device_sample_rate,
        steps_us.len(),
        rms(&jitter_us),
        estimate_us,
        rms(&steps_us),
        max_abs(&steps_us),
        ahead_mean,
        ahead_min,
    );
    assert!(steps_us.len() > 50, "too few callbacks: {}", steps_us.len());
}
