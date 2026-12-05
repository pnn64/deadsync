//! Windows error codes and thread scheduling.

pub mod shell_path;

use std::ffi::c_void;
use std::fmt;
use std::ptr::NonNull;

#[cfg_attr(
    target_arch = "x86",
    link(
        name = "kernel32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn GetLastError() -> u32;
    fn FormatMessageW(
        flags: u32,
        source: *const c_void,
        message_id: u32,
        language_id: u32,
        buffer: *mut u16,
        size: u32,
        arguments: *const c_void,
    ) -> u32;
    fn GetCurrentThread() -> *mut c_void;
    fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
}

#[cfg_attr(
    target_arch = "x86",
    link(
        name = "avrt.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "avrt.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut c_void;
    fn AvSetMmThreadPriority(task: *mut c_void, priority: i32) -> i32;
    fn AvRevertMmThreadCharacteristics(task: *mut c_void) -> i32;
}

const FORMAT_MESSAGE_IGNORE_INSERTS: u32 = 0x200;
const FORMAT_MESSAGE_FROM_SYSTEM: u32 = 0x1000;

/// A Windows `HRESULT`. Win32 error codes travel as `HRESULT_FROM_WIN32`.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HResult(pub i32);

impl HResult {
    pub const S_OK: Self = Self(0);
    pub const S_FALSE: Self = Self(1);
    pub const E_NOTIMPL: Self = Self(0x8000_4001_u32 as i32);
    pub const E_NOINTERFACE: Self = Self(0x8000_4002_u32 as i32);
    pub const E_POINTER: Self = Self(0x8000_4003_u32 as i32);
    pub const E_FAIL: Self = Self(0x8000_4005_u32 as i32);
    pub const E_ACCESSDENIED: Self = Self(0x8007_0005_u32 as i32);
    pub const E_OUTOFMEMORY: Self = Self(0x8007_000E_u32 as i32);
    pub const E_INVALIDARG: Self = Self(0x8007_0057_u32 as i32);

    /// `HRESULT_FROM_WIN32`.
    #[must_use]
    pub const fn from_win32(code: u32) -> Self {
        if code as i32 <= 0 {
            Self(code as i32)
        } else {
            Self(((code & 0xffff) | 0x8007_0000) as i32)
        }
    }

    /// This thread's last Win32 error.
    #[must_use]
    pub fn last_error() -> Self {
        // SAFETY: reads this thread's error state.
        Self::from_win32(unsafe { GetLastError() })
    }

    #[must_use]
    pub const fn is_ok(self) -> bool {
        self.0 >= 0
    }

    /// `Ok` for success codes, including `S_FALSE`.
    ///
    /// # Errors
    ///
    /// Returns `self` for failure codes.
    pub const fn ok(self) -> Result<(), Self> {
        if self.is_ok() { Ok(()) } else { Err(self) }
    }

    /// The system's description of this code, or an empty string.
    #[must_use]
    pub fn message(self) -> String {
        let mut buffer = [0u16; 512];
        // SAFETY: the buffer holds `buffer.len()` UTF-16 units, and no
        // insert arguments are read.
        let len = unsafe {
            FormatMessageW(
                FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                std::ptr::null(),
                self.0 as u32,
                0,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                std::ptr::null(),
            )
        };
        let mut text = &buffer[..(len as usize).min(buffer.len())];
        while let Some((&last, rest)) = text.split_last() {
            if !matches!(last, 32 | 9..=13) {
                break;
            }
            text = rest;
        }
        String::from_utf16_lossy(text)
    }
}

impl fmt::Display for HResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.message();
        if message.is_empty() {
            write!(f, "{:#010X}", self.0)
        } else {
            write!(f, "{message} ({:#010X})", self.0)
        }
    }
}

impl fmt::Debug for HResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HRESULT({:#010X})", self.0)
    }
}

impl std::error::Error for HResult {}

/// `THREAD_PRIORITY_HIGHEST`.
pub const THREAD_PRIORITY_HIGHEST: i32 = 2;

/// Sets the current thread's priority within its process priority class.
///
/// # Errors
///
/// Returns the Win32 error when Windows rejects the priority.
pub fn set_current_thread_priority(priority: i32) -> Result<(), HResult> {
    // SAFETY: the pseudo-handle names the calling thread.
    if unsafe { SetThreadPriority(GetCurrentThread(), priority) } != 0 {
        Ok(())
    } else {
        Err(HResult::last_error())
    }
}

/// A priority within an MMCSS task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmcssPriority {
    Low = -1,
    Normal = 0,
    High = 1,
    Critical = 2,
}

/// The current thread's membership in a multimedia class scheduler (MMCSS)
/// task, left when dropped. It belongs to the thread that joined.
pub struct MmcssTask {
    handle: NonNull<c_void>,
    index: u32,
}

impl MmcssTask {
    /// Joins the current thread to `task`, such as `"Pro Audio"` or `"Games"`.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error when the task is unknown or MMCSS is off.
    pub fn join(task: &str) -> Result<Self, HResult> {
        let name: Vec<u16> = task.encode_utf16().chain([0]).collect();
        let mut index = 0;
        // SAFETY: `name` is NUL-terminated and `index` is writable.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
        NonNull::new(handle)
            .map(|handle| Self { handle, index })
            .ok_or_else(HResult::last_error)
    }

    /// The task index Windows assigned.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Sets this thread's priority within the task.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error when Windows rejects the priority.
    pub fn set_priority(&self, priority: MmcssPriority) -> Result<(), HResult> {
        // SAFETY: the handle is live until `drop`.
        if unsafe { AvSetMmThreadPriority(self.handle.as_ptr(), priority as i32) } != 0 {
            Ok(())
        } else {
            Err(HResult::last_error())
        }
    }
}

impl Drop for MmcssTask {
    fn drop(&mut self) {
        // SAFETY: the handle came from `join` on this thread and is reverted
        // once. A failure leaves nothing to clean up.
        unsafe { AvRevertMmThreadCharacteristics(self.handle.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_format_like_the_windows_crate() {
        // The text follows the Windows display language.
        let message = HResult::E_ACCESSDENIED.message();
        assert!(!message.is_empty() && !message.ends_with(['\r', '\n', ' ']));
        assert_eq!(
            HResult::E_ACCESSDENIED.to_string(),
            format!("{message} (0x80070005)")
        );
        assert_eq!(HResult::from_win32(5), HResult::E_ACCESSDENIED);
        assert_eq!(HResult::from_win32(0), HResult::S_OK);
        assert_eq!(format!("{:?}", HResult::S_FALSE), "HRESULT(0x00000001)");
        // AUDCLNT codes have no system message.
        assert_eq!(HResult(0x8889_0008_u32 as i32).to_string(), "0x88890008");
        assert!(HResult::S_FALSE.ok().is_ok());
        assert!(HResult::E_NOTIMPL.ok().is_err());
    }

    #[test]
    fn mmcss_joins_and_leaves_a_task() {
        let task = MmcssTask::join("Pro Audio").expect("MMCSS is running");
        task.set_priority(MmcssPriority::Critical)
            .expect("critical priority is accepted");
        drop(task);
        assert!(MmcssTask::join("deadlib-os-missing-task").is_err());
        set_current_thread_priority(0).expect("normal priority is accepted");
    }
}
