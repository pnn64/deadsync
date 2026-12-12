//! Minimal standalone AppKit host for the Metal renderer. Applications which already
//! own a native view can instead use Renderer::new_view.
use crate::{
    Error, Result,
    objc::{self, Id, Obj, Pool, send0, send1, send4},
};
use std::{ffi::c_void, ptr};
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSApplicationLoad() -> u8;
    static NSDefaultRunLoopMode: Id;
}
unsafe extern "C" {
    fn pthread_main_np() -> i32;
}
#[repr(C)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
pub struct Window {
    app: Id,
    window: Obj,
}
impl Window {
    /// Creates a standalone window on the main thread.
    pub fn new(width: u32, height: u32, title: &str) -> Result<Self> {
        if unsafe { pthread_main_np() } == 0 {
            return Err(Error::Invalid("AppKit requires main thread"));
        }
        if width == 0 || height == 0 {
            return Err(Error::Invalid("window extent"));
        }
        let _pool = Pool::new();
        unsafe {
            NSApplicationLoad();
            let app: Id = send0(
                objc::class(c"NSApplication")?,
                objc::sel(c"sharedApplication"),
            );
            if app.is_null() {
                return Err(Error::Unavailable("NSApplication"));
            }
            send1::<u8, _>(app, objc::sel(c"setActivationPolicy:"), 0isize);
            send0::<()>(app, objc::sel(c"finishLaunching"));
            let title = objc::string(title)?;
            let alloc: Id = send0(objc::class(c"NSWindow")?, objc::sel(c"alloc"));
            let window = Obj::owned(
                send4(
                    alloc,
                    objc::sel(c"initWithContentRect:styleMask:backing:defer:"),
                    Rect {
                        x: 0.,
                        y: 0.,
                        width: width as f64,
                        height: height as f64,
                    },
                    3usize,
                    2usize,
                    0u8,
                ),
                "NSWindow",
            )?;
            send1::<(), _>(window.id(), objc::sel(c"setReleasedWhenClosed:"), 0u8);
            send1::<(), _>(window.id(), objc::sel(c"setTitle:"), title);
            send0::<()>(window.id(), objc::sel(c"center"));
            send1::<(), _>(
                window.id(),
                objc::sel(c"makeKeyAndOrderFront:"),
                ptr::null_mut::<c_void>(),
            );
            send1::<(), _>(app, objc::sel(c"activateIgnoringOtherApps:"), 1u8);
            Ok(Self { app, window })
        }
    }
    /// Borrowed NSView. Keep the window alive until after dropping its renderer.
    pub fn view(&self) -> *mut c_void {
        unsafe { send0(self.window.id(), objc::sel(c"contentView")) }
    }
    pub fn scale(&self) -> f64 {
        unsafe { send0(self.window.id(), objc::sel(c"backingScaleFactor")) }
    }
    /// Nonblocking event pump; returns false after the window has closed.
    pub fn pump(&self) -> bool {
        let _pool = Pool::new();
        unsafe {
            let past: Id = send0(
                objc::class(c"NSDate").expect("Foundation"),
                objc::sel(c"distantPast"),
            );
            loop {
                let event: Id = send4(
                    self.app,
                    objc::sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:"),
                    usize::MAX,
                    past,
                    NSDefaultRunLoopMode,
                    1u8,
                );
                if event.is_null() {
                    break;
                }
                send1::<(), _>(self.app, objc::sel(c"sendEvent:"), event);
            }
            send0::<()>(self.app, objc::sel(c"updateWindows"));
            send0::<u8>(self.window.id(), objc::sel(c"isVisible")) != 0
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        let _pool = Pool::new();
        unsafe {
            send0::<()>(self.window.id(), objc::sel(c"close"));
        }
    }
}
