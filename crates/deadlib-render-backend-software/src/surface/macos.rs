//! Core Animation presentation. The compositor retains each frame's pixels
//! through a CGDataProvider; its release callback frees the allocation.

use super::{Result, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    ffi::c_void,
    io,
    num::NonZeroU32,
    ptr::{self, NonNull},
    sync::Arc,
};

unsafe extern "C" {
    fn pthread_main_np() -> i32;
    fn deadlib_layer_create(view: *mut c_void, state: *mut *mut c_void) -> i32;
    fn deadlib_layer_present(
        state: *mut c_void,
        width: usize,
        height: usize,
        pixels: *const c_void,
        bytes: usize,
        release: unsafe extern "C" fn(*mut c_void, *const c_void, usize),
    ) -> i32;
    fn deadlib_layer_destroy(state: *mut c_void);
}

pub(crate) struct Surface {
    // Owned observer, root layer, child layer and color space. NonNull keeps
    // this surface on the thread that registered the observer.
    state: NonNull<c_void>,
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    _window: Arc<Window>,
}

impl Surface {
    pub(crate) fn new(window: Arc<Window>) -> Result<Self> {
        // SAFETY: pthread_main_np has no preconditions.
        if unsafe { pthread_main_np() } != 1 {
            return Err(
                io::Error::other("software renderer requires the AppKit main thread").into(),
            );
        }
        let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("software renderer requires an AppKit window").into());
        };
        let mut state = ptr::null_mut();
        // SAFETY: the window owns a live NSView. Only a successful creation
        // transfers a retained observer through the out parameter.
        let status = unsafe { deadlib_layer_create(handle.ns_view.as_ptr(), &mut state) };
        assert!(status >= 0, "unable to create software RGB color space");
        let state = NonNull::new(state)
            .ok_or_else(|| io::Error::other("unable to create AppKit software layer"))?;
        Ok(Self {
            state,
            width: 0,
            height: 0,
            pixels: Vec::new(),
            _window: window,
        })
    }

    pub(crate) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        pixel_count(width.get(), height.get())?;
        self.width = width.get() as usize;
        self.height = height.get() as usize;
        Ok(())
    }

    pub(crate) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        // A previous CGImage may still be in use by the compositor. Never
        // mutate published pixels; ownership of each allocation moves into
        // its provider. The renderer will overwrite the entire slice.
        self.pixels = vec![0; self.width * self.height];
        Ok(&mut self.pixels)
    }

    pub(crate) fn present(&mut self) -> Result<()> {
        unsafe extern "C" fn release(_info: *mut c_void, data: *const c_void, bytes: usize) {
            // SAFETY: exactly the boxed slice transferred to the provider.
            let pixels = ptr::slice_from_raw_parts_mut(
                data.cast_mut().cast::<u32>(),
                bytes / size_of::<u32>(),
            );
            drop(unsafe { Box::from_raw(pixels) });
        }
        let bytes = self.pixels.len() * size_of::<u32>();
        let pixels =
            Box::into_raw(std::mem::take(&mut self.pixels).into_boxed_slice()).cast::<c_void>();
        // SAFETY: the live layer borrows self. A created provider owns the
        // pixels until its last release, even when image creation fails.
        match unsafe {
            deadlib_layer_present(
                self.state.as_ptr(),
                self.width,
                self.height,
                pixels,
                bytes,
                release,
            )
        } {
            1 => Ok(()),
            0 => Err(io::Error::other("unable to create software framebuffer image").into()),
            _ => {
                // SAFETY: no provider was created, ownership stayed here.
                unsafe { release(ptr::null_mut(), pixels, bytes) };
                panic!("unable to create software framebuffer data provider")
            }
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: unregister both observers and consume the retained state
        // exactly once, before the owning window is dropped.
        unsafe { deadlib_layer_destroy(self.state.as_ptr()) };
    }
}
