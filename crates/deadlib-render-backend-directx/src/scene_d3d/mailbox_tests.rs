use super::*;
#[allow(dead_code)]
#[path = "../../examples/support/window.rs"]
mod window;

#[test]
#[ignore = "requires a Direct3D 11 device and a waitable DXGI swap chain"]
fn busy_mailbox_renders_and_copies_only_the_latest_frame() {
    let window = window::Window::new(32, 32, false);
    let mut config = SceneConfig::default();
    config.surface.width = 32;
    config.surface.height = 32;
    // SAFETY: the hidden window stays on this thread and outlives the renderer.
    let mut renderer = unsafe { SceneRenderer::new_win32(window.hwnd(), config) }.unwrap();
    renderer.set_tearing_enabled(false);
    assert!(renderer.capabilities().waitable);
    let deadline = || Instant::now() + Duration::from_secs(2);

    // Hold the initial permit so a compositor refresh cannot race this test.
    assert_eq!(renderer.prepare_frame(deadline()).unwrap(), None);
    let Surface::Window(w) = &mut renderer.surface else {
        unreachable!()
    };
    assert!(std::mem::take(&mut w.permit));
    let mut fastest_poll_ns = u64::MAX;
    for (serial, color) in [(1, [1., 0., 0., 1.]), (2, [0., 1., 0., 1.])] {
        let frame = SceneFrame {
            clear_color: color,
            projection: sc::IDENTITY,
            cameras: &[],
            sprites: &[],
            mesh: &[],
            textured_vertices: &[],
            textured_instances: &[],
            targets: &[],
            ops: &[],
            updates: &[],
        };
        let FrameOutcome::Deferred {
            reason: DeferredReason::QueueBusy,
            report,
        } = renderer.draw(&frame, deadline(), true).unwrap()
        else {
            panic!("the held permit should defer presentation");
        };
        assert_eq!(
            report.serial, serial,
            "the GPU should still render the scene"
        );
        fastest_poll_ns = fastest_poll_ns.min(report.queue_wait_ns);
        assert!(renderer.take_capture().is_none());
    }
    // Measure only queue admission, excluding GPU retirement and recording.
    // Use the faster attempt so one preemption does not fail the test.
    assert!(
        fastest_poll_ns < 1_000_000,
        "both busy draws incurred the old 1 ms wait (best {fastest_poll_ns} ns)"
    );

    let Surface::Window(w) = &mut renderer.surface else {
        unreachable!()
    };
    w.permit = true;
    let mut report = FrameReport::default();
    assert_eq!(renderer.publish_mailbox(&mut report).unwrap(), None);
    renderer.capture_texture().unwrap();
    renderer.read_capture().unwrap();
    let pixels = renderer.take_capture().unwrap();
    assert_eq!(pixels.len(), 32 * 32 * 4);
    assert!(pixels.chunks_exact(4).all(|p| p == [0, 255, 0, 255]));
    renderer.resize(48, 48).unwrap();
    assert!(renderer.mailbox_target.is_none());
}
