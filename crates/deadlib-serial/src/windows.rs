use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};

mod discovery;
pub use discovery::available_ports;

// Win32 DCB. The bit fields between BaudRate and wReserved occupy one DWORD.
#[derive(Default)]
#[repr(C)]
struct Dcb {
    length: u32,
    baud: u32,
    flags: u32,
    reserved: u16,
    xon_limit: u16,
    xoff_limit: u16,
    bits: u8,
    parity: u8,
    stops: u8,
    xon: u8,
    xoff: u8,
    error: u8,
    eof: u8,
    event: u8,
    reserved1: u16,
}
const _: () = assert!(size_of::<Dcb>() == 28);

impl Dcb {
    fn configure_115200(&mut self) {
        self.baud = 115_200;
        // Keep reserved bits and fTXContinueOnXoff. Enable fBinary only.
        self.flags = (self.flags & !0x7f7f) | 1;
        self.bits = 8;
        self.parity = 0;
        self.stops = 0;
        self.xon = 17;
        self.xoff = 19;
        self.error = 0;
        self.eof = 26;
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const (),
        disposition: u32,
        flags: u32,
        template: RawHandle,
    ) -> RawHandle;
    fn GetCommState(handle: RawHandle, state: *mut Dcb) -> i32;
    fn SetCommState(handle: RawHandle, state: *const Dcb) -> i32;
    fn EscapeCommFunction(handle: RawHandle, function: u32) -> i32;
    fn SetCommTimeouts(handle: RawHandle, timeouts: *const [u32; 5]) -> i32;
    fn ClearCommError(handle: RawHandle, errors: *mut u32, status: *mut [u32; 3]) -> i32;
    fn PurgeComm(handle: RawHandle, flags: u32) -> i32;
    fn ReadFile(
        handle: RawHandle,
        buffer: *mut u8,
        size: u32,
        count: *mut u32,
        overlapped: *mut (),
    ) -> i32;
    fn WriteFile(
        handle: RawHandle,
        buffer: *const u8,
        size: u32,
        count: *mut u32,
        overlapped: *mut (),
    ) -> i32;
    fn FlushFileBuffers(handle: RawHandle) -> i32;
}

pub struct Port(OwnedHandle);

fn setup_error() -> io::Error {
    crate::diagnostic(io::Error::last_os_error())
}

impl Port {
    /// Open an exclusive 115200 baud 8N1 port, without flow control. Request
    /// DTR for USB CDC boards. A driver may ignore the DTR request.
    pub fn open_115200(path: &str, timeout_ms: u32) -> io::Result<Self> {
        let mut name = Vec::with_capacity(path.len() + 5);
        if !path.starts_with('\\') {
            name.extend(r"\\.\".encode_utf16());
        }
        name.extend(path.encode_utf16());
        name.push(0);
        // SAFETY: name is terminated. OPEN_EXISTING, no sharing, synchronous
        // access. The newly created handle is owned until Port drops.
        let raw =
            unsafe { CreateFileW(name.as_ptr(), 0xc000_0000, 0, null(), 3, 0x80, null_mut()) };
        if raw as isize == -1 {
            return Err(setup_error());
        }
        let port = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut state = Dcb {
            length: size_of::<Dcb>() as u32,
            ..Default::default()
        };
        // SAFETY: the live handle and fixed-size DCB and COMMTIMEOUTS records
        // remain valid throughout each synchronous call.
        unsafe {
            if GetCommState(raw, &mut state) == 0 {
                return Err(setup_error());
            }
            state.configure_115200();
            if SetCommState(raw, &state) == 0 {
                return Err(setup_error());
            }
            const SETDTR: u32 = 5;
            EscapeCommFunction(raw, SETDTR);
            // Return data already buffered or wait for the first byte.
            let ms = timeout_ms.min(u32::MAX - 1);
            let timeouts = [u32::MAX, u32::MAX, ms, 0, ms];
            if SetCommTimeouts(raw, &timeouts) == 0 {
                return Err(setup_error());
            }
        }
        Ok(port)
    }

    /// Non-consuming heartbeat, including driver disconnect errors.
    #[inline]
    pub fn bytes_to_read(&self) -> io::Result<u32> {
        let mut status = [0; 3];
        let mut errors = 0;
        // COMSTAT contains flags, cbInQue, cbOutQue, each one DWORD.
        if unsafe { ClearCommError(self.0.as_raw_handle(), &mut errors, &mut status) } == 0 {
            return Err(setup_error());
        }
        Ok(status[1])
    }

    pub fn clear_input(&self) -> io::Result<()> {
        // PURGE_RXABORT | PURGE_RXCLEAR, leave pending output alone.
        if unsafe { PurgeComm(self.0.as_raw_handle(), 2 | 8) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Read for Port {
    #[inline]
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let mut count = 0;
        // SAFETY: non-overlapped I/O cannot outlive the borrowed slice.
        if unsafe {
            ReadFile(
                self.0.as_raw_handle(),
                data.as_mut_ptr(),
                data.len() as u32,
                &mut count,
                null_mut(),
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else if count == 0 {
            Err(crate::timeout())
        } else {
            Ok(count as usize)
        }
    }
}

impl Write for Port {
    #[inline]
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut count = 0;
        // SAFETY: the handle and both buffers stay live until WriteFile returns.
        if unsafe {
            WriteFile(
                self.0.as_raw_handle(),
                data.as_ptr(),
                data.len() as u32,
                &mut count,
                null_mut(),
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(count as usize)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if unsafe { FlushFileBuffers(self.0.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dcb_preserves_driver_limits_and_disables_flow_control() {
        let mut dcb = Dcb {
            flags: u32::MAX,
            xon_limit: 12,
            xoff_limit: 19,
            event: 8,
            parity: 1,
            stops: 2,
            ..Default::default()
        };
        dcb.configure_115200();
        assert_eq!(
            (dcb.baud, dcb.bits, dcb.parity, dcb.stops),
            (115_200, 8, 0, 0)
        );
        assert_eq!(dcb.flags, 0xffff_8081);
        assert_eq!((dcb.xon_limit, dcb.xoff_limit, dcb.event), (12, 19, 8));
        assert_eq!((dcb.xon, dcb.xoff, dcb.error, dcb.eof), (17, 19, 0, 26));
    }
}
