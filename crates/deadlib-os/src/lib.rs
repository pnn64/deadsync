//! Dependency-free operating system primitives shared by the platform layer
//! and the audio backends.

pub mod calendar;
pub mod dirs;
#[cfg(unix)]
pub mod dylib;
pub mod host_time;
#[cfg(target_os = "linux")]
pub mod linux_rt;
pub mod listing;
#[cfg(windows)]
pub mod win32;
