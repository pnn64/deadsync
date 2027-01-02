use super::event_loop::{DESTROY_WINDOW, Event, Shared};
use super::{MonitorHandle, NotSupportedError, OsError, VideoModeHandle, dpi, keyboard, monitor};
use crate::dpi::{PhysicalPosition, PhysicalSize, Size};
use crate::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, Win32WindowHandle, WindowHandle, WindowsDisplayHandle,
};
use std::{
    fmt, mem,
    num::NonZeroIsize,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering},
    },
};
use crate::win32::*;

const CLASS: *const u16 = deadlib_platform::win32_wide!("DeadlibWindow");
// Every window uses the executable module registered for CLASS. Cache the
// existing lookup once per registration, without growing each Window.
static INSTANCE: AtomicIsize = AtomicIsize::new(0);
const ACTIVE: u8 = 1;
const FOCUSED: u8 = 2;
const FULL_FOCUS: u8 = ACTIVE | FOCUSED;
const OWNER_COMMAND: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(isize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fullscreen {
    Exclusive(VideoModeHandle),
    Borderless(Option<MonitorHandle>),
}

#[derive(Debug)]
pub struct BadIcon(String);
impl fmt::Display for BadIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BadIcon {}

#[derive(Debug)]
struct IconHandle(isize);
impl Drop for IconHandle {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0 as HICON) };
    }
}

#[derive(Clone, Debug)]
pub struct Icon(Arc<IconHandle>);
impl Icon {
    pub fn from_rgba(mut rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, BadIcon> {
        let pixels = (width as usize).checked_mul(height as usize);
        if pixels.and_then(|n| n.checked_mul(4)) != Some(rgba.len())
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || width == 0
            || height == 0
        {
            return Err(BadIcon("invalid icon RGBA dimensions".into()));
        }
        let mut mask = Vec::with_capacity(rgba.len() / 4);
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            mask.push(pixel[3].wrapping_sub(u8::MAX));
        }
        // Win32 reads word-aligned mask scanlines. In particular a 1x1
        // icon still requires two mask bytes, even with 32-bit alpha.
        let mask_bytes = (width as usize).div_ceil(16) * 2 * height as usize;
        mask.resize(mask.len().max(mask_bytes), 0);
        let handle = unsafe {
            CreateIcon(
                ptr::null_mut(),
                width as i32,
                height as i32,
                1,
                32,
                mask.as_ptr(),
                rgba.as_ptr(),
            )
        };
        if handle.is_null() {
            Err(BadIcon(std::io::Error::last_os_error().to_string()))
        } else {
            Ok(Self(Arc::new(IconHandle(handle as isize))))
        }
    }
}

#[derive(Clone, Debug)]
pub struct WindowAttributes {
    title: String,
    size: Size,
    position: Option<PhysicalPosition<i32>>,
    resizable: bool,
    transparent: bool,
    visible: bool,
    fullscreen: Option<Fullscreen>,
    icon: Option<Icon>,
}

impl WindowAttributes {
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
    pub fn with_inner_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
    pub fn with_position(mut self, position: PhysicalPosition<i32>) -> Self {
        self.position = Some(position);
        self
    }
    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
    pub fn with_transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }
    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
    pub fn with_fullscreen(mut self, fullscreen: Option<Fullscreen>) -> Self {
        self.fullscreen = fullscreen;
        self
    }
    pub fn with_window_icon(mut self, icon: Option<Icon>) -> Self {
        self.icon = icon;
        self
    }
}

struct SavedPlacement {
    placement: WINDOWPLACEMENT,
    style: u32,
    ex_style: u32,
}

#[derive(Default)]
struct FullscreenState {
    mode: Option<Fullscreen>,
    saved: Option<SavedPlacement>,
}

enum Command {
    Fullscreen(Option<Fullscreen>),
    Transparent(bool),
    Cursor(bool),
}

struct State {
    shared: Arc<Shared>,
    dpi: AtomicU32,
    focus: AtomicU8,
    cursor: AtomicBool,
    transparent: AtomicBool,
    modal: AtomicBool,
    redraw_requested: AtomicBool,
    fullscreen: Mutex<FullscreenState>,
    keyboard: Mutex<keyboard::Keyboard>,
    commands: Mutex<Vec<Command>>,
    _icon: Option<Icon>,
}

impl State {
    #[inline]
    fn emit(&self, hwnd: HWND, event: Event) {
        self.shared.emit(WindowId(hwnd as isize), event);
    }

    fn focus(&self, hwnd: HWND, flag: u8, enabled: bool) {
        let old = if enabled {
            self.focus.fetch_or(flag, Ordering::Relaxed)
        } else {
            self.focus.fetch_and(!flag, Ordering::Relaxed)
        };
        let new = if enabled { old | flag } else { old & !flag };
        if (old == FULL_FOCUS) != (new == FULL_FOCUS) {
            self.emit(hwnd, Event::Focus(new == FULL_FOCUS));
        }
    }

    fn command(&self, hwnd: HWND, command: Command) {
        if unsafe { GetCurrentThreadId() } == self.shared.owner {
            self.execute(hwnd, command);
        } else {
            self.commands.lock().unwrap().push(command);
            unsafe { PostMessageW(hwnd, OWNER_COMMAND, 0, 0) };
        }
    }

    fn execute(&self, hwnd: HWND, command: Command) {
        match command {
            Command::Fullscreen(mode) => self.change_fullscreen(hwnd, mode),
            Command::Cursor(visible) => {
                if self.cursor.swap(visible, Ordering::Relaxed) != visible {
                    let mut p = POINT::default();
                    unsafe {
                        if GetCursorPos(&mut p) != 0 && WindowFromPoint(p) == hwnd {
                            ScreenToClient(hwnd, &mut p);
                            let mut client = RECT::default();
                            if GetClientRect(hwnd, &mut client) != 0 && PtInRect(&client, p) != 0 {
                                SetCursor(if visible {
                                    LoadCursorW(ptr::null_mut(), IDC_ARROW)
                                } else {
                                    ptr::null_mut()
                                });
                            }
                        }
                    }
                }
            }
            Command::Transparent(transparent) => {
                if self.transparent.swap(transparent, Ordering::Relaxed) != transparent {
                    unsafe {
                        let region = if transparent {
                            CreateRectRgn(0, 0, -1, -1)
                        } else {
                            ptr::null_mut()
                        };
                        let blur = DWM_BLURBEHIND {
                            dwFlags: DWM_BB_ENABLE
                                | if transparent { DWM_BB_BLURREGION } else { 0 },
                            fEnable: transparent.into(),
                            hRgnBlur: region,
                            fTransitionOnMaximized: 0,
                        };
                        DwmEnableBlurBehindWindow(hwnd, &blur);
                        if !region.is_null() {
                            DeleteObject(region);
                        }
                    }
                }
            }
        }
    }

    fn change_fullscreen(&self, hwnd: HWND, mode: Option<Fullscreen>) {
        let old = {
            let mut state = self.fullscreen.lock().unwrap();
            if state.mode == mode {
                return;
            }
            if let (Some(Fullscreen::Borderless(Some(saved))), Some(Fullscreen::Borderless(None))) =
                (&state.mode, &mode)
            {
                if monitor::current(hwnd).as_ref() == Some(saved) {
                    return;
                }
            }
            let old = state.mode.clone();
            if old.is_none() && mode.is_some() {
                let mut placement: WINDOWPLACEMENT = unsafe { mem::zeroed() };
                placement.length = mem::size_of::<WINDOWPLACEMENT>() as u32;
                unsafe {
                    GetWindowPlacement(hwnd, &mut placement);
                    state.saved = Some(SavedPlacement {
                        placement,
                        style: GetWindowLongW(hwnd, GWL_STYLE) as u32,
                        ex_style: GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
                    });
                }
            }
            state.mode = mode.clone();
            old
        };
        if matches!(old, Some(Fullscreen::Exclusive(_))) {
            unsafe {
                ChangeDisplaySettingsExW(
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    CDS_FULLSCREEN,
                    ptr::null_mut(),
                )
            };
        }
        let monitor = match &mode {
            Some(Fullscreen::Exclusive(mode)) => {
                if let Some(info) = mode.monitor.info() {
                    let result = unsafe {
                        ChangeDisplaySettingsExW(
                            info.szDevice.as_ptr(),
                            &*mode.mode,
                            ptr::null_mut(),
                            CDS_FULLSCREEN,
                            ptr::null_mut(),
                        )
                    };
                    if result != DISP_CHANGE_SUCCESSFUL {
                        deadlib_log::warn!("Failed to apply exclusive window mode: {result}");
                    }
                }
                Some(mode.monitor.clone())
            }
            Some(Fullscreen::Borderless(monitor)) => {
                monitor.clone().or_else(|| monitor::current(hwnd))
            }
            None => None,
        };
        unsafe {
            if let Some(monitor) = monitor {
                if let Some(info) = monitor.info() {
                    let rect = info.monitorInfo.rcMonitor;
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    SetWindowLongW(
                        hwnd,
                        GWL_STYLE,
                        ((style & !WS_OVERLAPPEDWINDOW)
                            | if matches!(mode, Some(Fullscreen::Exclusive(_))) {
                                WS_POPUP
                            } else {
                                0
                            }) as i32,
                    );
                    SetWindowLongW(
                        hwnd,
                        GWL_EXSTYLE,
                        (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & !WS_EX_WINDOWEDGE) as i32,
                    );
                    super::taskbar::mark_fullscreen(hwnd, true);
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER
                            | SWP_FRAMECHANGED
                            | if IsWindowVisible(hwnd) == 0 {
                                SWP_NOACTIVATE
                            } else {
                                0
                            },
                    );
                }
            } else if mode.is_none() {
                let saved = self.fullscreen.lock().unwrap().saved.take();
                if let Some(saved) = saved {
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    let keep = WS_VISIBLE | WS_MINIMIZE | WS_MAXIMIZE;
                    SetWindowLongW(
                        hwnd,
                        GWL_STYLE,
                        ((saved.style & !keep) | (style & keep)) as i32,
                    );
                    SetWindowLongW(hwnd, GWL_EXSTYLE, saved.ex_style as i32);
                    super::taskbar::mark_fullscreen(hwnd, false);
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let mut placement = saved.placement;
                    if IsWindowVisible(hwnd) == 0 {
                        placement.showCmd = SW_HIDE as u32;
                    }
                    SetWindowPlacement(hwnd, &placement);
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
        }
    }
}

/// The native HWND remains owned until the final Window reference is dropped.
pub struct Window {
    hwnd: isize,
    state: Arc<State>,
}

impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Window").field("id", &self.id()).finish()
    }
}

impl Window {
    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes {
            title: "winit window".into(),
            size: PhysicalSize::new(800, 600).into(),
            position: None,
            resizable: true,
            transparent: false,
            visible: true,
            fullscreen: None,
            icon: None,
        }
    }

    pub(super) fn create(
        shared: &Arc<Shared>,
        attributes: WindowAttributes,
    ) -> Result<Self, OsError> {
        let monitor = attributes
            .position
            .and_then(|p| {
                monitor::from_raw(unsafe {
                    MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST)
                })
            })
            .or_else(monitor::primary);
        let dpi = monitor.as_ref().map_or(96, |m| dpi::monitor_dpi(m.raw()));
        let state = Arc::new(State {
            shared: shared.clone(),
            dpi: AtomicU32::new(dpi),
            focus: AtomicU8::new(0),
            cursor: AtomicBool::new(true),
            transparent: AtomicBool::new(false),
            modal: AtomicBool::new(false),
            redraw_requested: AtomicBool::new(false),
            fullscreen: Mutex::default(),
            keyboard: Mutex::default(),
            commands: Mutex::default(),
            _icon: attributes.icon,
        });
        let mut style =
            WS_CAPTION | WS_BORDER | WS_CLIPSIBLINGS | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        if attributes.resizable {
            style |= WS_SIZEBOX;
        }
        let ex_style = WS_EX_WINDOWEDGE | WS_EX_APPWINDOW;
        let (x, y) = attributes
            .position
            .map_or((CW_USEDEFAULT, CW_USEDEFAULT), |p| (p.x, p.y));
        let (width, height) =
            dpi::outer_size(dpi::physical(attributes.size, dpi), style, ex_style, dpi);
        let title: Vec<u16> = attributes.title.encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                CLASS,
                title.as_ptr(),
                style,
                x,
                y,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                INSTANCE.load(Ordering::Relaxed) as _,
                Arc::as_ptr(&state).cast(),
            )
        };
        if hwnd.is_null() {
            return Err(OsError::last());
        }
        let window = Self {
            hwnd: hwnd as isize,
            state,
        };
        let actual_dpi = dpi::window_dpi(hwnd);
        window.state.dpi.store(actual_dpi, Ordering::Relaxed);
        // A default-position window may be placed on a monitor with a
        // different DPI; adjust using the actual window's DPI before showing.
        let desired = dpi::physical(attributes.size, actual_dpi);
        if window.inner_size() != desired {
            window.request_inner_size(desired);
        }
        if let Some(icon) = &window.state._icon {
            unsafe {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon.0.0);
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon.0.0);
            }
        }
        if attributes.transparent {
            window.set_transparent(true);
        }
        if attributes.fullscreen.is_some() {
            window.set_fullscreen(attributes.fullscreen);
        }
        if attributes.visible {
            window.set_visible(true);
        }
        Ok(window)
    }

    #[inline]
    pub(super) fn raw(&self) -> HWND {
        self.hwnd as HWND
    }
    #[inline]
    pub fn id(&self) -> WindowId {
        WindowId(self.hwnd)
    }
    #[inline]
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        client_size(self.raw())
    }
    pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, NotSupportedError> {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(self.raw(), &mut rect) } != 0 {
            Ok(PhysicalPosition::new(rect.left, rect.top))
        } else {
            Err(NotSupportedError::last())
        }
    }
    pub(crate) fn outer_position_for_client(
        &self,
        target: PhysicalPosition<i32>,
        monitor_top: i32,
    ) -> PhysicalPosition<i32> {
        let Ok(outer) = self.outer_position() else {
            return target;
        };
        // Express the frame origin relative to the client area. This gives
        // the signed offset for the actual window style and monitor DPI.
        let mut offset = POINT {
            x: outer.x,
            y: outer.y,
        };
        if unsafe { ScreenToClient(self.raw(), &mut offset) } == 0 {
            return target;
        }
        client_to_outer_position(target, offset, monitor_top)
    }

    pub fn request_inner_size(&self, size: impl Into<Size>) -> Option<PhysicalSize<u32>> {
        let size = dpi::physical(size.into(), self.state.dpi.load(Ordering::Relaxed));
        let hwnd = self.raw();
        unsafe {
            let (w, h) = dpi::outer_size(
                size,
                GetWindowLongW(hwnd, GWL_STYLE) as u32,
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
                self.state.dpi.load(Ordering::Relaxed),
            );
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
            InvalidateRect(hwnd, ptr::null(), 0);
        }
        None
    }
    pub fn set_outer_position(&self, position: PhysicalPosition<i32>) {
        unsafe {
            SetWindowPos(
                self.raw(),
                ptr::null_mut(),
                position.x,
                position.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
            InvalidateRect(self.raw(), ptr::null(), 0);
        }
    }
    #[inline]
    pub fn scale_factor(&self) -> f64 {
        self.state.dpi.load(Ordering::Relaxed) as f64 / 96.0
    }
    #[inline]
    pub fn current_monitor(&self) -> Option<MonitorHandle> {
        monitor::current(self.raw())
    }
    #[inline]
    pub fn request_redraw(&self) {
        self.state.redraw_requested.store(true, Ordering::Relaxed);
        unsafe { RedrawWindow(self.raw(), ptr::null(), ptr::null_mut(), RDW_INTERNALPAINT) };
    }
    #[inline]
    pub fn has_focus(&self) -> bool {
        self.state.focus.load(Ordering::Relaxed) == FULL_FOCUS
    }
    #[inline]
    pub fn is_minimized(&self) -> Option<bool> {
        Some(unsafe { IsIconic(self.raw()) } != 0)
    }
    pub fn set_minimized(&self, minimized: bool) {
        if self.is_minimized() == Some(minimized) {
            return;
        }
        self.show(if minimized { SW_MINIMIZE } else { SW_RESTORE });
    }
    pub fn is_fullscreen(&self) -> bool {
        self.state.fullscreen.lock().unwrap().mode.is_some()
    }
    pub fn fullscreen(&self) -> Option<Fullscreen> {
        self.state.fullscreen.lock().unwrap().mode.clone()
    }
    pub fn set_fullscreen(&self, fullscreen: Option<Fullscreen>) {
        self.state
            .command(self.raw(), Command::Fullscreen(fullscreen));
    }
    fn show(&self, cmd: i32) {
        unsafe {
            if GetCurrentThreadId() == self.state.shared.owner {
                ShowWindow(self.raw(), cmd);
            } else {
                ShowWindowAsync(self.raw(), cmd);
            }
        }
    }
    pub fn set_visible(&self, visible: bool) {
        if (unsafe { IsWindowVisible(self.raw()) } != 0) != visible {
            let command = if visible { SW_SHOW } else { SW_HIDE };
            self.show(command);
            // STARTUPINFO can override the process's first ShowWindow call
            // (e.g. a hidden launcher). Explicit application visibility is
            // authoritative after the native window has been initialized.
            if unsafe { GetCurrentThreadId() } == self.state.shared.owner
                && (unsafe { IsWindowVisible(self.raw()) } != 0) != visible
            {
                self.show(command);
            }
        }
    }
    pub fn set_transparent(&self, transparent: bool) {
        self.state
            .command(self.raw(), Command::Transparent(transparent));
    }
    pub fn set_cursor_visible(&self, visible: bool) {
        self.state.command(self.raw(), Command::Cursor(visible));
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if GetCurrentThreadId() == self.state.shared.owner {
                DestroyWindow(self.raw());
            } else {
                PostMessageW(self.raw(), DESTROY_WINDOW, 0, 0);
            }
        }
    }
}

impl HasWindowHandle for Window {
    #[inline]
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let mut handle =
            Win32WindowHandle::new(NonZeroIsize::new(self.hwnd).ok_or(HandleError::Unavailable)?);
        handle.hinstance = NonZeroIsize::new(INSTANCE.load(Ordering::Relaxed));
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

impl HasDisplayHandle for Window {
    #[inline]
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new()))
        })
    }
}

pub(super) fn client_to_outer_position(
    target: PhysicalPosition<i32>,
    offset: POINT,
    monitor_top: i32,
) -> PhysicalPosition<i32> {
    // The side frame can extend past the edge without spilling the rendered
    // image onto another monitor. Keep the title bar reachable at the top.
    PhysicalPosition::new(
        target.x.saturating_add(offset.x),
        target.y.saturating_add(offset.y).max(monitor_top),
    )
}

fn client_size(hwnd: HWND) -> PhysicalSize<u32> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) };
    PhysicalSize::new(rect.right as u32, rect.bottom as u32)
}

pub(super) fn register_class() -> Result<(), OsError> {
    unsafe {
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(ptr::null()),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            lpszClassName: CLASS,
            ..mem::zeroed()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            Err(OsError::last())
        } else {
            // No other data is published with this process-wide value.
            INSTANCE.store(class.hInstance as isize, Ordering::Relaxed);
            Ok(())
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        unsafe {
            let state = (*(lp as *const CREATESTRUCTW))
                .lpCreateParams
                .cast::<State>();
            Arc::increment_strong_count(state);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize as _);
            dpi::enable_nonclient(hwnd);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
    }
    // Ignored messages do not touch Rust state (especially WM_MOUSEMOVE).
    if !matches!(
        msg,
        WM_NCDESTROY
            | DESTROY_WINDOW
            | OWNER_COMMAND
            | WM_CLOSE
            | WM_SIZE
            | WM_PAINT
            | WM_ERASEBKGND
            | WM_NCACTIVATE
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_SETCURSOR
            | WM_DPICHANGED
            | WM_WINDOWPOSCHANGING
            | WM_ENTERSIZEMOVE
            | WM_EXITSIZEMOVE
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_KEYUP
            | WM_SYSKEYUP
            | WM_CHAR
            | WM_SYSCHAR
            | WM_DEADCHAR
            | WM_SYSDEADCHAR
            | WM_SYSCOMMAND
    ) {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
    if raw.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // User callbacks can drop the last Window, so hold the state until this
    // invocation returns even if a nested WM_NCDESTROY removes the HWND owner.
    unsafe { Arc::increment_strong_count(raw) };
    let state = unsafe { Arc::from_raw(raw) };
    match msg {
        WM_NCDESTROY => {
            if matches!(
                state.fullscreen.lock().unwrap().mode,
                Some(Fullscreen::Exclusive(_))
            ) {
                unsafe {
                    ChangeDisplaySettingsExW(
                        ptr::null(),
                        ptr::null(),
                        ptr::null_mut(),
                        CDS_FULLSCREEN,
                        ptr::null_mut(),
                    )
                };
            }
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                Arc::decrement_strong_count(raw);
            }
        }
        DESTROY_WINDOW => {
            unsafe { DestroyWindow(hwnd) };
            return 0;
        }
        OWNER_COMMAND => {
            let commands = mem::take(&mut *state.commands.lock().unwrap());
            for command in commands {
                state.execute(hwnd, command);
            }
            return 0;
        }
        WM_CLOSE => {
            state.emit(hwnd, Event::Close);
            return 0;
        }
        WM_SIZE => {
            state.emit(
                hwnd,
                Event::Resize(PhysicalSize::new(
                    lp as u32 & 0xffff,
                    (lp as u32 >> 16) & 0xffff,
                )),
            );
            return 0;
        }
        WM_PAINT => {
            // Dispatch before paint validation, as the old event loop did:
            // presentation should not wait for the default window procedure.
            // A redraw requested during dispatch must be reissued after
            // validation. Atomic state avoids the old redraw mutex.
            let ready = state.shared.can_dispatch();
            state.redraw_requested.store(!ready, Ordering::Relaxed);
            if ready {
                state.emit(hwnd, Event::Redraw);
            }
            let result = unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            if state.redraw_requested.swap(false, Ordering::Relaxed) {
                unsafe { RedrawWindow(hwnd, ptr::null(), ptr::null_mut(), RDW_INTERNALPAINT) };
            }
            if ready && state.modal.load(Ordering::Relaxed) {
                state.shared.modal_wait();
            }
            return result;
        }
        WM_ERASEBKGND => return 1,
        WM_NCACTIVATE => state.focus(hwnd, ACTIVE, wp != 0),
        WM_SETFOCUS => {
            for event in keyboard::focus_events(true) {
                state.emit(hwnd, event);
            }
            state.focus(hwnd, FOCUSED, true);
            return 0;
        }
        WM_KILLFOCUS => {
            state.keyboard.lock().unwrap().reset();
            for event in keyboard::focus_events(false) {
                state.emit(hwnd, event);
            }
            state.focus(hwnd, FOCUSED, false);
            return 0;
        }
        WM_SETCURSOR if lp as u32 & 0xffff == HTCLIENT => {
            unsafe {
                SetCursor(if state.cursor.load(Ordering::Relaxed) {
                    LoadCursorW(ptr::null_mut(), IDC_ARROW)
                } else {
                    ptr::null_mut()
                })
            };
            return 1;
        }
        WM_DPICHANGED => {
            let new = (wp as u32 & 0xffff).max(1);
            let old = state.dpi.swap(new, Ordering::Relaxed);
            if old != new {
                let suggested = unsafe { *(lp as *const RECT) };
                let fullscreen = state.fullscreen.lock().unwrap().mode.is_some();
                let (w, h) = if fullscreen || unsafe { IsZoomed(hwnd) } != 0 {
                    (
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                    )
                } else {
                    let size = client_size(hwnd);
                    let scale = new as f64 / old as f64;
                    let size = PhysicalSize::new(
                        (size.width as f64 * scale).round() as u32,
                        (size.height as f64 * scale).round() as u32,
                    );
                    unsafe {
                        dpi::outer_size(
                            size,
                            GetWindowLongW(hwnd, GWL_STYLE) as u32,
                            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
                            new,
                        )
                    }
                };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        suggested.left,
                        suggested.top,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            return 0;
        }
        WM_WINDOWPOSCHANGING => {
            let mut fullscreen = state.fullscreen.lock().unwrap();
            if let Some(mode) = &mut fullscreen.mode {
                let pos = unsafe { &mut *(lp as *mut WINDOWPOS) };
                if pos.flags & (SWP_NOMOVE | SWP_NOSIZE) != (SWP_NOMOVE | SWP_NOSIZE) {
                    let mut current = RECT::default();
                    if pos.flags & (SWP_NOMOVE | SWP_NOSIZE) != 0 {
                        unsafe { GetWindowRect(hwnd, &mut current) };
                    }
                    let x = if pos.flags & SWP_NOMOVE == 0 {
                        pos.x
                    } else {
                        current.left
                    };
                    let y = if pos.flags & SWP_NOMOVE == 0 {
                        pos.y
                    } else {
                        current.top
                    };
                    let w = if pos.flags & SWP_NOSIZE == 0 {
                        pos.cx
                    } else {
                        current.right - current.left
                    };
                    let h = if pos.flags & SWP_NOSIZE == 0 {
                        pos.cy
                    } else {
                        current.bottom - current.top
                    };
                    let proposed = RECT {
                        left: x,
                        top: y,
                        right: x + w,
                        bottom: y + h,
                    };
                    let target = match mode {
                        Fullscreen::Exclusive(mode) => Some(mode.monitor.clone()),
                        Fullscreen::Borderless(saved) => {
                            let new = monitor::from_raw(unsafe {
                                MonitorFromRect(&proposed, MONITOR_DEFAULTTONULL)
                            });
                            if new.is_some() && *saved != new {
                                *saved = new.clone();
                                new
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(info) = target.and_then(|m| m.info()) {
                        let r = info.monitorInfo.rcMonitor;
                        pos.x = r.left;
                        pos.y = r.top;
                        pos.cx = r.right - r.left;
                        pos.cy = r.bottom - r.top;
                    }
                }
            }
            return 0;
        }
        WM_ENTERSIZEMOVE => state.modal.store(true, Ordering::Relaxed),
        WM_EXITSIZEMOVE => state.modal.store(false, Ordering::Relaxed),
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            if !(msg == WM_SYSKEYDOWN && wp == VK_F4 as usize) {
                let next = keyboard::next_message(hwnd);
                let event = state.keyboard.lock().unwrap().key(msg, wp, lp, next);
                if let Some(event) = event {
                    state.emit(hwnd, event);
                }
            }
            if msg != WM_SYSKEYDOWN {
                return 0;
            }
        }
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => {
            let next = keyboard::next_message(hwnd);
            let event = state.keyboard.lock().unwrap().character(msg, wp, next);
            if let Some(event) = event {
                state.emit(hwnd, event);
            }
            return 0;
        }
        WM_SYSCOMMAND
            if wp & 0xfff0 == SC_SCREENSAVE as usize
                && state.fullscreen.lock().unwrap().mode.is_some() =>
        {
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
