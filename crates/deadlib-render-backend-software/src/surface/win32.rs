//! DIB-backed presentation on the window/event-loop thread. Unlike a generic
//! cross-thread surface, the DCs can be acquired and released directly here.

use super::{Result, invalid_size, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    io,
    num::NonZeroU32,
    ptr::{self, NonNull},
    slice,
    sync::Arc,
};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*};

pub(crate) struct Surface {
    hwnd: HWND,
    dc: HDC,
    bitmap: Option<Bitmap>,
    // Must outlive the window DC. Raw handles keep the surface !Send/!Sync.
    _window: Arc<Window>,
}

struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    pixels: NonNull<u32>,
    len: usize,
    width: i32,
    height: i32,
}

impl Surface {
    pub(crate) fn new(window: Arc<Window>) -> Result<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("software renderer requires a Win32 window").into());
        };
        let hwnd = handle.hwnd.get() as HWND;
        // SAFETY: the Arc keeps the HWND alive; all GDI operations are on the
        // owning renderer thread, including destruction.
        let dc = unsafe { GetDC(hwnd) };
        if dc.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self {
            hwnd,
            dc,
            bitmap: None,
            _window: window,
        })
    }

    pub(crate) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        let len = pixel_count(width.get(), height.get())?;
        let width = i32::try_from(width.get()).map_err(|_| invalid_size())?;
        let height = i32::try_from(height.get()).map_err(|_| invalid_size())?;
        if self
            .bitmap
            .as_ref()
            .is_some_and(|b| b.width == width && b.height == height)
        {
            return Ok(());
        }
        self.bitmap = Some(Bitmap::new(self.dc, width, height, len)?);
        Ok(())
    }

    #[inline]
    pub(crate) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        let b = self
            .bitmap
            .as_mut()
            .expect("resize software surface before drawing");
        // SAFETY: the DIB section holds len initialized 32-bit pixels; the
        // renderer has exclusive access and writes every pixel before blitting.
        Ok(unsafe { slice::from_raw_parts_mut(b.pixels.as_ptr(), b.len) })
    }

    #[inline]
    pub(crate) fn present(&mut self) -> Result<()> {
        let b = self
            .bitmap
            .as_ref()
            .expect("resize software surface before presenting");
        // SAFETY: both DCs remain valid, and the DIB is selected in b.dc.
        // Match the previous full-frame SRCCOPY and validation (including
        // when the window is occluded or minimized).
        unsafe {
            BitBlt(self.dc, 0, 0, b.width, b.height, b.dc, 0, 0, SRCCOPY);
            ValidateRect(self.hwnd, ptr::null());
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.bitmap = None;
        unsafe {
            ReleaseDC(self.hwnd, self.dc);
        }
    }
}

#[repr(C)]
struct BitmapInfo {
    header: BITMAPINFOHEADER,
    masks: [u32; 3],
}

impl Bitmap {
    fn new(window_dc: HDC, width: i32, height: i32, len: usize) -> Result<Self> {
        let dc = unsafe { CreateCompatibleDC(window_dc) };
        if dc.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let info = BitmapInfo {
            header: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_BITFIELDS,
                ..Default::default()
            },
            masks: [0xff0000, 0xff00, 0xff],
        };
        let mut pixels = ptr::null_mut();
        let bitmap = unsafe {
            CreateDIBSection(
                dc,
                (&raw const info).cast(),
                DIB_RGB_COLORS,
                &mut pixels,
                ptr::null_mut(),
                0,
            )
        };
        if bitmap.is_null() || pixels.is_null() {
            let error = io::Error::last_os_error();
            unsafe {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
            }
            return Err(error.into());
        }
        let old_bitmap = unsafe { SelectObject(dc, bitmap) };
        if old_bitmap.is_null() || old_bitmap as isize == -1 {
            let error = io::Error::last_os_error();
            unsafe {
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
            return Err(error.into());
        }
        Ok(Self {
            dc,
            bitmap,
            old_bitmap,
            pixels: NonNull::new(pixels.cast()).unwrap(),
            len,
            width,
            height,
        })
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // A bitmap must not be selected into a DC when it is deleted.
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
