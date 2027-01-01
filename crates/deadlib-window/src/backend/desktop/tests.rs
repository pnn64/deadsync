use super::*;

#[test]
fn desktop_ownership_contract() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Window>();
    send_sync::<EventLoopProxy<String>>();
    send_sync::<MonitorHandle>();
    send_sync::<VideoModeHandle>();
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
