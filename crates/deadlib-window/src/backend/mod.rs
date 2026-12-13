#[cfg(windows)]
mod win32;
#[cfg(not(windows))]
mod desktop;

#[cfg(windows)]
pub use self::win32::*;
#[cfg(not(windows))]
pub use self::desktop::*;
