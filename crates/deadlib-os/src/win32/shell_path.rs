//! Win32 known-folder and COM string ownership without a bindings crate.

use std::{
    ffi::{OsString, c_char, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr, slice,
};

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
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(
        module: *mut c_void,
        name: *const c_char,
    ) -> Option<unsafe extern "system" fn() -> isize>;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const LOCAL_APP_DATA: Guid = Guid {
    data1: 0xf1b32785,
    data2: 0x6fba,
    data3: 0x4fcf,
    data4: [0x9d, 0x55, 0x7b, 0x8e, 0x7f, 0x15, 0x70, 0x91],
};
const ROAMING_APP_DATA: Guid = Guid {
    data1: 0x3eb685db,
    data2: 0x65f9,
    data3: 0x4cf6,
    data4: [0xa0, 0x3a, 0xe3, 0xef, 0x65, 0x72, 0x9f, 0x3d],
};

#[cfg_attr(
    target_arch = "x86",
    link(
        name = "shell32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "shell32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn SHGetKnownFolderPath(
        id: *const Guid,
        flags: u32,
        token: *mut c_void,
        path: *mut *mut u16,
    ) -> i32;
}

type CoTaskMemFree = unsafe extern "system" fn(*const c_void);
const OLE32: [u16; 10] = [111, 108, 101, 51, 50, 46, 100, 108, 108, 0];

/// An owned reference to Ole32's task allocator. Resolving the export on
/// Ole32 itself, rather than importing it from Combase, preserves Win7 support.
pub struct ComTaskAllocator {
    module: *mut c_void,
    free: CoTaskMemFree,
}

impl ComTaskAllocator {
    /// # Errors
    /// Returns the system error if Ole32 or its allocator export is missing.
    pub fn new() -> io::Result<Self> {
        let module = unsafe { LoadLibraryW(OLE32.as_ptr()) };
        if module.is_null() {
            return Err(io::Error::last_os_error());
        }
        let Some(free) = (unsafe { GetProcAddress(module, c"CoTaskMemFree".as_ptr()) }) else {
            let error = io::Error::last_os_error();
            unsafe {
                FreeLibrary(module);
            }
            return Err(error);
        };
        // SAFETY: the named export is Ole32's CoTaskMemFree with the system ABI.
        let free = unsafe { std::mem::transmute::<_, CoTaskMemFree>(free) };
        Ok(Self { module, free })
    }

    /// # Safety
    /// `ptr` must be null or owned by the caller and allocated by the COM
    /// task allocator.
    pub unsafe fn free(&self, ptr: *mut u16) {
        unsafe { (self.free)(ptr.cast()) };
    }
}

impl Drop for ComTaskAllocator {
    fn drop(&mut self) {
        // SAFETY: this balances the successful LoadLibraryW call.
        unsafe {
            FreeLibrary(self.module);
        }
    }
}

/// A COM-owned, NUL-terminated UTF-16 path.
pub struct ShellPath<'a> {
    ptr: *mut u16,
    allocator: &'a ComTaskAllocator,
}

impl<'a> ShellPath<'a> {
    /// # Safety
    /// `ptr` must be null or a NUL-terminated UTF-16 string owned by the
    /// caller and allocated by the COM task allocator.
    pub unsafe fn from_raw(ptr: *mut u16, allocator: &'a ComTaskAllocator) -> Self {
        Self { ptr, allocator }
    }

    pub fn into_path_buf(self) -> Option<PathBuf> {
        if self.ptr.is_null() {
            return None;
        }
        // SAFETY: from_raw requires a NUL-terminated string. The OsString
        // preserves unpaired surrogates and outlives the COM allocation.
        let path = unsafe {
            let mut len = 0;
            while *self.ptr.add(len) != 0 {
                len += 1;
            }
            slice::from_raw_parts(self.ptr, len)
        };
        Some(PathBuf::from(OsString::from_wide(path)))
    }
}

impl Drop for ShellPath<'_> {
    fn drop(&mut self) {
        unsafe { self.allocator.free(self.ptr) };
    }
}

pub(crate) fn local_app_data(allocator: &ComTaskAllocator) -> Option<PathBuf> {
    known_folder(&LOCAL_APP_DATA, allocator)
}

pub(crate) fn roaming_app_data(allocator: &ComTaskAllocator) -> Option<PathBuf> {
    known_folder(&ROAMING_APP_DATA, allocator)
}

fn known_folder(id: &Guid, allocator: &ComTaskAllocator) -> Option<PathBuf> {
    let mut path = ptr::null_mut();
    // SAFETY: the ID and output pointer are valid; null token selects the
    // current user, and zero flags request the current known-folder location.
    let result = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut path) };
    if result != 0 {
        // The API requires freeing the output even on failure.
        unsafe { allocator.free(path) };
        return None;
    }
    unsafe { ShellPath::from_raw(path, allocator) }.into_path_buf()
}
