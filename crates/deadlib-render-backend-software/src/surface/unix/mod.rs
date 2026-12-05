use super::{Result, invalid_size, pixel_count};
use deadlib_window::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    fs::File,
    io,
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

mod wayland;
mod x11;

pub(crate) struct Surface(PlatformSurface);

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

/// Anonymous shared backing, usable by both MIT-SHM and wl_shm. The named
/// fallback is unlinked immediately and creates files exclusively.
fn shared_file() -> io::Result<File> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        use rustix::fs::{MemfdFlags, SealFlags};
        if let Ok(fd) = rustix::fs::memfd_create(
            c"deadsync-framebuffer",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        ) {
            rustix::fs::fcntl_add_seals(&fd, SealFlags::SHRINK | SealFlags::SEAL)?;
            return Ok(File::from(fd));
        }
    }
    use rustix::shm::{Mode, OFlags};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let name = format!(
            "/deadsync-fb-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        match rustix::shm::open(
            &name,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
            Mode::RUSR | Mode::WUSR,
        ) {
            Ok(fd) => {
                rustix::shm::unlink(&name)?;
                return Ok(File::from(fd));
            }
            Err(rustix::io::Errno::EXIST) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(io::Error::other(
        "unable to allocate shared software framebuffer",
    ))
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
