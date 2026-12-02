//! The native host clock shared by audio, input, and rendering.
//! Process-relative animation time lives in [`crate::uptime`].

#[cfg(all(unix, not(target_os = "macos")))]
pub use deadlib_os::host_time::CLOCK_ID;
#[cfg(target_os = "macos")]
pub use deadlib_os::host_time::mach_ticks_to_nanos;
#[cfg(windows)]
pub use deadlib_os::host_time::{current_qpc_nanos, qpc_ticks_to_nanos};
pub use deadlib_os::host_time::{now_nanos, timespec_nanos, timeval_nanos};
