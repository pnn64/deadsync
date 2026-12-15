//! NSOpenGL's native drawable and context. No general-purpose GL surface
//! abstraction is needed: rendering and AppKit window management share the
//! event-loop thread.
use deadlib_os::dylib::Library;
use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use deadlib_window::window::Window;
use std::{
    error::Error,
    ffi::{CStr, c_void},
    io,
    sync::{Arc, OnceLock},
};

#[path = "cgl/drawable.rs"]
mod drawable;
use deadlib_window::appkit::pthread_main_np;
use drawable::Drawable;

pub(super) struct Context {
    // Detach and release the context before dropping the window.
    drawable: Drawable,
    library: &'static Library,
    _window: Arc<Window>,
}

impl Context {
    pub(super) fn new(
        window: Arc<Window>,
        options: crate::BackendOptions<'_>,
        _width: u32,
        _height: u32,
    ) -> Result<Self, Box<dyn Error>> {
        // SAFETY: pthread_main_np has no preconditions.
        if unsafe { pthread_main_np() } != 1 {
            return Err(io::Error::other(
                "OpenGL drawable must be created on the AppKit event-loop thread",
            )
            .into());
        }
        static OPENGL: OnceLock<Result<Library, String>> = OnceLock::new();
        let library = OPENGL
            .get_or_init(|| Library::open(&["/System/Library/Frameworks/OpenGL.framework/OpenGL"]))
            .as_ref()
            .map_err(|message| io::Error::other(message.clone()))?;
        let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("CGL requires an AppKit view").into());
        };
        let view = handle.ns_view.as_ptr();
        // SAFETY: the window owns a live NSView on the main thread.
        let drawable = unsafe { Drawable::new(view, options.high_dpi_enabled) }
            .ok_or_else(|| io::Error::other("No suitable CGL context"))?;
        Ok(Self {
            drawable,
            library,
            _window: window,
        })
    }

    pub(super) fn proc_address(&self, name: &CStr) -> *const c_void {
        self.library
            .symbol_address(name)
            .map_or(std::ptr::null(), |p| p.as_ptr())
    }

    #[inline]
    pub(super) fn swap_buffers(&self) -> io::Result<()> {
        self.drawable.swap_buffers();
        Ok(())
    }
    pub(super) fn set_swap_interval(&self, enabled: bool) -> io::Result<()> {
        self.drawable.set_swap_interval(enabled);
        Ok(())
    }
    pub(super) fn resize(&self, _width: u32, _height: u32) {
        self.drawable.update();
    }
}
