use deadlib_audio_core::position::{
    load_callback_clock_snapshot_now, publish_callback_window_end,
    publish_callback_window_start_nanos_with_device_clock,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn callback_observations_are_coherent_and_missing_time_stays_missing() {
    let done = Arc::new(AtomicBool::new(false));
    let writer_done = Arc::clone(&done);
    let writer = std::thread::spawn(move || {
        for generation in 1..=100_000u64 {
            let base = generation * 256;
            publish_callback_window_start_nanos_with_device_clock(
                base,
                base * 1_000 + 42,
                generation % 2 == 0,
            );
            publish_callback_window_end(base, 64);
        }
        writer_done.store(true, Ordering::Release);
    });
    loop {
        let (now, window) = load_callback_clock_snapshot_now(|| 1 << 60);
        assert_eq!(now, 1 << 60);
        if window.last_nanos != 0 {
            assert_eq!(window.last_nanos - 1, window.last_base_frames * 1_000 + 42);
            assert_eq!(
                window.device_correlated,
                (window.last_base_frames / 256) % 2 == 0
            );
            assert!(matches!(window.last_callback_frames, 0 | 64));
            if window.last_callback_frames != 0 {
                assert_eq!(window.total_frames, window.last_base_frames + 64);
            }
        }
        if window.prev_nanos != 0 {
            assert_eq!(window.prev_nanos - 1, window.prev_base_frames * 1_000 + 42);
            assert_eq!(window.prev_callback_frames, 64);
        }
        if done.load(Ordering::Acquire) {
            break;
        }
    }
    writer.join().unwrap();

    publish_callback_window_start_nanos_with_device_clock(25_600_000, 0, true);
    publish_callback_window_end(25_600_000, 64);
    let (_, window) = load_callback_clock_snapshot_now(|| 1 << 60);
    assert_eq!(window.last_nanos, 0);
    assert_eq!(window.total_frames, 25_600_064);
    assert_eq!(
        deadlib_audio_core::stream_position_frames_from_window(48_000, 25_600_000, 1 << 60, window,),
        None
    );
}
