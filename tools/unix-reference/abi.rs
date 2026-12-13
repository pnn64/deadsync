//! Cross-compile these assertions against the pinned libc on each target.
use crate::{tty, unix};
use std::mem::{align_of, offset_of, size_of};

macro_rules! layout {
    ($local:ty, $reference:ty, $($field:ident),+) => {
        const _: () = {
            assert!(size_of::<$local>() == size_of::<$reference>());
            assert!(align_of::<$local>() == align_of::<$reference>());
            $(assert!(offset_of!($local, $field) == offset_of!($reference, $field));)+
        };
    };
}

macro_rules! constants {
    ($module:ident, $($name:ident),+) => {
        const _: () = { $(assert!($module::$name == libc::$name);)+ };
    };
}

layout!(
    tty::Termios,
    libc::termios,
    c_iflag,
    c_oflag,
    c_cflag,
    c_lflag,
    c_cc
);
constants!(
    tty, NCCS, TCSANOW, CLOCAL, CREAD, CSIZE, CS8, CSTOPB, PARENB, B115200
);
constants!(unix, ESRCH);
const _: unsafe extern "C" fn(libc::pid_t, i32) -> i32 = unix::kill;
const _: unsafe extern "C" fn(i32) -> ! = unix::_exit;
const _: unsafe extern "C" fn(*mut tty::Termios, libc::speed_t) -> i32 = tty::cfsetispeed;
const _: unsafe extern "C" fn(*mut tty::Termios, libc::speed_t) -> i32 = tty::cfsetospeed;
#[cfg(not(target_env = "musl"))]
const _: () = {
    let speeds = offset_of!(tty::Termios, speeds);
    assert!(speeds == offset_of!(libc::termios, c_ispeed));
    assert!(speeds + size_of::<tty::Word>() == offset_of!(libc::termios, c_ospeed));
};

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod input {
    use super::*;
    use crate::sys;
    const _: () = assert!(crate::host_time::CLOCK_ID == libc::CLOCK_MONOTONIC);
    const _: () = assert!(sys::EAGAIN == libc::EWOULDBLOCK);
    const _: unsafe extern "C" fn(i32, sys::Request, ...) -> i32 = libc::ioctl;
    constants!(sys, EAGAIN);
    #[cfg(target_os = "linux")]
    constants!(
        sys,
        IN_ATTRIB,
        IN_CREATE,
        IN_DELETE,
        IN_MOVED_TO,
        IN_MOVED_FROM,
        IN_NONBLOCK,
        IN_CLOEXEC
    );
    #[cfg(target_os = "linux")]
    const _: () = assert!(offset_of!(tty::Termios, c_line) == offset_of!(libc::termios, c_line));
    #[cfg(target_os = "freebsd")]
    constants!(
        sys,
        EPERM,
        EACCES,
        AF_UNIX,
        SOCK_SEQPACKET,
        O_NONBLOCK,
        F_GETFL,
        F_SETFL,
        F_SETFD,
        FD_CLOEXEC
    );
    #[cfg(target_os = "freebsd")]
    layout!(
        sys::SockaddrUn,
        libc::sockaddr_un,
        sun_len,
        sun_family,
        sun_path
    );
    #[cfg(target_os = "freebsd")]
    const _: unsafe extern "C" fn(i32, *const sys::SockaddrUn, libc::socklen_t) -> i32 =
        sys::connect;
}
