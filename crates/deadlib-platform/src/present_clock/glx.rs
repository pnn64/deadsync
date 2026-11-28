//! Vblanks from `GLX_SGI_video_sync`, for X11 displays whose vblanks the
//! kernel does not expose, such as NVIDIA's legacy driver on FreeBSD, which
//! has no `/dev/dri`.
//!
//! A thread with its own X connection and GLX context waits for each vblank
//! and stamps it on waking, so its stamps run late by its wake-up time.
//! It uses GLX 1.2 calls, which every GLX implementation offers. On
//! FreeBSD 14.3 with a GeForce GT 610 at 75 Hz, the driver's counter skipped
//! no vblank, and the stamps fell 0.6 us (5th percentile) to 10 us (90th)
//! after the earliest; the tracker places the grid at the earliest.
//!
//! libX11 and libGL load at run time, so a system without them only lacks
//! this source.

use super::{VblankGrid, VblankTracker};
use deadlib_os::dylib::Library;
use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::{Mutex, OnceLock};

deadlib_os::library_api! {
    /// libX11 entry points.
    #[allow(non_snake_case)]
    struct X11 {
        XOpenDisplay: fn(*const c_char) -> *mut c_void;
        XDefaultScreen: fn(*mut c_void) -> c_int;
        XRootWindow: fn(*mut c_void, c_int) -> c_ulong;
        XCreateColormap: fn(*mut c_void, c_ulong, *mut c_void, c_int) -> c_ulong;
        XCreateWindow: fn(
            *mut c_void,
            c_ulong,
            c_int,
            c_int,
            c_uint,
            c_uint,
            c_uint,
            c_int,
            c_uint,
            *mut c_void,
            c_ulong,
            *mut SetWindowAttributes,
        ) -> c_ulong;
        XCloseDisplay: fn(*mut c_void) -> c_int;
        XFree: fn(*mut c_void) -> c_int;
    }
}

deadlib_os::library_api! {
    /// libGL's GLX entry points.
    #[allow(non_snake_case)]
    struct Glx {
        glXQueryExtensionsString: fn(*mut c_void, c_int) -> *const c_char;
        glXChooseVisual: fn(*mut c_void, c_int, *const c_int) -> *mut VisualInfo;
        glXCreateContext: fn(*mut c_void, *mut VisualInfo, *mut c_void, c_int) -> *mut c_void;
        glXMakeCurrent: fn(*mut c_void, c_ulong, *mut c_void) -> c_int;
        glXGetProcAddress: fn(*const u8) -> *mut c_void;
    }
}

/// `int glXWaitVideoSyncSGI(int divisor, int remainder, unsigned int *count)`.
type WaitVideoSync = unsafe extern "C" fn(c_int, c_int, *mut c_uint) -> c_int;

/// Xlib's `XVisualInfo`.
#[repr(C)]
struct VisualInfo {
    visual: *mut c_void,
    visual_id: c_ulong,
    screen: c_int,
    depth: c_int,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    colormap_size: c_int,
    bits_per_rgb: c_int,
}

/// Xlib's `XSetWindowAttributes`.
#[repr(C)]
#[derive(Default)]
struct SetWindowAttributes {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    colormap: c_ulong,
    cursor: c_ulong,
}

const GLX_RGBA: c_int = 4;
const ALLOC_NONE: c_int = 0;
const INPUT_OUTPUT: c_uint = 1;
const CW_COLORMAP: c_ulong = 1 << 13;

/// Stamps from the waiting thread; `None` until it has two.
static VBLANKS: Mutex<Option<VblankTracker>> = Mutex::new(None);
/// Whether the waiting thread started.
static WAITING: OnceLock<bool> = OnceLock::new();

pub(super) fn vblank_grid() -> Option<VblankGrid> {
    if !*WAITING.get_or_init(start) {
        return None;
    }
    let vblanks = VBLANKS.lock().ok()?;
    vblanks.as_ref()?.grid(crate::host_time::now_nanos(), 0)
}

/// The waiting thread's tracker as it stands.
#[cfg(test)]
pub(super) fn tracker() -> Option<VblankTracker> {
    *VBLANKS.lock().ok()?
}

/// Starts the waiting thread in an X11 session. Under Wayland, XWayland's
/// GLX has no vblanks of its own to wait for.
fn start() -> bool {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    // A GLX context is current on one thread, so the thread makes its own.
    std::thread::Builder::new()
        .name("vblank-wait".into())
        .spawn(|| {
            if let Some(waiter) = Waiter::open() {
                waiter.run();
            }
        })
        .is_ok()
}

/// An X connection with a GLX context current on a 1x1 window that is never
/// mapped, which is all `glXWaitVideoSyncSGI` needs. NVIDIA's waits only
/// follow the display with a window current: with a pbuffer they return at
/// once with a zero count. The context is current on the thread that
/// opened it, the only one that can wait with it.
pub(super) struct Waiter {
    wait: WaitVideoSync,
    /// Keep the libraries the function pointers point into loaded.
    _x11: X11,
    _glx: Glx,
}

impl Waiter {
    pub(super) fn open() -> Option<Self> {
        // SAFETY: the field types are the libX11 and GLX prototypes.
        let x11 = unsafe { X11::load(Library::open(&["libX11.so.6", "libX11.so"]).ok()?) }.ok()?;
        // SAFETY: as above.
        let glx = unsafe { Glx::load(Library::open(&["libGL.so.1", "libGL.so"]).ok()?) }.ok()?;
        // SAFETY: a null name opens the display named by DISPLAY.
        let display = unsafe { (x11.XOpenDisplay)(std::ptr::null()) };
        if display.is_null() {
            return None;
        }
        // SAFETY: `display` is open; on failure it is closed before returning.
        let wait = unsafe { current_context(&x11, &glx, display) };
        if wait.is_none() {
            // SAFETY: `display` is open and nothing else uses it.
            unsafe { (x11.XCloseDisplay)(display) };
        }
        Some(Self {
            wait: wait?,
            _x11: x11,
            _glx: glx,
        })
    }

    /// Waits for one vblank; its count, and the host time on waking.
    pub(super) fn next(&self) -> Option<(c_uint, u64)> {
        let mut count = 0;
        // SAFETY: this thread holds the current context the wait needs.
        let status = unsafe { (self.wait)(1, 0, &mut count) };
        (status == 0).then(|| (count, crate::host_time::now_nanos()))
    }

    /// Feeds every vblank to [`VBLANKS`] for as long as the waits succeed.
    fn run(self) {
        // The first wait may return for a vblank already under way, so it
        // only sets the count to follow on from.
        let Some((mut last, _)) = self.next() else {
            return;
        };
        while let Some((count, at_ns)) = self.next() {
            if count == last {
                // With no display lit, as when a KVM switches away, NVIDIA's
                // waits return at once with an unchanged count.
                std::thread::sleep(std::time::Duration::from_millis(250));
                continue;
            }
            last = count;
            let Ok(mut vblanks) = VBLANKS.lock() else {
                return;
            };
            match vblanks.as_mut() {
                Some(vblanks) => vblanks.observe(at_ns, Some(count), 0),
                None => *vblanks = Some(VblankTracker::after_waking(at_ns, Some(count))),
            }
        }
    }
}

/// Makes a GLX context current on a 1x1 window that is never mapped and
/// returns `glXWaitVideoSyncSGI`, if the display offers it.
///
/// # Safety
///
/// `display` must be an open X connection used by this thread alone.
unsafe fn current_context(x11: &X11, glx: &Glx, display: *mut c_void) -> Option<WaitVideoSync> {
    // SAFETY: `display` is open.
    let screen = unsafe { (x11.XDefaultScreen)(display) };
    // SAFETY: as above; the result is null or a NUL-terminated string.
    let extensions = unsafe { (glx.glXQueryExtensionsString)(display, screen) };
    if extensions.is_null() {
        return None;
    }
    // SAFETY: checked non-null above.
    let extensions = unsafe { CStr::from_ptr(extensions) }.to_bytes();
    if !extensions
        .split(|&byte| byte == b' ')
        .any(|name| name == b"GLX_SGI_video_sync")
    {
        return None;
    }
    let visual_attributes = [GLX_RGBA, 0];
    // SAFETY: the attribute list is zero-terminated.
    let info = unsafe { (glx.glXChooseVisual)(display, screen, visual_attributes.as_ptr()) };
    if info.is_null() {
        return None;
    }
    // SAFETY: a non-null result is one XVisualInfo, read and then freed.
    let (visual, depth) = unsafe { ((*info).visual, (*info).depth) };
    // SAFETY: `info` is this display's visual; no sharing, direct rendering
    // where available.
    let context = unsafe { (glx.glXCreateContext)(display, info, std::ptr::null_mut(), 1) };
    // SAFETY: glXChooseVisual's result is released with XFree.
    unsafe { (x11.XFree)(info.cast()) };
    if context.is_null() {
        return None;
    }
    // SAFETY: `display` is open and `screen` is its default screen.
    let root = unsafe { (x11.XRootWindow)(display, screen) };
    let mut attributes = SetWindowAttributes {
        // SAFETY: `visual` belongs to this screen.
        colormap: unsafe { (x11.XCreateColormap)(display, root, visual, ALLOC_NONE) },
        ..SetWindowAttributes::default()
    };
    // SAFETY: the window takes the visual and depth GLX chose, with the
    // matching colormap; it is never mapped.
    let window = unsafe {
        (x11.XCreateWindow)(
            display,
            root,
            0,
            0,
            1,
            1,
            0,
            depth,
            INPUT_OUTPUT,
            visual,
            CW_COLORMAP,
            &mut attributes,
        )
    };
    // SAFETY: the window and context share the visual and this display.
    if window == 0 || unsafe { (glx.glXMakeCurrent)(display, window, context) } == 0 {
        return None;
    }
    // SAFETY: the name is NUL-terminated.
    let wait = unsafe { (glx.glXGetProcAddress)(c"glXWaitVideoSyncSGI".as_ptr().cast()) };
    // SAFETY: a non-null address is glXWaitVideoSyncSGI, which has this type.
    (!wait.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, WaitVideoSync>(wait) })
}
