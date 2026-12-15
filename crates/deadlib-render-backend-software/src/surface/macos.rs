//! Core Animation presentation. The compositor retains each frame's pixels
//! through a CGDataProvider; its release callback frees the allocation.

use super::{Result, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{ffi::c_void, io, num::NonZeroU32, ptr, sync::Arc};

mod layer;
use deadlib_window::appkit::pthread_main_np;
use layer::Layer;

pub(crate) struct Surface {
    // Drop before the Window. Raw layer handles keep the surface thread-bound.
    state: Layer,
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
        // SAFETY: the retained window owns this view on the AppKit thread.
        let state = unsafe { Layer::new(handle.ns_view.as_ptr()) }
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
            self.state
                .present(self.width, self.height, pixels, bytes, release)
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
