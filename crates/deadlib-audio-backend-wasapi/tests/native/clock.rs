use super::*;
use deadlib_audio_core::{
    MixControls, load_callback_clock_snapshot_now, music_total_frames, music_transport,
    reset_music_stream_clock_state, sfx_transport, stream_position_frames_from_window,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct ClockSample {
    submitted: u64,
    padding: u32,
    available: u32,
    device_position: u64,
    device_qpc: u64,
    anchor: u64,
    base: u64,
    inferred: f64,
    reference: f64,
}

// This opt-in diagnostic writes only silence. The reference is the endpoint's
// reported stream clock, not a physical loopback or an acoustic measurement.
// Set DEADLIB_WASAPI_CLOCK_DURATION_SECS to run each shared path for 1–600 seconds.
#[test]
#[ignore = "requires a Windows output endpoint; records silent device-clock validation"]
fn device_clock_tracks_rendered_frames() {
    let duration_secs = std::env::var("DEADLIB_WASAPI_CLOCK_DURATION_SECS")
        .ok()
        .map(|value| value.parse::<u64>().expect("invalid clock run duration"))
        .unwrap_or(2);
    assert!(
        (1..=600).contains(&duration_secs),
        "clock run duration must be between 1 and 600 seconds"
    );
    let duration = Duration::from_secs(duration_secs);
    // Keep storage bounded and allocated before starting playback. A faster
    // endpoint must fail the duration check rather than silently shorten a run.
    let sample_limit = duration_secs as usize * 1_024;
    let stall_ms = std::env::var("DEADLIB_WASAPI_CLOCK_STALL_MS")
        .ok()
        .map(|value| value.parse::<u64>().expect("invalid clock stall duration"))
        .unwrap_or(0)
        .min(1_000);
    let _com = ComGuard::new().unwrap();
    let endpoint = enumerate_output_devices()
        .unwrap()
        .into_iter()
        .find(|device| device.is_default)
        .expect("no default output endpoint");
    for legacy in [false, true] {
        reset_music_stream_clock_state();
        let prep = prepare(
            Some(endpoint.id.clone()),
            endpoint.name.clone(),
            None,
            WasapiAccessMode::Shared,
        )
        .unwrap();
        let device = open_output_device(prep.device_id.as_deref()).unwrap();
        // Declare the event before every client/service which can use it.
        // SAFETY: this unnamed event is exclusively owned by its guard.
        let event = WasapiEvent(
            unsafe { Threading::CreateEventW(None, false, false, PCWSTR::null()) }.unwrap(),
        );
        let initialized = if legacy {
            let client = build_audio_client(&device).unwrap();
            initialize_shared(&client, &prep.format).unwrap();
            init::InitializedClient {
                client,
                period_frames: None,
                path: "legacy shared",
            }
        } else {
            init::initialize_client(&device, &prep).unwrap()
        };
        let client = initialized.client;
        // SAFETY: all interfaces and out parameters are live on this COM thread.
        let (renderer, clock, capacity, frequency) = unsafe {
            client.SetEventHandle(event.0).unwrap();
            let renderer = client.GetService::<Audio::IAudioRenderClient>().unwrap();
            let clock = client.GetService::<Audio::IAudioClock>().unwrap();
            let capacity = client.GetBufferSize().unwrap();
            let frequency = clock.GetFrequency().unwrap();
            (renderer, clock, capacity, frequency)
        };
        assert_ne!(frequency, 0);
        let mut shared_clock =
            Some(SharedPlaybackClock::new(prep.sample_rate_hz, frequency).unwrap());
        let latency = query_stream_latency_ns(&client).unwrap();
        let (stream, handle) = music_transport(prep.sample_rate_hz, prep.channels);
        let mut render = RenderState::new(handle, Arc::new(MixControls::new()), prep.channels);
        let (sender, mut receiver) = sfx_transport(16);
        let session_start_frame = music_total_frames();
        let mut samples = Vec::with_capacity(sample_limit);
        write_frames(
            &clock,
            &renderer,
            &mut render,
            &mut receiver,
            &prep,
            capacity,
            prep.frame_time.convert(capacity),
            &mut shared_clock,
        )
        .unwrap();
        // SAFETY: the initialized client has one full silent packet queued.
        unsafe { client.Start().unwrap() };
        let started = StartedAudioClient(&client);
        let start = Instant::now();
        let mut stalled = false;
        while start.elapsed() < duration && samples.len() < sample_limit {
            if stall_ms != 0 && !stalled && start.elapsed() >= Duration::from_millis(500) {
                std::thread::sleep(Duration::from_millis(stall_ms));
                stalled = true;
            }
            // SAFETY: the event and client remain live throughout this loop.
            assert_eq!(
                unsafe { Threading::WaitForSingleObject(event.0, 1_000) },
                Foundation::WAIT_OBJECT_0,
                "shared output callback stalled"
            );
            let padding = unsafe { client.GetCurrentPadding().unwrap() };
            let available = capacity.saturating_sub(padding);
            if available == 0 {
                continue;
            }
            let submitted = music_total_frames();
            write_frames(
                &clock,
                &renderer,
                &mut render,
                &mut receiver,
                &prep,
                available,
                prep.frame_time.convert(padding),
                &mut shared_clock,
            )
            .unwrap();
            let (mut position, mut qpc) = (0, 0);
            // Read a fresh independent clock pair after the production write.
            // SAFETY: both out pointers are writable locals; the clock is live.
            unsafe { clock.GetPosition(&mut position, Some(&mut qpc)).unwrap() };
            let (_, _, _, window) =
                load_callback_clock_snapshot_now(|_, _| Some(qpc.saturating_mul(100)));
            let inferred = stream_position_frames_from_window(
                prep.sample_rate_hz,
                session_start_frame,
                qpc.saturating_mul(100),
                window,
            )
            .unwrap_or(f64::NAN);
            let reference = position as f64 * f64::from(prep.sample_rate_hz) / frequency as f64;
            samples.push(ClockSample {
                submitted,
                padding,
                available,
                device_position: position,
                device_qpc: qpc,
                anchor: window.last_nanos.saturating_sub(1),
                base: window.last_base_frames,
                inferred,
                reference,
            });
        }
        let elapsed = start.elapsed();
        drop(started);
        drop(sender);
        drop(stream);
        println!(
            "clock_run_columns\tpath\trequested_duration_s\telapsed_ns\tsample_limit\tstall_ms\tstall_performed"
        );
        println!(
            "clock_run\t{}\t{}\t{}\t{}\t{}\t{}",
            initialized.path,
            duration_secs,
            elapsed.as_nanos(),
            sample_limit,
            stall_ms,
            stalled,
        );
        assert!(samples.len() >= 10, "too few callbacks: {}", samples.len());
        let counters_monotonic = samples.windows(2).all(|pair| {
            pair[1].submitted > pair[0].submitted
                && pair[1].device_position >= pair[0].device_position
                && pair[1].device_qpc >= pair[0].device_qpc
        });
        let steady: Vec<_> = samples
            .iter()
            .filter(|sample| {
                sample.reference >= f64::from(prep.sample_rate_hz) / 10.0
                    && sample.inferred.is_finite()
            })
            .collect();
        assert!(!steady.is_empty(), "device clock did not advance");
        let mut errors: Vec<_> = steady
            .iter()
            .map(|sample| sample.inferred - sample.reference)
            .collect();
        errors.sort_by(f64::total_cmp);
        let median = errors[errors.len() / 2];
        let maximum = errors.iter().copied().map(f64::abs).fold(0.0, f64::max);
        println!(
            "clock_summary\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            endpoint.name,
            initialized.path,
            prep.sample_rate_hz,
            capacity,
            frequency,
            latency,
            samples.len(),
            steady.len(),
            median,
            maximum,
            session_start_frame,
        );
        println!(
            "clock_columns\tpath\tsubmitted\tpadding\tavailable\tdevice_position\tdevice_qpc_hns\tanchor_ns\tbase\tinferred_frames\treference_frames"
        );
        for sample in samples {
            println!(
                "clock_sample\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                initialized.path,
                sample.submitted,
                sample.padding,
                sample.available,
                sample.device_position,
                sample.device_qpc,
                sample.anchor,
                sample.base,
                sample.inferred,
                sample.reference,
            );
        }
        assert!(
            elapsed >= duration,
            "{} reached the {sample_limit}-sample limit after {elapsed:?}, before the requested {duration:?}",
            initialized.path
        );
        assert!(
            counters_monotonic,
            "{} submitted, device-position or QPC counters moved backward",
            initialized.path
        );
        assert!(
            median.abs() < f64::from(prep.sample_rate_hz) / 1_000.0,
            "{} median clock error exceeds 1 ms: {median} frames",
            initialized.path
        );
    }
}
