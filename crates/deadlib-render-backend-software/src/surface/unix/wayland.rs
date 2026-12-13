//! Two reusable wl_shm buffers. Wait for the compositor's release event
//! before writing or resizing a buffer; present with full-buffer damage.

use super::{Mapping, Result, byte_count, invalid_size, pool_size, shared_file};
use deadlib_window::{
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle},
    window::Window,
};
use std::{ffi::c_void, fs::File, io, num::NonZeroU32, os::fd::AsRawFd, ptr::NonNull, sync::Arc};

unsafe extern "C" {
    fn fb_wl_new(display: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn fb_wl_wait(native: *mut c_void, index: u32) -> bool;
    fn fb_wl_resize(
        native: *mut c_void,
        index: u32,
        fd: i32,
        capacity: i32,
        width: i32,
        height: i32,
        stride: i32,
    ) -> bool;
    fn fb_wl_present(native: *mut c_void, index: u32, width: i32, height: i32);
    fn fb_wl_clear(native: *mut c_void);
    fn fb_wl_destroy(native: *mut c_void);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Size {
    width: i32,
    height: i32,
    stride: i32,
    pixels: usize,
    capacity: i32,
}

impl Size {
    fn new(width: NonZeroU32, height: NonZeroU32) -> Result<Self> {
        let bytes = byte_count(width.get(), height.get())?;
        let width = i32::try_from(width.get()).map_err(|_| invalid_size())?;
        let height = i32::try_from(height.get()).map_err(|_| invalid_size())?;
        let stride = width.checked_mul(4).ok_or_else(invalid_size)?;
        let capacity = i32::try_from(pool_size(bytes)?).map_err(|_| invalid_size())?;
        Ok(Self {
            width,
            height,
            stride,
            pixels: bytes / 4,
            capacity,
        })
    }
}

pub(super) struct Surface {
    native: NonNull<c_void>,
    buffers: Option<[Buffer; 2]>,
    back: usize,
    size: Option<Size>,
    _window: Arc<Window>,
}

impl Surface {
    pub(super) fn new(window: Arc<Window>) -> Result<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle()?.as_raw() else {
            return Err(io::Error::other("Wayland display handle required").into());
        };
        let RawWindowHandle::Wayland(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("Wayland window handle required").into());
        };
        // SAFETY: the retained Window outlives the borrowed surface and display.
        let native =
            NonNull::new(unsafe { fb_wl_new(display.display.as_ptr(), handle.surface.as_ptr()) })
                .ok_or_else(io::Error::last_os_error)?;
        Ok(Self {
            native,
            buffers: None,
            back: 1,
            size: None,
            _window: window,
        })
    }
    pub(super) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        self.size = Some(Size::new(width, height)?);
        Ok(())
    }
    pub(super) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        let size = self.size.expect("resize software surface before drawing");
        let native = self.native;
        let buffers = match &mut self.buffers {
            Some(buffers) => buffers,
            slot => {
                let mut buffers = [Buffer::new(size)?, Buffer::new(size)?];
                for (i, b) in buffers.iter_mut().enumerate() {
                    if let Err(error) = b.configure(native, i, size) {
                        // Roll back both pools before their backing files drop.
                        unsafe { fb_wl_clear(native.as_ptr()) }
                        return Err(error);
                    }
                }
                slot.insert(buffers)
            }
        };
        let back = &mut buffers[self.back];
        // SAFETY: the index toggles between the two native slots. Only
        // this thread dispatches releases for these buffers.
        if !unsafe { fb_wl_wait(native.as_ptr(), self.back as u32) } {
            return Err(io::Error::last_os_error().into());
        }
        if back.size != size {
            back.configure(native, self.back, size)?;
        }
        // SAFETY: the compositor released this buffer before any mutation.
        Ok(unsafe { back.mapping.pixels(size.pixels) })
    }
    pub(super) fn present(&mut self) -> Result<()> {
        let size = self.buffers.as_ref().expect("draw before presenting")[self.back].size;
        unsafe {
            fb_wl_present(
                self.native.as_ptr(),
                self.back as u32,
                size.width,
                size.height,
            )
        }
        self.back ^= 1;
        Ok(())
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        // Destroy the proxies and their queue before unmapping either slot.
        unsafe { fb_wl_destroy(self.native.as_ptr()) }
    }
}
struct Buffer {
    file: File,
    mapping: Mapping,
    size: Size,
}
impl Buffer {
    fn new(size: Size) -> Result<Self> {
        let file = shared_file(size.capacity as usize)?;
        let mapping = Mapping::new(&file, size.capacity as usize)?;
        Ok(Self {
            file,
            mapping,
            size,
        })
    }
    fn configure(&mut self, native: NonNull<c_void>, index: usize, size: Size) -> Result<()> {
        if size.capacity as usize > self.mapping.bytes {
            self.file.set_len(size.capacity as u64)?;
            self.mapping = Mapping::new(&self.file, size.capacity as usize)?;
        }
        // The compositor takes its own fd reference when the pool is created.
        if !unsafe {
            fb_wl_resize(
                native.as_ptr(),
                index as u32,
                self.file.as_raw_fd(),
                size.capacity,
                size.width,
                size.height,
                size.stride,
            )
        } {
            return Err(io::Error::other("Wayland framebuffer allocation failed").into());
        }
        self.size = size;
        Ok(())
    }
}
