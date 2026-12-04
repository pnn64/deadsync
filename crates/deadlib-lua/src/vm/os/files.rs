//! File operations on Lua's interned path strings.
use crate::{Error, vm::ByteString};

#[cfg(unix)]
mod platform {
    use super::*;
    use std::ffi::c_char;
    unsafe extern "C" {
        #[link_name = "remove"]
        fn remove_path(path: *const c_char) -> i32;
        #[link_name = "rename"]
        fn rename_path(from: *const c_char, to: *const c_char) -> i32;
    }
    fn status(result: i32) -> Result<(), i32> {
        if result == 0 {
            Ok(())
        } else {
            Err(super::super::super::io::errno(
                std::io::Error::last_os_error(),
            ))
        }
    }
    pub(in crate::vm::os) fn remove(path: &ByteString) -> Result<Result<(), i32>, Error> {
        // SAFETY: interned storage includes a trailing NUL and stays live
        // through the synchronous call. Interior NULs delimit paths in C.
        Ok(status(unsafe {
            remove_path(path.c_bytes().as_ptr().cast())
        }))
    }
    pub(in crate::vm::os) fn rename(
        from: &ByteString,
        to: &ByteString,
    ) -> Result<Result<(), i32>, Error> {
        // SAFETY: both terminated paths live through the atomic native rename.
        Ok(status(unsafe {
            rename_path(from.c_bytes().as_ptr().cast(), to.c_bytes().as_ptr().cast())
        }))
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::vm::io;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeleteFileW(path: *const u16) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    fn status(result: i32) -> Result<(), i32> {
        if result != 0 {
            Ok(())
        } else {
            Err(io::errno(std::io::Error::last_os_error()))
        }
    }
    pub(in crate::vm::os) fn remove(path: &ByteString) -> Result<Result<(), i32>, Error> {
        let path = io::c_bytes(path);
        if path.is_empty() {
            // Preserve the native empty-name error rather than normalizing it
            // into an absolute path or treating it as the current directory.
            return Ok(status(unsafe { DeleteFileW([0u16].as_ptr()) }));
        }
        let path = match io::input::windows_path(path)? {
            Ok(path) => path,
            Err(code) => return Ok(Err(code)),
        };
        // SAFETY: the shared path converter returns terminated UTF-16 storage.
        // DeleteFileW retains the Windows reference's rejection of directories.
        Ok(status(unsafe { DeleteFileW(path.as_ptr()) }))
    }
    pub(in crate::vm::os) fn rename(
        from: &ByteString,
        to: &ByteString,
    ) -> Result<Result<(), i32>, Error> {
        // Preserve the existing CRT rename's path/error behavior, including
        // empty and overlong names. It does not add a verbatim-path prefix.
        let from = io::input::windows_wide(io::c_bytes(from))?;
        let to = io::input::windows_wide(io::c_bytes(to))?;
        // SAFETY: both buffers remain live. COPY_ALLOWED matches the existing
        // CRT behavior; omitting REPLACE_EXISTING preserves the atomic refusal
        // to overwrite an existing destination, without a racy existence check.
        Ok(status(unsafe {
            MoveFileExW(from.as_ptr(), to.as_ptr(), 2)
        }))
    }
}

#[cfg(any(unix, windows))]
pub(super) use platform::{remove, rename};

#[cfg(not(any(unix, windows)))]
pub(super) fn remove(path: &ByteString) -> Result<Result<(), i32>, Error> {
    use super::super::io;
    Ok(std::fs::remove_file(io::path(io::c_bytes(path))).map_err(io::errno))
}
#[cfg(not(any(unix, windows)))]
pub(super) fn rename(from: &ByteString, to: &ByteString) -> Result<Result<(), i32>, Error> {
    use super::super::io;
    Ok(std::fs::rename(io::path(io::c_bytes(from)), io::path(io::c_bytes(to))).map_err(io::errno))
}
