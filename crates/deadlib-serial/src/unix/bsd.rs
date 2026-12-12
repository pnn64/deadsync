use super::{PollFd, check, settings, tcsetattr};
use std::ffi::{c_int, c_ulong};
use std::io;
use std::os::fd::RawFd;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::available_ports;

#[cfg(target_os = "macos")]
type Flag = c_ulong;
#[cfg(target_os = "freebsd")]
type Flag = u32;

#[repr(C)]
#[derive(Default)]
pub(super) struct Termios {
    pub(super) input: Flag,
    pub(super) output: Flag,
    pub(super) control: Flag,
    pub(super) local: Flag,
    cc: [u8; 20],
    ispeed: Flag,
    ospeed: Flag,
}

#[cfg(target_os = "macos")]
pub(super) const OPEN_FLAGS: c_int = 0x20000 | 4;
#[cfg(target_os = "freebsd")]
pub(super) const OPEN_FLAGS: c_int = 0x8000 | 4;
pub(super) const TCIFLUSH: c_int = 1;
pub(super) const TIOCEXCL: c_ulong = 0x2000740d;
pub(super) const TIOCNXCL: c_ulong = 0x2000740e;
pub(super) const TIOCMBIS: c_ulong = 0x8004746c;
pub(super) const FIONREAD: c_ulong = 0x4004667f;
pub(super) const CREAD: Flag = 0x800;
pub(super) const CLOCAL: Flag = 0x8000;

unsafe extern "C" {
    fn poll(fds: *mut PollFd, count: u32, timeout_ms: c_int) -> c_int;
    #[cfg(target_os = "freebsd")]
    fn cfsetspeed(t: *mut Termios, speed: Flag) -> c_int;
}

#[inline]
pub(super) fn wait(p: &mut PollFd, ms: u32) -> c_int {
    unsafe { poll(p, 1, ms.min(i32::MAX as u32) as i32) }
}

pub(super) fn configure(fd: RawFd) -> io::Result<()> {
    const IGNPAR: Flag = 4;
    const INPCK: Flag = 16;
    const IXON: Flag = 0x200;
    const IXOFF: Flag = 0x400;
    const CS8: Flag = 0x300;
    const CSTOPB: Flag = 0x400;
    const PARENB: Flag = 0x1000;
    const PARODD: Flag = 0x2000;
    const CRTSCTS: Flag = 0x30000;
    let mut t = settings(fd)?;
    t.input = (t.input & !(INPCK | IXON | IXOFF)) | IGNPAR;
    t.control = (t.control & !(CSTOPB | PARENB | PARODD | CRTSCTS)) | CS8;
    #[cfg(target_os = "macos")]
    {
        // macOS uses a conventional termios speed before IOSSIOSPEED.
        t.ispeed = 9600;
        t.ospeed = 9600;
    }
    #[cfg(target_os = "freebsd")]
    check(unsafe { cfsetspeed(&mut t, 115_200) })?;
    check(unsafe { tcsetattr(fd, 0, &t) })?;
    #[cfg(target_os = "macos")]
    {
        const IOSSIOSPEED: c_ulong = 0x80045402;
        let speed: Flag = 115_200;
        check(unsafe { super::ioctl(fd, IOSSIOSPEED, &raw const speed) })?;
    }
    Ok(())
}

#[cfg(target_os = "freebsd")]
pub fn available_ports() -> io::Result<Vec<crate::SerialPortInfo>> {
    let mut ports = Vec::new();
    for entry in std::fs::read_dir("/dev")? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if ["cuaU", "cuau", "cuad"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            && !name.ends_with(".init")
            && !name.ends_with(".lock")
        {
            ports.push(crate::SerialPortInfo {
                port_name: entry.path().to_string_lossy().into_owned(),
                port_type: crate::SerialPortType::Unknown,
            });
        }
    }
    Ok(ports)
}
