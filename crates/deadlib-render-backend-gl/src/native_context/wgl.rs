//! Direct desktop WGL window/context lifetime. The old WGL(None) selection
//! used the legacy pixel-format/context API (not the ARB bootstrap).
use crate::{GlApi, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    error::Error,
    ffi::{CStr, c_char, c_void},
    io,
    os::windows::ffi::OsStrExt,
    ptr,
    sync::Arc,
};

type Handle = *mut c_void;
type SwapInterval = unsafe extern "system" fn(i32) -> i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PixelFormat {
    size: u16,
    version: u16,
    flags: u32,
    pixel_type: u8,
    color_bits: u8,
    red_bits: u8,
    red_shift: u8,
    green_bits: u8,
    green_shift: u8,
    blue_bits: u8,
    blue_shift: u8,
    alpha_bits: u8,
    alpha_shift: u8,
    accum_bits: u8,
    accum_red_bits: u8,
    accum_green_bits: u8,
    accum_blue_bits: u8,
    accum_alpha_bits: u8,
    depth_bits: u8,
    stencil_bits: u8,
    aux_buffers: u8,
    layer_type: u8,
    reserved: u8,
    layer_mask: u32,
    visible_mask: u32,
    damage_mask: u32,
}
const _: () = assert!(size_of::<PixelFormat>() == 40);
const PFD_DOUBLEBUFFER: u32 = 1;
const PFD_DRAW_TO_WINDOW: u32 = 4;
const PFD_SUPPORT_OPENGL: u32 = 0x20;
const PFD_STEREO_DONTCARE: u32 = 0x8000_0000;
const PFD_TYPE_RGBA: u8 = 0;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDC(hwnd: Handle) -> Handle;
    fn ReleaseDC(hwnd: Handle, dc: Handle) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn ChoosePixelFormat(dc: Handle, format: *const PixelFormat) -> i32;
    fn DescribePixelFormat(dc: Handle, index: i32, size: u32, format: *mut PixelFormat) -> i32;
    fn GetPixelFormat(dc: Handle) -> i32;
    fn SetPixelFormat(dc: Handle, index: i32, format: *const PixelFormat) -> i32;
    fn SwapBuffers(dc: Handle) -> i32;
}
#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglCreateContext(dc: Handle) -> Handle;
    fn wglDeleteContext(context: Handle) -> i32;
    fn wglMakeCurrent(dc: Handle, context: Handle) -> i32;
    fn wglGetCurrentContext() -> Handle;
    fn wglGetProcAddress(name: *const c_char) -> *const c_void;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const c_char) -> *const c_void;
}

const OPENGL_DLL: [u16; 13] = [111, 112, 101, 110, 103, 108, 51, 50, 46, 100, 108, 108, 0];

struct Module {
    handle: Handle,
    owned: bool,
}
impl Module {
    fn open() -> io::Result<Self> {
        // The default DLL is already pinned by the WGL import table.
        // Preserve the old loader override for custom GL implementations.
        let (handle, owned) = if let Some(path) = std::env::var_os("GLUTIN_WGL_OPENGL_DLL") {
            let path: Vec<u16> = path.encode_wide().chain([0]).collect();
            (unsafe { LoadLibraryW(path.as_ptr()) }, true)
        } else {
            (unsafe { GetModuleHandleW(OPENGL_DLL.as_ptr()) }, false)
        };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self { handle, owned })
        }
    }
}
impl Drop for Module {
    fn drop(&mut self) {
        if self.owned {
            unsafe {
                FreeLibrary(self.handle);
            }
        }
    }
}

pub(super) struct Context {
    hwnd: Handle,
    dc: Handle,
    context: Handle,
    module: Module,
    interval: Option<SwapInterval>,
    // Keep the window alive until WGL and the DC have been released.
    _window: Arc<Window>,
}

impl Context {
    pub(super) fn new(
        window: Arc<Window>,
        _debug: bool,
        _width: u32,
        _height: u32,
    ) -> Result<(Self, GlApi), Box<dyn Error>> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("WGL requires a Win32 window").into());
        };
        let hwnd = handle.hwnd.get() as Handle;
        let module = Module::open()?;
        let dc = unsafe { GetDC(hwnd) };
        if dc.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let mut result = Self {
            hwnd,
            dc,
            context: ptr::null_mut(),
            module,
            interval: None,
            _window: window,
        };
        // The native window has exactly one pixel format over its lifetime.
        // Fresh windows use the same RGB8 / depth24 / double-buffer template.
        // Reinitializing the renderer on the same window must not set it again.
        let requested = PixelFormat {
            size: size_of::<PixelFormat>() as u16,
            version: 1,
            flags: PFD_SUPPORT_OPENGL | PFD_DRAW_TO_WINDOW | PFD_DOUBLEBUFFER | PFD_STEREO_DONTCARE,
            color_bits: 24,
            red_bits: 8,
            green_bits: 8,
            blue_bits: 8,
            depth_bits: 24,
            ..PixelFormat::default()
        };
        unsafe {
            let existing = GetPixelFormat(dc);
            let index = if existing == 0 {
                ChoosePixelFormat(dc, &requested)
            } else {
                existing
            };
            if index == 0 {
                return Err(io::Error::other("No suitable WGL pixel format").into());
            }
            let mut actual = PixelFormat::default();
            if DescribePixelFormat(dc, index, size_of::<PixelFormat>() as u32, &mut actual) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            if actual.pixel_type != PFD_TYPE_RGBA {
                return Err(io::Error::other("WGL pixel format is not RGBA").into());
            }
            if existing == 0 && SetPixelFormat(dc, index, &actual) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            result.context = wglCreateContext(dc);
            if result.context.is_null() || wglMakeCurrent(dc, result.context) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let function = result.proc_address(c"wglSwapIntervalEXT");
            if !function.is_null() {
                result.interval =
                    Some(std::mem::transmute::<*const c_void, SwapInterval>(function));
            }
        }
        Ok((result, GlApi::Desktop))
    }

    pub(super) fn proc_address(&self, name: &CStr) -> *const c_void {
        unsafe {
            let p = wglGetProcAddress(name.as_ptr());
            // WGL drivers can return 1, 2, 3 or -1 for unsupported functions.
            if p as usize > 3 && p as usize != usize::MAX {
                p
            } else {
                GetProcAddress(self.module.handle, name.as_ptr())
            }
        }
    }

    #[inline]
    pub(super) fn swap_buffers(&self) -> io::Result<()> {
        if unsafe { SwapBuffers(self.dc) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn set_swap_interval(&self, enabled: bool) -> io::Result<()> {
        let interval = self
            .interval
            .ok_or_else(|| io::Error::other("WGL swap control not supported"))?;
        if unsafe { interval(i32::from(enabled)) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    #[inline(always)]
    pub(super) fn resize(&self, _width: u32, _height: u32) {
        // WGL tracks window resizing automatically.
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            if !self.context.is_null() {
                if wglGetCurrentContext() == self.context {
                    wglMakeCurrent(ptr::null_mut(), ptr::null_mut());
                }
                wglDeleteContext(self.context);
            }
            ReleaseDC(self.hwnd, self.dc);
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a desktop WGL driver"]
fn wgl_swap_control_and_context_lifetime() {
    use deadlib_window::{dpi::PhysicalSize, event_loop::EventLoop};
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(320u32, 240u32)),
            )
            .unwrap(),
    );
    let mut pixel_format = 0;
    for _ in 0..2 {
        let (context, _) = Context::new(Arc::clone(&window), false, 320, 240).unwrap();
        let format = unsafe { GetPixelFormat(context.dc) };
        assert_ne!(format, 0);
        if pixel_format == 0 {
            pixel_format = format;
        }
        assert_eq!(pixel_format, format);
        assert_eq!(unsafe { wglGetCurrentContext() }, context.context);
        let proc = context.proc_address(c"wglGetSwapIntervalEXT");
        if context.interval.is_some() && !proc.is_null() {
            let get = unsafe {
                std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> i32>(proc)
            };
            for enabled in [true, false, true, false] {
                context.set_swap_interval(enabled).unwrap();
                assert_eq!(unsafe { get() }, i32::from(enabled));
            }
        }
        context.swap_buffers().unwrap();
        drop(context);
        assert!(unsafe { wglGetCurrentContext() }.is_null());
    }
}
