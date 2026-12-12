use std::ffi::{c_int, c_ulong};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(not(target_os = "linux"))]
mod bsd;
#[cfg(not(target_os = "linux"))]
use bsd as system;
use system::Termios;
pub use system::available_ports;

#[repr(C)]
struct PollFd {
    fd: RawFd,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn ioctl(fd: RawFd, request: c_ulong, ...) -> c_int;
    fn flock(fd: RawFd, operation: c_int) -> c_int;
    fn fcntl(fd: RawFd, command: c_int, ...) -> c_int;
    fn tcgetattr(fd: RawFd, state: *mut Termios) -> c_int;
    fn tcsetattr(fd: RawFd, action: c_int, state: *const Termios) -> c_int;
    fn cfmakeraw(state: *mut Termios);
    fn tcflush(fd: RawFd, queue: c_int) -> c_int;
    fn tcdrain(fd: RawFd) -> c_int;
}

fn check(result: c_int) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn settings(fd: RawFd) -> io::Result<Termios> {
    let mut t = Termios::default();
    // SAFETY: the target's termios layout is used for libc, including c_cc.
    check(unsafe { tcgetattr(fd, &mut t) })?;
    Ok(t)
}

pub struct Port {
    file: File,
    timeout_ms: u32,
}

impl Port {
    /// Exclusive 115200 baud 8N1 with no flow control. DTR is best effort.
    pub fn open_115200(path: &str, timeout_ms: u32) -> io::Result<Self> {
        Self::open(path, timeout_ms).map_err(crate::diagnostic)
    }

    fn open(path: &str, timeout_ms: u32) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(system::OPEN_FLAGS)
            .open(path)?;
        let fd = file.as_raw_fd();
        // SAFETY: fd is owned by file. TIOCEXCL takes no data. Construct Port
        // immediately so failures during setup release exclusivity as well.
        check(unsafe { ioctl(fd, system::TIOCEXCL, 0) })?;
        let port = Self { file, timeout_ms };
        const LOCK_EX_NB: c_int = 2 | 4;
        if let Err(e) = check(unsafe { flock(fd, LOCK_EX_NB) }) {
            if e.kind() == io::ErrorKind::WouldBlock {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "Unable to acquire exclusive lock on serial port",
                ));
            }
            return Err(e);
        }
        let mut raw = settings(fd)?;
        raw.control |= system::CREAD | system::CLOCAL;
        // SAFETY: both calls take the same initialized termios record.
        unsafe {
            cfmakeraw(&mut raw);
            check(tcsetattr(fd, 0, &raw))?;
        }
        let actual = settings(fd)?;
        if (actual.input, actual.output, actual.control, actual.local)
            != (raw.input, raw.output, raw.control, raw.local)
        {
            return Err(io::Error::other("Settings did not apply correctly"));
        }
        #[cfg(target_os = "macos")]
        check(unsafe { tcflush(fd, 3) })?; // TCIOFLUSH before changing speed
        const F_SETFL: c_int = 4;
        check(unsafe { fcntl(fd, F_SETFL, 0) })?;
        system::configure(fd)?;
        // Some USB CDC devices need DTR, pseudo-terminals may reject it.
        let dtr: c_int = 2;
        unsafe {
            ioctl(fd, system::TIOCMBIS, &raw const dtr);
        }
        Ok(port)
    }

    pub fn clear_input(&self) -> io::Result<()> {
        check(unsafe { tcflush(self.file.as_raw_fd(), system::TCIFLUSH) })
    }

    #[inline]
    pub fn bytes_to_read(&self) -> io::Result<u32> {
        let mut count: c_int = 0;
        // SAFETY: FIONREAD returns one int without consuming input.
        check(unsafe { ioctl(self.file.as_raw_fd(), system::FIONREAD, &raw mut count) })?;
        Ok(count as u32)
    }

    #[inline]
    fn wait(&self, events: i16) -> io::Result<()> {
        let mut p = PollFd {
            fd: self.file.as_raw_fd(),
            events,
            revents: 0,
        };
        match system::wait(&mut p, self.timeout_ms) {
            -1 => Err(io::Error::last_os_error()),
            0 => Err(crate::timeout()),
            _ if p.revents == events => Ok(()),
            // POLLHUP or POLLNVAL takes precedence over queued data.
            _ if p.revents & (0x10 | 0x20) != 0 => {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "Broken pipe"))
            }
            _ => Err(io::Error::other("I/O error")),
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        // Release TIOCEXCL before File closes and releases the flock.
        unsafe {
            ioctl(self.file.as_raw_fd(), system::TIOCNXCL, 0);
        }
    }
}

impl Read for Port {
    #[inline]
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.wait(1)?; // POLLIN
        self.file.read(data).map_err(crate::diagnostic)
    }
}

impl Write for Port {
    #[inline]
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.wait(4)?; // POLLOUT
        self.file.write(data).map_err(crate::diagnostic)
    }

    fn flush(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms.into());
        loop {
            let result = check(unsafe { tcdrain(self.file.as_raw_fd()) });
            if !matches!(&result, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
                return result.map_err(|_| io::Error::other("flush failed"));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timeout for retrying flush reached",
                ));
            }
        }
    }
}
