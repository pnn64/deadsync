//! EGL desktop GL and GLES 3 on X11 and Wayland.
//! Only the window-surface path is needed; driver entry points are resolved
//! once, and the render thread owns the current API and context.
#![allow(non_snake_case)]
use deadlib_os::dylib::Library;
use deadlib_window::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use deadlib_window::window::Window;
use std::{
    error::Error,
    ffi::{CStr, c_char, c_ulong, c_void},
    io, ptr,
    sync::{Arc, OnceLock},
};

type Handle = *mut c_void;
const NONE: i32 = 0x3038;
const EXTENSIONS: i32 = 0x3055;
const TRACK_REFERENCES: i32 = 0x3352;
const BAD_ATTRIBUTE: i32 = 0x3004;
const OPENGL: u32 = 0x30a2;
const GLES: u32 = 0x30a0;

#[derive(Clone, Copy)]
enum Profile {
    Core,
    Es,
    Compatibility,
}
impl Profile {
    fn api(self) -> u32 {
        match self {
            Self::Es => GLES,
            _ => OPENGL,
        }
    }
}

deadlib_os::library_api! {
    struct Egl {
        eglGetDisplay: fn(Handle) -> Handle;
        eglInitialize: fn(Handle, *mut i32, *mut i32) -> u32;
        eglTerminate: fn(Handle) -> u32;
        eglGetError: fn() -> i32;
        eglQueryString: fn(Handle, i32) -> *const c_char;
        eglGetProcAddress: fn(*const c_char) -> *const c_void;
        eglChooseConfig: fn(Handle, *const i32, *mut Handle, i32, *mut i32) -> u32;
        eglGetConfigAttrib: fn(Handle, Handle, i32, *mut i32) -> u32;
        eglBindAPI: fn(u32) -> u32;
        eglCreateContext: fn(Handle, Handle, Handle, *const i32) -> Handle;
        eglDestroyContext: fn(Handle, Handle) -> u32;
        eglCreateWindowSurface: fn(Handle, Handle, Handle, *const i32) -> Handle;
        eglDestroySurface: fn(Handle, Handle) -> u32;
        eglMakeCurrent: fn(Handle, Handle, Handle, Handle) -> u32;
        eglGetCurrentContext: fn() -> Handle;
        eglSwapBuffers: fn(Handle, Handle) -> u32;
        eglSwapInterval: fn(Handle, i32) -> u32;
        #[optional] eglGetPlatformDisplay: fn(u32, Handle, *const isize) -> Handle;
        #[optional] eglCreatePlatformWindowSurface: fn(Handle, Handle, Handle, *const isize) -> Handle;
    }
}
deadlib_os::library_api! {
    struct WaylandEgl {
        wl_egl_window_create: fn(Handle, i32, i32) -> Handle;
        wl_egl_window_destroy: fn(Handle);
        wl_egl_window_resize: fn(Handle, i32, i32, i32, i32);
    }
}

type GetPlatformDisplayExt = unsafe extern "C" fn(u32, Handle, *const i32) -> Handle;
type CreatePlatformSurfaceExt = unsafe extern "C" fn(Handle, Handle, Handle, *const i32) -> Handle;
type CreatePlatformSurface = unsafe extern "C" fn(Handle, Handle, Handle, *const isize) -> Handle;

fn egl() -> io::Result<&'static Egl> {
    static EGL: OnceLock<Result<Egl, String>> = OnceLock::new();
    EGL.get_or_init(|| {
        let lib = Library::open(&["libEGL.so.1", "libEGL.so"])?;
        // SAFETY: the table lists the native EGL C prototypes.
        unsafe { Egl::load(lib) }
    })
    .as_ref()
    .map_err(|error| io::Error::other(error.clone()))
}

fn wayland_egl() -> io::Result<&'static WaylandEgl> {
    static API: OnceLock<Result<WaylandEgl, String>> = OnceLock::new();
    API.get_or_init(|| {
        let lib = Library::open(&["libwayland-egl.so.1", "libwayland-egl.so"])?;
        unsafe { WaylandEgl::load(lib) }
    })
    .as_ref()
    .map_err(|error| io::Error::other(error.clone()))
}

fn egl_error(api: &Egl, name: &str) -> io::Error {
    io::Error::other(format!("{name}: EGL error 0x{:04x}", unsafe {
        (api.eglGetError)()
    }))
}

fn with_extensions<T>(api: &Egl, display: Handle, inspect: impl FnOnce(&[u8]) -> T) -> T {
    // The driver owns the string until the associated display is terminated;
    // these slices are used only during setup, before that can happen.
    let text = unsafe { (api.eglQueryString)(display, EXTENSIONS) };
    if text.is_null() {
        unsafe { (api.eglGetError)() };
        inspect(&[])
    } else {
        inspect(unsafe { CStr::from_ptr(text) }.to_bytes())
    }
}

fn has_extension(list: &[u8], name: &[u8]) -> bool {
    list.split(|&b| b == b' ').any(|part| part == name)
}

unsafe fn extension<F: Copy>(api: &Egl, name: &CStr) -> Option<F> {
    const {
        assert!(size_of::<F>() == size_of::<*const c_void>());
    }
    let address = api._library.symbol_address(name).map_or_else(
        || unsafe { (api.eglGetProcAddress)(name.as_ptr()) },
        |address| address.as_ptr().cast_const(),
    );
    (!address.is_null()).then(|| unsafe { std::mem::transmute_copy(&address) })
}

#[derive(Clone, Copy)]
enum SurfaceApi {
    Platform(CreatePlatformSurface),
    Ext(CreatePlatformSurfaceExt),
    Legacy,
}

struct Display {
    api: &'static Egl,
    raw: Handle,
    surface_api: SurfaceApi,
    tracked: bool,
    version: (i32, i32),
}
impl Display {
    fn open(raw: RawDisplayHandle) -> io::Result<Self> {
        let api = egl()?;
        let ((platform, native, screen, khr, ext, legacy), reference_extension) =
            with_extensions(api, ptr::null_mut(), |extensions| {
                let result = match raw {
                    RawDisplayHandle::Wayland(h) => (
                        0x31d8,
                        h.display.as_ptr(),
                        None,
                        has_extension(extensions, b"EGL_KHR_platform_wayland"),
                        has_extension(extensions, b"EGL_EXT_platform_wayland"),
                        false,
                    ),
                    RawDisplayHandle::Xlib(h) => (
                        0x31d5,
                        h.display.map_or(ptr::null_mut(), |p| p.as_ptr()),
                        Some((0x31d6, h.screen)),
                        has_extension(extensions, b"EGL_KHR_platform_x11"),
                        has_extension(extensions, b"EGL_EXT_platform_x11"),
                        true,
                    ),
                    RawDisplayHandle::Xcb(h) => (
                        0x31dc,
                        h.connection.map_or(ptr::null_mut(), |p| p.as_ptr()),
                        Some((0x31de, h.screen)),
                        false,
                        has_extension(extensions, b"EGL_EXT_platform_xcb")
                            || has_extension(extensions, b"EGL_MESA_platform_xcb"),
                        false,
                    ),
                    _ => return Err(io::Error::other("EGL needs an X11 or Wayland display")),
                };
                Ok((
                    result,
                    has_extension(extensions, b"EGL_KHR_display_reference"),
                ))
            })?;
        // The tracked display-reference attribute is attempted first, as in
        // the previous backend; older EGL vendors can reject it.
        if khr {
            if let (Some(get), Some(surface)) = (
                api.eglGetPlatformDisplay
                    .or_else(|| unsafe { extension(api, c"eglGetPlatformDisplay") }),
                api.eglCreatePlatformWindowSurface
                    .or_else(|| unsafe { extension(api, c"eglCreatePlatformWindowSurface") }),
            ) {
                for tracked in [true, false] {
                    if tracked && !reference_extension {
                        continue;
                    }
                    let mut attrs = [NONE as isize; 5];
                    let mut n = 0;
                    if let Some((key, value)) = screen {
                        attrs[..2].copy_from_slice(&[key as isize, value as isize]);
                        n = 2;
                    }
                    if tracked {
                        attrs[n..n + 2].copy_from_slice(&[TRACK_REFERENCES as isize, 1]);
                    }
                    let display = unsafe { get(platform, native, attrs.as_ptr()) };
                    if !display.is_null() {
                        return Self::initialize(
                            api,
                            display,
                            SurfaceApi::Platform(surface),
                            tracked,
                        );
                    }
                    let error = unsafe { (api.eglGetError)() };
                    if !tracked && error == BAD_ATTRIBUTE {
                        return Err(io::Error::other("eglGetPlatformDisplay: bad attribute"));
                    }
                }
            }
        }
        if ext {
            let get: Option<GetPlatformDisplayExt> =
                unsafe { extension(api, c"eglGetPlatformDisplayEXT") };
            let surface: Option<CreatePlatformSurfaceExt> =
                unsafe { extension(api, c"eglCreatePlatformWindowSurfaceEXT") };
            if let (Some(get), Some(surface)) = (get, surface) {
                for tracked in [true, false] {
                    if tracked && !reference_extension {
                        continue;
                    }
                    let mut attrs = [NONE; 5];
                    let mut n = 0;
                    if let Some((key, value)) = screen {
                        attrs[..2].copy_from_slice(&[key, value]);
                        n = 2;
                    }
                    if tracked {
                        attrs[n..n + 2].copy_from_slice(&[TRACK_REFERENCES, 1]);
                    }
                    let display = unsafe { get(platform, native, attrs.as_ptr()) };
                    if !display.is_null() {
                        return Self::initialize(api, display, SurfaceApi::Ext(surface), tracked);
                    }
                    let error = unsafe { (api.eglGetError)() };
                    if !tracked && error == BAD_ATTRIBUTE {
                        return Err(io::Error::other("eglGetPlatformDisplayEXT: bad attribute"));
                    }
                }
            }
        }
        if legacy {
            let display = unsafe { (api.eglGetDisplay)(native) };
            if !display.is_null() {
                return Self::initialize(api, display, SurfaceApi::Legacy, false);
            }
            return Err(egl_error(api, "eglGetDisplay"));
        }
        Err(io::Error::other("No EGL display for the window platform"))
    }

    fn initialize(
        api: &'static Egl,
        raw: Handle,
        surface_api: SurfaceApi,
        tracked: bool,
    ) -> io::Result<Self> {
        let mut major = 0;
        let mut minor = 0;
        if unsafe { (api.eglInitialize)(raw, &mut major, &mut minor) } == 0 {
            return Err(egl_error(api, "eglInitialize"));
        }
        Ok(Self {
            api,
            raw,
            surface_api,
            tracked,
            version: (major, minor),
        })
    }

    fn config(&self, window: RawWindowHandle, profile: Profile) -> io::Result<Handle> {
        let attrs = [
            0x303f,
            0x308e, // RGB buffer
            0x3024,
            8,
            0x3023,
            8,
            0x3022,
            8, // R/G/B
            0x3021,
            0,
            0x3025,
            24,
            0x3026,
            0, // alpha/depth/stencil
            0x3033,
            4, // window surface
            0x3040,
            if matches!(profile, Profile::Es) {
                0x40
            } else {
                8
            }, // ES3 / GL
            NONE,
        ];
        let visual = match window {
            RawWindowHandle::Xlib(h) if h.visual_id != 0 => Some(h.visual_id as u32),
            RawWindowHandle::Xcb(h) => Some(
                h.visual_id
                    .ok_or_else(|| io::Error::other("XCB window missing visual ID"))?
                    .get(),
            ),
            _ => None,
        };
        // No visual constraint, e.g. Wayland: only the first sorted config
        // is consumed. Don't query or allocate the full config array.
        if visual.is_none() {
            let mut config = ptr::null_mut();
            let mut count = 0;
            if unsafe {
                (self.api.eglChooseConfig)(self.raw, attrs.as_ptr(), &mut config, 1, &mut count)
            } == 0
            {
                return Err(egl_error(self.api, "eglChooseConfig"));
            }
            if count > 0 && !config.is_null() {
                return Ok(config);
            }
        } else {
            // EGL ignores EGL_NATIVE_VISUAL_ID as a selection attribute.
            // Read a bounded ordered prefix and filter by the window visual.
            // Only allocate the complete list when the visual is not in it.
            let matches_visual = |config| {
                let mut value = 0;
                (unsafe { (self.api.eglGetConfigAttrib)(self.raw, config, 0x302e, &mut value) })
                    != 0
                    && Some(value as u32) == visual
            };
            let mut configs = [ptr::null_mut(); 64];
            let mut count = 0;
            if unsafe {
                (self.api.eglChooseConfig)(
                    self.raw,
                    attrs.as_ptr(),
                    configs.as_mut_ptr(),
                    configs.len() as i32,
                    &mut count,
                )
            } == 0
            {
                return Err(egl_error(self.api, "eglChooseConfig"));
            }
            if let Some(config) = configs
                .into_iter()
                .take(count.max(0) as usize)
                .find(|&config| matches_visual(config))
            {
                return Ok(config);
            }
            if count == configs.len() as i32 {
                if unsafe {
                    (self.api.eglChooseConfig)(
                        self.raw,
                        attrs.as_ptr(),
                        ptr::null_mut(),
                        0,
                        &mut count,
                    )
                } == 0
                {
                    return Err(egl_error(self.api, "eglChooseConfig count"));
                }
                if count > configs.len() as i32 {
                    let mut all = vec![ptr::null_mut(); count as usize];
                    if unsafe {
                        (self.api.eglChooseConfig)(
                            self.raw,
                            attrs.as_ptr(),
                            all.as_mut_ptr(),
                            count,
                            &mut count,
                        )
                    } == 0
                    {
                        return Err(egl_error(self.api, "eglChooseConfig"));
                    }
                    if let Some(config) = all
                        .into_iter()
                        .take(count.max(0) as usize)
                        .skip(configs.len())
                        .find(|&config| matches_visual(config))
                    {
                        return Ok(config);
                    }
                }
            }
        }
        Err(io::Error::other("No suitable EGL window config"))
    }

    fn surface(&self, config: Handle, window: &mut NativeWindow) -> io::Result<Handle> {
        let attrs = [0x3086, 0x3084, NONE]; // render buffer / back buffer
        let surface = unsafe {
            match self.surface_api {
                SurfaceApi::Platform(create) => create(
                    self.raw,
                    config,
                    window.platform(),
                    attrs.map(|v| v as isize).as_ptr(),
                ),
                SurfaceApi::Ext(create) => {
                    create(self.raw, config, window.platform(), attrs.as_ptr())
                }
                SurfaceApi::Legacy => (self.api.eglCreateWindowSurface)(
                    self.raw,
                    config,
                    window.legacy(),
                    attrs.as_ptr(),
                ),
            }
        };
        if surface.is_null() {
            Err(egl_error(self.api, "eglCreateWindowSurface"))
        } else {
            Ok(surface)
        }
    }

    fn create_current(
        &self,
        window: &mut NativeWindow,
        raw: RawWindowHandle,
        debug: bool,
        profile: Profile,
    ) -> io::Result<(Handle, Handle)> {
        let api = self.api;
        let config = self.config(raw, profile)?;
        let surface = self.surface(config, window)?;
        let result = (|| {
            if unsafe { (api.eglBindAPI)(profile.api()) } == 0 {
                return Err(egl_error(api, "eglBindAPI"));
            }
            let mut attrs = [NONE; 9];
            match profile {
                Profile::Core => {
                    if self.version < (1, 5)
                        && !with_extensions(api, self.raw, |list| {
                            has_extension(list, b"EGL_KHR_create_context")
                        })
                    {
                        return Err(io::Error::other("EGL cannot request a core context"));
                    }
                    attrs[..6].copy_from_slice(&[0x3098, 3, 0x30fb, 3, 0x30fd, 1]);
                    if debug && self.version >= (1, 5) {
                        attrs[6..8].copy_from_slice(&[0x31b0, 1]);
                    }
                }
                Profile::Es => attrs[..2].copy_from_slice(&[0x3098, 3]),
                // An unversioned desktop request returns the driver's best
                // backwards-compatible context, including on EGL 1.4.
                Profile::Compatibility => {}
            }
            let context = unsafe {
                (api.eglCreateContext)(self.raw, config, ptr::null_mut(), attrs.as_ptr())
            };
            if context.is_null() {
                return Err(egl_error(api, "eglCreateContext"));
            }
            if unsafe { (api.eglMakeCurrent)(self.raw, surface, surface, context) } == 0 {
                let error = egl_error(api, "eglMakeCurrent");
                unsafe {
                    (api.eglDestroyContext)(self.raw, context);
                }
                return Err(error);
            }
            Ok((surface, context))
        })();
        if result.is_err() {
            unsafe {
                (api.eglDestroySurface)(self.raw, surface);
            }
        }
        result
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // Untracked EGL displays are singletons shared with other clients.
        // Only terminate when a reference was requested from the driver.
        if self.tracked {
            unsafe {
                (self.api.eglTerminate)(self.raw);
            }
        }
    }
}

struct WaylandWindow {
    api: &'static WaylandEgl,
    raw: Handle,
}
impl Drop for WaylandWindow {
    fn drop(&mut self) {
        unsafe {
            (self.api.wl_egl_window_destroy)(self.raw);
        }
    }
}

enum NativeWindow {
    Xlib(c_ulong),
    Xcb(u32),
    Wayland(WaylandWindow),
}
impl NativeWindow {
    fn new(raw: RawWindowHandle, width: u32, height: u32) -> io::Result<Self> {
        match raw {
            RawWindowHandle::Xlib(h) => Ok(Self::Xlib(h.window)),
            RawWindowHandle::Xcb(h) => Ok(Self::Xcb(h.window.get())),
            RawWindowHandle::Wayland(h) => {
                let api = wayland_egl()?;
                let raw = unsafe {
                    (api.wl_egl_window_create)(h.surface.as_ptr(), width as i32, height as i32)
                };
                if raw.is_null() {
                    return Err(io::Error::other("wl_egl_window_create failed"));
                }
                Ok(Self::Wayland(WaylandWindow { api, raw }))
            }
            _ => Err(io::Error::other("Unsupported EGL window handle")),
        }
    }
    fn platform(&mut self) -> Handle {
        match self {
            Self::Xlib(xid) => (xid as *mut c_ulong).cast(),
            Self::Xcb(xid) => (xid as *mut u32).cast(),
            Self::Wayland(window) => window.raw,
        }
    }
    fn legacy(&self) -> Handle {
        match self {
            Self::Xlib(xid) => *xid as Handle,
            Self::Xcb(xid) => *xid as usize as Handle,
            Self::Wayland(window) => window.raw,
        }
    }
}

pub(super) struct Context {
    client_api: u32,
    surface: Handle,
    context: Handle,
    native: NativeWindow,
    display: Display,
    _window: Arc<Window>,
}
impl Context {
    pub(super) fn new(
        window: Arc<Window>,
        options: crate::BackendOptions<'_>,
        width: u32,
        height: u32,
    ) -> Result<Self, Box<dyn Error>> {
        let display = Display::open(window.display_handle()?.as_raw())?;
        let raw = window.window_handle()?.as_raw();
        let mut native = NativeWindow::new(raw, width, height)?;
        let mut create =
            |profile| display.create_current(&mut native, raw, options.gfx_debug_enabled, profile);
        // Prefer an instanced renderer before falling back to GL 2.1.
        let ((surface, context), client_api) = match create(Profile::Core) {
            Ok(pair) => (pair, OPENGL),
            Err(core) => match create(Profile::Es) {
                Ok(pair) => (pair, GLES),
                Err(es) => (create(Profile::Compatibility).map_err(|compat| io::Error::other(
                    format!("EGL context creation failed (core: {core}, GLES: {es}, compatibility: {compat})")
                ))?, OPENGL),
            }
        };
        Ok(Self {
            client_api,
            surface,
            context,
            native,
            display,
            _window: window,
        })
    }

    pub(super) fn proc_address(&self, name: &CStr) -> *const c_void {
        unsafe { (self.display.api.eglGetProcAddress)(name.as_ptr()) }
    }

    #[inline]
    pub(super) fn swap_buffers(&self) -> io::Result<()> {
        // The only EGL context on the render thread stays bound. No redundant
        // eglBindAPI per swap (the previous generic wrapper did this).
        if unsafe { (self.display.api.eglSwapBuffers)(self.display.raw, self.surface) } != 0 {
            Ok(())
        } else {
            Err(egl_error(self.display.api, "eglSwapBuffers"))
        }
    }

    pub(super) fn set_swap_interval(&self, enabled: bool) -> io::Result<()> {
        if unsafe { (self.display.api.eglSwapInterval)(self.display.raw, i32::from(enabled)) } != 0
        {
            Ok(())
        } else {
            Err(egl_error(self.display.api, "eglSwapInterval"))
        }
    }

    pub(super) fn resize(&self, width: u32, height: u32) {
        if let NativeWindow::Wayland(window) = &self.native {
            unsafe {
                (window.api.wl_egl_window_resize)(window.raw, width as i32, height as i32, 0, 0);
            }
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        let api = self.display.api;
        let display = self.display.raw;
        unsafe {
            (api.eglBindAPI)(self.client_api);
            if (api.eglGetCurrentContext)() == self.context {
                (api.eglMakeCurrent)(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            }
            (api.eglDestroyContext)(display, self.context);
            (api.eglDestroySurface)(display, self.surface);
        }
    }
}
