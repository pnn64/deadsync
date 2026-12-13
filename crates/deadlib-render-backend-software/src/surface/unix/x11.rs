//! Borrow the display from the window. The server either reads a fenced
//! mapping through MIT-SHM or receives native-endian pixels over the wire.
use super::{Mapping, Result, byte_count, invalid_size, pool_size, shared_file};
use deadlib_window::{
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle},
    window::Window,
};
use std::{
    ffi::c_void,
    io,
    num::NonZeroU32,
    os::fd::IntoRawFd,
    ptr::{self, NonNull},
    sync::Arc,
};

unsafe extern "C" {
    fn fb_x11_new(
        display: *mut c_void,
        xlib: bool,
        xid: u32,
        visual: *mut u32,
        probe: i32,
        shared: *mut bool,
    ) -> *mut c_void;
    fn fb_x11_wait(surface: *mut c_void) -> bool;
    fn fb_x11_replace(surface: *mut c_void, fd: i32) -> bool;
    fn fb_x11_present(surface: *mut c_void, width: u16, height: u16, pixels: *const u32) -> bool;
    fn fb_x11_destroy(surface: *mut c_void);
}

enum Buffer {
    Shared(Option<Mapping>),
    Wire(Vec<u32>),
}

pub(super) struct Surface {
    native: NonNull<c_void>,
    size: Option<(u16, u16)>,
    buffer: Buffer,
    _window: Arc<Window>,
}

impl Surface {
    pub(super) fn new(window: Arc<Window>) -> Result<Self> {
        let (display, xlib) = match window.display_handle()?.as_raw() {
            RawDisplayHandle::Xcb(h) => (h.connection, false),
            RawDisplayHandle::Xlib(h) => (h.display, true),
            _ => return Err(io::Error::other("X11 display handle required").into()),
        };
        let (xid, mut visual) = match window.window_handle()?.as_raw() {
            RawWindowHandle::Xcb(h) => (h.window.get(), h.visual_id.map_or(0, NonZeroU32::get)),
            RawWindowHandle::Xlib(h) => (
                u32::try_from(h.window)?,
                u32::try_from(h.visual_id).unwrap_or(0),
            ),
            _ => return Err(io::Error::other("X11 window handle required").into()),
        };
        let probe = shared_file(4096).map_or(-1, IntoRawFd::into_raw_fd);
        let mut shared = false;
        // SAFETY: the retained Window owns the display and XID. The probe
        // descriptor is consumed on every return path, including fallback.
        let ptr = unsafe {
            fb_x11_new(
                display.map_or(ptr::null_mut(), NonNull::as_ptr),
                xlib,
                xid,
                &mut visual,
                probe,
                &mut shared,
            )
        };
        let Some(native) = NonNull::new(ptr) else {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Unsupported {
                return Err(
                    io::Error::other(format!("unsupported X11 pixel visual 0x{visual:x}")).into(),
                );
            }
            return Err(error.into());
        };
        let buffer = if shared {
            Buffer::Shared(None)
        } else {
            deadlib_log::warn!("X11 shared memory unavailable; using wire framebuffer");
            Buffer::Wire(Vec::new())
        };
        Ok(Self {
            native,
            size: None,
            buffer,
            _window: window,
        })
    }

    pub(super) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        let w = u16::try_from(width.get()).map_err(|_| invalid_size())?;
        let h = u16::try_from(height.get()).map_err(|_| invalid_size())?;
        if self.size == Some((w, h)) {
            return Ok(());
        }
        let bytes = byte_count(width.get(), height.get())?;
        match &mut self.buffer {
            Buffer::Wire(pixels) => pixels.resize(bytes / 4, 0),
            Buffer::Shared(slot) => {
                let capacity = pool_size(bytes)?;
                if slot.as_ref().is_none_or(|m| m.bytes < capacity) {
                    wait(self.native)?;
                    let file = shared_file(capacity)?;
                    let mapping = Mapping::new(&file, capacity)?;
                    // XCB consumes the descriptor; the mapping needs no open file.
                    if !unsafe { fb_x11_replace(self.native.as_ptr(), file.into_raw_fd()) } {
                        return Err(io::Error::other("X11 framebuffer attachment failed").into());
                    }
                    *slot = Some(mapping);
                }
            }
        }
        self.size = Some((w, h));
        Ok(())
    }

    #[inline]
    pub(super) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        let (w, h) = self.size.expect("resize software surface before drawing");
        match &mut self.buffer {
            Buffer::Wire(pixels) => Ok(pixels),
            Buffer::Shared(slot) => {
                wait(self.native)?;
                // SAFETY: the fence excludes server reads until present.
                Ok(unsafe {
                    slot.as_mut()
                        .unwrap()
                        .pixels(usize::from(w) * usize::from(h))
                })
            }
        }
    }

    pub(super) fn present(&mut self) -> Result<()> {
        let (w, h) = self
            .size
            .expect("resize software surface before presenting");
        let pixels = match &self.buffer {
            Buffer::Wire(pixels) => pixels.as_ptr(),
            Buffer::Shared(_) => ptr::null(),
        };
        // SAFETY: XCB copies wire bytes before returning. Shared storage
        // remains mapped until the reply fence signals completion.
        if !unsafe { fb_x11_present(self.native.as_ptr(), w, h, pixels) } {
            return Err(io::Error::other("X11 framebuffer presentation failed").into());
        }
        Ok(())
    }
}
#[inline]
fn wait(surface: NonNull<c_void>) -> Result<()> {
    if unsafe { fb_x11_wait(surface.as_ptr()) } {
        Ok(())
    } else {
        Err(io::Error::other("X11 buffer synchronization failed").into())
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        // Finish the last read and detach before the mapping and window drop.
        unsafe { fb_x11_destroy(self.native.as_ptr()) }
    }
}
