//! Unix updater process control. pid_t is a signed int on all three targets.
use std::ffi::c_int;

pub const ESRCH: c_int = 3;

unsafe extern "C" {
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86"),
        link_name = "kill$UNIX2003"
    )]
    pub fn kill(pid: c_int, signal: c_int) -> c_int;
    pub fn _exit(status: c_int) -> !;
}
