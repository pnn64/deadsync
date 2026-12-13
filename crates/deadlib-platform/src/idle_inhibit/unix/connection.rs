//! Core libxcb suffices for the four fixed-size extension requests we use.
//! Query both opcodes together and keep them local to this connection.
use std::{
    ffi::{c_char, c_int, c_void},
    fmt,
    ptr::{self, NonNull},
};

#[repr(C)]
struct Cookie {
    sequence: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IoVec {
    base: *mut c_void,
    len: usize,
}

#[repr(C)]
struct ProtocolRequest {
    count: usize,
    extension: *mut c_void,
    major: u8,
    is_void: u8,
}

// Prefix of xcb_generic_error_t, copied before freeing the library's record.
#[repr(C)]
#[derive(Clone, Copy)]
struct ErrorFields {
    response: u8,
    code: u8,
    sequence: u16,
    value: u32,
    minor: u16,
    major: u8,
}

type Handle = *mut c_void;

#[link(name = "xcb")]
unsafe extern "C" {
    fn xcb_connect(display: *const c_char, screen: *mut c_int) -> Handle;
    fn xcb_connection_has_error(conn: Handle) -> c_int;
    fn xcb_disconnect(conn: Handle);
    fn xcb_query_extension(conn: Handle, len: u16, name: *const c_char) -> Cookie;
    fn xcb_send_request(
        conn: Handle,
        flags: c_int,
        parts: *mut IoVec,
        request: *const ProtocolRequest,
    ) -> u32;
    fn xcb_wait_for_reply(conn: Handle, sequence: u32, error: *mut Handle) -> *mut u8;
    fn xcb_request_check(conn: Handle, cookie: Cookie) -> *mut ErrorFields;
}

unsafe extern "C" {
    fn free(ptr: Handle);
    fn getenv(name: *const c_char) -> *const c_char;
}

pub(super) fn display_set() -> bool {
    // SAFETY: only test presence. Do not retain or dereference the environment
    // pointer. An empty value still goes to xcb_connect for its diagnostic.
    !unsafe { getenv(c"DISPLAY".as_ptr()) }.is_null()
}

pub(super) struct Connection(NonNull<c_void>);

// SAFETY: libxcb is thread-safe. This private connection has one owner,
// with no callbacks or borrowed data surviving a call.
unsafe impl Send for Connection {}
unsafe impl Sync for Connection {}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: even failed connections are owned by the caller.
        unsafe { xcb_disconnect(self.0.as_ptr()) }
    }
}

impl Connection {
    pub(super) fn open() -> Result<(Self, Option<u8>, Option<u8>), &'static str> {
        // SAFETY: null selects DISPLAY and discards the screen number.
        let raw = unsafe { xcb_connect(ptr::null(), ptr::null_mut()) };
        let conn = Self(NonNull::new(raw).ok_or_else(|| connection_error(1))?);
        conn.check()?;
        // Prefetch both names before blocking, as the previous client did.
        let dpms = conn.query(b"DPMS");
        let saver = conn.query(b"MIT-SCREEN-SAVER");
        let dpms = conn.extension(dpms);
        let saver = conn.extension(saver);
        conn.check()?;
        Ok((conn, dpms, saver))
    }

    fn check(&self) -> Result<(), &'static str> {
        // SAFETY: self owns the live connection.
        match unsafe { xcb_connection_has_error(self.0.as_ptr()) } {
            0 => Ok(()),
            code => Err(connection_error(code)),
        }
    }

    fn query(&self, name: &[u8]) -> Cookie {
        // SAFETY: QueryExtension takes a counted name, copied during the call.
        unsafe { xcb_query_extension(self.0.as_ptr(), name.len() as u16, name.as_ptr().cast()) }
    }

    fn extension(&self, cookie: Cookie) -> Option<u8> {
        let reply = self.reply(cookie).ok()?;
        // QueryExtension: present, major opcode, first event, first error.
        (reply[0] != 0).then_some(reply[1])
    }

    pub(super) fn dpms_enabled(&self, major: u8) -> Result<bool, &'static str> {
        // DPMSInfo (7) returns a CARD16 power level followed by BOOL state.
        let reply = self.reply(self.send(major, 7, None, false))?;
        Ok(reply[2] != 0)
    }

    // Both QueryExtension and DPMSInfo place their data after the 8-byte header.
    fn reply(&self, cookie: Cookie) -> Result<[u8; 4], &'static str> {
        let mut error = ptr::null_mut();
        // SAFETY: these checked requests have 32-byte replies. libxcb returns
        // either an owned reply, an owned error, or neither on disconnect.
        unsafe {
            let ptr = xcb_wait_for_reply(self.0.as_ptr(), cookie.sequence, &mut error);
            if ptr.is_null() {
                if error.is_null() {
                    return Err("xcb connection error");
                }
                free(error);
                return Err("xcb protocol error");
            }
            let data = ptr.add(8).cast::<[u8; 4]>().read();
            free(ptr.cast());
            Ok(data)
        }
    }

    pub(super) fn set_dpms(&self, major: u8, enabled: bool) -> Result<(), ProtocolError> {
        let (minor, name) = if enabled {
            (4, "dpms::Enable")
        } else {
            (5, "dpms::Disable")
        };
        self.checked(self.send(major, minor, None, true), name)
    }

    pub(super) fn suspend(&self, major: u8, suspend: bool) -> Result<(), ProtocolError> {
        // ScreenSaverSuspend (5) uses a native-order CARD32, not a byte.
        self.checked(
            self.send(major, 5, Some(u32::from(suspend)), true),
            "screensaver::Suspend",
        )
    }

    fn send(&self, major: u8, minor: u8, value: Option<u32>, is_void: bool) -> Cookie {
        const XCB_REQUEST_CHECKED: c_int = 1;
        // The major opcode is already resolved. XCB fills byte 0 and the
        // word count, leaving byte 1 (the extension minor opcode) intact.
        let request = ProtocolRequest {
            count: 1,
            extension: ptr::null_mut(),
            major,
            is_void: u8::from(is_void),
        };
        let mut words = [
            u32::from_ne_bytes([0, minor, 0, 0]),
            value.unwrap_or_default(),
        ];
        let mut parts = [IoVec {
            base: ptr::null_mut(),
            len: 0,
        }; 3];
        parts[2] = IoVec {
            base: words.as_mut_ptr().cast(),
            len: if value.is_some() { 8 } else { 4 },
        };
        // SAFETY: libxcb reserves the preceding two iovecs. The one payload
        // is word-aligned, fully initialized and copied before return.
        let sequence = unsafe {
            xcb_send_request(
                self.0.as_ptr(),
                XCB_REQUEST_CHECKED,
                parts.as_mut_ptr().add(2),
                &request,
            )
        };
        Cookie { sequence }
    }

    fn checked(&self, cookie: Cookie, name: &'static str) -> Result<(), ProtocolError> {
        // SAFETY: cookie belongs to a checked void request on this connection.
        unsafe {
            let error = xcb_request_check(self.0.as_ptr(), cookie);
            if error.is_null() {
                return Ok(());
            }
            let fields = error.read();
            free(error.cast());
            Err(ProtocolError(fields, name))
        }
    }
}

fn connection_error(code: c_int) -> &'static str {
    match code {
        2 => "Connection closed, X extension not supported",
        3 => "Connection closed, insufficient memory",
        4 => "Connection closed, exceeded request length that server accepts.",
        5 => "Connection closed, error during parsing display string",
        6 => "Connection closed, the server does not have a screen matching the display",
        7 => "Connection closed, some file descriptor passing operation failed",
        _ => "Connection error, possible I/O error",
    }
}

// Preserve the previous XCB warning text without allocating a message.
pub(super) struct ProtocolError(ErrorFields, &'static str);

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(e, request) = self;
        let names = [
            "",
            "Request",
            "Value",
            "Window",
            "Pixmap",
            "Atom",
            "Cursor",
            "Font",
            "Match",
            "Drawable",
            "Access",
            "Alloc",
            "Colormap",
            "GContext",
            "IdChoice",
            "Name",
            "Length",
            "Implementation",
        ];
        let Some(kind) = names.get(e.code as usize).filter(|_| e.code != 0) else {
            return write!(f, "Unknown(UnknownError, Some({request:?}))");
        };
        let ty = match e.code {
            2..=7 | 9 | 12..=14 => "ValueError",
            _ => "RequestError",
        };
        write!(
            f,
            "X({kind}({ty} {{ response_type: {}, error_code: {}, sequence: {}, bad_value: {}, minor_opcode: {}, major_opcode: {}, pad: 1 }}), Some({request:?}))",
            e.response, e.code, e.sequence, e.value, e.minor, e.major
        )
    }
}
