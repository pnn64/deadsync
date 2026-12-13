//! Preserve WGI registration diagnostics, including COM's thread error.
use super::com::{Com, Guid, Raw, Unknown};
use std::{fmt, ptr::null_mut, slice};

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn GetErrorInfo(reserved: u32, out: *mut Raw) -> i32;
    fn SysStringLen(s: *const u16) -> u32;
    fn SysFreeString(s: *mut u16);
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FormatMessageW(
        flags: u32,
        source: Raw,
        code: u32,
        lang: u32,
        buf: *mut *mut u16,
        size: u32,
        args: Raw,
    ) -> u32;
    fn GetModuleHandleA(name: *const std::ffi::c_char) -> Raw;
    fn LocalFree(p: Raw) -> Raw;
}

#[repr(C)]
struct ErrorInfo {
    base: Unknown,
    guid: usize,
    source: usize,
    description: unsafe extern "system" fn(Raw, *mut *mut u16) -> i32,
}

#[repr(C)]
struct Restricted {
    base: Unknown,
    details: unsafe extern "system" fn(
        Raw,
        *mut *mut u16,
        *mut i32,
        *mut *mut u16,
        *mut *mut u16,
    ) -> i32,
}

#[derive(Default)]
struct BStr(*mut u16);
impl Drop for BStr {
    fn drop(&mut self) {
        // SAFETY: null or a BSTR transferred by an error-info getter.
        unsafe { SysFreeString(self.0) }
    }
}

pub(crate) struct Error(i32, Option<Com<ErrorInfo>>);

impl Error {
    pub(super) fn code(hr: i32) -> Self {
        Self(hr, None)
    }

    #[inline(always)]
    fn current() -> Option<Com<ErrorInfo>> {
        let mut p = null_mut();
        // SAFETY: GetErrorInfo consumes the calling thread's error reference.
        unsafe {
            GetErrorInfo(0, &mut p);
            (!p.is_null()).then(|| Com::from_raw(p))
        }
    }

    #[inline(always)]
    pub(super) fn discard() {
        drop(Self::current())
    }

    pub(super) fn check(hr: i32) -> Result<(), Self> {
        if hr < 0 {
            Err(Self(hr, Self::current()))
        } else {
            Ok(())
        }
    }

    fn message(&self) -> String {
        const RESTRICTED: Guid = Guid::new(0x82ba7092_4c88_427d_a7bc_16dd93feb67e);
        let text = |mut w: &[u16]| {
            while matches!(w.last(), Some(9..=13 | 32)) {
                w = &w[..w.len() - 1];
            }
            String::from_utf16_lossy(w)
        };
        if let Some(info) = &self.1 {
            let mut msg = BStr::default();
            // SAFETY: IRestrictedErrorInfo returns three owned BSTRs. Prefer
            // the restricted description, then the regular description.
            unsafe {
                if let Some(r) = info.query::<Restricted>(&RESTRICTED) {
                    let mut fallback = BStr::default();
                    let mut sid = BStr::default();
                    let mut code = 0;
                    (r.table().details)(
                        r.as_raw(),
                        &mut fallback.0,
                        &mut code,
                        &mut msg.0,
                        &mut sid.0,
                    );
                    if SysStringLen(msg.0) == 0 {
                        msg = fallback;
                    }
                }
                if SysStringLen(msg.0) == 0 {
                    msg = BStr::default();
                    (info.table().description)(info.as_raw(), &mut msg.0);
                }
                if !msg.0.is_null() {
                    return text(slice::from_raw_parts(msg.0, SysStringLen(msg.0) as usize));
                }
                return String::new();
            }
        }
        let mut p = null_mut();
        let mut code = self.0 as u32;
        // SAFETY: allocate the localized message with FormatMessageW and
        // release its exact buffer with LocalFree. NT errors use ntdll.
        unsafe {
            let mut flags = 0x100 | 0x200 | 0x1000;
            let source = if code & 0x10000000 != 0 {
                flags |= 0x800;
                code ^= 0x10000000;
                GetModuleHandleA(c"ntdll.dll".as_ptr())
            } else {
                null_mut()
            };
            let n = FormatMessageW(flags, source, code, 0, &mut p, 0, null_mut());
            if p.is_null() {
                return String::new();
            }
            let message = text(slice::from_raw_parts(p, n as usize));
            LocalFree(p.cast());
            message
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.message();
        if message.is_empty() {
            write!(f, "{:#010X}", self.0)
        } else {
            write!(f, "{} ({:#010X})", message, self.0)
        }
    }
}
