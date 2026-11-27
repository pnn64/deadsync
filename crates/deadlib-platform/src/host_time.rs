//! The host clock lives in `deadlib-os`, so dependency-free crates such as the
//! audio backends read the same clock.

#[cfg(target_os = "macos")]
pub use deadlib_os::host_time::mach_ticks_to_nanos;
pub use deadlib_os::host_time::{now_nanos, timespec_nanos, timeval_nanos};
