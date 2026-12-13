#[cfg(feature = "baseline")]
use original as native;
#[cfg(feature = "allocations")]
#[cfg_attr(feature = "heap", path = "heap.rs")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::hint::black_box;

macro_rules! window {
    ($w:ident, $el:expr) => {
        $el.create_window(
            $w::window::Window::default_attributes()
                .with_title("deadlib-window test")
                .with_inner_size($w::dpi::PhysicalSize::new(320, 240)),
        )
        .unwrap()
    };
}
macro_rules! check {
    ($w:ident) => {{
        use $w::{
            event::{ApplicationHandler, ControlFlow, WindowEvent},
            event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
            raw_window_handle::{HasDisplayHandle, HasWindowHandle},
            window::{Window, WindowId},
        };
        struct App {
            window: Option<Window>,
            proxy: EventLoopProxy<u32>,
            count: u32,
            redraw: bool,
            resized: bool,
            ticks: u32,
        }
        impl ApplicationHandler<u32> for App {
            fn resumed(&mut self, active: &ActiveEventLoop) {
                let monitors: Vec<_> = active.available_monitors().collect();
                assert!(!monitors.is_empty());
                for m in monitors {
                    println!(
                        "output {:?} {:?} {:?} {:?} {} modes",
                        m.name(),
                        m.position(),
                        m.size(),
                        m.refresh_rate_millihertz(),
                        m.video_modes().count()
                    );
                }
                let window = window!($w, active);
                println!(
                    "window {:?} {} {:?} {:?}",
                    window.inner_size(),
                    window.scale_factor(),
                    window.is_minimized(),
                    window.outer_position()
                );
                assert!(window.window_handle().is_ok() && window.display_handle().is_ok());
                window.set_cursor_visible(false);
                window.set_cursor_visible(true);
                window.request_redraw();
                window.request_redraw();
                self.window = Some(window);
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    for i in 0..1024 {
                        proxy.send_event(i).unwrap();
                    }
                });
            }
            fn user_event(&mut self, _: &ActiveEventLoop, i: u32) {
                assert_eq!(i, self.count);
                self.count += 1;
            }
            fn window_event(
                &mut self,
                _active: &ActiveEventLoop,
                id: WindowId,
                event: WindowEvent,
            ) {
                let window = self.window.as_ref().unwrap();
                if std::env::var_os("DEADLIB_KEY_TRACE").is_some() {
                    match event {
                        WindowEvent::KeyboardInput { event } => println!("{event:?}"),
                        WindowEvent::CloseRequested => {
                            _active.exit();
                        }
                        _ => {}
                    }
                }
                assert_eq!(id, window.id());
                match event {
                    WindowEvent::RedrawRequested => {
                        if !self.redraw {
                            self.redraw = true;
                            if let Some(size) =
                                window.request_inner_size($w::dpi::PhysicalSize::new(360, 270))
                            {
                                self.resized = size.width == 360;
                            }
                        }
                    }
                    WindowEvent::Resized(s) => {
                        self.resized |= s.width == 360 && s.height == 270;
                    }
                    _ => {}
                }
            }
            fn about_to_wait(&mut self, active: &ActiveEventLoop) {
                self.ticks += 1;
                if self.count == 1024
                    && self.redraw
                    && self.resized
                    && std::env::var_os("DEADLIB_KEY_TRACE").is_none()
                {
                    active.exit();
                }
                assert!(self.ticks < 500, "no resize or redraw");
                if self.resized && self.redraw && self.count < 1024 {
                    active.set_control_flow(ControlFlow::Wait);
                    return;
                }
                active.set_control_flow(ControlFlow::WaitUntil(
                    std::time::Instant::now() + std::time::Duration::from_millis(5),
                ));
            }
        }
        let el = EventLoop::<u32>::with_user_event().build().unwrap();
        let mut a = App {
            window: None,
            proxy: el.create_proxy(),
            count: 0,
            redraw: false,
            resized: false,
            ticks: 0,
        };
        el.run_app(&mut a).unwrap();
        assert_eq!(a.proxy.send_event(3).unwrap_err().0, 3);
        println!(
            "{} FIFO events, redraw, resize and shutdown passed",
            a.count
        );
    }};
}
#[cfg(not(feature = "allocations"))]
macro_rules! dispatch {
    ($w:ident) => {{
        use $w::{
            event::{ApplicationHandler, ControlFlow, WindowEvent},
            event_loop::{ActiveEventLoop, EventLoop},
            window::{Window, WindowId},
        };
        struct Poll {
            w: Window,
            ticks: usize,
            frames: usize,
            clock: cycles::Cycles,
            start: u64,
        }
        impl ApplicationHandler for Poll {
            fn resumed(&mut self, active: &ActiveEventLoop) {
                active.set_control_flow(ControlFlow::Poll);
            }
            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
                if matches!(e, WindowEvent::RedrawRequested) {
                    self.frames += 1;
                }
            }
            fn about_to_wait(&mut self, active: &ActiveEventLoop) {
                self.ticks += 1;
                self.w.request_redraw();
                if self.ticks % 512 == 0 {
                    let stop = self.clock.read();
                    if self.ticks > 512 {
                        println!("{} {} {}", stringify!($w), self.frames, stop - self.start);
                    }
                    if self.ticks == 33 * 512 {
                        active.exit();
                    }
                    self.frames = 0;
                    self.start = self.clock.read();
                }
            }
        }
        let el = EventLoop::builder().build().unwrap();
        let mut a = Poll {
            w: window!($w, el),
            ticks: 0,
            frames: 0,
            clock: cycles::Cycles::new(),
            start: 0,
        };
        el.run_app(&mut a).unwrap();
    }};
}
fn main() {
    match std::env::args().nth(2).unwrap().as_str() {
        #[cfg(not(feature = "allocations"))]
        "dispatch" => {
            dispatch!(original);
            dispatch!(native);
            return;
        }
        "old" => return check!(original),
        "new" => return check!(native),
        _ => {}
    }
    use original::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
    let el = original::event_loop::EventLoop::<u32>::with_user_event()
        .build()
        .unwrap();
    let a = window!(original, el);
    #[cfg(feature = "baseline")]
    let other = &el;
    #[cfg(not(feature = "baseline"))]
    let other = native::event_loop::EventLoop::<u32>::with_user_event()
        .build()
        .unwrap();
    let b = window!(native, other);
    #[cfg(all(feature = "allocations", not(feature = "heap")))]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(feature = "heap")]
    println!("label,side,n,calls,bytes,reallocs,growth");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    macro_rules! read {
        ($name:literal,$n:expr,$method:ident) => {
            compare(
                $name,
                $n,
                || {
                    let _ = black_box(black_box(&a).$method());
                },
                || {
                    let _ = black_box(black_box(&b).$method());
                },
            );
        };
    }
    read!("size", 1024, inner_size);
    read!("scale", 262144, scale_factor);
    read!("position", 1024, outer_position);
    read!("minimized", 1024, is_minimized);
    read!("focus", 262144, has_focus);
    read!("monitor", 16384, current_monitor);
    read!("fullscreen", 65536, fullscreen);
    read!("redraw", 4096, request_redraw);
    compare(
        "handles",
        262144,
        || {
            let _ = black_box((black_box(&a).display_handle(), a.window_handle()));
        },
        || {
            let _ = black_box((black_box(&b).display_handle(), b.window_handle()));
        },
    );
    let pa = el.create_proxy();
    let pb = other.create_proxy();
    compare(
        "proxy",
        4096,
        || pa.send_event(black_box(42)).unwrap(),
        || pb.send_event(black_box(42)).unwrap(),
    );
}
