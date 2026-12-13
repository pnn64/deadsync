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
    ptr::NonNull,
    sync::{Arc, OnceLock},
};

unsafe extern "C" {
    fn pthread_main_np() -> i32;
    fn deadlib_cgl_create(
        view: *mut c_void,
        high_dpi: bool,
        owned_view: *mut *mut c_void,
    ) -> *mut c_void;
    fn deadlib_cgl_swap(context: *mut c_void);
    fn deadlib_cgl_interval(context: *mut c_void, interval: i32);
    fn deadlib_cgl_update(context: *mut c_void);
    fn deadlib_cgl_destroy(context: *mut c_void, view: *mut c_void);
}

pub(super) struct Context {
    // Owned NSOpenGLContext and NSView. NonNull keeps both on the creating thread.
    context: NonNull<c_void>,
    library: &'static Library,
    view: *mut c_void,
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
        let mut view = std::ptr::null_mut();
        // SAFETY: the window owns a live NSView on the main thread. On success
        // the bridge transfers one retain each for the view and context.
        let context = unsafe {
            deadlib_cgl_create(handle.ns_view.as_ptr(), options.high_dpi_enabled, &mut view)
        };
        let context =
            NonNull::new(context).ok_or_else(|| io::Error::other("No suitable CGL context"))?;
        Ok(Self {
            context,
            library,
            view,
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
        // SAFETY: self owns a live context on its AppKit thread.
        unsafe { deadlib_cgl_swap(self.context.as_ptr()) };
        Ok(())
    }

    pub(super) fn set_swap_interval(&self, enabled: bool) -> io::Result<()> {
        // SAFETY: AppKit copies the interval during the call.
        unsafe { deadlib_cgl_interval(self.context.as_ptr(), i32::from(enabled)) };
        Ok(())
    }

    pub(super) fn resize(&self, _width: u32, _height: u32) {
        // SAFETY: both the context and its drawable are live.
        unsafe { deadlib_cgl_update(self.context.as_ptr()) };
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: consumes both retains once, before the window is released.
        unsafe { deadlib_cgl_destroy(self.context.as_ptr(), self.view) };
    }
}
