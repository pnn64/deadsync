//! The Windows audio APIs this backend calls, declared by hand: the COM
//! interfaces of the MMDevice API and WASAPI, and the few kernel32 and ole32
//! functions around them. Wrappers own their references and allocations.
#![allow(non_snake_case)]

use deadlib_os::win32::HResult;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::slice;
use std::string::FromUtf16Error;

#[cfg_attr(
    target_arch = "x86",
    link(
        name = "kernel32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn CreateEventW(
        attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn SetEvent(event: *mut c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn WaitForMultipleObjectsEx(
        count: u32,
        handles: *const *mut c_void,
        wait_all: i32,
        milliseconds: u32,
        alertable: i32,
    ) -> u32;
    #[cfg(target_vendor = "win7")]
    fn GetModuleHandleA(name: *const std::ffi::c_char) -> *mut c_void;
    #[cfg(target_vendor = "win7")]
    fn GetProcAddress(
        module: *mut c_void,
        name: *const std::ffi::c_char,
    ) -> Option<unsafe extern "system" fn()>;
}

// Bound to ole32.dll by name: Windows 7 has no combase.dll, where newer import
// libraries place the CoTaskMem functions.
#[cfg_attr(
    target_arch = "x86",
    link(
        name = "ole32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "ole32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const c_void, flags: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        object: *mut *mut c_void,
    ) -> HResult;
    #[cfg(not(target_vendor = "win7"))]
    pub(crate) fn CoTaskMemFree(memory: *const c_void);
    #[cfg(test)]
    pub(crate) fn CoTaskMemAlloc(size: usize) -> *mut c_void;
    fn PropVariantClear(value: *mut PropVariant) -> HResult;
}

// Dependencies can declare CoTaskMemFree as an import from combase.dll.
// Even a raw Ole32 import can lose symbol resolution to that import library.
// Resolve the Win7 provider explicitly once, without an eager Combase import.
#[cfg(target_vendor = "win7")]
pub(crate) unsafe fn CoTaskMemFree(memory: *const c_void) {
    type Free = unsafe extern "system" fn(*const c_void);
    static FREE: std::sync::LazyLock<Free> = std::sync::LazyLock::new(|| {
        // The other eager Ole32 imports keep this module loaded for the
        // lifetime of the process, and these exports exist on Windows 7.
        let module = unsafe { GetModuleHandleA(c"ole32.dll".as_ptr()) };
        assert!(!module.is_null(), "Ole32 is not loaded");
        let address = unsafe { GetProcAddress(module, c"CoTaskMemFree".as_ptr()) }
            .expect("Ole32 has no CoTaskMemFree export");
        // SAFETY: Ole32's named export has the Free signature and system ABI.
        unsafe { std::mem::transmute::<unsafe extern "system" fn(), Free>(address) }
    });
    // SAFETY: the caller owns a COM task allocation or passes null.
    unsafe { FREE(memory) };
}

pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const WAIT_FAILED: u32 = u32::MAX;

pub const AUDCLNT_E_UNSUPPORTED_FORMAT: HResult = HResult(0x8889_0008_u32 as i32);
pub const AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED: HResult = HResult(0x8889_0019_u32 as i32);
#[cfg(test)]
pub const AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED: HResult = HResult(0x8889_000E_u32 as i32);
#[cfg(test)]
pub const AUDCLNT_E_ENGINE_PERIODICITY_LOCKED: HResult = HResult(0x8889_0028_u32 as i32);

pub const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
pub const AUDCLNT_SHAREMODE_EXCLUSIVE: i32 = 1;
pub const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
#[cfg(test)]
pub const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 2;
pub const AUDCLNT_STREAMOPTIONS_NONE: i32 = 0;
pub const AUDIO_CATEGORY_GAME_MEDIA: i32 = 7;

pub const WAVE_FORMAT_PCM: u16 = 1;
pub const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
pub const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;
pub const KSDATAFORMAT_SUBTYPE_PCM: Guid = Guid::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
pub const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: Guid =
    Guid::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const CLSCTX_ALL: u32 = 23;
const COINIT_MULTITHREADED: u32 = 0;
const STGM_READ: u32 = 0;
const VT_LPWSTR: u16 = 31;
const E_RENDER: i32 = 0;
const E_CONSOLE: i32 = 0;
const DEVICE_STATE_ACTIVE: u32 = 1;
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    /// `0xaaaaaaaa_bbbb_cccc_dddd_eeeeeeeeeeee` for `{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}`.
    pub const fn from_u128(value: u128) -> Self {
        Self {
            data1: (value >> 96) as u32,
            data2: (value >> 80) as u16,
            data3: (value >> 64) as u16,
            data4: (value as u64).to_be_bytes(),
        }
    }

    /// A GUID as stored in memory.
    pub const fn from_bytes(bytes: &[u8; 16]) -> Self {
        Self {
            data1: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            data2: u16::from_le_bytes([bytes[4], bytes[5]]),
            data3: u16::from_le_bytes([bytes[6], bytes[7]]),
            data4: [
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ],
        }
    }
}

/// `WAVEFORMATEX`. Extensible formats continue past these 18 bytes.
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
pub struct WaveFormatEx {
    pub wFormatTag: u16,
    pub nChannels: u16,
    pub nSamplesPerSec: u32,
    pub nAvgBytesPerSec: u32,
    pub nBlockAlign: u16,
    pub wBitsPerSample: u16,
    pub cbSize: u16,
}

/// `WAVEFORMATEXTENSIBLE`, with its sample union read as valid bits.
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
pub struct WaveFormatExtensible {
    pub Format: WaveFormatEx,
    pub wValidBitsPerSample: u16,
    pub dwChannelMask: u32,
    pub SubFormat: Guid,
}

#[repr(C)]
pub struct AudioClientProperties {
    pub cbSize: u32,
    pub bIsOffload: i32,
    pub eCategory: i32,
    pub Options: i32,
}

#[repr(C)]
pub struct PropertyKey {
    pub fmtid: Guid,
    pub pid: u32,
}

/// `PROPVARIANT`: a type tag, padding, and a pointer-sized union.
#[repr(C, align(8))]
pub struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    data: [usize; 2],
}

/// A COM interface: its IID and the layout of its vtable.
///
/// # Safety
///
/// `Vtbl` must match the interface's vtable and start with `IUnknown`.
pub unsafe trait Interface {
    const IID: Guid;
    type Vtbl;
}

/// An owned interface pointer, released when dropped.
#[repr(transparent)]
pub struct Com<I: Interface> {
    raw: NonNull<c_void>,
    _interface: PhantomData<*const I>,
}

impl<I: Interface> Com<I> {
    /// Takes over one reference to a live `I`.
    ///
    /// # Safety
    ///
    /// `raw` is null or an `I` pointer whose reference the caller hands over.
    pub unsafe fn from_raw(raw: *mut c_void) -> Option<Self> {
        NonNull::new(raw).map(|raw| Self {
            raw,
            _interface: PhantomData,
        })
    }

    pub fn as_raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    pub(crate) fn vtbl(&self) -> &I::Vtbl {
        // SAFETY: a COM object starts with a pointer to its vtable, which lives
        // at least as long as the object.
        unsafe { &**self.raw.as_ptr().cast::<*const I::Vtbl>() }
    }

    fn unknown(&self) -> &IUnknownVtbl {
        // SAFETY: as in `vtbl`; every vtable starts with `IUnknown`.
        unsafe { &**self.raw.as_ptr().cast::<*const IUnknownVtbl>() }
    }

    /// Another interface of the same object.
    pub fn cast<J: Interface>(&self) -> Result<Com<J>, HResult> {
        // SAFETY: a successful `QueryInterface` hands over a `J` reference.
        unsafe { new_interface(|out| (self.unknown().QueryInterface)(self.as_raw(), &J::IID, out)) }
    }

    /// `QueryInterface` by raw IID.
    ///
    /// # Safety
    ///
    /// `iid` and `out` are valid as `QueryInterface` requires.
    #[cfg(test)]
    pub unsafe fn query(&self, iid: *const Guid, out: *mut *mut c_void) -> HResult {
        // SAFETY: forwarded under the caller's guarantees.
        unsafe { (self.unknown().QueryInterface)(self.as_raw(), iid, out) }
    }
}

impl<I: Interface> Drop for Com<I> {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference.
        unsafe { (self.unknown().Release)(self.as_raw()) };
    }
}

impl<I: Interface> std::fmt::Debug for Com<I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Com").field(&self.raw).finish()
    }
}

/// Runs a call that returns a new interface through its out pointer.
///
/// # Safety
///
/// On success `call` stores an owned `I` reference through the pointer.
unsafe fn new_interface<I: Interface>(
    call: impl FnOnce(*mut *mut c_void) -> HResult,
) -> Result<Com<I>, HResult> {
    let mut out = ptr::null_mut();
    call(&mut out).ok()?;
    // SAFETY: the caller guarantees what a successful call stored.
    unsafe { Com::from_raw(out) }.ok_or(HResult::E_POINTER)
}

macro_rules! interface {
    ($name:ident, $vtbl:ident, $iid:literal) => {
        pub enum $name {}

        // SAFETY: the vtable struct follows the Windows SDK declaration.
        unsafe impl Interface for $name {
            const IID: Guid = Guid::from_u128($iid);
            type Vtbl = $vtbl;
        }
    };
}

/// Pointer-sized slot for a method this backend never calls.
type Unused = usize;

#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    pub AddRef: unsafe extern "system" fn(*mut c_void) -> u32,
    pub Release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[cfg(test)]
interface!(
    IUnknown,
    IUnknownVtbl,
    0x00000000_0000_0000_c000_000000000046
);

#[repr(C)]
pub struct IMMDeviceEnumeratorVtbl {
    pub base: IUnknownVtbl,
    pub EnumAudioEndpoints:
        unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> HResult,
    pub GetDefaultAudioEndpoint:
        unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HResult,
    pub GetDevice: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HResult,
}

interface!(
    IMMDeviceEnumerator,
    IMMDeviceEnumeratorVtbl,
    0xa95664d2_9614_4f35_a746_de8db63617e6
);

#[repr(C)]
pub struct IMMDeviceCollectionVtbl {
    pub base: IUnknownVtbl,
    pub GetCount: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
    pub Item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HResult,
}

interface!(
    IMMDeviceCollection,
    IMMDeviceCollectionVtbl,
    0x0bd7a1be_7a1a_44db_8397_cc5392387b5e
);

#[repr(C)]
pub struct IMMDeviceVtbl {
    pub base: IUnknownVtbl,
    pub Activate: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        u32,
        *const PropVariant,
        *mut *mut c_void,
    ) -> HResult,
    pub OpenPropertyStore: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HResult,
    pub GetId: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HResult,
}

interface!(
    IMMDevice,
    IMMDeviceVtbl,
    0xd666063f_1587_4e43_81f1_b948e807363f
);

#[repr(C)]
pub struct IPropertyStoreVtbl {
    pub base: IUnknownVtbl,
    pub GetCount: Unused,
    pub GetAt: Unused,
    pub GetValue:
        unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariant) -> HResult,
}

interface!(
    IPropertyStore,
    IPropertyStoreVtbl,
    0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99
);

#[repr(C)]
pub struct IAudioClientVtbl {
    pub base: IUnknownVtbl,
    pub Initialize: unsafe extern "system" fn(
        *mut c_void,
        i32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const Guid,
    ) -> HResult,
    pub GetBufferSize: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
    pub GetStreamLatency: unsafe extern "system" fn(*mut c_void, *mut i64) -> HResult,
    pub GetCurrentPadding: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
    pub IsFormatSupported: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *const WaveFormatEx,
        *mut *mut WaveFormatEx,
    ) -> HResult,
    pub GetMixFormat: unsafe extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> HResult,
    pub GetDevicePeriod: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> HResult,
    pub Start: unsafe extern "system" fn(*mut c_void) -> HResult,
    pub Stop: unsafe extern "system" fn(*mut c_void) -> HResult,
    pub Reset: Unused,
    pub SetEventHandle: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult,
    pub GetService:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
}

interface!(
    IAudioClient,
    IAudioClientVtbl,
    0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2
);

#[repr(C)]
pub struct IAudioClient2Vtbl {
    pub base: IAudioClientVtbl,
    pub IsOffloadCapable: Unused,
    pub SetClientProperties:
        unsafe extern "system" fn(*mut c_void, *const AudioClientProperties) -> HResult,
    pub GetBufferSizeLimits: Unused,
}

#[cfg(test)]
interface!(
    IAudioClient2,
    IAudioClient2Vtbl,
    0x726778cd_f60a_4eda_82de_e47610cd78aa
);

#[repr(C)]
pub struct IAudioClient3Vtbl {
    pub base: IAudioClient2Vtbl,
    pub GetSharedModeEnginePeriod: unsafe extern "system" fn(
        *mut c_void,
        *const WaveFormatEx,
        *mut u32,
        *mut u32,
        *mut u32,
        *mut u32,
    ) -> HResult,
    pub GetCurrentSharedModeEnginePeriod: Unused,
    pub InitializeSharedAudioStream: unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        *const WaveFormatEx,
        *const Guid,
    ) -> HResult,
}

interface!(
    IAudioClient3,
    IAudioClient3Vtbl,
    0x7ed4ee07_8e67_4cd4_8c1a_2b7a5987ad42
);

#[repr(C)]
pub struct IAudioRenderClientVtbl {
    pub base: IUnknownVtbl,
    pub GetBuffer: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> HResult,
    pub ReleaseBuffer: unsafe extern "system" fn(*mut c_void, u32, u32) -> HResult,
}

interface!(
    IAudioRenderClient,
    IAudioRenderClientVtbl,
    0xf294acfc_3146_4483_a7bf_addca7c260e2
);

#[repr(C)]
pub struct IAudioClockVtbl {
    pub base: IUnknownVtbl,
    pub GetFrequency: unsafe extern "system" fn(*mut c_void, *mut u64) -> HResult,
    pub GetPosition: unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64) -> HResult,
}

interface!(
    IAudioClock,
    IAudioClockVtbl,
    0xcd63314f_3fba_4a1b_812c_ef96358728e7
);

/// This thread's membership in the multithreaded COM apartment.
pub struct ComApartment(PhantomData<*const ()>);

impl ComApartment {
    pub fn enter() -> Result<Self, HResult> {
        // SAFETY: balanced by `CoUninitialize` on this thread in `drop`.
        unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED) }.ok()?;
        Ok(Self(PhantomData))
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: `enter` succeeded on this thread (the type is not `Send`).
        unsafe { CoUninitialize() };
    }
}

impl Com<IMMDeviceEnumerator> {
    pub fn create() -> Result<Self, HResult> {
        // SAFETY: success hands over an `IMMDeviceEnumerator` reference.
        unsafe {
            new_interface(|out| {
                CoCreateInstance(
                    &CLSID_MM_DEVICE_ENUMERATOR,
                    ptr::null_mut(),
                    CLSCTX_ALL,
                    &IMMDeviceEnumerator::IID,
                    out,
                )
            })
        }
    }

    pub fn default_render_endpoint(&self) -> Result<Com<IMMDevice>, HResult> {
        let get = self.vtbl().GetDefaultAudioEndpoint;
        // SAFETY: success hands over an `IMMDevice` reference.
        unsafe { new_interface(|out| get(self.as_raw(), E_RENDER, E_CONSOLE, out)) }
    }

    pub fn active_render_endpoints(&self) -> Result<Com<IMMDeviceCollection>, HResult> {
        let enumerate = self.vtbl().EnumAudioEndpoints;
        // SAFETY: success hands over an `IMMDeviceCollection` reference.
        unsafe { new_interface(|out| enumerate(self.as_raw(), E_RENDER, DEVICE_STATE_ACTIVE, out)) }
    }

    /// The endpoint with a NUL-terminated UTF-16 id.
    pub fn device(&self, id: &[u16]) -> Result<Com<IMMDevice>, HResult> {
        assert_eq!(id.last(), Some(&0), "device ids must be NUL-terminated");
        let get = self.vtbl().GetDevice;
        // SAFETY: `id` is NUL-terminated; success hands over an `IMMDevice`.
        unsafe { new_interface(|out| get(self.as_raw(), id.as_ptr(), out)) }
    }
}

impl Com<IMMDeviceCollection> {
    pub fn count(&self) -> Result<u32, HResult> {
        let mut count = 0;
        // SAFETY: `count` is writable.
        unsafe { (self.vtbl().GetCount)(self.as_raw(), &mut count) }.ok()?;
        Ok(count)
    }

    pub fn item(&self, index: u32) -> Result<Com<IMMDevice>, HResult> {
        let item = self.vtbl().Item;
        // SAFETY: success hands over an `IMMDevice` reference.
        unsafe { new_interface(|out| item(self.as_raw(), index, out)) }
    }
}

impl Com<IMMDevice> {
    pub fn activate<I: Interface>(&self) -> Result<Com<I>, HResult> {
        let activate = self.vtbl().Activate;
        // SAFETY: success hands over an `I` reference.
        unsafe {
            new_interface(|out| activate(self.as_raw(), &I::IID, CLSCTX_ALL, ptr::null(), out))
        }
    }

    pub fn id(&self) -> Result<CoTaskString, HResult> {
        let mut id = ptr::null_mut();
        // SAFETY: `id` is writable; success stores a CoTaskMem string.
        unsafe { (self.vtbl().GetId)(self.as_raw(), &mut id) }.ok()?;
        NonNull::new(id).map(CoTaskString).ok_or(HResult::E_POINTER)
    }

    pub fn property_store(&self) -> Result<Com<IPropertyStore>, HResult> {
        let open = self.vtbl().OpenPropertyStore;
        // SAFETY: success hands over an `IPropertyStore` reference.
        unsafe { new_interface(|out| open(self.as_raw(), STGM_READ, out)) }
    }
}

impl Com<IPropertyStore> {
    /// The endpoint's friendly name; `None` when it is not a valid string.
    pub fn friendly_name(&self) -> Result<Option<String>, HResult> {
        let mut value = PropVariant {
            vt: 0,
            reserved: [0; 3],
            data: [0; 2],
        };
        // SAFETY: the key and the zeroed variant are valid for the call.
        unsafe { (self.vtbl().GetValue)(self.as_raw(), &PKEY_DEVICE_FRIENDLY_NAME, &mut value) }
            .ok()?;
        let text = (value.vt == VT_LPWSTR)
            .then(|| NonNull::new(value.data[0] as *mut u16))
            .flatten()
            // SAFETY: a `VT_LPWSTR` variant holds a NUL-terminated string.
            .and_then(|text| unsafe { wide_text(text) }.ok());
        // SAFETY: releases whatever the variant owns, once.
        let _ = unsafe { PropVariantClear(&mut value) };
        Ok(text)
    }
}

/// Shared-mode periods in frames, from `GetSharedModeEnginePeriod`.
pub struct SharedPeriods {
    pub default: u32,
    pub fundamental: u32,
    pub min: u32,
    pub max: u32,
}

impl Com<IAudioClient> {
    /// `format` is a complete `WAVEFORMATEX`, including any extension.
    pub fn initialize(
        &self,
        mode: i32,
        flags: u32,
        duration: i64,
        period: i64,
        format: &[u8],
    ) -> Result<(), HResult> {
        let format = format_ptr(format);
        // SAFETY: `format` spans the whole descriptor; no session GUID.
        unsafe {
            (self.vtbl().Initialize)(
                self.as_raw(),
                mode,
                flags,
                duration,
                period,
                format,
                ptr::null(),
            )
        }
        .ok()
    }

    pub fn buffer_size(&self) -> Result<u32, HResult> {
        let mut frames = 0;
        // SAFETY: `frames` is writable.
        unsafe { (self.vtbl().GetBufferSize)(self.as_raw(), &mut frames) }.ok()?;
        Ok(frames)
    }

    pub fn stream_latency(&self) -> Result<i64, HResult> {
        let mut latency = 0;
        // SAFETY: `latency` is writable.
        unsafe { (self.vtbl().GetStreamLatency)(self.as_raw(), &mut latency) }.ok()?;
        Ok(latency)
    }

    pub fn current_padding(&self) -> Result<u32, HResult> {
        let mut frames = 0;
        // SAFETY: `frames` is writable.
        unsafe { (self.vtbl().GetCurrentPadding)(self.as_raw(), &mut frames) }.ok()?;
        Ok(frames)
    }

    /// The status of `IsFormatSupported`: `S_OK` only for exact support.
    pub fn is_format_supported(&self, mode: i32, format: &[u8]) -> HResult {
        let mut closest = ptr::null_mut();
        // Shared queries report a closest match; exclusive ones must not ask.
        let closest_out: *mut *mut WaveFormatEx = if mode == AUDCLNT_SHAREMODE_SHARED {
            &mut closest
        } else {
            ptr::null_mut()
        };
        // SAFETY: `format` spans the whole descriptor and `closest_out` is
        // null or writable.
        let status = unsafe {
            (self.vtbl().IsFormatSupported)(self.as_raw(), mode, format_ptr(format), closest_out)
        };
        if !closest.is_null() {
            // SAFETY: the closest match is a CoTaskMem allocation we own.
            unsafe { CoTaskMemFree(closest.cast()) };
        }
        status
    }

    pub fn mix_format(&self) -> Result<CoTaskFormat, HResult> {
        let mut format = ptr::null_mut();
        // SAFETY: `format` is writable; success stores a CoTaskMem allocation.
        unsafe { (self.vtbl().GetMixFormat)(self.as_raw(), &mut format) }.ok()?;
        NonNull::new(format)
            .map(CoTaskFormat)
            .ok_or(HResult::E_POINTER)
    }

    /// `(default, minimum)` device periods in 100 ns units.
    pub fn device_period(&self) -> Result<(i64, i64), HResult> {
        let (mut default, mut min) = (0, 0);
        // SAFETY: both outputs are writable.
        unsafe { (self.vtbl().GetDevicePeriod)(self.as_raw(), &mut default, &mut min) }.ok()?;
        Ok((default, min))
    }

    pub fn start(&self) -> Result<(), HResult> {
        // SAFETY: a plain method call on a live client.
        unsafe { (self.vtbl().Start)(self.as_raw()) }.ok()
    }

    pub fn stop(&self) -> Result<(), HResult> {
        // SAFETY: a plain method call on a live client.
        unsafe { (self.vtbl().Stop)(self.as_raw()) }.ok()
    }

    /// The client signals `event`, which must outlive the client.
    pub fn set_event_handle(&self, event: &Event) -> Result<(), HResult> {
        // SAFETY: the event handle is live.
        unsafe { (self.vtbl().SetEventHandle)(self.as_raw(), event.raw()) }.ok()
    }

    pub fn service<I: Interface>(&self) -> Result<Com<I>, HResult> {
        let get = self.vtbl().GetService;
        // SAFETY: success hands over an `I` reference.
        unsafe { new_interface(|out| get(self.as_raw(), &I::IID, out)) }
    }
}

impl Com<IAudioClient3> {
    pub fn set_client_properties(&self, properties: &AudioClientProperties) -> Result<(), HResult> {
        // SAFETY: `properties` is valid for the call.
        unsafe { (self.vtbl().base.SetClientProperties)(self.as_raw(), properties) }.ok()
    }

    pub fn shared_mode_engine_period(&self, format: &[u8]) -> Result<SharedPeriods, HResult> {
        let mut periods = SharedPeriods {
            default: 0,
            fundamental: 0,
            min: 0,
            max: 0,
        };
        // SAFETY: `format` spans the descriptor; the outputs are writable.
        unsafe {
            (self.vtbl().GetSharedModeEnginePeriod)(
                self.as_raw(),
                format_ptr(format),
                &mut periods.default,
                &mut periods.fundamental,
                &mut periods.min,
                &mut periods.max,
            )
        }
        .ok()?;
        Ok(periods)
    }

    pub fn initialize_shared_audio_stream(
        &self,
        flags: u32,
        period_frames: u32,
        format: &[u8],
    ) -> Result<(), HResult> {
        // SAFETY: `format` spans the descriptor; no session GUID.
        unsafe {
            (self.vtbl().InitializeSharedAudioStream)(
                self.as_raw(),
                flags,
                period_frames,
                format_ptr(format),
                ptr::null(),
            )
        }
        .ok()
    }
}

impl Com<IAudioRenderClient> {
    /// Lends `frames` frames of output memory until `release_buffer`.
    pub fn buffer(&self, frames: u32) -> Result<*mut u8, HResult> {
        let mut data = ptr::null_mut();
        // SAFETY: `data` is writable.
        unsafe { (self.vtbl().GetBuffer)(self.as_raw(), frames, &mut data) }.ok()?;
        Ok(data)
    }

    pub fn release_buffer(&self, frames: u32, flags: u32) -> Result<(), HResult> {
        // SAFETY: a plain method call on a live render client.
        unsafe { (self.vtbl().ReleaseBuffer)(self.as_raw(), frames, flags) }.ok()
    }
}

impl Com<IAudioClock> {
    pub fn frequency(&self) -> Result<u64, HResult> {
        let mut frequency = 0;
        // SAFETY: `frequency` is writable.
        unsafe { (self.vtbl().GetFrequency)(self.as_raw(), &mut frequency) }.ok()?;
        Ok(frequency)
    }

    /// The presented position in clock units, and its QPC time in 100 ns units.
    pub fn position(&self) -> Result<(u64, u64), HResult> {
        let (mut position, mut qpc) = (0, 0);
        // SAFETY: both outputs are writable.
        unsafe { (self.vtbl().GetPosition)(self.as_raw(), &mut position, &mut qpc) }.ok()?;
        Ok((position, qpc))
    }
}

fn format_ptr(format: &[u8]) -> *const WaveFormatEx {
    assert!(
        format.len() >= size_of::<WaveFormatEx>(),
        "truncated WAVEFORMATEX"
    );
    format.as_ptr().cast()
}

/// Decodes a NUL-terminated UTF-16 string.
///
/// # Safety
///
/// `text` points to a NUL-terminated string.
unsafe fn wide_text(text: NonNull<u16>) -> Result<String, FromUtf16Error> {
    let mut len = 0;
    // SAFETY: the string is NUL-terminated, so every unit read is in bounds.
    while unsafe { *text.as_ptr().add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units precede the terminator.
    String::from_utf16(unsafe { slice::from_raw_parts(text.as_ptr(), len) })
}

/// A NUL-terminated UTF-16 string from `CoTaskMemAlloc`, freed on drop.
pub struct CoTaskString(NonNull<u16>);

impl CoTaskString {
    pub fn decode(&self) -> Result<String, FromUtf16Error> {
        // SAFETY: COM strings are NUL-terminated.
        unsafe { wide_text(self.0) }
    }
}

impl Drop for CoTaskString {
    fn drop(&mut self) {
        // SAFETY: owned CoTaskMem allocation, freed once.
        unsafe { CoTaskMemFree(self.0.as_ptr().cast()) };
    }
}

/// A `WAVEFORMATEX`, with any extension, from `CoTaskMemAlloc`; freed on drop.
pub struct CoTaskFormat(NonNull<WaveFormatEx>);

impl CoTaskFormat {
    pub fn wave(&self) -> WaveFormatEx {
        // SAFETY: the allocation starts with a `WAVEFORMATEX`.
        unsafe { self.0.as_ptr().read_unaligned() }
    }

    /// The whole descriptor, extension included.
    pub fn to_vec(&self) -> Vec<u8> {
        let len = size_of::<WaveFormatEx>() + usize::from(self.wave().cbSize);
        // SAFETY: `cbSize` counts the extension bytes after the header.
        unsafe { slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), len) }.to_vec()
    }
}

impl Drop for CoTaskFormat {
    fn drop(&mut self) {
        // SAFETY: owned CoTaskMem allocation, freed once.
        unsafe { CoTaskMemFree(self.0.as_ptr().cast()) };
    }
}

/// An unnamed Win32 event, closed when dropped.
pub struct Event(NonNull<c_void>);

// SAFETY: event handles may be waited on, signaled and closed from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    pub fn new(manual_reset: bool, signaled: bool) -> Result<Self, HResult> {
        // SAFETY: no attributes or name; the handle is owned by the result.
        let handle = unsafe {
            CreateEventW(
                ptr::null(),
                i32::from(manual_reset),
                i32::from(signaled),
                ptr::null(),
            )
        };
        NonNull::new(handle)
            .map(Self)
            .ok_or_else(HResult::last_error)
    }

    pub fn raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    pub fn set(&self) {
        // SAFETY: the handle is live.
        unsafe { SetEvent(self.raw()) };
    }

    /// `WAIT_OBJECT_0`, `WAIT_TIMEOUT` or `WAIT_FAILED`.
    pub fn wait(&self, timeout_ms: u32) -> u32 {
        // SAFETY: the handle is live.
        unsafe { WaitForSingleObject(self.raw(), timeout_ms) }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        unsafe { CloseHandle(self.raw()) };
    }
}

/// Waits for any of `events`: `WAIT_OBJECT_0 + index`, `WAIT_TIMEOUT` or
/// `WAIT_FAILED`.
pub fn wait_any<const N: usize>(events: [&Event; N], timeout_ms: u32) -> u32 {
    let handles = events.map(Event::raw);
    // SAFETY: every handle is live for the call.
    unsafe { WaitForMultipleObjectsEx(N as u32, handles.as_ptr(), 0, timeout_ms, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_windows_headers() {
        assert_eq!(size_of::<WaveFormatEx>(), 18);
        assert_eq!(size_of::<WaveFormatExtensible>(), 40);
        assert_eq!(std::mem::offset_of!(WaveFormatExtensible, SubFormat), 24);
        assert_eq!(size_of::<AudioClientProperties>(), 16);
        assert_eq!(size_of::<PropVariant>(), 8 + 2 * size_of::<usize>());
        assert_eq!(
            Guid::from_bytes(&[3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]),
            KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        );
        let word = size_of::<usize>();
        assert_eq!(size_of::<IAudioClientVtbl>(), 15 * word);
        assert_eq!(size_of::<IAudioClient3Vtbl>(), 21 * word);
        assert_eq!(size_of::<IMMDeviceVtbl>(), 6 * word);
    }
}
