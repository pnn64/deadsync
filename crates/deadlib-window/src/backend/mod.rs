#[cfg(windows)]
mod win32;
#[cfg(not(windows))]
mod winit;

#[cfg(windows)]
pub use self::win32::*;
#[cfg(not(windows))]
pub use self::winit::*;
