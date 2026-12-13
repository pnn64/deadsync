//! Measure the production surface, including buffer acquisition and presentation.
//! Use separate Wayland windows so each side waits for its own releases.
#[path = "src/surface/mod.rs"]
mod native;
#[path = "old/mod.rs"]
mod old;

#[cfg(feature = "allocations")]
#[cfg_attr(feature = "heap", path = "heap.rs")]
mod allocations;
#[cfg(feature = "allocations")]
fn compare(_window: &Window, label: &str, n: usize, mut old: impl FnMut(), mut new: impl FnMut()) {
    // Together with the counter's three warmups this completes a resize cycle.
    old();
    new();
    allocations::compare(label, n * 8, old, new);
}
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
fn compare(window: &Window, label: &str, n: usize, old: impl FnMut(), new: impl FnMut()) {
    // On X11, drain queued wire images at each batch boundary. Otherwise the
    // next side pays for a growing backlog from all previous batches.
    fn batch(window: &Window, n: usize, mut op: impl FnMut()) -> impl FnMut() {
        let mut left = n;
        move || {
            op();
            left -= 1;
            if left == 0 {
                black_box(window.inner_size());
                left = n;
            }
        }
    }
    cycles::compare(label, n, batch(window, n, old), batch(window, n, new));
}

use deadlib_window::{dpi::PhysicalSize, event_loop::EventLoop, window::Window};
use std::{hint::black_box, num::NonZeroU32, sync::Arc};

fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

macro_rules! first {
    ($module:ident,$window:ident) => {{
        let mut s = $module::Surface::new($window.clone()).unwrap();
        s.resize(nz(320), nz(240)).unwrap();
        let pixels = s.buffer_mut().unwrap();
        pixels.fill(0x00112233);
        s.present().unwrap();
    }};
}

macro_rules! frame {
    ($s:ident,$width:expr,$height:expr,$fill:expr) => {{
        $s.resize(nz($width), nz($height)).unwrap();
        let pixels = $s.buffer_mut().unwrap();
        assert_eq!(pixels.len(), ($width * $height) as usize);
        if $fill {
            pixels.fill(black_box(0x00cc4411));
        } else {
            pixels[0] = black_box(0x00f0f108);
        }
        black_box(&*pixels);
        $s.present().unwrap();
    }};
}

// The verifier captures the compositor output, then acknowledges each frame.
macro_rules! capture {
    ($module:ident,$w:ident) => {{
        let mut s = $module::Surface::new($w.clone()).unwrap();
        for (width, height, frame) in [(320u32, 240u32, 7u32), (513, 257, 19), (96, 72, 31)] {
            let _ = $w.request_inner_size(PhysicalSize::new(width, height));
            s.resize(nz(width), nz(height)).unwrap();
            for (i, pixel) in s.buffer_mut().unwrap().iter_mut().enumerate() {
                let x = i as u32 % width;
                let y = i as u32 / width;
                *pixel = ((x * 17 + frame) & 255) << 16
                    | ((y * 31 + frame * 3) & 255) << 8
                    | ((x + y * 7 + frame * 11) & 255);
            }
            s.present().unwrap();
            println!("ready {width} {height} {frame}");
            std::io::stdin().read_line(&mut String::new()).unwrap();
        }
    }};
}

fn main() {
    fn thread_safe<T: Send + Sync>() {}
    thread_safe::<old::Surface>();
    thread_safe::<native::Surface>();
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    #[cfg(all(feature = "allocations", not(feature = "heap")))]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(feature = "heap")]
    println!("label,side,n,calls,bytes,reallocs,growth");
    let el = EventLoop::builder().build().unwrap();
    let window = || {
        Arc::new(
            el.create_window(
                Window::default_attributes().with_inner_size(PhysicalSize::new(854, 480)),
            )
            .unwrap(),
        )
    };
    let w = window();
    match std::env::args().nth(2).as_deref() {
        Some("capture-old") => return capture!(old, w),
        Some("capture-new") => return capture!(native, w),
        _ => {}
    }
    use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let other = if matches!(
        w.window_handle().unwrap().as_raw(),
        RawWindowHandle::Wayland(_)
    ) {
        window()
    } else {
        w.clone()
    };
    // Check both stacking orders. Weston's partially covered window can
    // have a very different cache footprint from its foreground window.
    let (w, other) = if std::env::args().nth(2).as_deref() == Some("reverse") {
        first!(native, w);
        first!(old, other);
        (other, w)
    } else {
        first!(old, w);
        first!(native, other);
        (w, other)
    };
    for (width, height) in [(65536, 65536), (u32::MAX, 1), (u32::MAX, u32::MAX)] {
        let a = old::Surface::new(w.clone())
            .unwrap()
            .resize(nz(width), nz(height))
            .unwrap_err();
        let b = native::Surface::new(other.clone())
            .unwrap()
            .resize(nz(width), nz(height))
            .unwrap_err();
        assert_eq!(a.to_string(), b.to_string());
    }
    compare(
        &w,
        "create_draw_drop",
        4,
        || first!(old, w),
        || first!(native, other),
    );
    macro_rules! grow {
        ($m:ident, $window:ident) => {{
            let mut s = $m::Surface::new($window.clone()).unwrap();
            for (width, height) in [(320, 240), (513, 257), (854, 480), (854, 480)] {
                frame!(s, width, height, false);
            }
        }};
    }
    compare(
        &w,
        "grow_drop",
        4,
        || grow!(old, w),
        || grow!(native, other),
    );
    let mut a = old::Surface::new(w.clone()).unwrap();
    let mut b = native::Surface::new(other.clone()).unwrap();
    for (label, width, height, n) in [("present320", 320, 240, 32), ("present854", 854, 480, 16)] {
        compare(
            &w,
            label,
            n,
            || frame!(a, width, height, false),
            || frame!(b, width, height, false),
        );
    }
    compare(
        &w,
        "fill854",
        16,
        || frame!(a, 854, 480, true),
        || frame!(b, 854, 480, true),
    );
    let mut i = 0;
    let mut j = 0;
    let dims = [(320, 240), (320, 240), (513, 257), (513, 257)];
    compare(
        &w,
        "resize",
        16,
        || {
            let (x, y) = dims[i % 4];
            i += 1;
            frame!(a, x, y, false);
        },
        || {
            let (x, y) = dims[j % 4];
            j += 1;
            frame!(b, x, y, false);
        },
    );
}
