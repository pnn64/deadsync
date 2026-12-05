use crate::dpi::{PhysicalPosition, PhysicalSize};
use std::{cmp::Reverse, mem, ptr};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};
use windows_sys::core::BOOL;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorHandle(isize);

impl MonitorHandle {
    #[inline]
    pub(crate) fn hmonitor(&self) -> isize {
        self.0
    }

    #[inline]
    pub(super) fn raw(&self) -> HMONITOR {
        self.0 as HMONITOR
    }

    pub(super) fn info(&self) -> Option<MONITORINFOEXW> {
        let mut info: MONITORINFOEXW = unsafe { mem::zeroed() };
        info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
        (unsafe { GetMonitorInfoW(self.raw(), &mut info.monitorInfo) } != 0).then_some(info)
    }

    pub fn name(&self) -> Option<String> {
        let info = self.info()?;
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        Some(String::from_utf16_lossy(&info.szDevice[..end]))
    }

    pub fn size(&self) -> PhysicalSize<u32> {
        let r = self
            .info()
            .map_or_else(RECT::default, |i| i.monitorInfo.rcMonitor);
        PhysicalSize::new((r.right - r.left) as u32, (r.bottom - r.top) as u32)
    }

    pub fn position(&self) -> PhysicalPosition<i32> {
        let r = self
            .info()
            .map_or_else(RECT::default, |i| i.monitorInfo.rcMonitor);
        PhysicalPosition::new(r.left, r.top)
    }

    pub fn refresh_rate_millihertz(&self) -> Option<u32> {
        let info = self.info()?;
        enum_mode(&info, ENUM_CURRENT_SETTINGS).map(|mode| mode.dmDisplayFrequency * 1000)
    }

    pub fn video_modes(&self) -> impl Iterator<Item = VideoModeHandle> {
        let mut modes = Vec::new();
        if let Some(info) = self.info() {
            for index in 0.. {
                let Some(mode) = enum_mode(&info, index) else {
                    break;
                };
                modes.push(mode);
            }
        }
        // Stable ordering retains the first driver record for each public mode,
        // without allocating a separate tree node and DEVMODE for duplicates.
        modes.sort_by_key(|mode| Reverse(mode_key(mode)));
        modes.dedup_by_key(|mode| mode_key(mode));
        let monitor = self.clone();
        modes.into_iter().map(move |mode| VideoModeHandle {
            monitor: monitor.clone(),
            mode: Box::new(mode),
        })
    }
}

fn enum_mode(info: &MONITORINFOEXW, index: u32) -> Option<DEVMODEW> {
    let mut mode: DEVMODEW = unsafe { mem::zeroed() };
    mode.dmSize = mem::size_of::<DEVMODEW>() as u16;
    (unsafe { EnumDisplaySettingsExW(info.szDevice.as_ptr(), index, &mut mode, 0) } != 0)
        .then_some(mode)
}

#[inline]
fn mode_key(mode: &DEVMODEW) -> (u32, u32, u32, u32) {
    (
        mode.dmPelsWidth,
        mode.dmPelsHeight,
        mode.dmDisplayFrequency,
        mode.dmBitsPerPel,
    )
}

#[derive(Clone)]
pub struct VideoModeHandle {
    pub(super) monitor: MonitorHandle,
    pub(super) mode: Box<DEVMODEW>,
}

impl std::fmt::Debug for VideoModeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoModeHandle")
            .field("size", &self.size())
            .field("refresh_rate_millihertz", &self.refresh_rate_millihertz())
            .field("monitor", &self.monitor)
            .finish()
    }
}

impl PartialEq for VideoModeHandle {
    fn eq(&self, other: &Self) -> bool {
        self.monitor == other.monitor && mode_key(&self.mode) == mode_key(&other.mode)
    }
}
impl Eq for VideoModeHandle {}

impl VideoModeHandle {
    pub fn size(&self) -> PhysicalSize<u32> {
        PhysicalSize::new(self.mode.dmPelsWidth, self.mode.dmPelsHeight)
    }
    pub fn refresh_rate_millihertz(&self) -> u32 {
        self.mode.dmDisplayFrequency * 1000
    }
}

pub(super) fn available() -> Vec<MonitorHandle> {
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // EnumDisplayMonitors invokes the callback synchronously on this thread.
        unsafe { &mut *(data as *mut Vec<MonitorHandle>) }.push(MonitorHandle(monitor as isize));
        1
    }
    let mut monitors = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(visit),
            &mut monitors as *mut _ as LPARAM,
        )
    };
    monitors
}

pub(super) fn primary() -> Option<MonitorHandle> {
    from_raw(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

pub(super) fn current(hwnd: HWND) -> Option<MonitorHandle> {
    from_raw(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

pub(super) fn from_raw(raw: HMONITOR) -> Option<MonitorHandle> {
    (!raw.is_null()).then_some(MonitorHandle(raw as isize))
}
