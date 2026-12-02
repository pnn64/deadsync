//! The part of libpipewire-0.3 this backend calls, loaded at run time, with
//! the C layouts it shares.

use deadlib_os::dylib::Library;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr;
use std::sync::OnceLock;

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
    PwMainLoop,
    PwLoop,
    PwContext,
    PwCore,
    PwThreadLoop,
    PwProperties,
    PwStream,
    SpaDict,
    SpaPod
);

deadlib_os::library_api! {
    /// libpipewire entry points, named as in C.
    pub struct Api {
        pw_init: fn(*mut c_int, *mut *mut *mut c_char);
        pw_main_loop_new: fn(*const SpaDict) -> *mut PwMainLoop;
        pw_main_loop_get_loop: fn(*mut PwMainLoop) -> *mut PwLoop;
        pw_main_loop_destroy: fn(*mut PwMainLoop);
        pw_context_new: fn(*mut PwLoop, *mut PwProperties, usize) -> *mut PwContext;
        pw_context_connect: fn(*mut PwContext, *mut PwProperties, usize) -> *mut PwCore;
        pw_context_destroy: fn(*mut PwContext);
        pw_core_disconnect: fn(*mut PwCore) -> c_int;
        pw_thread_loop_new: fn(*const c_char, *const SpaDict) -> *mut PwThreadLoop;
        pw_thread_loop_get_loop: fn(*mut PwThreadLoop) -> *mut PwLoop;
        pw_thread_loop_destroy: fn(*mut PwThreadLoop);
        pw_thread_loop_start: fn(*mut PwThreadLoop) -> c_int;
        pw_thread_loop_stop: fn(*mut PwThreadLoop);
        pw_thread_loop_lock: fn(*mut PwThreadLoop);
        pw_thread_loop_unlock: fn(*mut PwThreadLoop);
        pw_thread_loop_timed_wait: fn(*mut PwThreadLoop, c_int) -> c_int;
        pw_thread_loop_signal: fn(*mut PwThreadLoop, bool);
        pw_properties_new_string: fn(*const c_char) -> *mut PwProperties;
        pw_stream_new_simple: fn(
            *mut PwLoop,
            *const c_char,
            *mut PwProperties,
            *const PwStreamEvents,
            *mut c_void,
        ) -> *mut PwStream;
        pw_stream_destroy: fn(*mut PwStream);
        pw_stream_connect: fn(*mut PwStream, c_uint, u32, c_uint, *mut *const SpaPod, u32) -> c_int;
        pw_stream_dequeue_buffer: fn(*mut PwStream) -> *mut PwBuffer;
        pw_stream_queue_buffer: fn(*mut PwStream, *mut PwBuffer) -> c_int;
        // PipeWire 0.3.50 and later. Its presence also implies
        // `PwBuffer::requested` (0.3.49).
        #[optional]
        pw_stream_get_time_n: fn(*mut PwStream, *mut PwTime, usize) -> c_int;
    }
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

/// libpipewire, loaded and initialized on first use, kept for the process.
pub fn api() -> Result<&'static Api, &'static str> {
    API.get_or_init(|| {
        let library = Library::open(&["libpipewire-0.3.so.0", "libpipewire-0.3.so"])?;
        // SAFETY: every `Api` field is declared with its PipeWire prototype.
        let api = unsafe { Api::load(library) }?;
        // SAFETY: `pw_init` accepts null arguments; this runs once.
        unsafe { (api.pw_init)(ptr::null_mut(), ptr::null_mut()) };
        Ok(api)
    })
    .as_ref()
    .map_err(String::as_str)
}

pub const STREAM_STATE_ERROR: c_int = -1;
pub const STREAM_STATE_UNCONNECTED: c_int = 0;
pub const STREAM_STATE_CONNECTING: c_int = 1;

pub const DIRECTION_OUTPUT: c_uint = 1;
pub const ID_ANY: u32 = u32::MAX;
/// `PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS | PW_STREAM_FLAG_RT_PROCESS`.
pub const STREAM_FLAGS: c_uint = 1 | (1 << 2) | (1 << 4);
/// The `pw_stream_events` layout this table matches.
const STREAM_EVENTS_VERSION: u32 = 2;

/// `struct pw_stream_events`. Only the callbacks this backend sets are typed
/// precisely; PipeWire calls nothing that is `None`.
#[repr(C)]
pub struct PwStreamEvents {
    pub version: u32,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    pub state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    pub control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    pub io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
    pub param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const SpaPod)>,
    pub add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    pub remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    pub process: Option<unsafe extern "C" fn(*mut c_void)>,
    pub drained: Option<unsafe extern "C" fn(*mut c_void)>,
    pub command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    pub trigger_done: Option<unsafe extern "C" fn(*mut c_void)>,
}

impl PwStreamEvents {
    pub const fn new(
        state_changed: unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char),
        process: unsafe extern "C" fn(*mut c_void),
    ) -> Self {
        Self {
            version: STREAM_EVENTS_VERSION,
            destroy: None,
            state_changed: Some(state_changed),
            control_info: None,
            io_changed: None,
            param_changed: None,
            add_buffer: None,
            remove_buffer: None,
            process: Some(process),
            drained: None,
            command: None,
            trigger_done: None,
        }
    }
}

/// `struct pw_buffer`, up to the fields this backend reads.
#[repr(C)]
pub struct PwBuffer {
    pub buffer: *mut SpaBuffer,
    pub user_data: *mut c_void,
    pub size: u64,
    /// Frames the resampler wants this cycle; 0 for no suggestion. Only
    /// present from PipeWire 0.3.49.
    pub requested: u64,
}

#[repr(C)]
pub struct SpaBuffer {
    pub n_metas: u32,
    pub n_datas: u32,
    pub metas: *mut c_void,
    pub datas: *mut SpaData,
}

#[repr(C)]
pub struct SpaData {
    pub kind: u32,
    pub flags: u32,
    pub fd: i64,
    pub mapoffset: u32,
    pub maxsize: u32,
    pub data: *mut c_void,
    pub chunk: *mut SpaChunk,
}

#[repr(C)]
pub struct SpaChunk {
    pub offset: u32,
    pub size: u32,
    pub stride: i32,
    pub flags: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SpaFraction {
    pub num: u32,
    pub denom: u32,
}

/// `struct pw_time` as of PipeWire 1.1; older libraries fill a prefix.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PwTime {
    /// `CLOCK_MONOTONIC` nanoseconds of this report, updated every cycle.
    pub now: i64,
    /// The unit of `ticks` and `delay`, in seconds.
    pub rate: SpaFraction,
    pub ticks: u64,
    /// Ticks until the next written frame reaches the device.
    pub delay: i64,
    /// Application-defined buffer sizes queued in the stream; we publish frames.
    pub queued: u64,
    /// Frames held in the resampler (0.3.50).
    pub buffered: u64,
    pub queued_buffers: u32,
    pub avail_buffers: u32,
    pub size: u64,
}

const SPA_TYPE_ID: u32 = 3;
const SPA_TYPE_INT: u32 = 4;
const SPA_TYPE_ARRAY: u32 = 13;
const SPA_TYPE_OBJECT: u32 = 15;
const SPA_TYPE_OBJECT_FORMAT: u32 = 0x40003;
const SPA_PARAM_ENUM_FORMAT: u32 = 3;
const SPA_FORMAT_MEDIA_TYPE: u32 = 1;
const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 2;
const SPA_FORMAT_AUDIO_FORMAT: u32 = 0x10001;
const SPA_FORMAT_AUDIO_RATE: u32 = 0x10003;
const SPA_FORMAT_AUDIO_CHANNELS: u32 = 0x10004;
const SPA_FORMAT_AUDIO_POSITION: u32 = 0x10005;
const SPA_MEDIA_TYPE_AUDIO: u32 = 1;
const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;
#[cfg(target_endian = "little")]
const SPA_AUDIO_FORMAT_F32: u32 = 0x11b;
#[cfg(target_endian = "big")]
const SPA_AUDIO_FORMAT_F32: u32 = 0x11c;
const SPA_AUDIO_CHANNEL_FL: u32 = 3;
const SPA_AUDIO_CHANNEL_FR: u32 = 4;
/// `SPA_AUDIO_MAX_CHANNELS`; more channels go without positions.
const SPA_AUDIO_MAX_CHANNELS: u32 = 64;

/// An `EnumFormat` parameter pod for interleaved native-endian F32 audio.
#[repr(C, align(8))]
pub struct FormatPod {
    words: [u32; 4 + 5 * 6 + 6 + SPA_AUDIO_MAX_CHANNELS as usize],
}

impl FormatPod {
    /// Lays the pod out as `spa_format_audio_raw_build` does for
    /// `SPA_AUDIO_INFO_RAW_INIT(.format = F32, .rate, .channels)` with the
    /// first two positions set to front left and right.
    pub fn audio_f32(rate: u32, channels: u32) -> Self {
        let mut pod = Self {
            words: [0; 4 + 5 * 6 + 6 + SPA_AUDIO_MAX_CHANNELS as usize],
        };
        let mut len = 0;
        let mut push = |values: &[u32]| {
            pod.words[len..len + values.len()].copy_from_slice(values);
            len += values.len();
        };
        // Object header, then its body: object type and parameter id.
        push(&[
            0,
            SPA_TYPE_OBJECT,
            SPA_TYPE_OBJECT_FORMAT,
            SPA_PARAM_ENUM_FORMAT,
        ]);
        // Each property: key, flags, then a value pod padded to 8 bytes.
        push(&[
            SPA_FORMAT_MEDIA_TYPE,
            0,
            4,
            SPA_TYPE_ID,
            SPA_MEDIA_TYPE_AUDIO,
            0,
        ]);
        push(&[
            SPA_FORMAT_MEDIA_SUBTYPE,
            0,
            4,
            SPA_TYPE_ID,
            SPA_MEDIA_SUBTYPE_RAW,
            0,
        ]);
        push(&[
            SPA_FORMAT_AUDIO_FORMAT,
            0,
            4,
            SPA_TYPE_ID,
            SPA_AUDIO_FORMAT_F32,
            0,
        ]);
        if rate != 0 {
            push(&[SPA_FORMAT_AUDIO_RATE, 0, 4, SPA_TYPE_INT, rate, 0]);
        }
        if channels != 0 {
            push(&[SPA_FORMAT_AUDIO_CHANNELS, 0, 4, SPA_TYPE_INT, channels, 0]);
            if channels <= SPA_AUDIO_MAX_CHANNELS {
                // An array of ids: array header, element header, elements.
                let size = 8 + 4 * channels;
                push(&[
                    SPA_FORMAT_AUDIO_POSITION,
                    0,
                    size,
                    SPA_TYPE_ARRAY,
                    4,
                    SPA_TYPE_ID,
                ]);
                for channel in 0..channels {
                    push(&[match channel {
                        0 if channels >= 2 => SPA_AUDIO_CHANNEL_FL,
                        1 => SPA_AUDIO_CHANNEL_FR,
                        _ => 0,
                    }]);
                }
                if channels % 2 == 1 {
                    push(&[0]);
                }
            }
        }
        // The object size counts everything after its own 8-byte header.
        pod.words[0] = (len * 4 - 8) as u32;
        pod
    }

    pub fn as_ptr(&self) -> *const SpaPod {
        self.words.as_ptr().cast()
    }

    #[cfg(test)]
    fn words(&self) -> &[u32] {
        let len = (self.words[0] as usize + 8) / 4;
        &self.words[..len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_c_headers() {
        let word = size_of::<usize>();
        assert_eq!(size_of::<PwStreamEvents>(), 12 * word);
        assert_eq!(size_of::<SpaChunk>(), 16);
        assert_eq!(size_of::<SpaFraction>(), 8);
        assert_eq!(size_of::<PwTime>(), 64);
        if word == 8 {
            assert_eq!(size_of::<SpaBuffer>(), 24);
            assert_eq!(size_of::<SpaData>(), 40);
            assert_eq!(std::mem::offset_of!(PwBuffer, requested), 24);
            assert_eq!(std::mem::offset_of!(SpaData, maxsize), 20);
            assert_eq!(std::mem::offset_of!(SpaData, chunk), 32);
            assert_eq!(std::mem::offset_of!(PwTime, buffered), 40);
        }
    }

    /// Words of `spa_format_audio_raw_build` from the PipeWire 1.4.2 headers.
    #[test]
    fn format_pods_match_the_spa_builder() {
        const HEAD: [u32; 34] = [
            0, 0xf, 0x40003, 0x3, 0x1, 0, 0x4, 0x3, 0x1, 0, 0x2, 0, 0x4, 0x3, 0x1, 0, 0x10001, 0,
            0x4, 0x3, 0x11b, 0, 0x10003, 0, 0x4, 0x4, 0, 0, 0x10004, 0, 0x4, 0x4, 0, 0,
        ];
        let expected = |size: u32, rate: u32, channels: u32, tail: &[u32]| {
            let mut words = HEAD.to_vec();
            words[0] = size;
            words[26] = rate;
            words[32] = channels;
            words.extend_from_slice(tail);
            words
        };
        assert_eq!(
            FormatPod::audio_f32(48_000, 2).words(),
            expected(
                0xa0,
                0xbb80,
                2,
                &[0x10005, 0, 0x10, 0xd, 0x4, 0x3, 0x3, 0x4]
            )
        );
        assert_eq!(
            FormatPod::audio_f32(44_100, 1).words(),
            expected(0xa0, 0xac44, 1, &[0x10005, 0, 0xc, 0xd, 0x4, 0x3, 0, 0])
        );
        assert_eq!(
            FormatPod::audio_f32(96_000, 6).words(),
            expected(
                0xb0,
                0x17700,
                6,
                &[0x10005, 0, 0x20, 0xd, 0x4, 0x3, 0x3, 0x4, 0, 0, 0, 0]
            )
        );
        let mut tail = vec![0x10005, 0, 0x88, 0xd, 0x4, 0x3, 0x3, 0x4];
        tail.resize(tail.len() + 30, 0);
        assert_eq!(
            FormatPod::audio_f32(192_000, 32).words(),
            expected(0x118, 0x2ee00, 32, &tail)
        );
        assert_eq!(FormatPod::audio_f32(48_000, 64).words().len(), 104);
        assert_eq!(FormatPod::audio_f32(48_000, 65).words().len(), 34);
    }
}
