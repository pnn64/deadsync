//! Dependency-free operating system primitives shared by the platform layer
//! and the audio backends.

#[cfg(unix)]
pub mod dylib;
pub mod host_time;
#[cfg(windows)]
pub mod win32;
