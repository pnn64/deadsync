//! The part of libasound this backend calls, loaded at run time.
//!
//! Each wrapper is one libasound call. A failed call reports the function name
//! and the negative error code it returned. Handles close themselves on drop.

#[cfg(all(target_os = "linux", target_pointer_width = "32"))]
compile_error!(
    "32-bit Linux ALSA requires a verified dynamic libasound time32/time64 timestamp ABI; this binding currently supports 64-bit Linux only"
);

use deadlib_os::dylib::Library;
use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::fmt;
use std::ptr;
use std::sync::OnceLock;

/// `snd_pcm_uframes_t`.
pub type UFrames = c_ulong;
/// `snd_pcm_sframes_t`.
pub type SFrames = c_long;

const STREAM_PLAYBACK: c_uint = 0;
pub const ACCESS_RW_INTERLEAVED: c_uint = 3;
/// Native-endian signed 16-bit samples.
#[cfg(target_endian = "little")]
pub const FORMAT_S16: c_int = 2;
#[cfg(target_endian = "big")]
pub const FORMAT_S16: c_int = 3;
pub const STATE_PREPARED: c_uint = 2;
const TSTAMP_NONE: c_uint = 0;
const TSTAMP_ENABLE: c_uint = 1;
/// `SND_PCM_TSTAMP_TYPE_MONOTONIC`: stamps in `CLOCK_MONOTONIC`, the host clock.
const TSTAMP_TYPE_MONOTONIC: c_uint = 1;
/// The "nearest" rounding direction for the `*_near` setters.
const DIRECTION_NEAREST: c_int = 0;

/// `snd_htimestamp_t` is libc's `struct timespec`: two C `long`s on the
/// supported 64-bit Linux targets. The 32-bit ABI is deliberately rejected above.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timespec {
    pub tv_sec: c_long,
    pub tv_nsec: c_long,
}

unsafe extern "C" {
    fn free(pointer: *mut c_void);
}

macro_rules! opaque {
    ($($name:ident),+) => {
        $(
            #[repr(C)]
            pub struct $name {
                _private: [u8; 0],
            }
        )+
    };
}

opaque!(
    RawPcm,
    RawHwParams,
    RawSwParams,
    RawStatus,
    RawPcmInfo,
    RawCtl,
    RawCardInfo
);

deadlib_os::library_api! {
    /// libasound entry points, named as in C.
    pub struct Api {
        snd_card_next: fn(*mut c_int) -> c_int;
        snd_card_get_name: fn(c_int, *mut *mut c_char) -> c_int;
        snd_ctl_open: fn(*mut *mut RawCtl, *const c_char, c_int) -> c_int;
        snd_ctl_close: fn(*mut RawCtl) -> c_int;
        snd_ctl_card_info_malloc: fn(*mut *mut RawCardInfo) -> c_int;
        snd_ctl_card_info_free: fn(*mut RawCardInfo);
        snd_ctl_card_info: fn(*mut RawCtl, *mut RawCardInfo) -> c_int;
        snd_ctl_card_info_get_name: fn(*const RawCardInfo) -> *const c_char;
        snd_ctl_pcm_next_device: fn(*mut RawCtl, *mut c_int) -> c_int;
        snd_ctl_pcm_info: fn(*mut RawCtl, *mut RawPcmInfo) -> c_int;
        snd_pcm_info_malloc: fn(*mut *mut RawPcmInfo) -> c_int;
        snd_pcm_info_free: fn(*mut RawPcmInfo);
        snd_pcm_info_set_device: fn(*mut RawPcmInfo, c_uint);
        snd_pcm_info_set_subdevice: fn(*mut RawPcmInfo, c_uint);
        snd_pcm_info_set_stream: fn(*mut RawPcmInfo, c_uint);
        snd_pcm_info_get_name: fn(*const RawPcmInfo) -> *const c_char;
        snd_pcm_info_get_card: fn(*const RawPcmInfo) -> c_int;
        snd_pcm_info_get_device: fn(*const RawPcmInfo) -> c_uint;
        snd_pcm_info: fn(*mut RawPcm, *mut RawPcmInfo) -> c_int;
        snd_pcm_open: fn(*mut *mut RawPcm, *const c_char, c_uint, c_int) -> c_int;
        snd_pcm_close: fn(*mut RawPcm) -> c_int;
        snd_pcm_start: fn(*mut RawPcm) -> c_int;
        snd_pcm_drop: fn(*mut RawPcm) -> c_int;
        snd_pcm_recover: fn(*mut RawPcm, c_int, c_int) -> c_int;
        snd_pcm_wait: fn(*mut RawPcm, c_int) -> c_int;
        snd_pcm_state: fn(*mut RawPcm) -> c_uint;
        snd_pcm_delay: fn(*mut RawPcm, *mut SFrames) -> c_int;
        snd_pcm_writei: fn(*mut RawPcm, *const c_void, UFrames) -> SFrames;
        snd_pcm_hw_params: fn(*mut RawPcm, *mut RawHwParams) -> c_int;
        snd_pcm_hw_params_current: fn(*mut RawPcm, *mut RawHwParams) -> c_int;
        snd_pcm_hw_params_malloc: fn(*mut *mut RawHwParams) -> c_int;
        snd_pcm_hw_params_free: fn(*mut RawHwParams);
        snd_pcm_hw_params_any: fn(*mut RawPcm, *mut RawHwParams) -> c_int;
        snd_pcm_hw_params_test_access: fn(*mut RawPcm, *mut RawHwParams, c_uint) -> c_int;
        snd_pcm_hw_params_set_access: fn(*mut RawPcm, *mut RawHwParams, c_uint) -> c_int;
        snd_pcm_hw_params_test_format: fn(*mut RawPcm, *mut RawHwParams, c_int) -> c_int;
        snd_pcm_hw_params_set_format: fn(*mut RawPcm, *mut RawHwParams, c_int) -> c_int;
        snd_pcm_hw_params_set_rate_resample: fn(*mut RawPcm, *mut RawHwParams, c_uint) -> c_int;
        snd_pcm_hw_params_test_channels: fn(*mut RawPcm, *mut RawHwParams, c_uint) -> c_int;
        snd_pcm_hw_params_set_channels: fn(*mut RawPcm, *mut RawHwParams, c_uint) -> c_int;
        snd_pcm_hw_params_get_channels: fn(*const RawHwParams, *mut c_uint) -> c_int;
        snd_pcm_hw_params_get_channels_min: fn(*const RawHwParams, *mut c_uint) -> c_int;
        snd_pcm_hw_params_test_rate: fn(*mut RawPcm, *mut RawHwParams, c_uint, c_int) -> c_int;
        snd_pcm_hw_params_set_rate: fn(*mut RawPcm, *mut RawHwParams, c_uint, c_int) -> c_int;
        snd_pcm_hw_params_set_rate_near: fn(*mut RawPcm, *mut RawHwParams, *mut c_uint, *mut c_int) -> c_int;
        snd_pcm_hw_params_get_rate: fn(*const RawHwParams, *mut c_uint, *mut c_int) -> c_int;
        snd_pcm_hw_params_get_rate_min: fn(*const RawHwParams, *mut c_uint, *mut c_int) -> c_int;
        snd_pcm_hw_params_get_rate_max: fn(*const RawHwParams, *mut c_uint, *mut c_int) -> c_int;
        snd_pcm_hw_params_set_period_size_near: fn(*mut RawPcm, *mut RawHwParams, *mut UFrames, *mut c_int) -> c_int;
        snd_pcm_hw_params_get_period_size: fn(*const RawHwParams, *mut UFrames, *mut c_int) -> c_int;
        snd_pcm_hw_params_set_buffer_size_near: fn(*mut RawPcm, *mut RawHwParams, *mut UFrames) -> c_int;
        snd_pcm_hw_params_get_buffer_size: fn(*const RawHwParams, *mut UFrames) -> c_int;
        snd_pcm_sw_params: fn(*mut RawPcm, *mut RawSwParams) -> c_int;
        snd_pcm_sw_params_current: fn(*mut RawPcm, *mut RawSwParams) -> c_int;
        snd_pcm_sw_params_malloc: fn(*mut *mut RawSwParams) -> c_int;
        snd_pcm_sw_params_free: fn(*mut RawSwParams);
        snd_pcm_sw_params_set_start_threshold: fn(*mut RawPcm, *mut RawSwParams, UFrames) -> c_int;
        snd_pcm_sw_params_set_stop_threshold: fn(*mut RawPcm, *mut RawSwParams, UFrames) -> c_int;
        snd_pcm_sw_params_set_avail_min: fn(*mut RawPcm, *mut RawSwParams, UFrames) -> c_int;
        snd_pcm_sw_params_set_tstamp_mode: fn(*mut RawPcm, *mut RawSwParams, c_uint) -> c_int;
        snd_pcm_sw_params_set_tstamp_type: fn(*mut RawPcm, *mut RawSwParams, c_uint) -> c_int;
        snd_pcm_status_malloc: fn(*mut *mut RawStatus) -> c_int;
        snd_pcm_status_free: fn(*mut RawStatus);
        snd_pcm_status: fn(*mut RawPcm, *mut RawStatus) -> c_int;
        snd_pcm_status_get_delay: fn(*const RawStatus) -> SFrames;
        snd_pcm_status_get_htstamp: fn(*const RawStatus, *mut Timespec);
    }
}

const LIBRARY_NAMES: &[&str] = &["libasound.so.2", "libasound.so"];

fn open_library() -> Result<Library, String> {
    // Test builds can swap in a fixture that wraps libasound
    // (see scripts/alsa_fixture.c).
    #[cfg(test)]
    if let Ok(fixture) = std::env::var("ALSA_FIXTURE_LIBRARY") {
        return Library::open(&[fixture.as_str()]);
    }
    Library::open(LIBRARY_NAMES)
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

/// libasound, loaded on first use and kept for the life of the process.
fn api() -> Result<&'static Api, Error> {
    API.get_or_init(|| {
        // SAFETY: every `Api` field is declared with its libasound prototype.
        open_library().and_then(|library| unsafe { Api::load(library) })
    })
    .as_ref()
    .map_err(|message| Error::Unavailable(message.as_str()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// libasound could not be loaded.
    Unavailable(&'static str),
    /// A libasound call returned a negative error code.
    Call { function: &'static str, code: c_int },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unavailable(message) => write!(f, "libasound is unavailable: {message}"),
            Self::Call { function, code } => write!(
                f,
                "{function} failed: {}",
                std::io::Error::from_raw_os_error(code.saturating_neg())
            ),
        }
    }
}

/// Calls a libasound function that returns a negative error code on failure.
macro_rules! check {
    ($api:expr, $function:ident($($arg:expr),* $(,)?)) => {{
        // SAFETY: the wrappers only pass handles they own, which stay live
        // until their `Drop`, and pointers to locals of the declared types.
        let code: c_int = unsafe { ($api.$function)($($arg),*) };
        if code < 0 {
            Err(Error::Call {
                function: stringify!($function),
                code,
            })
        } else {
            Ok(code)
        }
    }};
}

/// Borrows a C string owned by an ALSA object; `None` if null or not UTF-8.
///
/// # Safety
///
/// `text` is null or a NUL-terminated string that outlives `'a`.
unsafe fn borrowed_text<'a>(text: *const c_char) -> Option<&'a str> {
    if text.is_null() {
        return None;
    }
    // SAFETY: non-null and NUL-terminated, as the caller guarantees.
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}

/// The installed sound card numbers, in order.
pub fn cards() -> Result<impl Iterator<Item = u32>, Error> {
    let api = api()?;
    let mut card: c_int = -1;
    Ok(std::iter::from_fn(move || {
        check!(api, snd_card_next(&mut card)).ok()?;
        u32::try_from(card).ok()
    }))
}

/// The short name of a sound card.
pub fn card_name(card: u32) -> Option<String> {
    let api = api().ok()?;
    let mut name = ptr::null_mut();
    check!(
        api,
        snd_card_get_name(c_int::try_from(card).ok()?, &mut name)
    )
    .ok()?;
    // SAFETY: on success `name` is null or a NUL-terminated string from malloc.
    let text = unsafe { borrowed_text(name) }.map(str::to_owned);
    // SAFETY: the caller of `snd_card_get_name` owns and frees the string.
    unsafe { free(name.cast()) };
    text
}

/// A sound card's control interface.
pub struct Ctl {
    api: &'static Api,
    raw: *mut RawCtl,
}

impl Ctl {
    pub fn open(name: &CStr) -> Result<Self, Error> {
        let api = api()?;
        let mut raw = ptr::null_mut();
        check!(api, snd_ctl_open(&mut raw, name.as_ptr(), 0))?;
        Ok(Self { api, raw })
    }

    pub fn card_info(&self) -> Result<CardInfo, Error> {
        let info = CardInfo::new(self.api)?;
        check!(self.api, snd_ctl_card_info(self.raw, info.raw))?;
        Ok(info)
    }

    /// The card's PCM device numbers, in order.
    pub fn pcm_devices(&self) -> impl Iterator<Item = u32> + '_ {
        let mut device: c_int = -1;
        std::iter::from_fn(move || {
            check!(self.api, snd_ctl_pcm_next_device(self.raw, &mut device)).ok()?;
            u32::try_from(device).ok()
        })
    }

    /// Playback details of subdevice 0 of a PCM device.
    pub fn playback_info(&self, device: u32) -> Result<PcmInfo, Error> {
        let info = PcmInfo::new(self.api)?;
        // SAFETY: `info` is a live allocation; the setters only store values.
        unsafe {
            (self.api.snd_pcm_info_set_device)(info.raw, device);
            (self.api.snd_pcm_info_set_subdevice)(info.raw, 0);
            (self.api.snd_pcm_info_set_stream)(info.raw, STREAM_PLAYBACK);
        }
        check!(self.api, snd_ctl_pcm_info(self.raw, info.raw))?;
        Ok(info)
    }
}

impl Drop for Ctl {
    fn drop(&mut self) {
        // SAFETY: the handle came from `snd_ctl_open` and is closed once.
        unsafe { (self.api.snd_ctl_close)(self.raw) };
    }
}

pub struct CardInfo {
    api: &'static Api,
    raw: *mut RawCardInfo,
}

impl CardInfo {
    fn new(api: &'static Api) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        check!(api, snd_ctl_card_info_malloc(&mut raw))?;
        Ok(Self { api, raw })
    }

    pub fn name(&self) -> Option<&str> {
        // SAFETY: the name lives inside `self.raw`.
        unsafe { borrowed_text((self.api.snd_ctl_card_info_get_name)(self.raw)) }
    }
}

impl Drop for CardInfo {
    fn drop(&mut self) {
        // SAFETY: allocated by `snd_ctl_card_info_malloc`, freed once.
        unsafe { (self.api.snd_ctl_card_info_free)(self.raw) };
    }
}

pub struct PcmInfo {
    api: &'static Api,
    raw: *mut RawPcmInfo,
}

impl PcmInfo {
    fn new(api: &'static Api) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        check!(api, snd_pcm_info_malloc(&mut raw))?;
        Ok(Self { api, raw })
    }

    pub fn name(&self) -> Option<&str> {
        // SAFETY: the name lives inside `self.raw`.
        unsafe { borrowed_text((self.api.snd_pcm_info_get_name)(self.raw)) }
    }

    /// The card number, or negative when the PCM is not backed by a card.
    pub fn card(&self) -> c_int {
        // SAFETY: `self.raw` is a live allocation.
        unsafe { (self.api.snd_pcm_info_get_card)(self.raw) }
    }

    pub fn device(&self) -> u32 {
        // SAFETY: `self.raw` is a live allocation.
        unsafe { (self.api.snd_pcm_info_get_device)(self.raw) }
    }
}

impl Drop for PcmInfo {
    fn drop(&mut self) {
        // SAFETY: allocated by `snd_pcm_info_malloc`, freed once.
        unsafe { (self.api.snd_pcm_info_free)(self.raw) };
    }
}

/// One `snd_pcm_status` report.
#[derive(Clone, Copy)]
pub struct Status {
    /// Frames queued ahead of the speaker.
    pub delay: SFrames,
    /// When the report was taken, in `CLOCK_MONOTONIC`.
    pub htstamp: Timespec,
}

/// A blocking playback PCM.
pub struct Pcm {
    api: &'static Api,
    raw: *mut RawPcm,
    /// Reused by every `status` call so the render loop does not allocate.
    status: *mut RawStatus,
}

impl Pcm {
    pub fn open(name: &CStr) -> Result<Self, Error> {
        let api = api()?;
        let mut raw = ptr::null_mut();
        check!(
            api,
            snd_pcm_open(&mut raw, name.as_ptr(), STREAM_PLAYBACK, 0)
        )?;
        let mut status = ptr::null_mut();
        if let Err(error) = check!(api, snd_pcm_status_malloc(&mut status)) {
            // SAFETY: `raw` was just opened and is not used again.
            unsafe { (api.snd_pcm_close)(raw) };
            return Err(error);
        }
        Ok(Self { api, raw, status })
    }

    pub fn info(&self) -> Result<PcmInfo, Error> {
        let info = PcmInfo::new(self.api)?;
        check!(self.api, snd_pcm_info(self.raw, info.raw))?;
        Ok(info)
    }

    /// Installs the single configuration `params` narrowed down to.
    pub fn hw_params(&self, params: &HwParams<'_>) -> Result<(), Error> {
        check!(self.api, snd_pcm_hw_params(self.raw, params.raw)).map(drop)
    }

    pub fn hw_params_current(&self) -> Result<HwParams<'_>, Error> {
        let params = HwParams::new(self)?;
        check!(self.api, snd_pcm_hw_params_current(self.raw, params.raw))?;
        Ok(params)
    }

    pub fn sw_params(&self, params: &SwParams<'_>) -> Result<(), Error> {
        check!(self.api, snd_pcm_sw_params(self.raw, params.raw)).map(drop)
    }

    pub fn sw_params_current(&self) -> Result<SwParams<'_>, Error> {
        let mut raw = ptr::null_mut();
        check!(self.api, snd_pcm_sw_params_malloc(&mut raw))?;
        let params = SwParams { pcm: self, raw };
        check!(self.api, snd_pcm_sw_params_current(self.raw, params.raw))?;
        Ok(params)
    }

    pub fn start(&self) -> Result<(), Error> {
        check!(self.api, snd_pcm_start(self.raw)).map(drop)
    }

    /// Stops playback, discarding queued frames.
    pub fn stop(&self) -> Result<(), Error> {
        check!(self.api, snd_pcm_drop(self.raw)).map(drop)
    }

    /// Recovers from an underrun or suspend reported by a failed write.
    pub fn recover(&self, error: Error) -> Result<(), Error> {
        let Error::Call { code, .. } = error else {
            return Err(error);
        };
        check!(self.api, snd_pcm_recover(self.raw, code, 1)).map(drop)
    }

    /// Waits until the device can take frames; false on timeout.
    pub fn wait(&self, timeout_ms: c_int) -> Result<bool, Error> {
        check!(self.api, snd_pcm_wait(self.raw, timeout_ms)).map(|ready| ready == 1)
    }

    pub fn state(&self) -> c_uint {
        // SAFETY: `self.raw` is an open PCM.
        unsafe { (self.api.snd_pcm_state)(self.raw) }
    }

    pub fn delay(&self) -> Result<SFrames, Error> {
        let mut delay = 0;
        check!(self.api, snd_pcm_delay(self.raw, &mut delay))?;
        Ok(delay)
    }

    pub fn status(&self) -> Result<Status, Error> {
        check!(self.api, snd_pcm_status(self.raw, self.status))?;
        let mut htstamp = Timespec::default();
        // SAFETY: `self.status` was just filled by `snd_pcm_status`.
        let delay = unsafe {
            (self.api.snd_pcm_status_get_htstamp)(self.status, &mut htstamp);
            (self.api.snd_pcm_status_get_delay)(self.status)
        };
        Ok(Status { delay, htstamp })
    }

    /// Writes interleaved frames; returns how many frames were taken.
    pub fn writei(&self, samples: &[i16], channels: usize) -> Result<usize, Error> {
        let frames = samples.len() / channels.max(1);
        // SAFETY: `samples` holds at least `frames` interleaved frames of the
        // configured S16 format and channel count.
        let written = unsafe {
            (self.api.snd_pcm_writei)(self.raw, samples.as_ptr().cast(), frames as UFrames)
        };
        usize::try_from(written).map_err(|_| Error::Call {
            function: "snd_pcm_writei",
            code: written as c_int,
        })
    }
}

impl Drop for Pcm {
    fn drop(&mut self) {
        // SAFETY: both came from this PCM's `open` and are released once.
        unsafe {
            (self.api.snd_pcm_status_free)(self.status);
            (self.api.snd_pcm_close)(self.raw);
        }
    }
}

/// A hardware configuration space for one PCM.
pub struct HwParams<'a> {
    pcm: &'a Pcm,
    raw: *mut RawHwParams,
}

impl<'a> HwParams<'a> {
    fn new(pcm: &'a Pcm) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        check!(pcm.api, snd_pcm_hw_params_malloc(&mut raw))?;
        Ok(Self { pcm, raw })
    }

    /// Every configuration the PCM supports.
    pub fn any(pcm: &'a Pcm) -> Result<Self, Error> {
        let params = Self::new(pcm)?;
        check!(pcm.api, snd_pcm_hw_params_any(pcm.raw, params.raw))?;
        Ok(params)
    }

    pub fn test_access(&self, access: c_uint) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_test_access(pcm, self.raw, access)).map(drop)
    }

    pub fn set_access(&self, access: c_uint) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_set_access(pcm, self.raw, access)).map(drop)
    }

    pub fn test_format(&self, format: c_int) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_test_format(pcm, self.raw, format)).map(drop)
    }

    pub fn set_format(&self, format: c_int) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_set_format(pcm, self.raw, format)).map(drop)
    }

    pub fn set_rate_resample(&self, resample: bool) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let resample = c_uint::from(resample);
        check!(
            api,
            snd_pcm_hw_params_set_rate_resample(pcm, self.raw, resample)
        )
        .map(drop)
    }

    pub fn test_channels(&self, channels: u32) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(
            api,
            snd_pcm_hw_params_test_channels(pcm, self.raw, channels)
        )
        .map(drop)
    }

    pub fn set_channels(&self, channels: u32) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_set_channels(pcm, self.raw, channels)).map(drop)
    }

    pub fn get_channels(&self) -> Result<u32, Error> {
        let mut channels = 0;
        check!(
            self.pcm.api,
            snd_pcm_hw_params_get_channels(self.raw, &mut channels)
        )?;
        Ok(channels)
    }

    pub fn get_channels_min(&self) -> Result<u32, Error> {
        let mut channels = 0;
        check!(
            self.pcm.api,
            snd_pcm_hw_params_get_channels_min(self.raw, &mut channels)
        )?;
        Ok(channels)
    }

    pub fn test_rate(&self, rate_hz: u32) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_test_rate(pcm, self.raw, rate_hz, 0)).map(drop)
    }

    pub fn set_rate(&self, rate_hz: u32) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_hw_params_set_rate(pcm, self.raw, rate_hz, 0)).map(drop)
    }

    /// Picks the supported rate nearest `rate_hz` and returns it.
    pub fn set_rate_near(&self, rate_hz: u32) -> Result<u32, Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let (mut rate_hz, mut direction) = (rate_hz, DIRECTION_NEAREST);
        check!(
            api,
            snd_pcm_hw_params_set_rate_near(pcm, self.raw, &mut rate_hz, &mut direction)
        )?;
        Ok(rate_hz)
    }

    pub fn get_rate(&self) -> Result<u32, Error> {
        let mut rate_hz = 0;
        let api = self.pcm.api;
        check!(
            api,
            snd_pcm_hw_params_get_rate(self.raw, &mut rate_hz, ptr::null_mut())
        )?;
        Ok(rate_hz)
    }

    pub fn get_rate_min(&self) -> Result<u32, Error> {
        let mut rate_hz = 0;
        let api = self.pcm.api;
        check!(
            api,
            snd_pcm_hw_params_get_rate_min(self.raw, &mut rate_hz, ptr::null_mut())
        )?;
        Ok(rate_hz)
    }

    pub fn get_rate_max(&self) -> Result<u32, Error> {
        let mut rate_hz = 0;
        let api = self.pcm.api;
        check!(
            api,
            snd_pcm_hw_params_get_rate_max(self.raw, &mut rate_hz, ptr::null_mut())
        )?;
        Ok(rate_hz)
    }

    /// Picks the supported period nearest `frames` and returns it.
    pub fn set_period_size_near(&self, frames: UFrames) -> Result<UFrames, Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let (mut frames, mut direction) = (frames, DIRECTION_NEAREST);
        check!(
            api,
            snd_pcm_hw_params_set_period_size_near(pcm, self.raw, &mut frames, &mut direction)
        )?;
        Ok(frames)
    }

    pub fn get_period_size(&self) -> Result<UFrames, Error> {
        let mut frames = 0;
        let api = self.pcm.api;
        check!(
            api,
            snd_pcm_hw_params_get_period_size(self.raw, &mut frames, ptr::null_mut())
        )?;
        Ok(frames)
    }

    /// Picks the supported buffer size nearest `frames` and returns it.
    pub fn set_buffer_size_near(&self, frames: UFrames) -> Result<UFrames, Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let mut frames = frames;
        check!(
            api,
            snd_pcm_hw_params_set_buffer_size_near(pcm, self.raw, &mut frames)
        )?;
        Ok(frames)
    }

    pub fn get_buffer_size(&self) -> Result<UFrames, Error> {
        let mut frames = 0;
        check!(
            self.pcm.api,
            snd_pcm_hw_params_get_buffer_size(self.raw, &mut frames)
        )?;
        Ok(frames)
    }
}

impl Drop for HwParams<'_> {
    fn drop(&mut self) {
        // SAFETY: allocated by `snd_pcm_hw_params_malloc`, freed once.
        unsafe { (self.pcm.api.snd_pcm_hw_params_free)(self.raw) };
    }
}

/// Software parameters for one PCM.
pub struct SwParams<'a> {
    pcm: &'a Pcm,
    raw: *mut RawSwParams,
}

impl SwParams<'_> {
    pub fn set_start_threshold(&self, frames: UFrames) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(
            api,
            snd_pcm_sw_params_set_start_threshold(pcm, self.raw, frames)
        )
        .map(drop)
    }

    pub fn set_stop_threshold(&self, frames: UFrames) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(
            api,
            snd_pcm_sw_params_set_stop_threshold(pcm, self.raw, frames)
        )
        .map(drop)
    }

    pub fn set_avail_min(&self, frames: UFrames) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        check!(api, snd_pcm_sw_params_set_avail_min(pcm, self.raw, frames)).map(drop)
    }

    /// Whether status reports carry timestamps.
    pub fn set_tstamp_mode(&self, enabled: bool) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let mode = if enabled { TSTAMP_ENABLE } else { TSTAMP_NONE };
        check!(api, snd_pcm_sw_params_set_tstamp_mode(pcm, self.raw, mode)).map(drop)
    }

    /// Stamps status reports with `CLOCK_MONOTONIC`, the host clock.
    pub fn set_tstamp_monotonic(&self) -> Result<(), Error> {
        let (api, pcm) = (self.pcm.api, self.pcm.raw);
        let clock = TSTAMP_TYPE_MONOTONIC;
        check!(api, snd_pcm_sw_params_set_tstamp_type(pcm, self.raw, clock)).map(drop)
    }
}

impl Drop for SwParams<'_> {
    fn drop(&mut self) {
        // SAFETY: allocated by `snd_pcm_sw_params_malloc`, freed once.
        unsafe { (self.pcm.api.snd_pcm_sw_params_free)(self.raw) };
    }
}
