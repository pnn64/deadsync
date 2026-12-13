use super::{Result, invalid_size, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    fs::File,
    io,
    num::NonZeroU32,
    os::fd::{AsRawFd, FromRawFd},
    ptr::NonNull,
    sync::Arc,
};

mod wayland;
mod x11;

pub(crate) struct Surface(PlatformSurface);

// SAFETY: all native operations and dispatch of the private Wayland queue
// require exclusive access. XCB and libwayland allow moving this ownership
// between threads. The retained Window is itself Send + Sync.
unsafe impl Send for Surface {}
unsafe impl Sync for Surface {}

enum PlatformSurface {
    X11(x11::Surface),
    Wayland(wayland::Surface),
}

impl Surface {
    pub(crate) fn new(window: Arc<Window>) -> Result<Self> {
        match window.window_handle()?.as_raw() {
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => {
                Ok(Self(PlatformSurface::X11(x11::Surface::new(window)?)))
            }
            RawWindowHandle::Wayland(_) => Ok(Self(PlatformSurface::Wayland(
                wayland::Surface::new(window)?,
            ))),
            _ => {
                Err(io::Error::other("software renderer requires an X11 or Wayland window").into())
            }
        }
    }

    pub(crate) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        match &mut self.0 {
            PlatformSurface::X11(surface) => surface.resize(width, height),
            PlatformSurface::Wayland(surface) => surface.resize(width, height),
        }
    }

    #[inline]
    pub(crate) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        match &mut self.0 {
            PlatformSurface::X11(surface) => surface.buffer_mut(),
            PlatformSurface::Wayland(surface) => surface.buffer_mut(),
        }
    }

    #[inline]
    pub(crate) fn present(&mut self) -> Result<()> {
        match &mut self.0 {
            PlatformSurface::X11(surface) => surface.present(),
            PlatformSurface::Wayland(surface) => surface.present(),
        }
    }
}

// The probe and integration tests also compile this module directly.
#[link(name = "deadlib_framebuffer", kind = "static")]
#[cfg_attr(target_os = "linux", link(name = "dl"))]
#[cfg_attr(target_os = "linux", link(name = "rt"))]
unsafe extern "C" {
    fn fb_shared_file() -> i32;
    fn fb_map(fd: i32, bytes: usize) -> *mut u32;
    fn fb_unmap(ptr: *mut u32, bytes: usize);
}

// A file stays private until its mapping is shared with the display server.
fn shared_file(bytes: usize) -> io::Result<File> {
    let fd = unsafe { fb_shared_file() };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fb_shared_file transfers a new, owned descriptor to us.
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(bytes as u64)?;
    Ok(file)
}

struct Mapping {
    ptr: NonNull<u32>,
    bytes: usize,
}
impl Mapping {
    fn new(file: &File, bytes: usize) -> io::Result<Self> {
        // SAFETY: the backing file has already been extended to bytes.
        let ptr = NonNull::new(unsafe { fb_map(file.as_raw_fd(), bytes) })
            .ok_or_else(io::Error::last_os_error)?;
        Ok(Self { ptr, bytes })
    }
    /// The caller must wait for the display server to finish reading this mapping.
    #[inline]
    unsafe fn pixels(&mut self, len: usize) -> &mut [u32] {
        assert!(len <= self.bytes / size_of::<u32>());
        // SAFETY: page-aligned shared mappings contain initialized pixels.
        // The exclusive borrow prevents resizing or unmapping during a draw.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), len) }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { fb_unmap(self.ptr.as_ptr(), self.bytes) }
    }
}

fn byte_count(width: u32, height: u32) -> Result<usize> {
    Ok(pixel_count(width, height)? * size_of::<u32>())
}

fn pool_size(bytes: usize) -> Result<usize> {
    bytes
        .checked_next_power_of_two()
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or_else(|| invalid_size().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;

    #[test]
    fn checked_capacity_rounds_up_without_overflow() {
        assert_eq!(pool_size(4096).unwrap(), 4096);
        assert_eq!(pool_size(4097).unwrap(), 8192);
        assert!(pool_size(isize::MAX as usize).is_err());
        assert!(byte_count(u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn shared_pixels_survive_descriptor_transfer() {
        let file = shared_file(4096).unwrap();
        let mut mapping = Mapping::new(&file, 4096).unwrap();
        // SAFETY: this test is the only user of the file and mapping.
        unsafe { mapping.pixels(1024)[1023] = 0x00123456 };
        let mut bytes = [0; 4];
        file.read_exact_at(&mut bytes, 4092).unwrap();
        assert_eq!(u32::from_ne_bytes(bytes), 0x00123456);
        drop(file);
        assert_eq!(unsafe { mapping.pixels(1024)[1023] }, 0x00123456);
    }
}
