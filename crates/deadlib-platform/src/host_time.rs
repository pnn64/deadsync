//! The host clock lives in `deadlib-os`, so dependency-free crates such as the
//! audio backends read the same clock and epoch.

pub use deadlib_os::host_time::{init, instant_nanos, now_nanos};
