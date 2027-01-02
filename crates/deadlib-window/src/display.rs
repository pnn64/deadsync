//! Monitor enumeration, fullscreen modes, and platform display restoration.
use crate::{
    dpi::PhysicalPosition, event_loop::ActiveEventLoop, monitor::MonitorHandle, window::Fullscreen,
};
pub use deadlib_platform::display::FullscreenType;
#[cfg(not(target_os = "windows"))]
use deadlib_log::info;
use deadlib_log::warn;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct VideoModeSpec {
    pub width: u32,
    pub height: u32,
    pub refresh_rate_millihertz: u32,
}

#[derive(Clone, Debug)]
pub struct MonitorSpec {
    pub name: String,
    pub modes: Vec<VideoModeSpec>,
}

#[cfg(windows)]
#[derive(Clone, Debug)]
struct DisplaySnapshot {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    name: String,
    friendly_name: String,
}

#[cfg(windows)]
fn snapshot_displays() -> Vec<DisplaySnapshot> {
    match platform::displays() {
        Ok(list) => list,
        Err(err) => {
            warn!("Falling back to default monitor names: {err}");
            Vec::new()
        }
    }
}

#[cfg(windows)]
#[inline(always)]
const fn names_match(lhs: &str, rhs: &str) -> bool {
    lhs.eq_ignore_ascii_case(rhs)
}

/// Returns a best-effort friendly name for each monitor handle.
/// OS APIs are queried for friendly names; if we cannot match a monitor,
/// we fall back to the backend's name or "Screen N".
#[must_use]
pub fn friendly_monitor_names(monitors: &[MonitorHandle]) -> Vec<String> {
    #[cfg(windows)]
    let snapshots = snapshot_displays();
    #[cfg(windows)]
    let mut used = vec![false; snapshots.len()];

    let mut seen_duplicates: HashMap<String, usize> = HashMap::new();

    monitors
        .iter()
        .enumerate()
        .map(|(idx, monitor)| {
            #[cfg(not(windows))]
            let base_name = monitor.label().unwrap_or_else(|| format!("Screen {}", idx + 1));
            #[cfg(windows)]
            let base_name = {
                let pos = monitor.position();
                let size = monitor.size();
                let mon_name = monitor.name();

                let mut matched_idx = snapshots
                    .iter()
                    .enumerate()
                    .find(|(snap_idx, snap)| {
                        !used[*snap_idx]
                            && snap.x == pos.x
                            && snap.y == pos.y
                            && snap.width == size.width
                            && snap.height == size.height
                    })
                    .map(|(i, _)| i);

                if matched_idx.is_none()
                    && let Some(name) = &mon_name
                {
                    matched_idx = snapshots
                        .iter()
                        .enumerate()
                        .find(|(snap_idx, snap)| {
                            !used[*snap_idx]
                                && (names_match(&snap.name, name)
                                    || names_match(&snap.friendly_name, name))
                        })
                        .map(|(i, _)| i);
                }

                if matched_idx.is_none() && idx < snapshots.len() && !used[idx] {
                    matched_idx = Some(idx);
                }

                if let Some(i) = matched_idx {
                    used[i] = true;
                    snapshots[i].friendly_name.clone()
                } else {
                    mon_name.unwrap_or_else(|| format!("Screen {}", idx + 1))
                }
            };

            let entry = seen_duplicates.entry(base_name.clone()).or_insert(0);
            *entry += 1;
            if *entry == 1 {
                base_name
            } else {
                format!("{} ({})", base_name, *entry)
            }
        })
        .collect()
}

/// Return monitor specs with friendly names and all advertised video modes.
#[must_use]
pub fn monitor_specs(monitors: &[MonitorHandle]) -> Vec<MonitorSpec> {
    let friendly_names = friendly_monitor_names(monitors);
    monitors
        .iter()
        .zip(friendly_names)
        .map(|(monitor, name)| {
            let modes = monitor
                .video_modes()
                .map(|vm| {
                    let size = vm.size();
                    VideoModeSpec {
                        width: size.width,
                        height: size.height,
                        refresh_rate_millihertz: vm.refresh_rate_millihertz(),
                    }
                })
                .collect();
            MonitorSpec { name, modes }
        })
        .collect()
}

#[inline(always)]
fn sorted_dedup<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort_unstable();
    values.dedup();
    values
}

/// Deduplicated list of resolutions supported by the provided monitor spec.
pub fn supported_resolutions(spec: Option<&MonitorSpec>) -> Vec<(u32, u32)> {
    spec.map_or_else(Vec::new, |spec| {
        let modes: Vec<(u32, u32)> = spec.modes.iter().map(|m| (m.width, m.height)).collect();
        sorted_dedup(modes)
    })
}

/// Deduplicated list of refresh rates (millihertz) for a given resolution.
pub fn supported_refresh_rates(spec: Option<&MonitorSpec>, width: u32, height: u32) -> Vec<u32> {
    spec.map_or_else(Vec::new, |spec| {
        let rates: Vec<u32> = spec
            .modes
            .iter()
            .filter(|m| m.width == width && m.height == height)
            .map(|m| m.refresh_rate_millihertz)
            .collect();
        sorted_dedup(rates)
    })
}

/// Resolve a monitor handle from the requested index, returning (handle, count, `clamped_index`).
#[must_use]
pub fn resolve_monitor(
    event_loop: &ActiveEventLoop,
    monitor_index: usize,
) -> (Option<MonitorHandle>, usize, usize) {
    let monitors: Vec<MonitorHandle> = event_loop.available_monitors().collect();
    let count = monitors.len();
    if monitors.is_empty() {
        return (event_loop.primary_monitor(), 0, 0);
    }
    let clamped = monitor_index.min(count.saturating_sub(1));
    let handle = monitors
        .get(clamped)
        .cloned()
        .or_else(|| monitors.first().cloned())
        .or_else(|| event_loop.primary_monitor());
    (handle, count, clamped)
}

/// Return the XRandR output name for `monitor_index` when running on a
/// multi-monitor X11 session, matching `available_monitors()` order.
/// Returns `None` on Wayland, single-monitor X11 setups, or without RandR.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn x11_sync_display_device(monitor_index: usize) -> Option<String> {
    crate::backend::x11_output_name_for_index(monitor_index)
}

/// Center the requested client area on the given monitor, clamped to its bounds.
#[must_use]
pub fn default_window_position(
    width: u32,
    height: u32,
    monitor: Option<MonitorHandle>,
) -> Option<PhysicalPosition<i32>> {
    let mon = monitor?;
    let mon_pos = mon.position();
    let mon_size = mon.size();
    let mon_w = mon_size.width as i32;
    let mon_h = mon_size.height as i32;
    let win_w = width as i32;
    let win_h = height as i32;
    if mon_w <= 0 || mon_h <= 0 || win_w <= 0 || win_h <= 0 {
        return None;
    }

    let center_x = mon_pos.x + (mon_w.saturating_sub(win_w)) / 2;
    let center_y = mon_pos.y + (mon_h.saturating_sub(win_h)) / 2;
    let min_x = mon_pos.x;
    let min_y = mon_pos.y;
    let max_x = mon_pos.x + mon_w.saturating_sub(win_w).max(0);
    let max_y = mon_pos.y + mon_h.saturating_sub(win_h).max(0);

    let x = center_x.clamp(min_x, max_x);
    let y = center_y.clamp(min_y, max_y);
    Some(PhysicalPosition::new(x, y))
}

fn centered_outer_position(
    window: &crate::window::Window,
    width: u32,
    height: u32,
    monitor: Option<MonitorHandle>,
) -> Option<PhysicalPosition<i32>> {
    #[cfg(windows)]
    {
        let top = monitor.as_ref()?.position().y;
        let target = default_window_position(width, height, monitor)?;
        Some(window.outer_position_for_client(target, top))
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        default_window_position(width, height, monitor)
    }
}

/// Place a new or restored window when there is no saved outer position.
pub fn center_window(
    window: &crate::window::Window,
    width: u32,
    height: u32,
    monitor: Option<MonitorHandle>,
) {
    if let Some(position) = centered_outer_position(window, width, height, monitor) {
        window.set_outer_position(position);
    }
}

/// Preserve automatic centering across an in-game resolution change only
/// while the window is still at its default position.
#[cfg(windows)]
pub fn window_is_centered(window: &crate::window::Window, monitor: Option<MonitorHandle>) -> bool {
    let size = window.inner_size();
    centered_outer_position(window, size.width, size.height, monitor)
        .is_some_and(|position| window.outer_position().is_ok_and(|outer| outer == position))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayError {
    MonitorQuery,
    ModeQuery,
    ModeChange(i32),
}

impl std::fmt::Display for DisplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MonitorQuery => f.write_str("could not query the selected monitor"),
            Self::ModeQuery => f.write_str("could not query the current display mode"),
            Self::ModeChange(code) => write!(f, "Windows rejected the display mode (code {code})"),
        }
    }
}

impl std::error::Error for DisplayError {}

/// Window-thread ownership of a temporary Windows display mode. Restores the
/// captured desktop timing on exit; no registry settings are changed.
#[derive(Default)]
pub struct FullscreenState {
    #[cfg(target_os = "windows")]
    mode: Option<platform::ScreenMode>,
}

impl FullscreenState {
    pub fn current_mode(&self) -> Option<VideoModeSpec> {
        #[cfg(target_os = "windows")]
        return self.mode.as_ref().map(platform::ScreenMode::spec);
        #[cfg(not(target_os = "windows"))]
        None
    }

    pub fn restore(&mut self) -> Result<(), DisplayError> {
        #[cfg(target_os = "windows")]
        if let Some(mode) = &mut self.mode {
            mode.set_active(false)?;
            self.mode = None;
        }
        Ok(())
    }

    pub fn set_focused(&mut self, focused: bool) -> Result<(), DisplayError> {
        #[cfg(target_os = "windows")]
        if let Some(mode) = &mut self.mode {
            mode.set_active(focused)?;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = focused;
        Ok(())
    }

    pub fn mode(
        &mut self,
        fullscreen_type: FullscreenType,
        width: u32,
        height: u32,
        refresh_rate_millihertz: u32,
        monitor: Option<MonitorHandle>,
        event_loop: &ActiveEventLoop,
    ) -> Result<Option<Fullscreen>, DisplayError> {
        self.restore()?;
        let monitor = monitor.or_else(|| event_loop.primary_monitor());
        #[cfg(target_os = "windows")]
        {
            if fullscreen_type == FullscreenType::Exclusive {
                let monitor = monitor.as_ref().ok_or(DisplayError::MonitorQuery)?;
                self.mode = Some(platform::ScreenMode::capture(monitor)?);
                if let Err(error) = self.mode.as_mut().expect("mode was captured").apply(
                    width,
                    height,
                    refresh_rate_millihertz,
                ) {
                    self.restore()?;
                    return Err(error);
                }
            }
            // Windows mode switching is owned above. Winit only manages the
            // fullscreen window, so it cannot replace an interlaced mode with
            // a deduplicated VideoModeHandle or assert on a rejected request.
            Ok(Some(Fullscreen::Borderless(monitor)))
        }
        #[cfg(not(target_os = "windows"))]
        Ok(fullscreen_mode(
            fullscreen_type,
            width,
            height,
            refresh_rate_millihertz,
            monitor,
        ))
    }
}

impl Drop for FullscreenState {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            warn!("Failed to restore desktop display mode: {error}");
        }
    }
}

/// X11's default policy follows ITGmania: highest rate, or nearest explicit rate.
#[cfg(not(target_os = "windows"))]
fn fullscreen_mode(
    fullscreen_type: FullscreenType,
    width: u32,
    height: u32,
    refresh_rate_millihertz: u32,
    monitor: Option<MonitorHandle>,
) -> Option<Fullscreen> {
    let mon = monitor;
    match fullscreen_type {
        FullscreenType::Exclusive => {
            if let Some(mon) = mon {
                let best_mode = mon
                    .video_modes()
                    .filter(|m| {
                        let sz = m.size();
                        sz.width == width && sz.height == height
                    })
                    .min_by_key(|mode| {
                        let rate = mode.refresh_rate_millihertz();
                        if refresh_rate_millihertz == 0 {
                            u32::MAX - rate
                        } else {
                            rate.abs_diff(refresh_rate_millihertz)
                        }
                    });
                if let Some(mode) = best_mode {
                    info!(
                        "Fullscreen: requesting EXCLUSIVE {}x{} @ {} mHz",
                        width,
                        height,
                        mode.refresh_rate_millihertz()
                    );
                    Some(Fullscreen::Exclusive(mode))
                } else {
                    warn!("No exact EXCLUSIVE mode {width}x{height}; using BORDERLESS.");
                    Some(Fullscreen::Borderless(Some(mon)))
                }
            } else {
                warn!("No primary monitor reported; using BORDERLESS fullscreen.");
                Some(Fullscreen::Borderless(None))
            }
        }
        FullscreenType::Borderless => Some(Fullscreen::Borderless(mon)),
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{DisplayError, DisplaySnapshot};
    use std::{
        io, mem,
        ptr::{null, null_mut},
    };
    use crate::win32::*;

    pub(super) struct ScreenMode {
        device: [u16; 32],
        desktop: DEVMODEW,
        fullscreen: DEVMODEW,
        active: bool,
    }

    impl ScreenMode {
        pub(super) fn spec(&self) -> super::VideoModeSpec {
            super::VideoModeSpec {
                width: self.fullscreen.dmPelsWidth,
                height: self.fullscreen.dmPelsHeight,
                refresh_rate_millihertz: self.fullscreen.dmDisplayFrequency.saturating_mul(1000),
            }
        }

        pub(super) fn capture(
            monitor: &crate::monitor::MonitorHandle,
        ) -> Result<Self, DisplayError> {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
            // SAFETY: The monitor handle comes from Win32; info is a properly
            // sized MONITORINFOEXW and remains writable throughout the call.
            if unsafe { GetMonitorInfoW(monitor.hmonitor() as HMONITOR, (&raw mut info).cast()) }
                == 0
            {
                return Err(DisplayError::MonitorQuery);
            }
            let desktop = current_mode(&info.szDevice)?;
            Ok(Self {
                device: info.szDevice,
                desktop,
                fullscreen: desktop,
                active: false,
            })
        }

        pub(super) fn apply(
            &mut self,
            width: u32,
            height: u32,
            rate: u32,
        ) -> Result<(), DisplayError> {
            let request = mode_request(width, height, rate);
            let selected = try_modes(request, self.desktop, |mode| {
                change_mode(&self.device, mode)
            })?;
            self.fullscreen = selected;
            self.active = true;
            // Capture the resolved native mode, including scan flags, for focus
            // restoration. Do not reconstruct it from the backend's reduced mode list.
            self.fullscreen = current_mode(&self.device)?;
            let mode = &self.fullscreen;
            let flags = mode.dmDisplayFlags;
            deadlib_log::info!(
                "Fullscreen: using EXCLUSIVE {}x{} @ {} Hz, display_flags=0x{:x} (requested {}x{} @ {} mHz)",
                mode.dmPelsWidth,
                mode.dmPelsHeight,
                mode.dmDisplayFrequency,
                flags,
                width,
                height,
                rate
            );
            Ok(())
        }

        pub(super) fn set_active(&mut self, active: bool) -> Result<(), DisplayError> {
            if self.active != active {
                let mode = if active {
                    &self.fullscreen
                } else {
                    &self.desktop
                };
                let result = change_mode(&self.device, mode);
                if result != DISP_CHANGE_SUCCESSFUL {
                    return Err(DisplayError::ModeChange(result));
                }
                self.active = active;
            }
            Ok(())
        }
    }

    fn current_mode(device: &[u16; 32]) -> Result<DEVMODEW, DisplayError> {
        let mut mode = DEVMODEW {
            dmSize: mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: device is the terminated name returned by GetMonitorInfoW;
        // mode is correctly sized writable storage, with no driver-extra bytes.
        if unsafe { EnumDisplaySettingsW(device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0 {
            Ok(mode)
        } else {
            Err(DisplayError::ModeQuery)
        }
    }

    fn change_mode(device: &[u16; 32], mode: &DEVMODEW) -> DISP_CHANGE {
        // SAFETY: device is terminated; mode is initialized and has the correct
        // size. The API only borrows both and does not update registry settings.
        unsafe {
            ChangeDisplaySettingsExW(device.as_ptr(), mode, null_mut(), CDS_FULLSCREEN, null())
        }
    }

    fn mode_request(width: u32, height: u32, rate: u32) -> DEVMODEW {
        let mut mode = DEVMODEW {
            dmSize: mem::size_of::<DEVMODEW>() as u16,
            dmPelsWidth: width,
            dmPelsHeight: height,
            dmBitsPerPel: 32,
            dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL,
            ..Default::default()
        };
        if rate != 0 {
            mode.dmDisplayFrequency = ((u64::from(rate) + 500) / 1000) as u32;
            mode.dmFields |= DM_DISPLAYFREQUENCY;
        }
        mode
    }

    /// Match ITGmania's Windows request/retry order, then recover the exact
    /// captured desktop timing if the requested resolution is rejected too.
    fn try_modes(
        mut request: DEVMODEW,
        desktop: DEVMODEW,
        mut apply: impl FnMut(&DEVMODEW) -> DISP_CHANGE,
    ) -> Result<DEVMODEW, DisplayError> {
        let mut result = apply(&request);
        if result != DISP_CHANGE_SUCCESSFUL && request.dmFields & DM_DISPLAYFREQUENCY != 0 {
            deadlib_log::warn!(
                "Fullscreen refresh {} Hz rejected ({}); retrying driver default",
                request.dmDisplayFrequency,
                result
            );
            request.dmFields &= !DM_DISPLAYFREQUENCY;
            request.dmDisplayFrequency = 0;
            result = apply(&request);
        }
        if result == DISP_CHANGE_SUCCESSFUL {
            return Ok(request);
        }
        deadlib_log::warn!(
            "Fullscreen {}x{} rejected ({}); restoring current desktop mode",
            request.dmPelsWidth,
            request.dmPelsHeight,
            result
        );
        result = apply(&desktop);
        if result == DISP_CHANGE_SUCCESSFUL {
            Ok(desktop)
        } else {
            Err(DisplayError::ModeChange(result))
        }
    }

    #[cfg(test)]
    mod mode_tests {
        use super::*;

        #[test]
        fn default_leaves_refresh_and_scan_choice_to_driver() {
            let request = mode_request(640, 480, 0);
            let mut calls = 0;
            let result = try_modes(request, DEVMODEW::default(), |mode| {
                calls += 1;
                assert_eq!((mode.dmPelsWidth, mode.dmPelsHeight), (640, 480));
                assert_eq!(mode.dmFields & DM_DISPLAYFREQUENCY, 0);
                assert_eq!(mode.dmFields & DM_DISPLAYFLAGS, 0);
                DISP_CHANGE_SUCCESSFUL
            });
            assert!(result.is_ok());
            assert_eq!(calls, 1);
        }

        #[test]
        fn rejected_explicit_rate_retries_default() {
            let mut calls = 0;
            let result = try_modes(
                mode_request(640, 480, 30_000),
                DEVMODEW::default(),
                |mode| {
                    calls += 1;
                    assert_eq!((mode.dmPelsWidth, mode.dmPelsHeight), (640, 480));
                    if calls == 1 {
                        assert_ne!(mode.dmFields & DM_DISPLAYFREQUENCY, 0);
                        assert_eq!(mode.dmDisplayFrequency, 30);
                        DISP_CHANGE_BADMODE
                    } else {
                        assert_eq!(mode.dmFields & DM_DISPLAYFREQUENCY, 0);
                        DISP_CHANGE_SUCCESSFUL
                    }
                },
            );
            assert!(result.is_ok());
            assert_eq!(calls, 2);
        }

        #[test]
        fn rejected_resolution_recovers_exact_interlaced_desktop() {
            let mut desktop = mode_request(640, 480, 30_000);
            desktop.dmFields |= DM_DISPLAYFLAGS;
            desktop.dmDisplayFlags = DM_INTERLACED;
            let mut calls = 0;
            let result = try_modes(mode_request(1920, 1080, 60_000), desktop, |mode| {
                calls += 1;
                if calls < 3 {
                    DISP_CHANGE_BADMODE
                } else {
                    assert_eq!((mode.dmPelsWidth, mode.dmPelsHeight), (640, 480));
                    assert_eq!(mode.dmDisplayFrequency, 30);
                    assert_ne!(mode.dmFields & DM_DISPLAYFLAGS, 0);
                    assert_eq!(mode.dmDisplayFlags, DM_INTERLACED);
                    DISP_CHANGE_SUCCESSFUL
                }
            });
            assert!(result.is_ok());
            assert_eq!(calls, 3);
        }

        #[test]
        fn failed_default_and_desktop_return_error() {
            let mut calls = 0;
            let result = try_modes(mode_request(640, 480, 0), DEVMODEW::default(), |_| {
                calls += 1;
                DISP_CHANGE_BADMODE
            });
            assert!(matches!(result, Err(DisplayError::ModeChange(-2))));
            assert_eq!(calls, 2);
        }
    }

    // SAFETY: Windows calls this callback synchronously during `EnumDisplayMonitors`; `state` is
    // the exact `Vec<HMONITOR>` pointer passed from `displays()` and remains valid for that call.
    unsafe extern "system" fn monitor_enum_proc(
        h_monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        state: LPARAM,
    ) -> BOOL {
        // SAFETY: `state` is created from `&mut handles as isize` in `displays()`,
        // and `EnumDisplayMonitors` does not outlive that call. The callback is
        // therefore allowed to cast it back to the original `Vec<HMONITOR>`.
        let monitors = unsafe { &mut *(state as *mut Vec<HMONITOR>) };
        monitors.push(h_monitor);
        1
    }

    fn utf16_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim().to_string()
    }

    fn friendly_name_from_config(monitor_info_ex: &MONITORINFOEXW) -> Option<String> {
        let mut path_count = 0;
        let mut mode_count = 0;
        // SAFETY: the Win32 API writes the path/mode counts into valid stack
        // locals passed by mutable pointer and does not retain those pointers.
        unsafe {
            if GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                &raw mut mode_count,
            ) != ERROR_SUCCESS
            {
                return None;
            }
        }

        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];

        // SAFETY: `paths` and `modes` are preallocated to the sizes requested by
        // `GetDisplayConfigBufferSizes`, and the API only writes into the provided
        // buffers for the duration of this call.
        unsafe {
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                paths.as_mut_ptr(),
                &raw mut mode_count,
                modes.as_mut_ptr(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                return None;
            }
        }

        paths.truncate(path_count as usize);
        for path in paths {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };

            // SAFETY: `source.header` is fully initialized with the struct size and
            // identifiers required by `DisplayConfigGetDeviceInfo`, and the API
            // writes only into this stack-allocated structure.
            unsafe {
                if DisplayConfigGetDeviceInfo(&raw mut source.header) != 0 {
                    continue;
                }
            }

            if source.viewGdiDeviceName != monitor_info_ex.szDevice {
                continue;
            }

            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };

            // SAFETY: `target.header` is fully initialized with the struct size and
            // identifiers required by `DisplayConfigGetDeviceInfo`, and the API
            // writes only into this stack-allocated structure.
            unsafe {
                if DisplayConfigGetDeviceInfo(&raw mut target.header) != 0 {
                    continue;
                }
            }

            let name = utf16_to_string(&target.monitorFriendlyDeviceName);
            if !name.is_empty() {
                return Some(name);
            }
        }

        None
    }

    fn device_string(monitor_info_ex: &MONITORINFOEXW) -> Option<String> {
        // SAFETY: `display_device` is initialized with its required `cb` size and
        // passed by mutable reference for the duration of the Win32 call only.
        unsafe {
            let mut display_device = DISPLAY_DEVICEW {
                cb: mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if EnumDisplayDevicesW(
                monitor_info_ex.szDevice.as_ptr(),
                0,
                &raw mut display_device,
                0,
            ) == 0
            {
                return None;
            }
            let name = utf16_to_string(&display_device.DeviceString);
            if name.is_empty() { None } else { Some(name) }
        }
    }

    fn monitor_snapshot(h_monitor: HMONITOR) -> Result<DisplaySnapshot, String> {
        let mut info_ex = MONITORINFOEXW::default();
        info_ex.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
        let ptr = &raw mut info_ex as *mut MONITORINFO;
        // SAFETY: `MONITORINFOEXW` begins with `MONITORINFO`, `cbSize` is set to
        // the concrete struct size, and `ptr` stays valid for the duration of the
        // API call.
        unsafe {
            if GetMonitorInfoW(h_monitor, ptr) == 0 {
                return Err(format!(
                    "GetMonitorInfoW failed: {:?}",
                    io::Error::last_os_error()
                ));
            }
        }

        let mut dev_mode = DEVMODEW {
            dmSize: mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: `dev_mode` has its required size field set and is passed by
        // mutable reference for the duration of the Win32 call only.
        unsafe {
            if EnumDisplaySettingsW(
                info_ex.szDevice.as_ptr(),
                ENUM_CURRENT_SETTINGS,
                &raw mut dev_mode,
            ) == 0
            {
                return Err(format!(
                    "EnumDisplaySettingsW failed: {:?}",
                    io::Error::last_os_error()
                ));
            }
        }

        let pos = dev_mode.dmPosition;
        let width = dev_mode.dmPelsWidth;
        let height = dev_mode.dmPelsHeight;

        let name = utf16_to_string(&info_ex.szDevice);
        let friendly_name = friendly_name_from_config(&info_ex)
            .or_else(|| device_string(&info_ex))
            .unwrap_or_else(|| format!("Unknown Display {h_monitor:?}"));

        Ok(DisplaySnapshot {
            x: pos.x,
            y: pos.y,
            width,
            height,
            name,
            friendly_name,
        })
    }

    pub fn displays() -> Result<Vec<DisplaySnapshot>, String> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        // SAFETY: the callback receives a pointer back to `handles`, which lives
        // until `EnumDisplayMonitors` returns. The API does not retain that state.
        unsafe {
            if EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(monitor_enum_proc),
                &raw mut handles as isize,
            ) == 0
            {
                return Err(format!(
                    "EnumDisplayMonitors failed: {:?}",
                    io::Error::last_os_error()
                ));
            }
        }

        let mut out = Vec::with_capacity(handles.len());
        for h in handles {
            if let Ok(snapshot) = monitor_snapshot(h) {
                out.push(snapshot);
            }
        }

        Ok(out)
    }
}
