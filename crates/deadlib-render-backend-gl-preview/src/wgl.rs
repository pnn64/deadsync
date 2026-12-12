//! Win32 surface, deliberately independent from the production window crate.
use crate::{Error, Result};
use std::time::{Duration, Instant};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr,
};
type Handle = *mut c_void;
type SwapInterval = unsafe extern "system" fn(i32) -> i32;
type GetSwapInterval = unsafe extern "system" fn() -> i32;
type ExtensionsArb = unsafe extern "system" fn(Handle) -> *const c_char;
type ExtensionsExt = unsafe extern "system" fn() -> *const c_char;
type CreateContextAttribs = unsafe extern "system" fn(Handle, Handle, *const i32) -> Handle;
type GetSyncValues = unsafe extern "system" fn(Handle, *mut i64, *mut i64, *mut i64) -> i32;
type GetMscRate = unsafe extern "system" fn(Handle, *mut i32, *mut i32) -> i32;
type DelayBeforeSwap = unsafe extern "system" fn(Handle, f32) -> i32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WglProfile {
    #[default]
    Compatibility,
    Core,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct WglOptions {
    pub profile: WglProfile,
    /// Explicit native format index, for same-output diagnostic comparisons.
    /// Fresh HWND required when the index differs from an existing format.
    pub pixel_format: Option<i32>,
    /// When VSync is enabled, request interval -1 instead of +1.
    pub adaptive: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwapMethod {
    Exchange,
    Copy,
    Undefined,
}
#[derive(Clone, Copy, Debug)]
pub struct WglFormat {
    pub index: i32,
    pub flags: u32,
    pub color_bits: u8,
    pub alpha_bits: u8,
    pub depth_bits: u8,
    pub stencil_bits: u8,
    pub swap_method: SwapMethod,
}
impl WglFormat {
    pub fn layer_swap(self) -> bool {
        self.flags & 0x800 != 0
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WglCapabilities {
    pub core_profile: bool,
    pub adaptive_vsync: bool,
    pub oml_sync_control: bool,
    pub nv_delay_before_swap: bool,
    pub dx_interop2: bool,
    pub pixel_format_arb: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct WglSyncSample {
    pub ust: i64,
    pub msc: i64,
    pub sbc: i64,
    pub refresh_num: i32,
    pub refresh_den: i32,
    pub query_ns: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct LateSwapWait {
    pub waited: bool,
    pub wait_ns: u64,
}

#[repr(C)]
#[derive(Default)]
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
const REQUIRED: u32 = 0x20 | 4 | 1;
fn accelerated_rgb8(f: &PixelFormat) -> bool {
    f.pixel_type == 0
        && f.flags & REQUIRED == REQUIRED
        && f.flags & 2 == 0
        && (f.flags & 0x40 == 0 || f.flags & 0x1000 != 0)
        && f.red_bits == 8
        && f.green_bits == 8
        && f.blue_bits == 8
        && (f.alpha_bits == 0 || f.alpha_bits == 8)
}
fn describe(index: i32, f: &PixelFormat) -> WglFormat {
    WglFormat {
        index,
        flags: f.flags,
        color_bits: f.color_bits,
        alpha_bits: f.alpha_bits,
        depth_bits: f.depth_bits,
        stencil_bits: f.stencil_bits,
        swap_method: if f.flags & 0x200 != 0 {
            SwapMethod::Exchange
        } else if f.flags & 0x400 != 0 {
            SwapMethod::Copy
        } else {
            SwapMethod::Undefined
        },
    }
}
fn extension(list: &str, name: &str) -> bool {
    list.split_ascii_whitespace().any(|e| e == name)
}
fn capabilities(list: &str) -> WglCapabilities {
    WglCapabilities {
        core_profile: extension(list, "WGL_ARB_create_context")
            && extension(list, "WGL_ARB_create_context_profile"),
        adaptive_vsync: extension(list, "WGL_EXT_swap_control")
            && extension(list, "WGL_EXT_swap_control_tear"),
        oml_sync_control: extension(list, "WGL_OML_sync_control"),
        nv_delay_before_swap: extension(list, "WGL_NV_delay_before_swap"),
        dx_interop2: extension(list, "WGL_NV_DX_interop2"),
        pixel_format_arb: extension(list, "WGL_ARB_pixel_format"),
    }
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetDC(hwnd: Handle) -> Handle;
    fn ReleaseDC(hwnd: Handle, dc: Handle) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn ChoosePixelFormat(dc: Handle, pfd: *const PixelFormat) -> i32;
    fn GetPixelFormat(dc: Handle) -> i32;
    fn DescribePixelFormat(dc: Handle, index: i32, size: u32, pfd: *mut PixelFormat) -> i32;
    fn SetPixelFormat(dc: Handle, index: i32, pfd: *const PixelFormat) -> i32;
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
    fn GetProcAddress(module: Handle, name: *const c_char) -> *const c_void;
}
const OPENGL_DLL: [u16; 13] = [111, 112, 101, 110, 103, 108, 51, 50, 46, 100, 108, 108, 0];
pub(crate) struct Wgl {
    hwnd: Handle,
    dc: Handle,
    rc: Handle,
    module: Handle,
    interval: Option<SwapInterval>,
    get_interval: Option<GetSwapInterval>,
    options: WglOptions,
    format: WglFormat,
    caps: WglCapabilities,
    extensions: String,
    sync_values: Option<GetSyncValues>,
    msc_rate: Option<GetMscRate>,
    delay: Option<DelayBeforeSwap>,
}
impl Wgl {
    /// Caller keeps HWND alive and dedicates this thread/context to renderer.
    pub(crate) unsafe fn new(hwnd: Handle, vsync: bool, options: WglOptions) -> Result<Self> {
        if options.adaptive && !vsync {
            return Err(Error::Invalid("adaptive requires VSync"));
        }
        if hwnd.is_null() {
            return Err(Error::Invalid("null HWND"));
        }
        let module = unsafe { GetModuleHandleW(OPENGL_DLL.as_ptr()) };
        if module.is_null() {
            return Err(Error::Os(std::io::Error::last_os_error()));
        }
        let dc = unsafe { GetDC(hwnd) };
        if dc.is_null() {
            return Err(Error::Os(std::io::Error::last_os_error()));
        }
        let mut s = Self {
            hwnd,
            dc,
            rc: ptr::null_mut(),
            module,
            interval: None,
            get_interval: None,
            options,
            format: describe(0, &PixelFormat::default()),
            caps: WglCapabilities::default(),
            extensions: String::new(),
            sync_values: None,
            msc_rate: None,
            delay: None,
        };
        let request = PixelFormat {
            size: 40,
            version: 1,
            flags: REQUIRED | 0x8000_0000,
            color_bits: 24,
            red_bits: 8,
            green_bits: 8,
            blue_bits: 8,
            depth_bits: 24,
            ..Default::default()
        };
        unsafe {
            let existing = GetPixelFormat(dc);
            let index = if existing == 0 {
                options
                    .pixel_format
                    .unwrap_or_else(|| ChoosePixelFormat(dc, &request))
            } else {
                if options.pixel_format.is_some_and(|index| index != existing) {
                    return Err(Error::Invalid("HWND pixel format already set"));
                }
                existing
            };
            let mut actual = PixelFormat::default();
            if index == 0 || DescribePixelFormat(dc, index, 40, &mut actual) == 0 {
                return Err(Error::Os(std::io::Error::last_os_error()));
            }
            if actual.pixel_type != 0 || actual.flags & REQUIRED != REQUIRED {
                return Err(Error::Unavailable("double-buffered RGBA WGL pixel format"));
            }
            if options.pixel_format.is_some() && !accelerated_rgb8(&actual) {
                return Err(Error::Invalid(
                    "explicit format must be accelerated non-stereo RGB8 double buffer",
                ));
            }
            s.format = describe(index, &actual);
            if existing == 0 && SetPixelFormat(dc, index, &actual) == 0 {
                return Err(Error::Os(std::io::Error::last_os_error()));
            }
            s.rc = wglCreateContext(dc);
            if s.rc.is_null() || wglMakeCurrent(dc, s.rc) == 0 {
                return Err(Error::Os(std::io::Error::last_os_error()));
            }
            s.read_extensions();
            if options.profile == WglProfile::Core {
                if !s.caps.core_profile {
                    return Err(Error::Unavailable("WGL_ARB_create_context_profile"));
                }
                let p = s.resolve(c"wglCreateContextAttribsARB");
                if p.is_null() {
                    return Err(Error::Unavailable("wglCreateContextAttribsARB"));
                }
                let f = std::mem::transmute::<*const c_void, CreateContextAttribs>(p);
                let attrs = [0x2091, 3, 0x2092, 3, 0x9126, 1, 0];
                let core = f(dc, ptr::null_mut(), attrs.as_ptr());
                if core.is_null() {
                    return Err(Error::Os(std::io::Error::last_os_error()));
                }
                if wglMakeCurrent(dc, core) == 0 {
                    let e = std::io::Error::last_os_error();
                    wglDeleteContext(core);
                    return Err(Error::Os(e));
                }
                wglDeleteContext(s.rc);
                s.rc = core;
                s.read_extensions();
            }
            let p = s.resolve(c"wglSwapIntervalEXT");
            if !p.is_null() {
                s.interval = Some(std::mem::transmute::<*const c_void, SwapInterval>(p));
            }
            let p = s.resolve(c"wglGetSwapIntervalEXT");
            if !p.is_null() {
                s.get_interval = Some(std::mem::transmute::<*const c_void, GetSwapInterval>(p));
            }
            if s.caps.oml_sync_control {
                let p = s.resolve(c"wglGetSyncValuesOML");
                let q = s.resolve(c"wglGetMscRateOML");
                if !p.is_null() && !q.is_null() {
                    s.sync_values = Some(std::mem::transmute::<*const c_void, GetSyncValues>(p));
                    s.msc_rate = Some(std::mem::transmute::<*const c_void, GetMscRate>(q));
                }
            }
            if s.caps.nv_delay_before_swap {
                let p = s.resolve(c"wglDelayBeforeSwapNV");
                if !p.is_null() {
                    s.delay = Some(std::mem::transmute::<*const c_void, DelayBeforeSwap>(p));
                }
            }
            if options.adaptive && !s.caps.adaptive_vsync {
                return Err(Error::Unavailable("WGL_EXT_swap_control_tear"));
            }
        }
        Ok(s)
    }
    unsafe fn read_extensions(&mut self) {
        let a = self.resolve(c"wglGetExtensionsStringARB");
        let b = self.resolve(c"wglGetExtensionsStringEXT");
        let mut p = ptr::null();
        if !a.is_null() {
            p = unsafe { std::mem::transmute::<*const c_void, ExtensionsArb>(a)(self.dc) };
        }
        if p.is_null() && !b.is_null() {
            p = unsafe { std::mem::transmute::<*const c_void, ExtensionsExt>(b)() };
        }
        self.extensions = if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        };
        self.caps = capabilities(&self.extensions);
    }
    pub(crate) fn capabilities(&self) -> WglCapabilities {
        self.caps
    }
    pub(crate) fn extensions(&self) -> &str {
        &self.extensions
    }
    pub(crate) fn format(&self) -> WglFormat {
        self.format
    }
    pub(crate) fn swap_interval(&self) -> Option<i32> {
        self.get_interval.map(|f| unsafe { f() })
    }
    /// Diagnostics only; enumerate native formats with no changes to the HWND.
    pub(crate) fn formats(&self) -> Vec<WglFormat> {
        let count = unsafe { DescribePixelFormat(self.dc, 1, 0, ptr::null_mut()) };
        let mut result = Vec::new();
        for index in 1..=count {
            let mut f = PixelFormat::default();
            if unsafe { DescribePixelFormat(self.dc, index, 40, &mut f) } != 0
                && accelerated_rgb8(&f)
            {
                result.push(describe(index, &f));
            }
        }
        result
    }
    pub(crate) fn sync_sample(&self) -> Result<WglSyncSample> {
        let values = self
            .sync_values
            .ok_or(Error::Unavailable("WGL_OML_sync_control"))?;
        let rate = self
            .msc_rate
            .ok_or(Error::Unavailable("WGL_OML_sync_control"))?;
        let start = Instant::now();
        let (mut ust, mut msc, mut sbc, mut num, mut den) = (0, 0, 0, 0, 0);
        if unsafe { values(self.dc, &mut ust, &mut msc, &mut sbc) } == 0
            || unsafe { rate(self.dc, &mut num, &mut den) } == 0
        {
            return Err(Error::Os(std::io::Error::last_os_error()));
        }
        if ust < 0 || msc < 0 || sbc < 0 || num <= 0 || den <= 0 {
            return Err(Error::Invalid("invalid OML timing values"));
        }
        Ok(WglSyncSample {
            ust,
            msc,
            sbc,
            refresh_num: num,
            refresh_den: den,
            query_ns: crate::nanos(start.elapsed()),
        })
    }
    pub(crate) fn delay_before_swap(&self, lead: Duration) -> Result<LateSwapWait> {
        let delay = self
            .delay
            .ok_or(Error::Unavailable("WGL_NV_delay_before_swap"))?;
        if lead.is_zero() || lead > Duration::from_secs(1) {
            return Err(Error::Invalid("late swap lead"));
        }
        let start = Instant::now();
        let waited = unsafe { delay(self.dc, lead.as_secs_f32()) } != 0;
        // FALSE is legitimate when no wait is necessary. Do not infer scanout.
        Ok(LateSwapWait {
            waited,
            wait_ns: crate::nanos(start.elapsed()),
        })
    }
    pub(crate) fn resolve(&self, name: &CStr) -> *const c_void {
        unsafe {
            let p = wglGetProcAddress(name.as_ptr());
            if p as usize > 3 && p as usize != usize::MAX {
                p
            } else {
                GetProcAddress(self.module, name.as_ptr())
            }
        }
    }
    pub(crate) fn swap(&self) -> Result<()> {
        if unsafe { SwapBuffers(self.dc) } != 0 {
            Ok(())
        } else {
            Err(Error::Os(std::io::Error::last_os_error()))
        }
    }
    pub(crate) fn has_swap_control(&self) -> bool {
        self.interval.is_some()
    }
    pub(crate) fn set_vsync(&self, enabled: bool) -> Result<()> {
        let f = self
            .interval
            .ok_or(Error::Unavailable("WGL_EXT_swap_control"))?;
        let interval = if !enabled {
            0
        } else if self.options.adaptive {
            -1
        } else {
            1
        };
        if unsafe { f(interval) } != 0 {
            Ok(())
        } else {
            Err(Error::Os(std::io::Error::last_os_error()))
        }
    }
}
impl Drop for Wgl {
    fn drop(&mut self) {
        unsafe {
            if !self.rc.is_null() {
                if wglGetCurrentContext() == self.rc {
                    wglMakeCurrent(ptr::null_mut(), ptr::null_mut());
                }
                wglDeleteContext(self.rc);
            }
            ReleaseDC(self.hwnd, self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capabilities_are_exact_tokens() {
        let c = capabilities(
            "WGL_ARB_create_context WGL_ARB_create_context_profile WGL_EXT_swap_control WGL_EXT_swap_control_tear WGL_NV_delay_before_swapX",
        );
        assert!(c.core_profile && c.adaptive_vsync);
        assert!(!c.nv_delay_before_swap);
        assert!(!capabilities("WGL_ARB_create_context_profile").core_profile);
    }
    #[test]
    fn format_selection_requires_hardware_rgb8() {
        let mut f = PixelFormat {
            flags: REQUIRED,
            red_bits: 8,
            green_bits: 8,
            blue_bits: 8,
            ..Default::default()
        };
        assert!(accelerated_rgb8(&f));
        f.flags |= 0x40;
        assert!(!accelerated_rgb8(&f));
        f.flags |= 0x1000;
        assert!(accelerated_rgb8(&f));
        f.flags |= 2;
        assert!(!accelerated_rgb8(&f));
    }
}
