use super::*;
use crate::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use crate::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ApplicationHandler, ControlFlow, WindowEvent},
};
use deadlib_platform::input::KeyCode;
use std::time::{Duration, Instant};
use crate::win32::*;

#[test]
fn hidden_window_and_ordered_worker_events() {
    struct App {
        window: Option<Window>,
        proxy: EventLoopProxy<u32>,
        received: Vec<u32>,
    }
    impl ApplicationHandler<u32> for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let window = event_loop
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(128, 96)),
                )
                .unwrap();
            assert_eq!(window.inner_size(), PhysicalSize::new(128, 96));
            let RawWindowHandle::Win32(handle) = window.window_handle().unwrap().as_raw() else {
                panic!("expected Win32 window");
            };
            // SAFETY: null selects the executable that registered the window class.
            let module = unsafe {
                GetModuleHandleW(std::ptr::null())
            };
            assert_eq!(handle.hinstance.unwrap().get(), module as isize);
            assert!(window.display_handle().is_ok());
            assert!(window.current_monitor().is_some());
            assert!(window.scale_factor() >= 1.0);
            self.window = Some(window);
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                proxy.send_event(1).unwrap();
                proxy.send_event(2).unwrap();
            });
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
        fn user_event(&mut self, event_loop: &ActiveEventLoop, event: u32) {
            self.received.push(event);
            if self.received.len() == 2 {
                event_loop.exit();
            }
        }
    }
    let events = EventLoop::<u32>::with_user_event()
        .with_any_thread(true)
        .build()
        .unwrap();
    let mut app = App {
        window: None,
        proxy: events.create_proxy(),
        received: Vec::new(),
    };
    events.run_app(&mut app).unwrap();
    assert_eq!(app.received, [1, 2]);
    assert_eq!(app.proxy.send_event(3).unwrap_err().0, 3);
    let window = app.window.take().unwrap();
    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
        panic!()
    };
    let hwnd = raw.hwnd.get() as HWND;
    assert_ne!(unsafe { IsWindow(hwnd) }, 0);
    // Renderer ownership can outlive the event loop's message target.
    let window = std::sync::Arc::new(window);
    let renderer = window.clone();
    drop(window);
    assert_ne!(unsafe { IsWindow(hwnd) }, 0);
    drop(renderer);
    assert_eq!(unsafe { IsWindow(hwnd) }, 0);
}

#[test]
fn redraw_resize_text_and_close_are_dispatched_in_order() {
    struct App {
        window: Option<Window>,
        redraws: usize,
        resized: bool,
        text: Option<String>,
        release: bool,
        closed: bool,
        deadline: Instant,
    }
    impl ApplicationHandler for App {
        fn resumed(&mut self, loop_: &ActiveEventLoop) {
            let window = loop_
                .create_window(
                    Window::default_attributes()
                        .with_title("deadlib-window event probe")
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(320, 180)),
                )
                .unwrap();
            let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
                panic!()
            };
            let hwnd = raw.hwnd.get() as HWND;
            window.set_outer_position(PhysicalPosition::new(40, 40));
            assert_eq!(
                window.outer_position().unwrap(),
                PhysicalPosition::new(40, 40)
            );
            window.request_inner_size(PhysicalSize::new(360, 200));
            assert_eq!(window.inner_size(), PhysicalSize::new(360, 200));
            // A non-text virtual key avoids TranslateMessage adding any extra
            // characters to this deliberately synthesized UTF-16 sequence.
            unsafe {
                PostMessageW(hwnd, WM_KEYDOWN, VK_F13 as usize, 0x64 << 16);
                PostMessageW(hwnd, WM_CHAR, 0xd83d, 0);
                PostMessageW(hwnd, WM_CHAR, 0xde00, 0);
                PostMessageW(
                    hwnd,
                    WM_KEYUP,
                    VK_F13 as usize,
                    ((0xc000_0000u32 | (0x64 << 16)) as i32) as isize,
                );
            }
            window.set_visible(true);
            window.request_redraw();
            self.window = Some(window);
        }
        fn window_event(&mut self, loop_: &ActiveEventLoop, _: WindowId, event: WindowEvent<'_>) {
            match event {
                WindowEvent::Resized(size) if size == PhysicalSize::new(360, 200) => {
                    self.resized = true
                }
                WindowEvent::KeyboardInput { event } if event.code == Some(KeyCode::F13) => {
                    if event.pressed {
                        self.text = event.text.map(str::to_owned);
                    } else {
                        self.release = true;
                    }
                }
                WindowEvent::RedrawRequested => {
                    self.redraws += 1;
                    let window = self.window.as_ref().unwrap();
                    if self.redraws < 3 {
                        window.request_redraw();
                    } else if self.text.is_some() && self.release && self.resized {
                        let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw()
                        else {
                            panic!()
                        };
                        unsafe { PostMessageW(raw.hwnd.get() as HWND, WM_CLOSE, 0, 0) };
                    }
                }
                WindowEvent::CloseRequested => {
                    self.closed = true;
                    loop_.exit();
                }
                _ => {}
            }
        }
        fn about_to_wait(&mut self, loop_: &ActiveEventLoop) {
            if Instant::now() >= self.deadline {
                loop_.exit();
            }
            loop_.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(5),
            ));
        }
    }
    let events = EventLoop::builder().with_any_thread(true).build().unwrap();
    let mut app = App {
        window: None,
        redraws: 0,
        resized: false,
        text: None,
        release: false,
        closed: false,
        deadline: Instant::now() + Duration::from_secs(5),
    };
    events.run_app(&mut app).unwrap();
    assert!(app.resized);
    assert_eq!(app.text.as_deref(), Some("😀"));
    assert!(app.release && app.closed && app.redraws >= 3);
}

#[test]
fn icon_validation_and_monitor_modes() {
    assert!(Icon::from_rgba(vec![255; 4], 1, 1).is_ok());
    assert!(Icon::from_rgba(vec![255; 5], 1, 1).is_err());
    assert!(Icon::from_rgba(vec![], u32::MAX, u32::MAX).is_err());
    let monitors = super::monitor::available();
    assert!(!monitors.is_empty());
    assert!(super::monitor::primary().is_some());
    for monitor in monitors {
        assert!(monitor.name().is_some());
        assert!(monitor.size().width > 0 && monitor.size().height > 0);
        let modes: Vec<_> = monitor.video_modes().collect();
        assert!(!modes.is_empty());
        assert!(modes.windows(2).all(|m| m[0] != m[1]));
    }
}

#[test]
fn frame_offsets_are_relative_to_the_selected_monitor() {
    let target = PhysicalPosition::new(-1920, -240);
    for (border, caption) in [(8, 31), (12, 47), (16, 62)] {
        let offset = POINT {
            x: -border,
            y: -caption,
        };
        assert_eq!(
            window::client_to_outer_position(target, offset, target.y),
            PhysicalPosition::new(target.x - border, target.y)
        );
        assert_eq!(
            window::client_to_outer_position(target, offset, -1080),
            PhysicalPosition::new(target.x - border, target.y - caption)
        );
    }
}

#[test]
fn center_window_uses_client_coordinates_and_keeps_the_title_bar_reachable() {
    struct App;
    impl ApplicationHandler for App {
        fn resumed(&mut self, loop_: &ActiveEventLoop) {
            let monitor = loop_.primary_monitor().unwrap();
            let origin = monitor.position();
            let size = monitor.size();
            let saved = PhysicalPosition::new(origin.x + 40, origin.y + 40);
            let window = loop_
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_position(saved)
                        .with_inner_size(PhysicalSize::new(640, 360)),
                )
                .unwrap();
            assert_eq!(window.outer_position().unwrap(), saved);
            let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
                panic!()
            };
            let hwnd = raw.hwnd.get() as HWND;
            window.request_inner_size(size);
            crate::display::center_window(&window, size.width, size.height, Some(monitor.clone()));
            let mut point = POINT {
                x: origin.x,
                y: origin.y,
            };
            assert_ne!(unsafe { ScreenToClient(hwnd, &mut point) }, 0);
            assert_eq!(point.x, 0);
            assert_eq!(window.outer_position().unwrap().y, origin.y);
            assert_eq!(window.inner_size(), size);
            assert_eq!(window.current_monitor(), Some(monitor));
            loop_.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
    }
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut App)
        .unwrap();
}

#[test]
fn borderless_monitor_bounds_and_windowed_restore() {
    struct App;
    impl ApplicationHandler for App {
        fn resumed(&mut self, loop_: &ActiveEventLoop) {
            let monitor = loop_.primary_monitor().unwrap();
            let window = loop_
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(640, 360)),
                )
                .unwrap();
            let position = window.outer_position().unwrap();
            window.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor.clone()))));
            assert_eq!(
                window.fullscreen(),
                Some(Fullscreen::Borderless(Some(monitor.clone())))
            );
            assert_eq!(window.inner_size(), monitor.size());
            assert_eq!(window.outer_position().unwrap(), monitor.position());
            window.set_fullscreen(None);
            assert_eq!(window.fullscreen(), None);
            assert_eq!(window.inner_size(), PhysicalSize::new(640, 360));
            assert_eq!(window.outer_position().unwrap(), position);
            loop_.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
    }
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut App)
        .unwrap();
}

#[test]
fn minimize_and_restore_preserve_client_size() {
    struct App;
    impl ApplicationHandler for App {
        fn resumed(&mut self, loop_: &ActiveEventLoop) {
            let window = loop_
                .create_window(
                    Window::default_attributes()
                        .with_visible(true)
                        .with_inner_size(PhysicalSize::new(320, 180)),
                )
                .unwrap();
            let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
                panic!()
            };
            let hwnd = raw.hwnd.get() as HWND;
            assert_eq!(window.has_focus(), unsafe {
                GetForegroundWindow() == hwnd && GetFocus() == hwnd
            });
            assert_eq!(window.is_minimized(), Some(false));
            window.set_minimized(true);
            assert_eq!(window.is_minimized(), Some(true));
            assert!(!window.has_focus());
            window.set_minimized(false);
            assert_eq!(window.is_minimized(), Some(false));
            assert_eq!(window.inner_size(), PhysicalSize::new(320, 180));
            window.set_visible(false);
            assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
            loop_.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}
    }
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut App)
        .unwrap();
}
