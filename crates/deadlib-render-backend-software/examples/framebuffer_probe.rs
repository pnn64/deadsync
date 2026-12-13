//! Native window smoke test: draw asymmetric RGB patterns across repeated
//! buffer releases and actual window resizes. On Win32 and X11, verify the
//! presented pixels by reading the native window back.
//!
//! Run on a desktop: cargo run -p deadlib-render-backend-software --example framebuffer_probe

#[path = "../src/surface/mod.rs"]
mod surface;

use deadlib_window::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowId},
};
use std::{num::NonZeroU32, sync::Arc};

fn pattern(x: usize, y: usize, frame: u32) -> u32 {
    ((x as u32 * 17 + frame) & 255) << 16
        | ((y as u32 * 31 + frame * 3) & 255) << 8
        | ((x as u32 + y as u32 * 7 + frame * 11) & 255)
}

struct Probe {
    surface: Option<surface::Surface>,
    window: Option<Arc<Window>>,
    frame: u32,
    sizes: Vec<PhysicalSize<u32>>,
    checked: bool,
}

impl ApplicationHandler for Probe {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("DeadSync framebuffer probe")
                        .with_inner_size(PhysicalSize::new(320, 240)),
                )
                .unwrap(),
        );
        self.surface = Some(surface::Surface::new(window.clone()).unwrap());
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent<'_>) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => self.window.as_ref().unwrap().request_redraw(),
            WindowEvent::RedrawRequested => {
                let window = self.window.as_ref().unwrap();
                let size = window.inner_size();
                let (Some(w), Some(h)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                else {
                    return;
                };
                if !self.sizes.contains(&size) {
                    self.sizes.push(size);
                }
                let surface = self.surface.as_mut().unwrap();
                surface.resize(w, h).unwrap();
                let pixels = surface.buffer_mut().unwrap();
                assert_eq!(pixels.len(), w.get() as usize * h.get() as usize);
                for (y, row) in pixels.chunks_exact_mut(w.get() as usize).enumerate() {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        *pixel = pattern(x, y, self.frame);
                    }
                }
                surface.present().unwrap();
                if self.frame % 8 == 6 {
                    self.checked |= verify_pixels(window, surface, size, self.frame);
                }
                self.frame += 1;
                if self.frame == 8 {
                    let _ = window.request_inner_size(PhysicalSize::new(513, 257));
                }
                if self.frame == 20 {
                    let _ = window.request_inner_size(PhysicalSize::new(96, 72));
                }
                if self.frame >= 32 {
                    event_loop.exit();
                } else {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
fn verify_pixels(
    window: &Window,
    _: &mut surface::Surface,
    size: PhysicalSize<u32>,
    frame: u32,
) -> bool {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, dc: *mut c_void) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetPixel(dc: *mut c_void, x: i32, y: i32) -> u32;
    }
    let RawWindowHandle::Win32(handle) = window.window_handle().unwrap().as_raw() else {
        unreachable!()
    };
    let hwnd = handle.hwnd.get() as _;
    let dc = unsafe { GetDC(hwnd) };
    assert!(!dc.is_null());
    for (x, y) in [
        (1, 1),
        (size.width / 2, size.height / 2),
        (size.width - 2, size.height - 2),
    ] {
        let expected = pattern(x as usize, y as usize, frame);
        let colorref =
            (expected & 0xff00) | ((expected & 0xff0000) >> 16) | ((expected & 0xff) << 16);
        assert_eq!(
            unsafe { GetPixel(dc, x as i32, y as i32) },
            colorref,
            "presented pixel ({x},{y})"
        );
    }
    unsafe {
        ReleaseDC(hwnd, dc);
    }
    true
}

#[cfg(all(unix, not(target_os = "macos")))]
fn verify_pixels(
    window: &Window,
    surface: &mut surface::Surface,
    size: PhysicalSize<u32>,
    frame: u32,
) -> bool {
    use std::ffi::c_void;
    #[repr(C)]
    struct Cookie {
        sequence: u32,
    }
    #[link(name = "xcb")]
    unsafe extern "C" {
        fn xcb_connect(name: *const i8, screen: *mut i32) -> *mut c_void;
        fn xcb_disconnect(conn: *mut c_void);
        fn xcb_get_image(
            conn: *mut c_void,
            format: u8,
            window: u32,
            x: i16,
            y: i16,
            width: u16,
            height: u16,
            mask: u32,
        ) -> Cookie;
        fn xcb_get_image_reply(
            conn: *mut c_void,
            cookie: Cookie,
            error: *mut *mut c_void,
        ) -> *mut c_void;
        fn xcb_get_image_data_length(reply: *const c_void) -> i32;
        fn xcb_get_image_data(reply: *const c_void) -> *const u8;
        fn free(p: *mut c_void);
    }
    let xid = match window.window_handle().unwrap().as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return false,
    };
    // Ensure the X server has consumed the MIT-SHM request before readback.
    let _ = surface.buffer_mut().unwrap();
    // A round trip flushes the borrowed connection for non-SHM images too.
    assert_eq!(window.inner_size(), size);
    // SAFETY: this test owns a separate readback connection and the reply.
    // Copy the pixels before releasing either, then check every RGB word.
    let bytes = unsafe {
        let conn = xcb_connect(std::ptr::null(), std::ptr::null_mut());
        assert!(!conn.is_null());
        let cookie = xcb_get_image(
            conn,
            2,
            xid,
            0,
            0,
            size.width as u16,
            size.height as u16,
            u32::MAX,
        );
        let image = xcb_get_image_reply(conn, cookie, std::ptr::null_mut());
        assert!(!image.is_null());
        let len = xcb_get_image_data_length(image) as usize;
        assert_eq!(len, size.width as usize * size.height as usize * 4);
        let bytes = std::slice::from_raw_parts(xcb_get_image_data(image), len).to_vec();
        free(image);
        xcb_disconnect(conn);
        bytes
    };
    for (y, row) in bytes.chunks_exact(size.width as usize * 4).enumerate() {
        for (x, &pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(u32::from_ne_bytes(pixel) & 0xffffff, pattern(x, y, frame));
        }
    }
    true
}

#[cfg(target_os = "macos")]
fn verify_pixels(_: &Window, _: &mut surface::Surface, _: PhysicalSize<u32>, _: u32) -> bool {
    false
}

fn main() {
    let event_loop = EventLoop::builder().build().unwrap();
    let mut probe = Probe {
        surface: None,
        window: None,
        frame: 0,
        sizes: Vec::new(),
        checked: false,
    };
    event_loop.run_app(&mut probe).unwrap();
    assert_eq!(probe.frame, 32);
    assert!(probe.sizes.len() >= 2, "resize events: {:?}", probe.sizes);
    println!(
        "presented {} frames; sizes={:?}; readback={}",
        probe.frame, probe.sizes, probe.checked
    );
}
