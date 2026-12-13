//! Shared Win32 ABI for deadlib, plus platform-private console, shell and scheduling APIs.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
use std::ffi::c_void;

/// UTF-16 literal for the fixed ASCII class names, DLL names and device names.
/// Evaluate at compile time so passing one to Win32 needs no conversion or allocation.
#[macro_export]
macro_rules! win32_wide {
    ($s:literal) => {{
        const DATA: [u16; $s.len() + 1] = {
            let bytes = $s.as_bytes();
            let mut out = [0; $s.len() + 1];
            let mut i = 0;
            while i < bytes.len() {
                assert!(bytes[i].is_ascii() && bytes[i] != 0);
                out[i] = bytes[i] as u16;
                i += 1;
            }
            out
        };
        DATA.as_ptr()
    }};
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID(u32, u16, u16, [u8; 8]);

impl GUID {
    pub const fn from_u128(id: u128) -> Self {
        Self(
            (id >> 96) as u32,
            (id >> 80) as u16,
            (id >> 64) as u16,
            (id as u64).to_be_bytes(),
        )
    }
}

// On 32-bit Windows the SDK uses the original LONG exports.
#[cfg(target_pointer_width = "32")]
pub use GetWindowLongW as GetWindowLongPtrW;
#[cfg(target_pointer_width = "32")]
pub use SetWindowLongW as SetWindowLongPtrW;

pub(crate) type AVRT_PRIORITY = i32;
pub type BOOL = i32;
pub(crate) type FILEOPENDIALOGOPTIONS = u32;
pub type HANDLE = *mut c_void;
pub type HICON = HANDLE;
pub type HINSTANCE = HANDLE;
pub type HRESULT = i32;
pub type HWND = HANDLE;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type PCWSTR = *const u16;
pub type PWSTR = *mut u16;
pub(crate) type SIGDN = i32;
pub(crate) type STD_HANDLE = u32;
pub(crate) type THREAD_PRIORITY = i32;
pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;
pub type WPARAM = usize;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CREATESTRUCTW {
    pub lpCreateParams: *mut c_void,
    pub hInstance: HINSTANCE,
    pub hMenu: HANDLE,
    pub hwndParent: HWND,
    pub cy: i32,
    pub cx: i32,
    pub y: i32,
    pub x: i32,
    pub style: i32,
    pub lpszName: PCWSTR,
    pub lpszClass: PCWSTR,
    pub dwExStyle: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

impl Default for MSG {
    fn default() -> Self {
        // SAFETY: MSG contains a nullable handle and integer fields. Zeroing
        // the whole output record allows a single contiguous initialization.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

// Foundation
pub(crate) const ERROR_CANCELLED: u32 = 1223;
pub(crate) const GENERIC_READ: u32 = 0x80000000;
pub(crate) const GENERIC_WRITE: u32 = 0x40000000;
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
#[cfg(test)]
pub(crate) const S_OK: HRESULT = 0;

// Storage / FileSystem
pub(crate) const FILE_ATTRIBUTE_NORMAL: u32 = 128;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub(crate) const FILE_TYPE_DISK: u32 = 1;
pub(crate) const FILE_TYPE_PIPE: u32 = 3;
pub const OPEN_EXISTING: u32 = 3;

// System / Com
pub(crate) const CLSCTX_INPROC_SERVER: u32 = 1;
pub const COINIT_APARTMENTTHREADED: i32 = 2;
pub(crate) const COINIT_DISABLE_OLE1DDE: i32 = 4;

// System / Console
pub(crate) const ATTACH_PARENT_PROCESS: u32 = 4294967295;
pub(crate) const STD_ERROR_HANDLE: STD_HANDLE = 4294967284;
pub(crate) const STD_INPUT_HANDLE: STD_HANDLE = 4294967286;
pub(crate) const STD_OUTPUT_HANDLE: STD_HANDLE = 4294967285;

// System / Threading
pub(crate) const AVRT_PRIORITY_CRITICAL: AVRT_PRIORITY = 2;
pub(crate) const AVRT_PRIORITY_HIGH: AVRT_PRIORITY = 1;
pub(crate) const AVRT_PRIORITY_NORMAL: AVRT_PRIORITY = 0;
pub(crate) const THREAD_PRIORITY_ABOVE_NORMAL: THREAD_PRIORITY = 1;
pub(crate) const THREAD_PRIORITY_HIGHEST: THREAD_PRIORITY = 2;

// UI / Input / KeyboardAndMouse
pub const MAPVK_VK_TO_VSC_EX: u32 = 4;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SHIFT: u16 = 0x10;

// UI / Shell
#[cfg(test)]
pub(crate) const FOLDERID_LocalAppData: GUID =
    GUID::from_u128(0xf1b32785_6fba_4fcf_9d55_7b8e7f157091);
#[cfg(test)]
pub(crate) const FOLDERID_RoamingAppData: GUID =
    GUID::from_u128(0x3eb685db_65f9_4cf6_a03a_e3ef65729f3d);
pub(crate) const FOS_FORCEFILESYSTEM: FILEOPENDIALOGOPTIONS = 0x40;
pub(crate) const FOS_PATHMUSTEXIST: FILEOPENDIALOGOPTIONS = 0x800;
pub(crate) const FOS_PICKFOLDERS: FILEOPENDIALOGOPTIONS = 0x20;
pub(crate) const FileOpenDialog: GUID = GUID::from_u128(0xdc1c5a9c_e88a_4dde_a5a1_60f82a20aef7);
pub(crate) const SIGDN_FILESYSPATH: SIGDN = -2147123200;

// UI / WindowsAndMessaging
pub const GWLP_USERDATA: i32 = -21;
pub const HWND_MESSAGE: HWND = -3isize as HWND;
pub const WM_KEYDOWN: u32 = 0x100;
pub const WM_KEYUP: u32 = 0x101;
pub const WM_SYSKEYDOWN: u32 = 0x104;
pub const WM_SYSKEYUP: u32 = 0x105;

#[link(name = "avrt")]
unsafe extern "system" {
    pub(crate) fn AvRevertMmThreadCharacteristics(avrthandle: HANDLE) -> BOOL;
    pub(crate) fn AvSetMmThreadCharacteristicsW(taskname: PCWSTR, taskindex: *mut u32) -> HANDLE;
    pub(crate) fn AvSetMmThreadPriority(avrthandle: HANDLE, priority: AVRT_PRIORITY) -> BOOL;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub(crate) fn AllocConsole() -> BOOL;
    pub(crate) fn AttachConsole(dwprocessid: u32) -> BOOL;
    pub fn CloseHandle(hobject: HANDLE) -> BOOL;
    pub fn CreateFileW(
        lpfilename: PCWSTR,
        dwdesiredaccess: u32,
        dwsharemode: u32,
        lpsecurityattributes: *const c_void,
        dwcreationdisposition: u32,
        dwflagsandattributes: u32,
        htemplatefile: HANDLE,
    ) -> HANDLE;
    pub(crate) fn GetConsoleWindow() -> HWND;
    pub(crate) fn GetCurrentThread() -> HANDLE;
    pub(crate) fn GetFileType(hfile: HANDLE) -> u32;
    pub fn GetModuleHandleW(lpmodulename: PCWSTR) -> HANDLE;
    pub(crate) fn GetStdHandle(nstdhandle: STD_HANDLE) -> HANDLE;
    pub(crate) fn SetStdHandle(nstdhandle: STD_HANDLE, hhandle: HANDLE) -> BOOL;
    pub(crate) fn SetThreadPriority(hthread: HANDLE, npriority: THREAD_PRIORITY) -> BOOL;
}

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoCreateInstance(
        rclsid: *const GUID,
        punkouter: *mut c_void,
        dwclscontext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
    pub fn CoInitializeEx(pvreserved: *const c_void, dwcoinit: u32) -> HRESULT;
    pub fn CoUninitialize();
}

#[link(name = "shell32")]
unsafe extern "system" {
    #[cfg(test)]
    pub(crate) fn SHCreateItemFromParsingName(
        pszpath: PCWSTR,
        pbc: *mut c_void,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
    #[cfg(test)]
    pub(crate) fn SHGetKnownFolderPath(
        rfid: *const GUID,
        dwflags: u32,
        htoken: HANDLE,
        ppszpath: *mut PWSTR,
    ) -> HRESULT;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn CreateWindowExW(
        dwexstyle: u32,
        lpclassname: PCWSTR,
        lpwindowname: PCWSTR,
        dwstyle: u32,
        x: i32,
        y: i32,
        nwidth: i32,
        nheight: i32,
        hwndparent: HWND,
        hmenu: HANDLE,
        hinstance: HINSTANCE,
        lpparam: *const c_void,
    ) -> HWND;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    pub fn DispatchMessageW(lpmsg: *const MSG) -> LRESULT;
    #[cfg(target_pointer_width = "64")]
    pub fn GetWindowLongPtrW(hwnd: HWND, nindex: i32) -> isize;
    pub fn GetWindowLongW(hwnd: HWND, nindex: i32) -> i32;
    #[cfg(target_pointer_width = "64")]
    pub fn SetWindowLongPtrW(hwnd: HWND, nindex: i32, dwnewlong: isize) -> isize;
    pub fn SetWindowLongW(hwnd: HWND, nindex: i32, dwnewlong: i32) -> i32;
    pub fn TranslateMessage(lpmsg: *const MSG) -> BOOL;
}

#[link(name = "winmm")]
unsafe extern "system" {
    pub(crate) fn timeBeginPeriod(uperiod: u32) -> u32;
    pub(crate) fn timeEndPeriod(uperiod: u32) -> u32;
}
