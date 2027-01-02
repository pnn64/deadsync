//! Only the owner thread dispatches desktop events.
use super::*;
pub(super) const WAYLAND: i32 = 2;
const CLOSE: i32 = 0;
const SIZE: i32 = 1;
const FOCUS: i32 = 2;
const OCCLUDED: i32 = 3;
const REDRAW: i32 = 4;
const POSITION: i32 = 5;
const SCALE: i32 = 6;
const KEY: i32 = 7;
const SCREEN: i32 = 8;
const MINIMIZED: i32 = 9;
const OUTPUTS: i32 = 10;
const FULLSCREEN: i32 = 11;

const RESIZE: i32 = 0;
const MOVE: i32 = 1;
const MINIMIZE: i32 = 2;
const VISIBLE: i32 = 3;
const TRANSPARENT: i32 = 4;
const CURSOR: i32 = 5;
const MODE: i32 = 6;
#[cfg(not(target_os = "macos"))]
const FOCUS_BARE: i32 = 7;
pub(super) const PRESENT_FEEDBACK: i32 = 8;

#[repr(C)]
pub(super) struct Options {
    pub title: *const c_char,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub positioned: bool,
    pub resizable: bool,
    pub visible: bool,
    pub transparent: bool,
    pub low_dpi: bool,
    pub icon: *const u8,
    pub icon_width: u32,
    pub icon_height: u32,
    pub monitor: u64,
    pub mode: u64,
    pub fullscreen: i32,
}
#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub(super) struct Handles {
    pub owner: usize,
    pub display: usize,
    pub window: usize,
    pub visual: usize,
    pub screen: i32,
}

#[repr(C)]
pub(super) struct Api {
    open: unsafe extern "C" fn() -> usize,
    close: unsafe extern "C" fn(usize),
    outputs: unsafe extern "C" fn(usize, *mut c_void),
    pub create: unsafe extern "C" fn(usize, *const c_void, *const Options, *mut Handles) -> bool,
    pub destroy: unsafe extern "C" fn(usize),
    pub command: unsafe extern "C" fn(usize, i32, i64, i64, i64) -> bool,
    pub pump: unsafe extern "C" fn(usize, i32, i64) -> i32,
}
#[cfg(not(target_os = "macos"))]
mod unix;
#[cfg(not(target_os = "macos"))]
pub(crate) use unix::x11::output_name_for_index as x11_output_name_for_index;
#[cfg(not(target_os = "macos"))]
pub(super) use unix::x11::query as dw_x11_query;
#[cfg(target_os = "macos")]
mod appkit;
#[cfg(target_os = "macos")]
pub(super) use appkit::wake as dw_wake;

pub(super) fn main_thread() -> bool {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn gettid() -> i32;
        }
        unsafe { gettid() as u32 == std::process::id() }
    }
    #[cfg(not(target_os = "linux"))]
    {
        unsafe extern "C" {
            fn pthread_main_np() -> i32;
        }
        unsafe { pthread_main_np() != 0 }
    }
}
pub(super) struct Hub {
    pub wake: Arc<Wake>,
    // Renderer-held windows can drop concurrently after run_app returns.
    pub teardown: Mutex<()>,
    pub api: &'static Api,
    pub ptr: usize,
    pub kind: i32,
    pub monitors: Mutex<Vec<MonitorHandle>>,
    pub has_events: AtomicBool,
    pub events: Mutex<VecDeque<Event>>,
}
impl Hub {
    #[inline]
    pub(super) fn push_event(&self, event: Event) {
        let mut guard = self.events.lock().unwrap();
        guard.push_back(event);
        self.has_events.store(true, Release);
    }
    pub fn open(wake: Arc<Wake>) -> Result<Self, EventLoopError> {
        #[cfg(target_os = "macos")]
        let (kind, api) = (3, &appkit::API);
        #[cfg(not(target_os = "macos"))]
        let (kind, api) = {
            let set = |key| std::env::var_os(key).is_some_and(|s| !s.is_empty());
            if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
                (WAYLAND, &unix::wayland::API)
            } else if set("DISPLAY") {
                (1, &unix::x11::API)
            } else {
                return Err(EventLoopError(
                    "neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set.".into(),
                ));
            }
        };
        let ptr = unsafe { (api.open)() };
        if ptr == 0 {
            return Err(EventLoopError(format!(
                "Failed to connect to {}",
                match kind {
                    1 => "X11",
                    2 => "Wayland",
                    _ => "AppKit",
                }
            )));
        }
        let hub = Self {
            wake,
            teardown: Mutex::new(()),
            api,
            ptr,
            kind,
            monitors: Mutex::default(),
            has_events: AtomicBool::new(false),
            events: Mutex::default(),
        };
        hub.refresh();
        Ok(hub)
    }
    pub fn refresh(&self) {
        let mut monitors = Vec::<MonitorHandle>::new();
        // SAFETY: enumeration callbacks run synchronously with this exclusive borrow.
        unsafe {
            (self.api.outputs)(self.ptr, (&mut monitors as *mut Vec<MonitorHandle>).cast());
        }
        *self.monitors.lock().unwrap() = monitors;
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        unsafe {
            (self.api.close)(self.ptr);
        }
    }
}

unsafe extern "C" fn dw_output(
    list: *mut Vec<MonitorHandle>,
    id: u64,
    name: *const c_char,
    label: *const c_char,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    rate: u32,
    scale: f64,
    primary: bool,
) {
    let string = |s: *const c_char| {
        (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
    };
    let out = Monitor {
        id,
        name: string(name),
        label: string(label),
        position: PhysicalPosition::new(x, y),
        size: PhysicalSize::new(width as u32, height as u32),
        rate,
        scale,
        primary,
        modes: Vec::new(),
    };
    unsafe { &mut *list }.push(MonitorHandle(Arc::new(out)));
}
unsafe extern "C" fn dw_video(
    list: *mut Vec<MonitorHandle>,
    mode: u64,
    width: u32,
    height: u32,
    rate: u32,
) {
    let m = Arc::get_mut(&mut unsafe { &mut *list }.last_mut().unwrap().0).unwrap();
    m.modes.push(VideoModeHandle {
        monitor: m.id,
        id: mode,
        size: PhysicalSize::new(width, height),
        rate,
    });
}

pub(super) enum Event {
    Window(WindowId, WindowEvent<'static>),
    Text(WindowId, Option<KeyCode>, bool, bool, Text),
    Outputs,
    Command(WindowId, i32, i64, i64, i64),
}
pub(super) enum Text {
    None,
    Inline([u8; 32], u8),
    Long(String),
}
impl Text {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Inline(bytes, n) => std::str::from_utf8(&bytes[..*n as usize]).ok(),
            Self::Long(s) => Some(s),
        }
    }
    pub(super) fn new(s: &str) -> Self {
        if s.len() > 32 {
            return Self::Long(s.into());
        }
        let mut bytes = [0; 32];
        bytes[..s.len()].copy_from_slice(s.as_bytes());
        Self::Inline(bytes, s.len() as u8)
    }
}

// SAFETY: callbacks occur only while a strong window reference exists.
// No application code runs inside a native callback or while holding the queue.
unsafe extern "C" fn dw_event(state: *const State, kind: i32, a: i64, b: i64, text: *const c_char) {
    let w = unsafe { &*state };
    let event = match kind {
        CLOSE => WindowEvent::CloseRequested,
        SIZE => {
            let size = PhysicalSize::new(a as u32, b as u32);
            w.size.store(pack(size.width, size.height), Release);
            WindowEvent::Resized(size)
        }
        FOCUS => {
            w.focus.store(a != 0, Release);
            WindowEvent::Focused(a != 0)
        }
        OCCLUDED => WindowEvent::Occluded(a != 0),
        REDRAW => {
            w.redraw.store(true, Release);
            return;
        }
        POSITION => {
            w.pos.store(pack(a as u32, b as u32), Release);
            return;
        }
        SCALE => {
            w.scale.store((a as f64 / 120.).to_bits(), Release);
            return;
        }
        KEY => {
            let text = if text.is_null() {
                Text::None
            } else {
                unsafe { CStr::from_ptr(text) }
                    .to_str()
                    .map_or(Text::None, Text::new)
            };
            #[cfg(target_os = "macos")]
            let key = appkit_key(a);
            #[cfg(not(target_os = "macos"))]
            let key = KeyCode::from_evdev_code(a as u16);
            w.hub.push_event(Event::Text(
                w.id,
                key,
                b & 1 != 0,
                b & 2 != 0,
                text,
            ));
            return;
        }
        SCREEN => {
            if w.monitor.swap(a as u64, AcqRel) != a as u64 {
                *w.presentation.lock().unwrap() = None;
                w.presentation_seq.fetch_add(1, Release);
            }
            return;
        }
        MINIMIZED => {
            w.minimized.store(a != 0, Release);
            return;
        }
        OUTPUTS => {
            w.hub.push_event(Event::Outputs);
            return;
        }
        FULLSCREEN => {
            let mut mode = w.fullscreen.lock().unwrap();
            if a == 0 {
                *mode = None;
            } else if mode.is_none() {
                *mode = Some(Fullscreen::Borderless(None));
            }
            w.fullscreen_active.store(a != 0, Release);
            return;
        }
        _ => return,
    };
    w.hub.push_event(Event::Window(w.id, event));
}

#[cfg(not(target_os = "macos"))]
pub(super) unsafe fn dw_presentation(state: *const State, feedback: PresentationFeedback) {
    let w = unsafe { &*state };
    *w.presentation.lock().unwrap() = Some(feedback);
    w.presentation_seq.fetch_add(1, Release);
}

// Mapping compatible with winit 0.30.13 (Apache-2.0, see deadlib-platform/LICENSE-winit-APACHE).
// NSEvent.keyCode is an Apple virtual key code, distinct from IOHID usage.
// 0x80..=0x83 are synthesized for the four extended function characters.
#[cfg(target_os = "macos")]
fn appkit_key(code: i64) -> Option<KeyCode> {
    Some(match code {
        0x00 => KeyCode::KeyA,
        0x01 => KeyCode::KeyS,
        0x02 => KeyCode::KeyD,
        0x03 => KeyCode::KeyF,
        0x04 => KeyCode::KeyH,
        0x05 => KeyCode::KeyG,
        0x06 => KeyCode::KeyZ,
        0x07 => KeyCode::KeyX,
        0x08 => KeyCode::KeyC,
        0x09 => KeyCode::KeyV,
        0x0a => KeyCode::Backquote,
        0x0b => KeyCode::KeyB,
        0x0c => KeyCode::KeyQ,
        0x0d => KeyCode::KeyW,
        0x0e => KeyCode::KeyE,
        0x0f => KeyCode::KeyR,
        0x10 => KeyCode::KeyY,
        0x11 => KeyCode::KeyT,
        0x12 => KeyCode::Digit1,
        0x13 => KeyCode::Digit2,
        0x14 => KeyCode::Digit3,
        0x15 => KeyCode::Digit4,
        0x16 => KeyCode::Digit6,
        0x17 => KeyCode::Digit5,
        0x18 => KeyCode::Equal,
        0x19 => KeyCode::Digit9,
        0x1a => KeyCode::Digit7,
        0x1b => KeyCode::Minus,
        0x1c => KeyCode::Digit8,
        0x1d => KeyCode::Digit0,
        0x1e => KeyCode::BracketRight,
        0x1f => KeyCode::KeyO,
        0x20 => KeyCode::KeyU,
        0x21 => KeyCode::BracketLeft,
        0x22 => KeyCode::KeyI,
        0x23 => KeyCode::KeyP,
        0x24 => KeyCode::Enter,
        0x25 => KeyCode::KeyL,
        0x26 => KeyCode::KeyJ,
        0x27 => KeyCode::Quote,
        0x28 => KeyCode::KeyK,
        0x29 => KeyCode::Semicolon,
        0x2a => KeyCode::Backslash,
        0x2b => KeyCode::Comma,
        0x2c => KeyCode::Slash,
        0x2d => KeyCode::KeyN,
        0x2e => KeyCode::KeyM,
        0x2f => KeyCode::Period,
        0x30 => KeyCode::Tab,
        0x31 => KeyCode::Space,
        0x32 => KeyCode::Backquote,
        0x33 => KeyCode::Backspace,
        0x35 => KeyCode::Escape,
        0x36 => KeyCode::SuperRight,
        0x37 => KeyCode::SuperLeft,
        0x38 => KeyCode::ShiftLeft,
        0x39 => KeyCode::CapsLock,
        0x3a => KeyCode::AltLeft,
        0x3b => KeyCode::ControlLeft,
        0x3c => KeyCode::ShiftRight,
        0x3d => KeyCode::AltRight,
        0x3e => KeyCode::ControlRight,
        0x3f => KeyCode::Fn,
        0x40 => KeyCode::F17,
        0x41 => KeyCode::NumpadDecimal,
        0x43 => KeyCode::NumpadMultiply,
        0x45 => KeyCode::NumpadAdd,
        0x47 => KeyCode::NumLock,
        0x49 => KeyCode::AudioVolumeUp,
        0x4a => KeyCode::AudioVolumeDown,
        0x4b => KeyCode::NumpadDivide,
        0x4c => KeyCode::NumpadEnter,
        0x4e => KeyCode::NumpadSubtract,
        0x4f => KeyCode::F18,
        0x50 => KeyCode::F19,
        0x51 => KeyCode::NumpadEqual,
        0x52 => KeyCode::Numpad0,
        0x53 => KeyCode::Numpad1,
        0x54 => KeyCode::Numpad2,
        0x55 => KeyCode::Numpad3,
        0x56 => KeyCode::Numpad4,
        0x57 => KeyCode::Numpad5,
        0x58 => KeyCode::Numpad6,
        0x59 => KeyCode::Numpad7,
        0x5a => KeyCode::F20,
        0x5b => KeyCode::Numpad8,
        0x5c => KeyCode::Numpad9,
        0x5d => KeyCode::IntlYen,
        0x60 => KeyCode::F5,
        0x61 => KeyCode::F6,
        0x62 => KeyCode::F7,
        0x63 => KeyCode::F3,
        0x64 => KeyCode::F8,
        0x65 => KeyCode::F9,
        0x67 => KeyCode::F11,
        0x69 => KeyCode::F13,
        0x6a => KeyCode::F16,
        0x6b => KeyCode::F14,
        0x6d => KeyCode::F10,
        0x6f => KeyCode::F12,
        0x71 => KeyCode::F15,
        0x72 => KeyCode::Insert,
        0x73 => KeyCode::Home,
        0x74 => KeyCode::PageUp,
        0x75 => KeyCode::Delete,
        0x76 => KeyCode::F4,
        0x77 => KeyCode::End,
        0x78 => KeyCode::F2,
        0x79 => KeyCode::PageDown,
        0x7a => KeyCode::F1,
        0x7b => KeyCode::ArrowLeft,
        0x7c => KeyCode::ArrowRight,
        0x7d => KeyCode::ArrowDown,
        0x7e => KeyCode::ArrowUp,
        0x80 => KeyCode::F21,
        0x81 => KeyCode::F22,
        0x82 => KeyCode::F23,
        0x83 => KeyCode::F24,
        _ => return None,
    })
}
