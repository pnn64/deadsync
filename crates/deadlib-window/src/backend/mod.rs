#[cfg(windows)]
mod win32;
#[cfg(not(windows))]
mod desktop;

#[cfg(windows)]
pub use self::win32::*;
#[cfg(not(windows))]
pub use self::desktop::*;
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use self::desktop::x11_output_name_for_index;
