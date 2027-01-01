//! Window, keyboard, GDI and display configuration declarations from the Windows SDK.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
pub(crate) use deadlib_platform::win32::*;
use std::ffi::c_void;

pub type DISP_CHANGE = i32;
pub type FARPROC = Option<unsafe extern "system" fn() -> isize>;
pub type HDC = HANDLE;
pub type HMONITOR = HANDLE;
pub type MONITORENUMPROC =
    Option<unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL>;
pub type PTIMERAPCROUTINE = Option<
    unsafe extern "system" fn(
        lpargtocompletionroutine: *const c_void,
        dwtimerlowvalue: u32,
        dwtimerhighvalue: u32,
    ),
>;

// DEVMODEW is only used for screens. Lay out the display member of both
// unions directly, including position and scan flags.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DEVMODEW {
    pub dmDeviceName: [u16; 32],
    pub dmSpecVersion: u16,
    pub dmDriverVersion: u16,
    pub dmSize: u16,
    pub dmDriverExtra: u16,
    pub dmFields: u32,
    pub dmPosition: POINT,
    pub dmDisplayOrientation: u32,
    pub dmDisplayFixedOutput: u32,
    pub dmColor: i16,
    pub dmDuplex: i16,
    pub dmYResolution: i16,
    pub dmTTOption: i16,
    pub dmCollate: i16,
    pub dmFormName: [u16; 32],
    pub dmLogPixels: u16,
    pub dmBitsPerPel: u32,
    pub dmPelsWidth: u32,
    pub dmPelsHeight: u32,
    pub dmDisplayFlags: u32,
    pub dmDisplayFrequency: u32,
    pub dmICMMethod: u32,
    pub dmICMIntent: u32,
    pub dmMediaType: u32,
    pub dmDitherType: u32,
    pub dmReserved1: u32,
    pub dmReserved2: u32,
    pub dmPanningWidth: u32,
    pub dmPanningHeight: u32,
}
impl Default for DEVMODEW {
    fn default() -> Self {
        // SAFETY: this SDK output record contains only integers and integer arrays.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_DEVICE_INFO_HEADER {
    pub r#type: i32,
    pub size: u32,
    pub adapterId: LUID,
    pub id: u32,
}

// The largest mode payload is a 48-byte, 8-byte aligned video signal.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_MODE_INFO {
    pub infoType: i32,
    pub id: u32,
    pub adapterId: LUID,
    pub Anonymous: [u64; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_PATH_INFO {
    pub sourceInfo: DISPLAYCONFIG_PATH_SOURCE_INFO,
    pub targetInfo: DISPLAYCONFIG_PATH_TARGET_INFO,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_PATH_SOURCE_INFO {
    pub adapterId: LUID,
    pub id: u32,
    pub Anonymous: u32,
    pub statusFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_PATH_TARGET_INFO {
    pub adapterId: LUID,
    pub id: u32,
    pub Anonymous: u32,
    pub outputTechnology: i32,
    pub rotation: i32,
    pub scaling: i32,
    pub refreshRate: [u32; 2],
    pub scanLineOrdering: i32,
    pub targetAvailable: BOOL,
    pub statusFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DISPLAYCONFIG_SOURCE_DEVICE_NAME {
    pub header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    pub viewGdiDeviceName: [u16; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DISPLAYCONFIG_TARGET_DEVICE_NAME {
    pub header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    pub flags: u32,
    pub outputTechnology: i32,
    pub edidManufactureId: u16,
    pub edidProductCodeId: u16,
    pub connectorInstance: u32,
    pub monitorFriendlyDeviceName: [u16; 64],
    pub monitorDevicePath: [u16; 128],
}
impl Default for DISPLAYCONFIG_TARGET_DEVICE_NAME {
    fn default() -> Self {
        // SAFETY: this SDK output record contains only integers and integer arrays.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DISPLAY_DEVICEW {
    pub cb: u32,
    pub DeviceName: [u16; 32],
    pub DeviceString: [u16; 128],
    pub StateFlags: u32,
    pub DeviceID: [u16; 128],
    pub DeviceKey: [u16; 128],
}
impl Default for DISPLAY_DEVICEW {
    fn default() -> Self {
        // SAFETY: this SDK output record contains only integers and integer arrays.
        unsafe { std::mem::zeroed() }
    }
}

// dwmapi.h uses byte packing even when HRGN is 64 bits.
#[repr(C, packed(1))]
#[derive(Clone, Copy, Default)]
pub struct DWM_BLURBEHIND {
    pub dwFlags: u32,
    pub fEnable: BOOL,
    pub hRgnBlur: *mut c_void,
    pub fTransitionOnMaximized: BOOL,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LUID {
    pub LowPart: u32,
    pub HighPart: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MONITORINFOEXW {
    pub monitorInfo: MONITORINFO,
    pub szDevice: [u16; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: u32,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WINDOWPOS {
    pub hwnd: HWND,
    pub hwndInsertAfter: HWND,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WNDCLASSW {
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: *mut c_void,
    pub hbrBackground: *mut c_void,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
}

// Devices / Display
pub const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;
pub const DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME: i32 = 2;
pub const QDC_ONLY_ACTIVE_PATHS: u32 = 2;

// Foundation
pub const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
pub const ERROR_SUCCESS: u32 = 0;
pub const WAIT_FAILED: u32 = 4294967295;

// Graphics / Dwm
pub const DWM_BB_BLURREGION: u32 = 2;
pub const DWM_BB_ENABLE: u32 = 1;

// Graphics / Gdi
pub const CDS_FULLSCREEN: u32 = 4;
#[cfg(test)]
pub const DISP_CHANGE_BADMODE: DISP_CHANGE = -2;
pub const DISP_CHANGE_SUCCESSFUL: DISP_CHANGE = 0;
pub const DM_BITSPERPEL: u32 = 0x40000;
#[cfg(test)]
pub const DM_DISPLAYFLAGS: u32 = 0x200000;
pub const DM_DISPLAYFREQUENCY: u32 = 0x400000;
#[cfg(test)]
pub const DM_INTERLACED: u32 = 0x2;
pub const DM_PELSHEIGHT: u32 = 0x100000;
pub const DM_PELSWIDTH: u32 = 0x80000;
pub const ENUM_CURRENT_SETTINGS: u32 = 4294967295;
pub const LOGPIXELSX: u32 = 88;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const MONITOR_DEFAULTTONULL: u32 = 0;
pub const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
pub const RDW_INTERNALPAINT: u32 = 2;
pub const SC_SCREENSAVE: u32 = 61760;

// System / Com
pub const CLSCTX_ALL: u32 = 23;

// System / Threading
pub const INFINITE: u32 = 4294967295;
pub const TIMER_ALL_ACCESS: u32 = 2031619;

// UI / Input / KeyboardAndMouse
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_CONTROL: u16 = 0x11;
#[cfg(test)]
pub const VK_F13: u16 = 0x7c;
pub const VK_F4: u16 = 0x73;
pub const VK_LCONTROL: u16 = 0xa2;
pub const VK_LMENU: u16 = 0xa4;
pub const VK_LSHIFT: u16 = 0xa0;
pub const VK_MENU: u16 = 0x12;
pub const VK_RCONTROL: u16 = 0xa3;
pub const VK_RMENU: u16 = 0xa5;
pub const VK_RSHIFT: u16 = 0xa1;

// UI / WindowsAndMessaging
pub const CS_HREDRAW: u32 = 2;
pub const CS_VREDRAW: u32 = 1;
pub const CW_USEDEFAULT: i32 = -2147483648;
pub const GWL_EXSTYLE: i32 = -20;
pub const GWL_STYLE: i32 = -16;
pub const HTCLIENT: u32 = 1;
pub const ICON_BIG: u32 = 1;
pub const ICON_SMALL: u32 = 0;
pub const IDC_ARROW: PCWSTR = 32512usize as PCWSTR;
pub const MWMO_INPUTAVAILABLE: u32 = 4;
pub const PM_NOREMOVE: u32 = 0;
pub const PM_REMOVE: u32 = 1;
pub const QS_ALLINPUT: u32 = 1279;
pub const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
pub const SWP_FRAMECHANGED: u32 = 0x20;
pub const SWP_NOACTIVATE: u32 = 0x10;
pub const SWP_NOMOVE: u32 = 0x2;
pub const SWP_NOSIZE: u32 = 0x1;
pub const SWP_NOZORDER: u32 = 0x4;
pub const SW_HIDE: i32 = 0;
pub const SW_MINIMIZE: i32 = 6;
pub const SW_RESTORE: i32 = 9;
pub const SW_SHOW: i32 = 5;
pub const WM_APP: u32 = 0x8000;
pub const WM_CHAR: u32 = 0x102;
pub const WM_CLOSE: u32 = 0x10;
pub const WM_DEADCHAR: u32 = 0x103;
pub const WM_DPICHANGED: u32 = 0x2e0;
pub const WM_ENTERSIZEMOVE: u32 = 0x231;
pub const WM_ERASEBKGND: u32 = 0x14;
pub const WM_EXITSIZEMOVE: u32 = 0x232;
pub const WM_KEYFIRST: u32 = 0x100;
pub const WM_KEYLAST: u32 = 0x109;
pub const WM_KILLFOCUS: u32 = 0x8;
pub const WM_NCACTIVATE: u32 = 0x86;
pub const WM_NCCREATE: u32 = 0x81;
pub const WM_NCDESTROY: u32 = 0x82;
pub const WM_PAINT: u32 = 0xf;
pub const WM_QUIT: u32 = 0x12;
pub const WM_SETCURSOR: u32 = 0x20;
pub const WM_SETFOCUS: u32 = 0x7;
pub const WM_SETICON: u32 = 0x80;
pub const WM_SIZE: u32 = 0x5;
pub const WM_SYSCHAR: u32 = 0x106;
pub const WM_SYSCOMMAND: u32 = 0x112;
pub const WM_SYSDEADCHAR: u32 = 0x107;
pub const WM_WINDOWPOSCHANGING: u32 = 0x46;
pub const WS_BORDER: u32 = 0x800000;
pub const WS_CAPTION: u32 = 0xc00000;
pub const WS_CLIPSIBLINGS: u32 = 0x4000000;
pub const WS_EX_APPWINDOW: u32 = 0x40000;
pub const WS_EX_WINDOWEDGE: u32 = 0x100;
pub const WS_MAXIMIZE: u32 = 0x1000000;
pub const WS_MAXIMIZEBOX: u32 = 0x10000;
pub const WS_MINIMIZE: u32 = 0x20000000;
pub const WS_MINIMIZEBOX: u32 = 0x20000;
pub const WS_OVERLAPPEDWINDOW: u32 = 0xcf0000;
pub const WS_POPUP: u32 = 0x80000000;
pub const WS_SIZEBOX: u32 = 0x40000;
pub const WS_SYSMENU: u32 = 0x80000;
pub const WS_VISIBLE: u32 = 0x10000000;

// Byte-packed DWM_TIMING_INFO from dwmapi.h. Only the leading timing
// fields are used. The remaining counters must still be writable by DWM.
#[cfg(all(windows, target_pointer_width = "64", not(target_vendor = "win7")))]
#[repr(C, packed(1))]
pub struct DWM_TIMING_INFO {
    pub cbSize: u32,
    pub rateRefresh: [u32; 2],
    pub qpcRefreshPeriod: u64,
    pub rateCompose: [u32; 2],
    pub qpcVBlank: u64,
    pub counters: [u8; 256],
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    #[cfg(all(windows, target_pointer_width = "64", not(target_vendor = "win7")))]
    pub fn DwmGetCompositionTimingInfo(hwnd: HWND, info: *mut DWM_TIMING_INFO) -> HRESULT;
    pub fn DwmEnableBlurBehindWindow(hwnd: HWND, pblurbehind: *const DWM_BLURBEHIND) -> HRESULT;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut c_void;
    pub fn DeleteObject(ho: *mut c_void) -> BOOL;
    pub fn GetDeviceCaps(hdc: HDC, index: i32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CreateWaitableTimerExW(
        lptimerattributes: *const c_void,
        lptimername: PCWSTR,
        dwflags: u32,
        dwdesiredaccess: u32,
    ) -> HANDLE;
    pub fn GetCurrentThreadId() -> u32;
    pub fn GetLastError() -> u32;
    pub fn GetProcAddress(hmodule: *mut c_void, lpprocname: *const u8) -> FARPROC;
    pub fn LoadLibraryW(lplibfilename: PCWSTR) -> *mut c_void;
    pub fn SetWaitableTimer(
        htimer: HANDLE,
        lpduetime: *const i64,
        lperiod: i32,
        pfncompletionroutine: PTIMERAPCROUTINE,
        lpargtocompletionroutine: *const c_void,
        fresume: BOOL,
    ) -> BOOL;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn AdjustWindowRectEx(lprect: *mut RECT, dwstyle: u32, bmenu: BOOL, dwexstyle: u32)
    -> BOOL;
    pub fn ChangeDisplaySettingsExW(
        lpszdevicename: PCWSTR,
        lpdevmode: *const DEVMODEW,
        hwnd: HWND,
        dwflags: u32,
        lparam: *const c_void,
    ) -> DISP_CHANGE;
    pub fn CreateIcon(
        hinstance: HINSTANCE,
        nwidth: i32,
        nheight: i32,
        cplanes: u8,
        cbitspixel: u8,
        lpbandbits: *const u8,
        lpbxorbits: *const u8,
    ) -> HICON;
    pub fn DestroyIcon(hicon: HICON) -> BOOL;
    pub fn DestroyWindow(hwnd: HWND) -> BOOL;
    pub fn DisplayConfigGetDeviceInfo(requestpacket: *mut DISPLAYCONFIG_DEVICE_INFO_HEADER) -> i32;
    pub fn EnumDisplayDevicesW(
        lpdevice: PCWSTR,
        idevnum: u32,
        lpdisplaydevice: *mut DISPLAY_DEVICEW,
        dwflags: u32,
    ) -> BOOL;
    pub fn EnumDisplayMonitors(
        hdc: HDC,
        lprcclip: *const RECT,
        lpfnenum: MONITORENUMPROC,
        dwdata: LPARAM,
    ) -> BOOL;
    pub fn EnumDisplaySettingsExW(
        lpszdevicename: PCWSTR,
        imodenum: u32,
        lpdevmode: *mut DEVMODEW,
        dwflags: u32,
    ) -> BOOL;
    pub fn EnumDisplaySettingsW(
        lpszdevicename: PCWSTR,
        imodenum: u32,
        lpdevmode: *mut DEVMODEW,
    ) -> BOOL;
    pub fn GetAsyncKeyState(vkey: i32) -> i16;
    pub fn GetClientRect(hwnd: HWND, lprect: *mut RECT) -> BOOL;
    pub fn GetCursorPos(lppoint: *mut POINT) -> BOOL;
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn GetDisplayConfigBufferSizes(
        flags: u32,
        numpatharrayelements: *mut u32,
        nummodeinfoarrayelements: *mut u32,
    ) -> u32;
    #[cfg(test)]
    pub fn GetFocus() -> HWND;
    #[cfg(test)]
    pub fn GetForegroundWindow() -> HWND;
    pub fn GetKeyboardLayout(idthread: u32) -> *mut c_void;
    pub fn GetKeyboardState(lpkeystate: *mut u8) -> BOOL;
    pub fn GetMonitorInfoW(hmonitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    pub fn GetQueueStatus(flags: u32) -> u32;
    pub fn GetWindowPlacement(hwnd: HWND, lpwndpl: *mut WINDOWPLACEMENT) -> BOOL;
    pub fn GetWindowRect(hwnd: HWND, lprect: *mut RECT) -> BOOL;
    pub fn InvalidateRect(hwnd: HWND, lprect: *const RECT, berase: BOOL) -> BOOL;
    pub fn IsIconic(hwnd: HWND) -> BOOL;
    pub fn IsProcessDPIAware() -> BOOL;
    #[cfg(test)]
    pub fn IsWindow(hwnd: HWND) -> BOOL;
    pub fn IsWindowVisible(hwnd: HWND) -> BOOL;
    pub fn IsZoomed(hwnd: HWND) -> BOOL;
    pub fn LoadCursorW(hinstance: HINSTANCE, lpcursorname: PCWSTR) -> *mut c_void;
    pub fn MapVirtualKeyExW(ucode: u32, umaptype: u32, dwhkl: *mut c_void) -> u32;
    pub fn MonitorFromPoint(pt: POINT, dwflags: u32) -> HMONITOR;
    pub fn MonitorFromRect(lprc: *const RECT, dwflags: u32) -> HMONITOR;
    pub fn MonitorFromWindow(hwnd: HWND, dwflags: u32) -> HMONITOR;
    pub fn MsgWaitForMultipleObjectsEx(
        ncount: u32,
        phandles: *const HANDLE,
        dwmilliseconds: u32,
        dwwakemask: u32,
        dwflags: u32,
    ) -> u32;
    pub fn PeekMessageW(
        lpmsg: *mut MSG,
        hwnd: HWND,
        wmsgfiltermin: u32,
        wmsgfiltermax: u32,
        wremovemsg: u32,
    ) -> BOOL;
    pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> BOOL;
    pub fn PtInRect(lprc: *const RECT, pt: POINT) -> BOOL;
    pub fn QueryDisplayConfig(
        flags: u32,
        numpatharrayelements: *mut u32,
        patharray: *mut DISPLAYCONFIG_PATH_INFO,
        nummodeinfoarrayelements: *mut u32,
        modeinfoarray: *mut DISPLAYCONFIG_MODE_INFO,
        currenttopologyid: *mut i32,
    ) -> u32;
    pub fn RedrawWindow(
        hwnd: HWND,
        lprcupdate: *const RECT,
        hrgnupdate: *mut c_void,
        flags: u32,
    ) -> BOOL;
    pub fn RegisterClassW(lpwndclass: *const WNDCLASSW) -> u16;
    pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    pub fn ScreenToClient(hwnd: HWND, lppoint: *mut POINT) -> BOOL;
    pub fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    pub fn SetCursor(hcursor: *mut c_void) -> *mut c_void;
    pub fn SetProcessDPIAware() -> BOOL;
    pub fn SetWindowPlacement(hwnd: HWND, lpwndpl: *const WINDOWPLACEMENT) -> BOOL;
    pub fn SetWindowPos(
        hwnd: HWND,
        hwndinsertafter: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        uflags: u32,
    ) -> BOOL;
    pub fn ShowWindow(hwnd: HWND, ncmdshow: i32) -> BOOL;
    pub fn ShowWindowAsync(hwnd: HWND, ncmdshow: i32) -> BOOL;
    pub fn ToUnicodeEx(
        wvirtkey: u32,
        wscancode: u32,
        lpkeystate: *const u8,
        pwszbuff: PWSTR,
        cchbuff: i32,
        wflags: u32,
        dwhkl: *mut c_void,
    ) -> i32;
    pub fn WindowFromPoint(point: POINT) -> HWND;
}
