//! Small opt-in native checks for initialization paths hidden from the public API.
use super::*;
use crate::com::IAudioClient3;

mod clock;

#[test]
#[ignore = "requires an available Windows audio endpoint"]
fn legacy_shared_stream_renders() {
    let _com = com_apartment().unwrap();
    let device = open_output_device(None).unwrap();
    // Declare the event first so every client is released before it is closed.
    let event = Event::new(false, false).unwrap();
    let client = build_audio_client(&device).unwrap();
    let format = get_mix_format_bytes(&client).unwrap();
    initialize_shared(&client, &format).unwrap();
    client.set_event_handle(&event).unwrap();
    let renderer = client.service::<IAudioRenderClient>().unwrap();
    let clock = client.service::<IAudioClock>().unwrap();
    let frames = client.buffer_size().unwrap();
    renderer.buffer(frames).unwrap();
    renderer
        .release_buffer(frames, com::AUDCLNT_BUFFERFLAGS_SILENT)
        .unwrap();
    client.start().unwrap();
    let _started = StartedAudioClient(&client);
    let first = clock.position().unwrap().0;
    for _ in 0..10 {
        assert_eq!(event.wait(1000), com::WAIT_OBJECT_0);
        let available = frames - client.current_padding().unwrap();
        if available > 0 {
            renderer.buffer(available).unwrap();
            renderer
                .release_buffer(available, com::AUDCLNT_BUFFERFLAGS_SILENT)
                .unwrap();
        }
    }
    let last = clock.position().unwrap().0;
    assert!(last > first, "legacy shared device clock stalled");
    let default = query_device_periods_hns(&client).unwrap().0;
    eprintln!(
        "Legacy shared: {frames} frames, default period {:.3} ms",
        default as f64 / 10_000.0
    );
}

#[test]
#[ignore = "requires a Windows 10/11 endpoint supporting IAudioClient3"]
fn modern_shared_selects_driver_minimum() {
    let _com = com_apartment().unwrap();
    let device = open_output_device(None).unwrap();
    let prep = prepare(None, "default".into(), None, WasapiAccessMode::Shared).unwrap();
    let initialized = init::initialize_client(&device, &prep).unwrap();
    let client3 = initialized.client.cast::<IAudioClient3>().unwrap();
    let periods = client3.shared_mode_engine_period(&prep.format).unwrap();
    let (min, max, fundamental) = (periods.min, periods.max, periods.fundamental);
    let period = initialized
        .period_frames
        .expect("modern initialization fell back");
    assert!(period >= min && period <= max && period.is_multiple_of(fundamental));
    assert!(period - fundamental < min);
    eprintln!(
        "Modern shared: selected {period} frames, minimum {min}, fundamental {fundamental}, default {}, maximum {max}",
        periods.default
    );
}
