//! Same Window and ownership lifetime on both sides of each pair.
mod parity;
use deadlib_window::{event_loop::EventLoop, raw_window_handle as native, window::Window};
use raw_window_handle as old;
use std::{hint::black_box, sync::Arc};

#[cfg(feature = "allocations")]
#[cfg_attr(feature = "heap", path = "heap.rs")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;

macro_rules! window {
    ($api:ident, $w:expr) => {
        $api::HasWindowHandle::window_handle(black_box($w)).unwrap()
    };
}
macro_rules! display {
    ($api:ident, $w:expr) => {
        $api::HasDisplayHandle::display_handle(black_box($w)).unwrap()
    };
}
macro_rules! pair {
    ($api:ident, $w:expr) => {{
        use $api::{RawDisplayHandle as D, RawWindowHandle as W};
        let w = black_box($w);
        match (
            $api::HasDisplayHandle::display_handle(w).unwrap().as_raw(),
            $api::HasWindowHandle::window_handle(w).unwrap().as_raw(),
        ) {
            (D::Windows(_), W::Win32(h)) => {
                (h.hwnd.get() as usize, h.hinstance.unwrap().get() as usize)
            }
            (D::Xlib(d), W::Xlib(h)) => (h.window as usize, d.display.unwrap().as_ptr() as usize),
            (D::Wayland(d), W::Wayland(h)) => {
                (h.surface.as_ptr() as usize, d.display.as_ptr() as usize)
            }
            (D::AppKit(_), W::AppKit(h)) => (h.ns_view.as_ptr() as usize, 0),
            _ => panic!("unexpected window/display pair"),
        }
    }};
}

fn main() {
    let events = EventLoop::builder().build().unwrap();
    let w = Arc::new(
        events
            .create_window(Window::default_attributes().with_visible(false))
            .unwrap(),
    );
    parity::check();
    parity::same(window!(old, &w), window!(native, &w));
    parity::same(display!(old, &w), display!(native, &w));
    assert_eq!(pair!(old, &w), pair!(native, &w));
    eprintln!("{:?} {:?}", window!(native, &w), display!(native, &w));
    compare(
        "window",
        65536,
        || {
            black_box(window!(old, &w).as_raw());
        },
        || {
            black_box(window!(native, &w).as_raw());
        },
    );
    compare(
        "display",
        65536,
        || {
            black_box(display!(old, &w).as_raw());
        },
        || {
            black_box(display!(native, &w).as_raw());
        },
    );
    compare(
        "renderer_pair",
        65536,
        || {
            black_box(pair!(old, &w));
        },
        || {
            black_box(pair!(native, &w));
        },
    );
}
