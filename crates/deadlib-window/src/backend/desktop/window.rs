use super::*;
use crate::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::ptr::NonNull;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(u64);
#[derive(Debug)]
pub(super) struct Monitor {
    pub id: u64,
    pub name: Option<String>,
    pub label: Option<String>,
    pub size: PhysicalSize<u32>,
    pub position: PhysicalPosition<i32>,
    pub rate: u32,
    pub scale: f64,
    pub primary: bool,
    pub modes: Vec<VideoModeHandle>,
}
#[derive(Clone, Debug)]
pub struct MonitorHandle(pub(super) Arc<Monitor>);
impl PartialEq for MonitorHandle {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}
impl Eq for MonitorHandle {}
impl MonitorHandle {
    pub fn name(&self) -> Option<String> {
        self.0.name.clone()
    }
    pub(crate) fn label(&self) -> Option<String> {
        self.0.label.clone().or_else(|| self.name())
    }
    pub fn size(&self) -> PhysicalSize<u32> {
        self.0.size
    }
    pub fn position(&self) -> PhysicalPosition<i32> {
        self.0.position
    }
    pub fn refresh_rate_millihertz(&self) -> Option<u32> {
        (self.0.rate != 0).then_some(self.0.rate)
    }
    pub fn video_modes(&self) -> impl Iterator<Item = VideoModeHandle> {
        let m = self.0.clone();
        (0..m.modes.len()).map(move |i| m.modes[i].clone())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoModeHandle {
    pub(super) monitor: u64,
    pub(super) id: u64,
    pub(super) size: PhysicalSize<u32>,
    pub(super) rate: u32,
}
impl VideoModeHandle {
    pub fn size(&self) -> PhysicalSize<u32> {
        self.size
    }
    pub fn refresh_rate_millihertz(&self) -> u32 {
        self.rate
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fullscreen {
    Exclusive(VideoModeHandle),
    Borderless(Option<MonitorHandle>),
}

// Wayland lets the client request an output, but the compositor owns its
// video mode. Resolve before caching or comparing fullscreen state so both
// creation and runtime changes use the same effective mode.
pub(super) fn resolve_fullscreen(
    kind: i32,
    requested: Option<Fullscreen>,
    monitors: &[MonitorHandle],
) -> Option<Fullscreen> {
    if kind == WAYLAND
        && let Some(Fullscreen::Exclusive(mode)) = requested
    {
        let output = monitors.iter().find(|m| m.0.id == mode.monitor).cloned();
        deadlib_log::info!("Wayland uses borderless fullscreen for exclusive requests");
        return Some(Fullscreen::Borderless(output));
    }
    requested
}

fn mode_fields(mode: &Option<Fullscreen>) -> (i32, u64, u64) {
    match mode {
        None => (0, 0, 0),
        Some(Fullscreen::Borderless(m)) => (1, m.as_ref().map_or(0, |m| m.0.id), 0),
        Some(Fullscreen::Exclusive(m)) => (2, m.monitor, m.id),
    }
}
#[derive(Clone, Debug)]
pub struct Icon {
    rgba: Arc<[u8]>,
    width: u32,
    height: u32,
}
impl Icon {
    pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, BadIcon> {
        let bytes = rgba.len();
        if !bytes.is_multiple_of(4) {
            return Err(BadIcon(format!(
                "The length of the \x60rgba\x60 argument ({bytes}) isn't divisible by 4, making it impossible to interpret as 32bpp RGBA pixels."
            )));
        }
        let count = bytes / 4;
        let expected = u64::from(width) * u64::from(height);
        if count as u64 != expected {
            return Err(BadIcon(format!(
                "The specified dimensions ({width}x{height}) don't match the number of pixels supplied by the \x60rgba\x60 argument ({count}). For those dimensions, the expected pixel count is {expected}."
            )));
        }
        Ok(Self {
            rgba: rgba.into(),
            width,
            height,
        })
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
    low_dpi: bool,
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
    pub fn with_position(mut self, p: PhysicalPosition<i32>) -> Self {
        self.position = Some(p);
        self
    }
    pub fn with_resizable(mut self, v: bool) -> Self {
        self.resizable = v;
        self
    }
    pub fn with_transparent(mut self, v: bool) -> Self {
        self.transparent = v;
        self
    }
    pub fn with_visible(mut self, v: bool) -> Self {
        self.visible = v;
        self
    }
    pub fn with_fullscreen(mut self, m: Option<Fullscreen>) -> Self {
        self.fullscreen = m;
        self
    }
    pub fn with_window_icon(mut self, i: Option<Icon>) -> Self {
        self.icon = i;
        self
    }
    #[cfg(target_os = "macos")]
    pub fn with_disallow_hidpi(mut self, v: bool) -> Self {
        self.low_dpi = v;
        self
    }
}
pub(super) fn pack(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}
fn physical(s: Size, scale: f64) -> PhysicalSize<u32> {
    match s {
        Size::Physical(p) => p,
        Size::Logical(l) => PhysicalSize::new(
            (l.width * scale).round() as u32,
            (l.height * scale).round() as u32,
        ),
    }
}

pub(super) struct State {
    pub id: WindowId,
    pub hub: Arc<Hub>,
    owner: OnceLock<usize>,
    pub size: AtomicU64,
    pub pos: AtomicU64,
    pub scale: AtomicU64,
    pub monitor: AtomicU64,
    pub live: AtomicBool,
    pub redraw: AtomicBool,
    pub focus: AtomicBool,
    pub minimized: AtomicBool,
    pub fullscreen_active: AtomicBool,
    pub fullscreen: Mutex<Option<Fullscreen>>,
    pub presentation_seq: AtomicU64,
    pub presentation: Mutex<Option<PresentationFeedback>>,
}
impl State {
    pub(super) fn apply(&self, cmd: i32, a: i64, b: i64, c: i64) -> bool {
        let _guard = self.hub.teardown.lock().unwrap();
        // SAFETY: only called on the owner thread, before destroy.
        unsafe { (self.hub.api.command)(*self.owner.get().unwrap(), cmd, a, b, c) }
    }
    fn command(&self, cmd: i32, a: i64, b: i64, c: i64) -> bool {
        if thread::current().id() == self.hub.wake.owner {
            return self.apply(cmd, a, b, c);
        }
        self.hub.push_event(Event::Command(self.id, cmd, a, b, c));
        self.hub.wake.signal();
        false
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(&owner) = self.owner.get() {
            let _guard = self.hub.teardown.lock().unwrap();
            // The display is retained by this record until native teardown finishes.
            unsafe {
                (self.hub.api.destroy)(owner);
            }
        }
    }
}
impl Core {
    pub(super) fn create(&self, mut attrs: WindowAttributes) -> Result<Window, OsError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let hub = &self.hub;
        let p = attrs.position.unwrap_or_default();
        let (fullscreen, monitor, mode, scale) = {
            let ms = hub.monitors.lock().unwrap();
            attrs.fullscreen = resolve_fullscreen(hub.kind, attrs.fullscreen, &ms);
            let (fullscreen, monitor, mode) = mode_fields(&attrs.fullscreen);
            let scale = if attrs.low_dpi || hub.kind == WAYLAND {
                1.
            } else {
                ms.iter()
                    .find(|m| m.0.id == monitor)
                    .or_else(|| ms.iter().find(|m| m.0.primary))
                    .or_else(|| ms.first())
                    .map_or(1., |m| m.0.scale)
            };
            (fullscreen, monitor, mode, scale)
        };
        let size = physical(attrs.size, scale);
        let title =
            CString::new(attrs.title).map_err(|_| OsError("Window title contains NUL".into()))?;
        let (icon, icon_width, icon_height) =
            attrs.icon.as_ref().map_or((std::ptr::null(), 0, 0), |i| {
                (i.rgba.as_ptr(), i.width, i.height)
            });
        let options = Options {
            title: title.as_ptr(),
            x: p.x,
            y: p.y,
            width: size.width.max(1),
            height: size.height.max(1),
            positioned: attrs.position.is_some(),
            resizable: attrs.resizable,
            visible: attrs.visible,
            transparent: attrs.transparent,
            low_dpi: attrs.low_dpi,
            icon,
            icon_width,
            icon_height,
            monitor,
            mode,
            fullscreen,
        };
        let state = Arc::new(State {
            id: WindowId(NEXT.fetch_add(1, Relaxed)),
            hub: hub.clone(),
            owner: OnceLock::new(),
            size: AtomicU64::new(pack(size.width, size.height)),
            pos: AtomicU64::new(pack(p.x as u32, p.y as u32)),
            scale: AtomicU64::new(scale.to_bits()),
            monitor: AtomicU64::new(monitor),
            live: AtomicBool::new(true),
            redraw: AtomicBool::new(true),
            focus: AtomicBool::new(false),
            minimized: AtomicBool::new(false),
            fullscreen_active: AtomicBool::new(attrs.fullscreen.is_some()),
            fullscreen: Mutex::new(attrs.fullscreen),
            presentation_seq: AtomicU64::new(0),
            presentation: Mutex::new(None),
        });
        let mut handles = Handles::default();
        // SAFETY: the record has a stable address. Options and title/icon
        // buffers are borrowed only during creation.
        if !unsafe { (hub.api.create)(hub.ptr, Arc::as_ptr(&state).cast(), &options, &mut handles) }
        {
            return Err(OsError("Failed to create a desktop window".into()));
        }
        state.owner.set(handles.owner).unwrap();
        let raw = RendererHandles::new(&handles)
            .ok_or_else(|| OsError("Invalid native renderer handle".into()))?;
        self.windows.borrow_mut().push(state.clone());
        Ok(Window(state, raw, hub.kind))
    }
}
// Cache the immutable renderer handles inline for per-frame borrowing.
pub struct Window(Arc<State>, RendererHandles, i32);
impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Window").field("id", &self.id()).finish()
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.0.live.store(false, SeqCst);
        self.0.hub.wake.signal();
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
            low_dpi: false,
        }
    }
    pub fn id(&self) -> WindowId {
        self.0.id
    }
    #[cfg(not(target_os = "macos"))]
    #[inline]
    fn query(&self, field: i32) -> u64 {
        // SAFETY: the Window keeps the XID, its display and the native
        // record alive. These XCB queries can also run on render threads.
        unsafe { dw_x11_query(*self.0.owner.get().unwrap(), field) }
    }
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        #[cfg(not(target_os = "macos"))]
        if self.2 == 1 {
            let v = self.query(1);
            return PhysicalSize::new((v >> 32) as u32, v as u32);
        }
        let v = self.0.size.load(Acquire);
        PhysicalSize::new((v >> 32) as u32, v as u32)
    }
    #[inline]
    pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, NotSupportedError> {
        if self.2 == WAYLAND {
            return Err(NotSupportedError);
        }
        #[cfg(target_os = "macos")]
        let v = self.0.pos.load(Acquire);
        #[cfg(not(target_os = "macos"))]
        let v = self.query(5);
        Ok(PhysicalPosition::new((v >> 32) as i32, v as i32))
    }
    pub fn request_inner_size(&self, size: impl Into<Size>) -> Option<PhysicalSize<u32>> {
        let p = physical(size.into(), self.scale_factor());
        self.0
            .command(0, p.width.max(1).into(), p.height.max(1).into(), 0)
            .then(|| self.inner_size())
    }
    pub fn set_outer_position(&self, p: PhysicalPosition<i32>) {
        self.0.command(1, p.x.into(), p.y.into(), 0);
    }
    pub fn scale_factor(&self) -> f64 {
        f64::from_bits(self.0.scale.load(Acquire))
    }
    pub fn current_monitor(&self) -> Option<MonitorHandle> {
        let id = self.0.monitor.load(Acquire);
        if self.2 == WAYLAND && id == 0 {
            return None;
        }
        let ms = self.0.hub.monitors.lock().unwrap();
        // A single output is both the only possible match and the fallback.
        if let [only] = ms.as_slice() {
            return Some(only.clone());
        }
        ms.iter()
            .find(|m| m.0.id == id)
            .or_else(|| ms.first())
            .cloned()
    }
    #[inline]
    pub fn request_redraw(&self) {
        if !self.0.redraw.load(Relaxed) && !self.0.redraw.swap(true, SeqCst) {
            self.0.hub.wake.signal();
        }
    }
    pub fn has_focus(&self) -> bool {
        self.0.focus.load(Acquire)
    }
    pub fn is_minimized(&self) -> Option<bool> {
        #[cfg(target_os = "macos")]
        {
            Some(self.0.minimized.load(Acquire))
        }
        #[cfg(not(target_os = "macos"))]
        {
            (self.2 != WAYLAND).then(|| self.query(9) != 0)
        }
    }
    pub fn set_minimized(&self, v: bool) {
        self.0.command(2, v.into(), 0, 0);
    }
    #[inline]
    pub fn is_fullscreen(&self) -> bool {
        self.0.fullscreen_active.load(Acquire)
    }
    pub fn fullscreen(&self) -> Option<Fullscreen> {
        self.0.fullscreen.lock().unwrap().clone()
    }
    pub fn set_fullscreen(&self, m: Option<Fullscreen>) {
        let m = resolve_fullscreen(self.2, m, &self.0.hub.monitors.lock().unwrap());
        let (kind, screen, mode) = mode_fields(&m);
        {
            let mut f = self.0.fullscreen.lock().unwrap();
            if *f == m {
                return;
            }
            self.0.fullscreen_active.store(m.is_some(), Release);
            *f = m;
        }
        self.0.command(6, kind.into(), screen as i64, mode as i64);
    }
    pub fn set_visible(&self, v: bool) {
        self.0.command(3, v.into(), 0, 0);
    }
    pub fn set_transparent(&self, v: bool) {
        self.0.command(4, v.into(), 0, 0);
    }
    pub fn set_cursor_visible(&self, v: bool) {
        self.0.command(5, v.into(), 0, 0);
    }
    pub fn supports_presentation_feedback(&self) -> bool {
        self.2 == WAYLAND && self.0.command(PRESENT_FEEDBACK, 1, 0, 0)
    }
    pub fn request_presentation_feedback(&self) -> bool {
        self.2 == WAYLAND && self.0.command(PRESENT_FEEDBACK, 0, 0, 0)
    }
    #[inline]
    pub(super) fn request_presentation_feedback_at(&self, now_ns: u64) -> bool {
        self.2 == WAYLAND && self.0.command(PRESENT_FEEDBACK, 0, now_ns as i64, 0)
    }
    #[inline]
    pub(super) fn presentation_seq(&self) -> u64 {
        self.0.presentation_seq.load(Acquire)
    }
    pub fn latest_presentation_feedback(&self) -> Option<PresentationFeedback> {
        if self.2 != WAYLAND {
            return None;
        }
        *self.0.presentation.lock().unwrap()
    }
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn focus_unmanaged(&self) -> bool {
        self.0.command(7, 0, 0, 0)
    }
    #[cfg(test)]
    pub(super) fn raw_owner(&self) -> usize {
        *self.0.owner.get().unwrap()
    }
}

// Existing renderer API. Validate the pair once, while both owner references
// are live. Each borrow below is tied to the Window that retains the State.
use std::num::NonZeroUsize;
struct RendererHandles {
    window: NonZeroUsize,
    #[cfg(not(target_os = "macos"))]
    display: NonZeroUsize,
    #[cfg(not(target_os = "macos"))]
    visual: usize,
    #[cfg(not(target_os = "macos"))]
    screen: i32,
}
impl RendererHandles {
    fn new(h: &Handles) -> Option<Self> {
        Some(Self {
            window: NonZeroUsize::new(h.window)?,
            #[cfg(not(target_os = "macos"))]
            display: NonZeroUsize::new(h.display)?,
            #[cfg(not(target_os = "macos"))]
            visual: h.visual,
            #[cfg(not(target_os = "macos"))]
            screen: h.screen,
        })
    }
}
#[inline]
fn address(value: NonZeroUsize) -> NonNull<c_void> {
    NonNull::new(value.get() as *mut c_void).unwrap()
}
impl HasWindowHandle for Window {
    #[inline]
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        use crate::raw_window_handle::*;
        let h = &self.1;
        #[cfg(target_os = "macos")]
        let raw = {
            if !main_thread() {
                return Err(HandleError::Unavailable);
            }
            RawWindowHandle::AppKit(AppKitWindowHandle::new(address(h.window)))
        };
        #[cfg(not(target_os = "macos"))]
        let raw = if self.2 == WAYLAND {
            RawWindowHandle::Wayland(WaylandWindowHandle::new(address(h.window)))
        } else {
            let mut x = XlibWindowHandle::new(h.window.get() as _);
            x.visual_id = h.visual as _;
            RawWindowHandle::Xlib(x)
        };
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}
impl HasDisplayHandle for Window {
    #[inline]
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        use crate::raw_window_handle::*;
        #[cfg(target_os = "macos")]
        let raw = RawDisplayHandle::AppKit(AppKitDisplayHandle::new());
        #[cfg(not(target_os = "macos"))]
        let raw = if self.2 == WAYLAND {
            RawDisplayHandle::Wayland(WaylandDisplayHandle::new(address(self.1.display)))
        } else {
            RawDisplayHandle::Xlib(XlibDisplayHandle::new(
                Some(address(self.1.display)),
                self.1.screen,
            ))
        };
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}
