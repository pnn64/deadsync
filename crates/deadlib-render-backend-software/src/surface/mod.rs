//! Native software presentation. The renderer always overwrites the whole
//! framebuffer, so no damage tracking, buffer-age API, or generic display
//! dispatch is needed. Pixels are native-endian 0x00RRGGBB words.
//!
//! Platform presentation protocols were adapted from the previous softbuffer
//! backend (see LICENSE-softbuffer-MIT); only DeadSync's desktop paths remain.

use std::io;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn invalid_size() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "software surface dimensions out of range",
    )
}

fn pixel_count(width: u32, height: u32) -> Result<usize> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(invalid_size)?;
    if pixels > isize::MAX as usize / size_of::<u32>() {
        return Err(invalid_size().into());
    }
    Ok(pixels)
}

#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub(super) use win32::Surface;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::Surface;

#[cfg(all(unix, not(target_os = "macos")))]
mod unix;
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) use unix::Surface;
