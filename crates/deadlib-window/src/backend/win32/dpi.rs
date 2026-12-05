//! Optional DPI APIs are resolved at runtime to retain Windows 7 startup.
use crate::dpi::{PhysicalSize, Size};
use std::{mem, ptr, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::*, UI::WindowsAndMessaging::*,
};
use windows_sys::core::{BOOL, HRESULT};

type WindowDpi = unsafe extern "system" fn(HWND) -> u32;
type MonitorDpi = unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> HRESULT;
type AdjustRect = unsafe extern "system" fn(*mut RECT, u32, BOOL, u32, u32) -> BOOL;
type ProcessContext = unsafe extern "system" fn(isize) -> BOOL;
type ProcessAwareness = unsafe extern "system" fn(i32) -> HRESULT;
type EnableNonClient = unsafe extern "system" fn(HWND) -> BOOL;

struct Api {
    window: Option<WindowDpi>,
    monitor: Option<MonitorDpi>,
    adjust: Option<AdjustRect>,
    enable_nonclient: Option<EnableNonClient>,
}

fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(windows_sys::w!("user32.dll"));
        // Keep shcore loaded for the lifetime of these optional function pointers.
        let shcore = LoadLibraryW(windows_sys::w!("shcore.dll"));
        macro_rules! load {
            ($module:expr, $name:literal, $ty:ty) => {{
                if $module.is_null() {
                    None
                } else {
                    mem::transmute::<FARPROC, Option<$ty>>(GetProcAddress(
                        $module,
                        concat!($name, "\0").as_ptr(),
                    ))
                }
            }};
        }
        if let Some(set) = load!(user32, "SetProcessDpiAwarenessContext", ProcessContext) {
            if set(-4) == 0 {
                set(-3);
            }
        } else if let Some(set) = load!(shcore, "SetProcessDpiAwareness", ProcessAwareness) {
            set(2);
        } else {
            SetProcessDPIAware();
        }
        Api {
            window: load!(user32, "GetDpiForWindow", WindowDpi),
            monitor: load!(shcore, "GetDpiForMonitor", MonitorDpi),
            adjust: load!(user32, "AdjustWindowRectExForDpi", AdjustRect),
            enable_nonclient: load!(user32, "EnableNonClientDpiScaling", EnableNonClient),
        }
    })
}

pub(super) fn initialize() {
    let _ = api();
}

pub(super) fn enable_nonclient(hwnd: HWND) {
    if let Some(enable) = api().enable_nonclient {
        unsafe { enable(hwnd) };
    }
}

pub(super) fn monitor_dpi(monitor: HMONITOR) -> u32 {
    if let Some(get) = api().monitor {
        let (mut x, mut y) = (0, 0);
        if unsafe { get(monitor, 0, &mut x, &mut y) } == 0 && x != 0 {
            return x;
        }
    }
    if unsafe { IsProcessDPIAware() } != 0 {
        let dc = unsafe { GetDC(ptr::null_mut()) };
        if !dc.is_null() {
            let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) };
            unsafe { ReleaseDC(ptr::null_mut(), dc) };
            if dpi > 0 {
                return dpi as u32;
            }
        }
    }
    96
}

pub(super) fn window_dpi(hwnd: HWND) -> u32 {
    if let Some(get) = api().window {
        let dpi = unsafe { get(hwnd) };
        if dpi != 0 {
            return dpi;
        }
    }
    monitor_dpi(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

pub(super) fn physical(size: Size, dpi: u32) -> PhysicalSize<u32> {
    match size {
        Size::Physical(size) => size,
        Size::Logical(size) => {
            let scale = dpi as f64 / 96.0;
            PhysicalSize::new(
                (size.width * scale).round() as u32,
                (size.height * scale).round() as u32,
            )
        }
    }
}

pub(super) fn outer_size(
    size: PhysicalSize<u32>,
    style: u32,
    ex_style: u32,
    dpi: u32,
) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: size.width.min(i32::MAX as u32) as i32,
        bottom: size.height.min(i32::MAX as u32) as i32,
    };
    unsafe {
        if let Some(adjust) = api().adjust {
            adjust(&mut rect, style, 0, ex_style, dpi);
        } else {
            AdjustWindowRectEx(&mut rect, style, 0, ex_style);
        }
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}
