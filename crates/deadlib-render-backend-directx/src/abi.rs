//! Small typed Win32/D3D11/DXGI ABI, verified against SDK 10.0.26100.0.
//! The renderer owns its COM interfaces exclusively on one thread. The
//! vtable indices below are the SDK C interface order, including IUnknown.
use crate::{Error, Result};
use std::{
    ffi::{c_char, c_void},
    marker::PhantomData,
    ptr::{self, NonNull},
    rc::Rc,
};
pub(crate) type Raw = *mut c_void;
pub(crate) type Hr = i32;
pub(crate) const E_INVALIDARG: Hr = 0x80070057u32 as Hr;
pub(crate) const E_NOTIMPL: Hr = 0x80004001u32 as Hr;
pub(crate) const E_NOINTERFACE: Hr = 0x80004002u32 as Hr;
pub(crate) const DXGI_INVALID_CALL: Hr = 0x887a0001u32 as Hr;
pub(crate) const DXGI_UNSUPPORTED: Hr = 0x887a0004u32 as Hr;
pub(crate) const DXGI_WAS_STILL_DRAWING: Hr = 0x887a000au32 as Hr;
pub(crate) const DXGI_OCCLUDED: Hr = 0x087a0001;
pub(crate) const RGBA8: u32 = 28;
pub(crate) const FLAG_WAITABLE: u32 = 64;
pub(crate) const FLAG_TEARING: u32 = 2048;
pub(crate) const PRESENT_TEARING: u32 = 512;
pub(crate) const PRESENT_DO_NOT_WAIT: u32 = 8;
pub(crate) const PRESENT_TEST: u32 = 1;
pub(crate) const GETDATA_DONOTFLUSH: u32 = 1;
pub(crate) const BIND_VERTEX: u32 = 1;
pub(crate) const BIND_INDEX: u32 = 2;
pub(crate) const BIND_SHADER_RESOURCE: u32 = 8;
pub(crate) const BIND_RENDER_TARGET: u32 = 32;
pub(crate) const USAGE_DEFAULT: u32 = 0;
pub(crate) const USAGE_IMMUTABLE: u32 = 1;
pub(crate) const USAGE_DYNAMIC: u32 = 2;
pub(crate) const USAGE_STAGING: u32 = 3;
pub(crate) const CPU_WRITE: u32 = 0x10000;
pub(crate) const CPU_READ: u32 = 0x20000;
pub(crate) const MAP_READ: u32 = 1;
pub(crate) const MAP_DISCARD: u32 = 4;
pub(crate) const MAP_NO_OVERWRITE: u32 = 5;

#[repr(C)]
pub(crate) struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
const fn guid(v: u128) -> Guid {
    Guid {
        a: (v >> 96) as u32,
        b: (v >> 80) as u16,
        c: (v >> 64) as u16,
        d: (v as u64).to_be_bytes(),
    }
}
pub(crate) const DXGI_DEVICE: Guid = guid(0x54ec77fa137744e68c3288fd5f44c84c);
pub(crate) const DXGI_DEVICE1: Guid = guid(0x77db970f627648baba28070143b4392c);
pub(crate) const FACTORY: Guid = guid(0x7b7166ec21c744aeb21ac9ae321ae369);
pub(crate) const FACTORY2: Guid = guid(0x50c83a1ce0724c4887b03630fa36a6d0);
pub(crate) const FACTORY5: Guid = guid(0x7632e1f5ee654dca87fd84cd75f8838d);
pub(crate) const SWAPCHAIN2: Guid = guid(0xa8be2ac4199f4946b33179599fb98de7);
pub(crate) const CONTEXT1: Guid = guid(0xbb2c6faab5fb40828e6b388b8cfa90e1);
pub(crate) const DEVICE5: Guid = guid(0x8ffde202a0e745df9e01e837801b5ea0);
pub(crate) const CONTEXT4: Guid = guid(0x917600daf58c4c3398d83e15b390fa24);
pub(crate) const FENCE: Guid = guid(0xaffde9d11df74bb78a340f46251dab80);
pub(crate) const TEXTURE2D: Guid = guid(0x6f15aaf2d2084e899ab4489535d34f9c);
#[inline]
pub(crate) fn check(op: &'static str, hr: Hr) -> Result<()> {
    if hr >= 0 {
        Ok(())
    } else {
        Err(Error::HResult {
            operation: op,
            code: hr,
        })
    }
}
pub(crate) fn unsupported(e: &Error) -> bool {
    matches!(
        e,
        Error::HResult {
            code: E_INVALIDARG | E_NOINTERFACE | E_NOTIMPL | DXGI_INVALID_CALL | DXGI_UNSUPPORTED,
            ..
        }
    )
}
pub(crate) struct Com {
    p: NonNull<c_void>,
    _thread: PhantomData<Rc<()>>,
}
impl Com {
    /// p must be an owned COM reference.
    pub(crate) unsafe fn owned(p: Raw) -> Option<Self> {
        Some(Self {
            p: NonNull::new(p)?,
            _thread: PhantomData,
        })
    }
    pub(crate) fn make(op: &'static str, f: impl FnOnce(*mut Raw) -> Hr) -> Result<Self> {
        let mut out = ptr::null_mut();
        let hr = f(&mut out);
        let result = unsafe { Self::owned(out) };
        check(op, hr)?;
        result.ok_or(Error::Unavailable(op))
    }
    #[inline(always)]
    pub(crate) fn raw(&self) -> Raw {
        self.p.as_ptr()
    }
    /// Only use an SDK-declared vtable index and its matching ABI type.
    #[inline(always)]
    pub(crate) unsafe fn slot<F: Copy>(&self, index: usize) -> F {
        let table = unsafe { *self.raw().cast::<*const *const c_void>() };
        unsafe { std::mem::transmute_copy(&*table.add(index)) }
    }
    pub(crate) fn query(&self, iid: &Guid) -> Result<Self> {
        Self::make(
            "QueryInterface",
            |out| call!(self,0,(*const Guid,*mut Raw)->Hr,iid,out),
        )
    }
}
macro_rules! call {
    ($obj:expr,$slot:expr,($($ty:ty),*)->$ret:ty $(,$arg:expr)*) => {{
        let obj = &$obj;
        let fun: unsafe extern "system" fn(Raw,$($ty),*)->$ret = unsafe { obj.slot($slot) };
        unsafe { fun(obj.raw(),$($arg),*) }
    }};
}
pub(crate) use call;
impl Drop for Com {
    fn drop(&mut self) {
        call!(self,2,()->u32);
    }
}

#[link(name = "d3d11")]
unsafe extern "system" {
    pub(crate) fn D3D11CreateDevice(
        adapter: Raw,
        driver: u32,
        software: Raw,
        flags: u32,
        feature_levels: *const u32,
        count: u32,
        sdk: u32,
        device: *mut Raw,
        level: *mut u32,
        context: *mut Raw,
    ) -> Hr;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(handle: Raw, ms: u32) -> u32;
    fn WaitForMultipleObjects(count: u32, handles: *const Raw, wait_all: i32, ms: u32) -> u32;
    fn CreateWaitableTimerExW(
        attributes: *const c_void,
        name: *const u16,
        flags: u32,
        access: u32,
    ) -> Raw;
    fn SetWaitableTimer(
        timer: Raw,
        due: *const i64,
        period: i32,
        completion: Option<unsafe extern "system" fn(*mut c_void, u32, u32)>,
        arg: *mut c_void,
        resume: i32,
    ) -> i32;
    fn CloseHandle(handle: Raw) -> i32;
}
pub(crate) struct Handle(NonNull<c_void>);
impl Handle {
    pub(crate) fn new(p: Raw) -> Option<Self> {
        Some(Self(NonNull::new(p)?))
    }
    pub(crate) fn wait(&self, ms: u32) -> Result<bool> {
        match unsafe { WaitForSingleObject(self.0.as_ptr(), ms) } {
            0 => Ok(true),
            258 => Ok(false),
            _ => Err(Error::Os(std::io::Error::last_os_error())),
        }
    }
    /// Wait for this object or a reusable high-resolution timer to fire first.
    /// Avoids Windows' 15.6 ms WaitForSingleObject timeout quantization on short
    /// bounded deadlines while waking immediately when DXGI signals the semaphore.
    pub(crate) fn wait_until_with_timer(
        &self,
        timer: &WaitTimer,
        duration: std::time::Duration,
    ) -> Result<bool> {
        let ticks = (duration.as_nanos() / 100)
            .max(1)
            .min(i64::MAX as u128) as i64;
        let due = -ticks;
        if unsafe { SetWaitableTimer(timer.0.as_ptr(), &due, 0, None, ptr::null_mut(), 0) } == 0 {
            return Err(Error::Os(std::io::Error::last_os_error()));
        }
        let handles = [self.0.as_ptr(), timer.0.as_ptr()];
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) } {
            0 => Ok(true),
            1 => self.wait(0),
            _ => Err(Error::Os(std::io::Error::last_os_error())),
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0.as_ptr());
        }
    }
}
pub(crate) struct WaitTimer(NonNull<c_void>);
impl WaitTimer {
    pub(crate) fn new() -> Option<Self> {
        // CREATE_WAITABLE_TIMER_HIGH_RESOLUTION (2), SYNCHRONIZE | TIMER_MODIFY_STATE.
        let h = unsafe { CreateWaitableTimerExW(ptr::null(), ptr::null(), 2, 0x0010_0002) };
        NonNull::new(h).map(Self)
    }
}
impl Drop for WaitTimer {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0.as_ptr());
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SampleDesc {
    pub count: u32,
    pub quality: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ModeDesc {
    pub width: u32,
    pub height: u32,
    pub refresh_num: u32,
    pub refresh_den: u32,
    pub format: u32,
    pub scanline: u32,
    pub scaling: u32,
}
#[repr(C)]
pub(crate) struct SwapDesc {
    pub mode: ModeDesc,
    pub sample: SampleDesc,
    pub usage: u32,
    pub count: u32,
    pub hwnd: Raw,
    pub windowed: i32,
    pub effect: u32,
    pub flags: u32,
}
#[repr(C)]
pub(crate) struct SwapDesc1 {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub stereo: i32,
    pub sample: SampleDesc,
    pub usage: u32,
    pub count: u32,
    pub scaling: u32,
    pub effect: u32,
    pub alpha: u32,
    pub flags: u32,
}
#[repr(C)]
pub(crate) struct AdapterDesc {
    pub description: [u16; 128],
    pub vendor: u32,
    pub device: u32,
    pub subsys: u32,
    pub revision: u32,
    pub video_memory: usize,
    pub system_memory: usize,
    pub shared_memory: usize,
    pub luid: [u32; 2],
}
#[repr(C)]
#[derive(Default)]
pub(crate) struct NativeFrameStats {
    pub present_count: u32,
    pub present_refresh_count: u32,
    pub sync_refresh_count: u32,
    pub sync_qpc: i64,
    pub sync_gpu: i64,
}
#[repr(C)]
pub(crate) struct BufferDesc {
    pub bytes: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
    pub stride: u32,
}
#[repr(C)]
pub(crate) struct SubresourceData {
    pub data: *const c_void,
    pub pitch: u32,
    pub slice_pitch: u32,
}
#[repr(C)]
pub(crate) struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample: SampleDesc,
    pub usage: u32,
    pub bind: u32,
    pub cpu: u32,
    pub misc: u32,
}
impl TextureDesc {
    pub(crate) fn rgba(w: u32, h: u32, usage: u32, bind: u32, cpu: u32) -> Self {
        Self {
            width: w,
            height: h,
            mip_levels: 1,
            array_size: 1,
            format: RGBA8,
            sample: SampleDesc {
                count: 1,
                quality: 0,
            },
            usage,
            bind,
            cpu,
            misc: 0,
        }
    }
}
#[repr(C)]
pub(crate) struct InputElement {
    pub semantic: *const c_char,
    pub semantic_index: u32,
    pub format: u32,
    pub slot: u32,
    pub offset: u32,
    pub class: u32,
    pub step: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct BlendTarget {
    pub enabled: i32,
    pub src: u32,
    pub dst: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub op_alpha: u32,
    pub mask: u8,
    pub _pad: [u8; 3],
}
#[repr(C)]
pub(crate) struct BlendDesc {
    pub alpha_to_coverage: i32,
    pub independent: i32,
    pub targets: [BlendTarget; 8],
}
#[repr(C)]
pub(crate) struct RasterizerDesc {
    pub fill: u32,
    pub cull: u32,
    pub ccw: i32,
    pub bias: i32,
    pub bias_clamp: f32,
    pub slope_bias: f32,
    pub depth_clip: i32,
    pub scissor: i32,
    pub multisample: i32,
    pub aa_line: i32,
}
#[repr(C)]
pub(crate) struct SamplerDesc {
    pub filter: u32,
    pub u: u32,
    pub v: u32,
    pub w: u32,
    pub mip_bias: f32,
    pub anisotropy: u32,
    pub compare: u32,
    pub border: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}
#[repr(C)]
pub(crate) struct QueryDesc {
    pub query: u32,
    pub misc: u32,
}
#[repr(C)]
pub(crate) struct Mapped {
    pub data: Raw,
    pub row_pitch: u32,
    pub depth_pitch: u32,
}
#[repr(C)]
pub(crate) struct Viewport {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}
#[repr(C)]
#[derive(Default)]
pub(crate) struct Disjoint {
    pub frequency: u64,
    pub disjoint: i32,
}
#[repr(C)]
pub(crate) struct Box3D {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}
const _: () = {
    assert!(size_of::<Guid>() == 16);
    assert!(size_of::<SampleDesc>() == 8);
    assert!(size_of::<ModeDesc>() == 28);
    assert!(size_of::<SwapDesc1>() == 48);
    assert!(
        size_of::<SwapDesc>()
            == if cfg!(target_pointer_width = "64") {
                72
            } else {
                60
            }
    );
    assert!(
        size_of::<AdapterDesc>()
            == if cfg!(target_pointer_width = "64") {
                304
            } else {
                292
            }
    );
    assert!(size_of::<BufferDesc>() == 24);
    assert!(size_of::<TextureDesc>() == 44);
    assert!(
        size_of::<InputElement>()
            == if cfg!(target_pointer_width = "64") {
                32
            } else {
                28
            }
    );
    assert!(size_of::<BlendTarget>() == 32 && size_of::<BlendDesc>() == 264);
    assert!(size_of::<RasterizerDesc>() == 40 && size_of::<SamplerDesc>() == 52);
    assert!(size_of::<Viewport>() == 24 && size_of::<QueryDesc>() == 8);
    assert!(size_of::<Disjoint>() == 16 && size_of::<NativeFrameStats>() == 32);
};

#[repr(C)]
pub(crate) struct DepthStencilDesc {
    pub enable: i32,
    pub write: u32,
    pub compare: u32,
    pub stencil_enable: i32,
    pub read_mask: u8,
    pub write_mask: u8,
    pub pad: [u8; 2],
    pub front: [u32; 4],
    pub back: [u32; 4],
}
const _: () = assert!(size_of::<DepthStencilDesc>() == 52);
