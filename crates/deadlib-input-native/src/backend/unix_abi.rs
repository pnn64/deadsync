//! Native input calls shared by evdev, FreeBSD hidraw and hotplug watches.
use std::ffi::c_int;

// musl declares the request as int. glibc and FreeBSD use unsigned long.
// Keep the request bits in the declared argument type, including the direction bit.
#[cfg(target_env = "musl")]
pub type Request = c_int;
#[cfg(not(target_env = "musl"))]
pub type Request = std::ffi::c_ulong;

unsafe extern "C" {
    pub fn ioctl(fd: c_int, request: Request, ...) -> c_int;
    pub fn close(fd: c_int) -> c_int;
}

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{c_char, c_int};

    // <sys/inotify.h>. IN_NONBLOCK and IN_CLOEXEC use the open(2) flag values.
    pub const IN_ATTRIB: u32 = 0x04;
    pub const IN_MOVED_FROM: u32 = 0x40;
    pub const IN_MOVED_TO: u32 = 0x80;
    pub const IN_CREATE: u32 = 0x100;
    pub const IN_DELETE: u32 = 0x200;
    pub const IN_NONBLOCK: c_int = if cfg!(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6"
    )) {
        0x80
    } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
        0x4000
    } else {
        0x800
    };
    pub const IN_CLOEXEC: c_int = if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
        0x400000
    } else {
        0x80000
    };
    pub const O_NONBLOCK: c_int = IN_NONBLOCK;
    pub const EINTR: c_int = 4;
    // EWOULDBLOCK aliases EAGAIN.
    pub const EAGAIN: c_int = 11;

    unsafe extern "C" {
        pub fn inotify_init1(flags: c_int) -> c_int;
        pub fn inotify_add_watch(fd: c_int, path: *const c_char, mask: u32) -> c_int;
        pub fn inotify_rm_watch(fd: c_int, watch: c_int) -> c_int;
    }
}

#[cfg(target_os = "freebsd")]
pub use freebsd::*;
#[cfg(target_os = "freebsd")]
mod freebsd {
    use std::ffi::{c_char, c_int, c_void};

    pub const EPERM: c_int = 1;
    pub const EACCES: c_int = 13;
    pub const EAGAIN: c_int = 35; // also EWOULDBLOCK

    pub const AF_UNIX: c_int = 1;
    pub const SOCK_SEQPACKET: c_int = 5;
    pub const F_SETFD: c_int = 2;
    pub const F_GETFL: c_int = 3;
    pub const F_SETFL: c_int = 4;
    pub const FD_CLOEXEC: c_int = 1;
    pub const O_NONBLOCK: c_int = 4;

    // FreeBSD <sys/un.h> includes a length byte before sa_family_t.
    #[repr(C)]
    pub struct SockaddrUn {
        pub sun_len: u8,
        pub sun_family: u8,
        pub sun_path: [c_char; 104],
    }

    unsafe extern "C" {
        pub fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
        pub fn connect(fd: c_int, address: *const SockaddrUn, len: u32) -> c_int;
        pub fn recv(fd: c_int, buffer: *mut c_void, len: usize, flags: c_int) -> isize;
        pub fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    }
}
