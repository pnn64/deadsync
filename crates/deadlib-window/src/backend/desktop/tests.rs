use super::*;

#[test]
fn desktop_ownership_contract() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Window>();
    send_sync::<EventLoopProxy<String>>();
    send_sync::<MonitorHandle>();
    send_sync::<VideoModeHandle>();
    send_sync::<RefreshSample>();
    send_sync::<PresentationFeedback>();
    send_sync::<RefreshSampler>();
}

#[test]
fn wayland_exclusive_uses_borderless_on_the_selected_output() {
    let monitor = |id| {
        MonitorHandle(Arc::new(Monitor {
            id,
            name: None,
            label: None,
            size: PhysicalSize::new(1920, 1080),
            position: PhysicalPosition::default(),
            rate: 144_000,
            scale: 1.0,
            primary: false,
            modes: Vec::new(),
        }))
    };
    let monitors = [monitor(17), monitor(42)];
    let exclusive = Some(Fullscreen::Exclusive(VideoModeHandle {
        monitor: 42,
        id: 1,
        size: monitors[1].size(),
        rate: 144_000,
    }));
    let borderless = Some(Fullscreen::Borderless(Some(monitors[1].clone())));
    assert_eq!(
        resolve_fullscreen(WAYLAND, exclusive.clone(), &monitors),
        borderless
    );
    assert_eq!(
        resolve_fullscreen(WAYLAND, borderless.clone(), &monitors),
        borderless
    );
    assert_eq!(resolve_fullscreen(WAYLAND, None, &monitors), None);

    // If the output was unplugged, let the compositor choose another one.
    assert_eq!(
        resolve_fullscreen(WAYLAND, exclusive.clone(), &monitors[..1]),
        Some(Fullscreen::Borderless(None))
    );
    for kind in [1, 3] {
        // X11 and AppKit
        assert_eq!(
            resolve_fullscreen(kind, exclusive.clone(), &monitors),
            exclusive
        );
    }
}

#[test]
fn queued_text_owns_inline_and_long_utf8() {
    for s in ["a".to_owned(), "\u{00e9}".repeat(16), "\u{1f3b5}".repeat(9)] {
        let copy = s.clone();
        let event = Text::new(&copy);
        drop(copy);
        assert_eq!(event.as_str(), Some(s.as_str()));
    }
    assert_eq!(Text::None.as_str(), None);
}

#[test]
fn queue_preserves_order_across_chunks_and_returns_rejected_values() {
    let (_reader, writer) = UnixStream::pair().unwrap();
    let wake = Arc::new(Wake {
        owner: thread::current().id(),
        waiting: AtomicBool::new(false),
        writer,
    });
    let proxy = EventLoopProxy(Arc::new(Queue {
        has_items: AtomicBool::new(false),
        values: Mutex::new(Some(LinkedList::new())),
        wake,
    }));
    let other = proxy.clone();
    thread::spawn(move || {
        for value in 0..1025u32 {
            other.send_event(value).unwrap();
        }
    })
    .join()
    .unwrap();
    let pending = proxy.0.values.lock().unwrap().take().unwrap();
    assert_eq!(pending.len(), 5);
    assert!(pending.into_iter().flatten().eq(0..1025));
    assert_eq!(proxy.send_event(77).unwrap_err().0, 77);
}

#[test]
fn packed_positions_preserve_signed_coordinates() {
    for (x, y) in [(-1920, 0), (0, -1080), (i32::MIN, i32::MAX)] {
        let value = pack(x as u32, y as u32);
        assert_eq!(((value >> 32) as i32, value as i32), (x, y));
    }
}

#[test]
fn icon_lengths_are_checked_before_native_creation() {
    assert!(Icon::from_rgba(vec![0; 4], 1, 1).is_ok());
    assert!(Icon::from_rgba(vec![0; 3], 1, 1).is_err());
    assert!(Icon::from_rgba(vec![0; 8], 1, 1).is_err());
    assert!(Icon::from_rgba(vec![], u32::MAX, u32::MAX).is_err());
}

#[test]
fn presentation_feedback_refresh_conversion_and_arming_policy() {
    let feedback = PresentationFeedback {
        sampled_ns: 100_000_000,
        presented_ns: 99_500_000,
        period_ns: 4_167_292,
        armed_ns: 96_000_000,
        seq: 123,
        flags: PRESENTATION_FLAG_VSYNC
            | PRESENTATION_FLAG_HW_CLOCK
            | PRESENTATION_FLAG_HW_COMPLETION,
        output_id: 7,
    };
    assert_eq!(
        feedback.refresh_sample(),
        Some(RefreshSample {
            sampled_ns: 100_000_000,
            vblank_ns: 99_500_000,
            period_ns: 4_167_292,
        })
    );
    assert_eq!(feedback.latency_ns(), Some(3_500_000));
    assert!(!feedback.is_zero_copy());
    assert!(!feedback.is_variable_rate());

    // Zero refresh period or variable refresh rate cannot produce a fixed-rate RefreshSample.
    assert_eq!(
        PresentationFeedback {
            period_ns: 0,
            ..feedback
        }
        .refresh_sample(),
        None
    );
    assert_eq!(
        PresentationFeedback {
            flags: feedback.flags | PRESENTATION_FLAG_VARIABLE_RATE,
            ..feedback
        }
        .refresh_sample(),
        None
    );
    assert_eq!(
        PresentationFeedback {
            armed_ns: 0,
            ..feedback
        }
        .latency_ns(),
        None
    );

    // Arming policy: always arm when empty, stay quiet inside interval, burst once stale.
    assert!(should_arm_feedback(None, 100_000_000, 16_000_000));
    assert!(!should_arm_feedback(
        Some(feedback),
        115_999_999,
        16_000_000
    ));
    assert!(should_arm_feedback(Some(feedback), 116_000_000, 16_000_000));
    assert!(should_arm_feedback(Some(feedback), 100_000_000, 0));

    // Phase-gated arming: during warmup (< 16 vblanks) paces by min_gap to
    // avoid exhausting 32 slots; once locked, stays quiet mid-refresh and
    // arms inside the predicted pre-vblank latch window.
    let period = feedback.period_ns; // 4_167_292 ns (240 Hz)
    assert!(should_arm_phase_gated(
        Some(feedback),
        4,
        100_000_000,
        700_000,
        100_300_000,
        0
    ));
    assert!(!should_arm_phase_gated(
        Some(feedback),
        4,
        100_000_000,
        100_000,
        100_100_000,
        0
    ));
    // Locked at armed_ns = 96_000_000 -> next latch at 100_167_292 and 104_334_584.
    // Mid-cycle (phase ~ 2.0 ms) stays quiet:
    assert!(!should_arm_phase_gated(
        Some(feedback),
        16,
        100_000_000,
        700_000,
        102_167_292,
        0
    ));
    // Inside lead window (~0.5 ms before 104_334_584) arms:
    assert!(should_arm_phase_gated(
        Some(feedback),
        16,
        100_000_000,
        700_000,
        103_834_584,
        0
    ));
    // Stale (> 2.5 refreshes without feedback) immediately recovers mid-cycle:
    assert!(should_arm_phase_gated(
        Some(feedback),
        16,
        100_000_000,
        700_000,
        100_000_000 + period * 3,
        0
    ));
}
