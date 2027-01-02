#![cfg(target_os = "linux")]

mod sys;

use deadlib_audio_core::diag::Level;
use deadlib_audio_core::{
    AudioOutputMode, CallbackInfo, OutputBackendReady, OutputBufferMut, OutputTelemetryClock,
    OutputTimingQuality, RenderState, SfxReceiver, info, log_enabled, note_output_clock_fallback,
    note_output_underrun, publish_output_timing, publish_output_timing_quality,
    report_audio_render_callback, warn,
};
use deadlib_os::host_time::now_nanos;
use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};
use sys::{Api, FormatPod, PwBuffer, PwStream, PwStreamEvents, PwThreadLoop, PwTime};

pub struct PipeWireOutputPrep {
    device_name: String,
    sample_rate_hz: u32,
    channels: usize,
}

static PIPEWIRE_AVAILABLE: OnceLock<bool> = OnceLock::new();

pub fn is_available() -> bool {
    *PIPEWIRE_AVAILABLE.get_or_init(|| sys::api().is_ok_and(daemon_accepts_connection))
}

fn daemon_accepts_connection(api: &Api) -> bool {
    // SAFETY: each object is checked for null and destroyed once, in reverse
    // order of creation.
    unsafe {
        let main_loop = (api.pw_main_loop_new)(ptr::null());
        if main_loop.is_null() {
            return false;
        }
        let main_loop_loop = (api.pw_main_loop_get_loop)(main_loop);
        let context = (api.pw_context_new)(main_loop_loop, ptr::null_mut(), 0);
        let mut available = false;
        if !context.is_null() {
            let core = (api.pw_context_connect)(context, ptr::null_mut(), 0);
            available = !core.is_null();
            if available {
                (api.pw_core_disconnect)(core);
            }
            (api.pw_context_destroy)(context);
        }
        (api.pw_main_loop_destroy)(main_loop);
        available
    }
}

impl PipeWireOutputPrep {
    pub fn ready(&self) -> OutputBackendReady {
        OutputBackendReady {
            device_sample_rate: self.sample_rate_hz,
            device_channels: self.channels,
            device_name: self.device_name.clone(),
            backend_name: "pipewire-shared",
            requested_output_mode: AudioOutputMode::Shared,
            fallback_from_native: false,
            timing_clock: OutputTelemetryClock::Monotonic,
            timing_quality: OutputTimingQuality::Fallback,
        }
    }
}

/// State shared with PipeWire's callbacks. It is boxed at a stable address
/// and freed only after the stream is destroyed.
struct Shared {
    api: &'static Api,
    thread_loop: *mut PwThreadLoop,
    stream: AtomicPtr<PwStream>,
    /// PipeWire keeps a pointer to this table for the stream's life.
    events: PwStreamEvents,
    state: AtomicI32,
    error: Mutex<Option<String>>,
    /// Touched only by `on_process`, on PipeWire's data thread.
    callback: UnsafeCell<CallbackState>,
    sample_rate_hz: u32,
    channels: u32,
}

pub struct PipeWireOutputStream {
    shared: NonNull<Shared>,
    loop_running: bool,
}

impl Drop for PipeWireOutputStream {
    fn drop(&mut self) {
        // SAFETY: `shared` came from `Box::leak` in `start`. Stopping the loop
        // and destroying the stream end every callback before the box is freed.
        unsafe {
            let shared = self.shared.as_ref();
            let api = shared.api;
            if self.loop_running {
                (api.pw_thread_loop_stop)(shared.thread_loop);
            }
            let stream = shared.stream.load(Ordering::Acquire);
            if !stream.is_null() {
                (api.pw_stream_destroy)(stream);
            }
            (api.pw_thread_loop_destroy)(shared.thread_loop);
            drop(Box::from_raw(self.shared.as_ptr()));
        }
    }
}

/// Holds the thread-loop lock until dropped.
struct LoopLock {
    api: &'static Api,
    thread_loop: *mut PwThreadLoop,
}

impl LoopLock {
    fn new(api: &'static Api, thread_loop: *mut PwThreadLoop) -> Self {
        // SAFETY: the loop outlives this guard.
        unsafe { (api.pw_thread_loop_lock)(thread_loop) };
        Self { api, thread_loop }
    }
}

impl Drop for LoopLock {
    fn drop(&mut self) {
        // SAFETY: locked in `new`.
        unsafe { (self.api.pw_thread_loop_unlock)(self.thread_loop) };
    }
}

const PW_TIME_FUTURE_TOLERANCE_NS: u64 = 50_000_000;
const PW_TIME_STALE_TOLERANCE_NS: u64 = 250_000_000;
const PW_TIME_NOW_REGRESSION_TOLERANCE_NS: u64 = 10_000_000;
const PW_TIME_HEARD_REGRESSION_TOLERANCE_NS: u64 = 25_000_000;

struct PwClockHealth {
    last_pw_now: u64,
    last_heard_at: u64,
    last_ticks: u64,
    last_size: u64,
}

impl PwClockHealth {
    #[inline(always)]
    const fn new() -> Self {
        Self {
            last_pw_now: 0,
            last_heard_at: 0,
            last_ticks: 0,
            last_size: 0,
        }
    }

    #[inline(always)]
    fn validate(&mut self, time: Option<PwTime>, sample_rate_hz: u32, now: u64) -> (Option<u64>, bool) {
        let Some(time) = time else {
            return (None, false);
        };
        let mut underrun = false;
        if time.ticks > 0 {
            if self.last_ticks > 0 && time.ticks > self.last_ticks {
                let quantum = time.size.max(self.last_size);
                if quantum > 0 && time.ticks - self.last_ticks > quantum.saturating_mul(2) {
                    underrun = true;
                }
            }
            self.last_ticks = time.ticks;
        }
        if time.size > 0 {
            self.last_size = time.size;
        }
        let Some(heard_at) = playback_nanos(time, sample_rate_hz) else {
            return (None, underrun);
        };
        let pw_now = time.now as u64;
        if now == 0
            || pw_now > now.saturating_add(PW_TIME_FUTURE_TOLERANCE_NS)
            || now.saturating_sub(pw_now) > PW_TIME_STALE_TOLERANCE_NS
            || (self.last_pw_now != 0
                && pw_now.saturating_add(PW_TIME_NOW_REGRESSION_TOLERANCE_NS) < self.last_pw_now)
            || (self.last_heard_at != 0
                && heard_at.saturating_add(PW_TIME_HEARD_REGRESSION_TOLERANCE_NS)
                    < self.last_heard_at)
        {
            return (None, underrun);
        }
        self.last_pw_now = pw_now;
        self.last_heard_at = heard_at;
        (Some(heard_at), underrun)
    }
}

struct CallbackState {
    render: RenderState,
    sfx_receiver: SfxReceiver,
    clock_health: PwClockHealth,
}

impl CallbackState {
    fn render_into(
        &mut self,
        data: &mut [u8],
        sample_rate_hz: u32,
        channels: usize,
        time: Option<PwTime>,
    ) -> usize {
        let sample_rate_hz = sample_rate_hz.max(1);
        let channels = channels.max(1);
        let stride = channels.saturating_mul(mem::size_of::<f32>());
        if stride == 0 {
            return 0;
        }
        let frames = data.len() / stride;
        let samples = frames.saturating_mul(channels);
        let bytes = samples.saturating_mul(mem::size_of::<f32>());
        if data.as_ptr().align_offset(mem::align_of::<f32>()) != 0 {
            data[..bytes].fill(0);
            note_output_underrun(now_nanos(), log_enabled!(Level::Trace));
            return bytes;
        }
        // SAFETY: alignment was checked above, `samples` was derived from the
        // available byte length, and PipeWire exclusively lends this mapped
        // buffer for the duration of the process callback.
        let output =
            unsafe { std::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<f32>(), samples) };
        let now = now_nanos();
        let (heard_at_nanos, tick_underrun) = self.clock_health.validate(time, sample_rate_hz, now);
        if tick_underrun {
            note_output_underrun(now, log_enabled!(Level::Trace));
        }
        let (anchor_nanos, quality) = callback_timing(heard_at_nanos, now);
        if heard_at_nanos.is_none() {
            note_output_clock_fallback(now, log_enabled!(Level::Trace));
        }
        let callback = CallbackInfo { anchor_nanos };
        let result = if heard_at_nanos.is_some() {
            self.render.render_with_device_clock(
                OutputBufferMut::F32(output),
                callback,
                self.sfx_receiver.try_iter(),
            )
        } else {
            self.render.render(
                OutputBufferMut::F32(output),
                callback,
                self.sfx_receiver.try_iter(),
            )
        };
        report_audio_render_callback(result, log_enabled!(Level::Trace), now_nanos);
        let period_ns = frames_to_nanos(sample_rate_hz, frames as u32);
        publish_output_timing(
            sample_rate_hz,
            period_ns,
            period_ns,
            frames as u32,
            0,
            frames as u32,
            heard_at_nanos.map_or(period_ns, |heard_at| heard_at.saturating_sub(now)),
        );
        publish_output_timing_quality(quality);
        bytes
    }
}

unsafe extern "C" fn on_state_changed(
    data: *mut c_void,
    _old: c_int,
    state: c_int,
    error: *const c_char,
) {
    // SAFETY: `data` is the `Shared` registered with the stream, which lives
    // until the stream is destroyed.
    let shared = unsafe { &*data.cast::<Shared>() };
    if state == sys::STREAM_STATE_ERROR {
        let message = if error.is_null() {
            "unknown PipeWire error".to_owned()
        } else {
            // SAFETY: PipeWire passes a NUL-terminated message for this call.
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        };
        warn!("PipeWire stream error: {message}");
        if let Ok(mut slot) = shared.error.lock() {
            *slot = Some(message);
        }
    }
    shared.state.store(state, Ordering::Release);
    // SAFETY: state changes arrive on the loop thread, which holds the lock.
    unsafe { (shared.api.pw_thread_loop_signal)(shared.thread_loop, false) };
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    // SAFETY: as in `on_state_changed`.
    let shared = unsafe { &*data.cast::<Shared>() };
    let stream = shared.stream.load(Ordering::Acquire);
    // SAFETY: the stream is connected while PipeWire calls `process`.
    let buffer = unsafe { (shared.api.pw_stream_dequeue_buffer)(stream) };
    if buffer.is_null() {
        return;
    }
    // SAFETY: the buffer stays lent until it is queued back, and this is the
    // stream's process callback.
    unsafe {
        fill_buffer(shared, stream, buffer);
        (shared.api.pw_stream_queue_buffer)(stream, buffer);
    }
}

/// Renders into the first data block of a dequeued buffer.
///
/// # Safety
///
/// `buffer` was dequeued from `stream` and is not yet queued back, and the
/// caller is the stream's process callback.
unsafe fn fill_buffer(shared: &Shared, stream: *mut PwStream, buffer: *mut PwBuffer) {
    // Queue accounting uses stream frames, including a zero-length packet when
    // the buffer metadata cannot be used.
    unsafe { (*buffer).size = 0 };
    // SAFETY: PipeWire hands out buffers with valid `spa_buffer` metadata.
    let spa_buffer = unsafe { (*buffer).buffer };
    if spa_buffer.is_null() || unsafe { (*spa_buffer).n_datas } == 0 {
        return;
    }
    // SAFETY: `n_datas > 0`, so the first data block exists.
    let data = unsafe { &mut *(*spa_buffer).datas };
    if data.data.is_null() || data.chunk.is_null() {
        return;
    }
    let stride = shared.channels * mem::size_of::<f32>() as u32;
    let time = query_time(shared, stream);
    let mut capacity = data.maxsize;
    // Fill only this cycle's request. A full buffer queues ahead of the device
    // and delays every later frame by the surplus. When PipeWire leaves
    // `requested == 0`, cap to the graph quantum (`time.size`) or our requested
    // latency instead of filling the entire `maxsize` allocation.
    let requested_frames = if shared.api.pw_stream_get_time_n.is_some() {
        // SAFETY: libraries with `pw_stream_get_time_n` have `requested`.
        unsafe { (*buffer).requested }
    } else {
        0
    };
    let target_frames = capped_cycle_frames(requested_frames, time, shared.sample_rate_hz);
    let target_bytes = target_frames.saturating_mul(u64::from(stride));
    if target_bytes > 0 && target_bytes < u64::from(capacity) {
        capacity = target_bytes as u32;
    }
    // SAFETY: PipeWire maps `maxsize` writable bytes at `data.data` for this
    // cycle, and `capacity <= maxsize`.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(data.data.cast::<u8>(), capacity as usize) };
    // SAFETY: only this callback touches the render state.
    let callback = unsafe { &mut *shared.callback.get() };
    let written = callback.render_into(
        bytes,
        shared.sample_rate_hz,
        shared.channels as usize,
        time,
    );
    // SAFETY: checked non-null above; the chunk belongs to this lent buffer.
    let chunk = unsafe { &mut *data.chunk };
    chunk.offset = 0;
    chunk.stride = stride as i32;
    chunk.size = written.min(data.maxsize as usize) as u32;
    // `pw_time.queued` sums this field, not the byte count in `spa_chunk`.
    unsafe { (*buffer).size = u64::from(chunk.size / stride) };
}

#[inline(always)]
fn capped_cycle_frames(requested_frames: u64, time: Option<PwTime>, sample_rate_hz: u32) -> u64 {
    if requested_frames > 0 {
        return requested_frames;
    }
    if let Some(time) = time
        && time.size > 0
    {
        return time.size;
    }
    u64::from(suggested_latency_frames(sample_rate_hz))
}

/// Queries the current `pw_time` report from PipeWire when supported.
fn query_time(shared: &Shared, stream: *mut PwStream) -> Option<PwTime> {
    let get_time = shared.api.pw_stream_get_time_n?;
    let mut time = PwTime::default();
    // SAFETY: `time` is a writable `pw_time` of the size passed.
    let result = unsafe { get_time(stream, &mut time, mem::size_of::<PwTime>()) };
    (result >= 0).then_some(time)
}

fn playback_nanos(time: PwTime, sample_rate_hz: u32) -> Option<u64> {
    const NANOS_PER_SECOND: i128 = 1_000_000_000;
    if time.now <= 0 || time.rate.num == 0 || time.rate.denom == 0 || sample_rate_hz == 0 {
        return None;
    }
    let stream_frames = i128::from(time.buffered) + i128::from(time.queued);
    let heard_at = i128::from(time.now)
        + i128::from(time.delay) * i128::from(time.rate.num) * NANOS_PER_SECOND
            / i128::from(time.rate.denom)
        + stream_frames * NANOS_PER_SECOND / i128::from(sample_rate_hz);
    u64::try_from(heard_at).ok().filter(|anchor| *anchor != 0)
}

fn callback_timing(heard_at_nanos: Option<u64>, now: u64) -> (u64, OutputTimingQuality) {
    match heard_at_nanos {
        Some(anchor) => (anchor, OutputTimingQuality::Trusted),
        None => (now, OutputTimingQuality::Fallback),
    }
}

pub fn prepare(
    requested_device_name: Option<String>,
    sample_rate_hz: u32,
    channels: usize,
) -> Result<PipeWireOutputPrep, String> {
    sys::api().map_err(|err| format!("PipeWire backend unavailable: {err}"))?;
    let device_name = match requested_device_name {
        Some(name) if !name.is_empty() => {
            format!("PipeWire default sink (requested '{name}' unsupported)")
        }
        _ => "PipeWire default sink".to_string(),
    };
    Ok(PipeWireOutputPrep {
        device_name,
        sample_rate_hz: sample_rate_hz.max(1),
        channels: channels.clamp(1, 32),
    })
}

pub fn start(
    prep: PipeWireOutputPrep,
    render: RenderState,
    sfx_receiver: SfxReceiver,
) -> Result<PipeWireOutputStream, String> {
    let api = sys::api().map_err(|err| format!("PipeWire backend unavailable: {err}"))?;
    // SAFETY: the name is NUL-terminated and no properties are passed.
    let thread_loop = unsafe { (api.pw_thread_loop_new)(c"pipewire_out".as_ptr(), ptr::null()) };
    if thread_loop.is_null() {
        return Err("failed to create PipeWire thread loop".to_string());
    }
    let shared = Box::new(Shared {
        api,
        thread_loop,
        stream: AtomicPtr::new(ptr::null_mut()),
        events: PwStreamEvents::new(on_state_changed, on_process),
        state: AtomicI32::new(sys::STREAM_STATE_UNCONNECTED),
        error: Mutex::new(None),
        callback: UnsafeCell::new(CallbackState {
            render,
            sfx_receiver,
            clock_health: PwClockHealth::new(),
        }),
        sample_rate_hz: prep.sample_rate_hz,
        channels: prep.channels as u32,
    });
    // From here on, dropping `output` tears down whatever has been created.
    let mut output = PipeWireOutputStream {
        shared: NonNull::from(Box::leak(shared)),
        loop_running: false,
    };
    connect(&mut output)?;
    info!(
        "PipeWire '{}' using {} Hz, {} ch shared output.",
        prep.device_name, prep.sample_rate_hz, prep.channels
    );
    publish_output_timing(prep.sample_rate_hz, 0, 0, 0, 0, 0, 0);
    publish_output_timing_quality(OutputTimingQuality::Fallback);
    Ok(output)
}

/// Starts the loop and connects the stream, then waits until PipeWire accepts
/// or rejects it. The loop lock is released before any failure is returned.
fn connect(output: &mut PipeWireOutputStream) -> Result<(), String> {
    // SAFETY: the shared state stays allocated until `output` drops.
    let shared = unsafe { output.shared.as_ref() };
    let api = shared.api;
    let _lock = LoopLock::new(api, shared.thread_loop);
    // SAFETY: the loop is live and locked.
    if unsafe { (api.pw_thread_loop_start)(shared.thread_loop) } < 0 {
        return Err("failed to start PipeWire thread loop".to_string());
    }
    output.loop_running = true;
    let property_string = stream_properties_string(shared.sample_rate_hz);
    // SAFETY: `property_string` is a NUL-terminated property list kept alive for the call.
    let properties = unsafe { (api.pw_properties_new_string)(property_string.as_ptr()) };
    if properties.is_null() {
        return Err("failed to allocate PipeWire stream properties".to_string());
    }
    // SAFETY: the stream takes the properties; the event table and callback
    // data live in `shared`, which outlives the stream.
    let stream = unsafe {
        (api.pw_stream_new_simple)(
            (api.pw_thread_loop_get_loop)(shared.thread_loop),
            c"audio-output".as_ptr(),
            properties,
            &shared.events,
            output.shared.as_ptr().cast(),
        )
    };
    if stream.is_null() {
        return Err("failed to create PipeWire stream".to_string());
    }
    shared.stream.store(stream, Ordering::Release);
    let format = FormatPod::audio_f32(shared.sample_rate_hz, shared.channels);
    let mut params = [format.as_ptr()];
    // SAFETY: PipeWire copies the format pod during the call.
    let connected = unsafe {
        (api.pw_stream_connect)(
            stream,
            sys::DIRECTION_OUTPUT,
            sys::ID_ANY,
            sys::STREAM_FLAGS,
            params.as_mut_ptr(),
            1,
        )
    };
    if connected < 0 {
        return Err("failed to connect PipeWire stream".to_string());
    }
    while matches!(
        shared.state.load(Ordering::Acquire),
        sys::STREAM_STATE_UNCONNECTED | sys::STREAM_STATE_CONNECTING
    ) {
        // SAFETY: the lock is held; waiting releases it until a signal.
        if unsafe { (api.pw_thread_loop_timed_wait)(shared.thread_loop, 5) } != 0 {
            return Err("timed out starting PipeWire stream".to_string());
        }
    }
    if shared.state.load(Ordering::Acquire) == sys::STREAM_STATE_ERROR {
        let error = shared.error.lock().ok().and_then(|error| error.clone());
        return Err(error.unwrap_or_else(|| "unknown PipeWire error".to_string()));
    }
    Ok(())
}

#[inline(always)]
fn suggested_latency_frames(sample_rate_hz: u32) -> u32 {
    let target = (sample_rate_hz.max(1) / 200).clamp(128, 1024);
    target.next_power_of_two().min(1024)
}

fn stream_properties_string(sample_rate_hz: u32) -> CString {
    let sample_rate_hz = sample_rate_hz.max(1);
    let latency_frames = suggested_latency_frames(sample_rate_hz);
    CString::new(format!(
        "media.type=Audio media.category=Playback media.role=Game node.latency={latency_frames}/{sample_rate_hz}"
    ))
    .expect("PipeWire stream property string contains no NUL")
}

#[inline(always)]
fn frames_to_nanos(sample_rate_hz: u32, frames: u32) -> u64 {
    if sample_rate_hz == 0 {
        return 0;
    }
    (u64::from(frames) * 1_000_000_000) / u64::from(sample_rate_hz.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_probe_is_stable_without_reconnecting() {
        let available = is_available();
        assert_eq!(is_available(), available);
    }

    #[test]
    fn playback_report_keeps_graph_ticks_and_stream_frames_in_their_own_rates() {
        let time = PwTime {
            now: 1_000_000_000,
            rate: sys::SpaFraction {
                num: 1,
                denom: 48_000,
            },
            delay: 480,
            buffered: 441,
            queued: 882,
            ..PwTime::default()
        };
        // 10 ms in the 48 kHz graph plus 30 ms queued/buffered at 44.1 kHz.
        assert_eq!(playback_nanos(time, 44_100), Some(1_040_000_000));
        assert_eq!(
            playback_nanos(
                PwTime {
                    delay: -480,
                    ..time
                },
                44_100
            ),
            Some(1_020_000_000)
        );
    }

    #[test]
    fn invalid_or_missing_reports_remain_fallback_timing() {
        let time = PwTime {
            now: 1_000_000_000,
            rate: sys::SpaFraction {
                num: 1,
                denom: 48_000,
            },
            ..PwTime::default()
        };
        for invalid in [
            PwTime::default(),
            PwTime {
                now: 0,
                queued: 480,
                ..time
            },
            PwTime { now: -1, ..time },
            PwTime {
                delay: -48_000,
                ..time
            },
            PwTime {
                rate: sys::SpaFraction {
                    num: 0,
                    denom: 48_000,
                },
                ..time
            },
            PwTime {
                rate: sys::SpaFraction { num: 1, denom: 0 },
                ..time
            },
            PwTime {
                delay: i64::MIN,
                ..time
            },
        ] {
            assert!(playback_nanos(invalid, 48_000).is_none());
        }
        assert!(playback_nanos(time, 0).is_none());
        assert_eq!(
            callback_timing(None, 123),
            (123, OutputTimingQuality::Fallback)
        );
        assert_eq!(
            callback_timing(Some(456), 123),
            (456, OutputTimingQuality::Trusted)
        );
    }

    #[test]
    fn latency_request_tracks_sample_rate_in_power_of_two_quantums() {
        assert_eq!(suggested_latency_frames(44_100), 256);
        assert_eq!(suggested_latency_frames(48_000), 256);
        assert_eq!(suggested_latency_frames(96_000), 512);
        assert_eq!(suggested_latency_frames(192_000), 1024);
        assert_eq!(suggested_latency_frames(384_000), 1024);
        assert_eq!(
            stream_properties_string(48_000).to_str().unwrap(),
            "media.type=Audio media.category=Playback media.role=Game node.latency=256/48000"
        );
    }

    #[test]
    fn zero_requested_caps_to_quantum_or_suggested_latency() {
        let with_quantum = PwTime {
            size: 512,
            ..PwTime::default()
        };
        assert_eq!(capped_cycle_frames(128, Some(with_quantum), 48_000), 128);
        assert_eq!(capped_cycle_frames(0, Some(with_quantum), 48_000), 512);
        assert_eq!(capped_cycle_frames(0, Some(PwTime::default()), 48_000), 256);
        assert_eq!(capped_cycle_frames(0, None, 96_000), 512);
    }

    #[test]
    fn clock_health_rejects_stale_future_and_regressed_reports_and_flags_tick_skips() {
        let mut health = PwClockHealth::new();
        let base = PwTime {
            now: 1_000_000_000,
            rate: sys::SpaFraction {
                num: 1,
                denom: 48_000,
            },
            ticks: 1_024,
            delay: 256,
            size: 256,
            ..PwTime::default()
        };
        let (heard, underrun) = health.validate(Some(base), 48_000, 1_000_500_000);
        assert!(heard.is_some());
        assert!(!underrun);

        // Stale > 250 ms or future > 50 ms falls back without poisoning last_pw_now.
        assert_eq!(
            health.validate(Some(base), 48_000, 1_300_000_000),
            (None, false)
        );
        assert_eq!(
            health.validate(
                Some(PwTime {
                    now: 1_200_000_000,
                    ..base
                }),
                48_000,
                1_100_000_000,
            ),
            (None, false)
        );

        // Regressed pw_now (> 10 ms) falls back.
        assert_eq!(
            health.validate(
                Some(PwTime {
                    now: 980_000_000,
                    ..base
                }),
                48_000,
                1_001_000_000,
            ),
            (None, false)
        );

        // Normal next cycle advances cleanly.
        let next = PwTime {
            now: 1_005_333_333,
            ticks: 1_280,
            ..base
        };
        let (heard, underrun) = health.validate(Some(next), 48_000, 1_005_500_000);
        assert!(heard.is_some());
        assert!(!underrun);

        // Skipping multiple cycles (`delta_ticks > 2 * quantum`) flags an underrun.
        let skipped = PwTime {
            now: 1_026_666_666,
            ticks: 2_304,
            ..base
        };
        let (heard, underrun) = health.validate(Some(skipped), 48_000, 1_027_000_000);
        assert!(heard.is_some());
        assert!(underrun);
    }
}
