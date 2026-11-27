#![cfg(target_os = "linux")]

mod sys;

use deadlib_audio_core::diag::Level;
use deadlib_audio_core::{
    AudioOutputMode, CallbackClockSource, CallbackInfo, OutputBackendReady, OutputBufferMut,
    OutputTelemetryClock, OutputTimingQuality, RenderState, SfxReceiver, info, log_enabled,
    note_output_underrun, publish_output_timing, publish_output_timing_quality,
    report_audio_render_callback, warn,
};
use deadlib_os::host_time::now_nanos;
use std::cell::UnsafeCell;
use std::ffi::{CStr, c_char, c_int, c_void};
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
            timing_quality: OutputTimingQuality::Trusted,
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

struct CallbackState {
    render: RenderState,
    sfx_receiver: SfxReceiver,
}

impl CallbackState {
    fn render_into(
        &mut self,
        data: &mut [u8],
        sample_rate_hz: u32,
        channels: usize,
        heard_in_ns: Option<i64>,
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
        let anchor_nanos = heard_in_ns.map_or(now, |delay| now.saturating_add_signed(delay));
        let result = self.render.render(
            OutputBufferMut::F32(output),
            CallbackInfo {
                anchor_nanos,
                clock: CallbackClockSource::Instant,
            },
            self.sfx_receiver.try_iter(),
        );
        report_audio_render_callback(result, log_enabled!(Level::Trace), now_nanos);
        let period_ns = frames_to_nanos(sample_rate_hz, frames as u32);
        publish_output_timing(
            sample_rate_hz,
            period_ns,
            period_ns,
            frames as u32,
            0,
            frames as u32,
            heard_in_ns.map_or(period_ns, |delay| delay.max(0).unsigned_abs()),
        );
        publish_output_timing_quality(OutputTimingQuality::Trusted);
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
    let mut capacity = data.maxsize;
    // Fill only this cycle's request. A full buffer queues ahead of the device
    // and delays every later frame by the surplus.
    if shared.api.pw_stream_get_time_n.is_some() {
        // SAFETY: libraries with `pw_stream_get_time_n` have `requested`.
        let requested = unsafe { (*buffer).requested }.saturating_mul(u64::from(stride));
        if requested > 0 && requested < u64::from(capacity) {
            capacity = requested as u32;
        }
    }
    let heard_in_ns = heard_in_ns(shared, stream);
    // SAFETY: PipeWire maps `maxsize` writable bytes at `data.data` for this
    // cycle, and `capacity <= maxsize`.
    let bytes = unsafe { std::slice::from_raw_parts_mut(data.data.cast::<u8>(), capacity as usize) };
    // SAFETY: only this callback touches the render state.
    let callback = unsafe { &mut *shared.callback.get() };
    let written = callback.render_into(
        bytes,
        shared.sample_rate_hz,
        shared.channels as usize,
        heard_in_ns,
    );
    // SAFETY: checked non-null above; the chunk belongs to this lent buffer.
    let chunk = unsafe { &mut *data.chunk };
    chunk.offset = 0;
    chunk.stride = stride as i32;
    chunk.size = written.min(data.maxsize as usize) as u32;
}

/// Nanoseconds from now until the next frame this stream writes is heard, when
/// PipeWire reports it. The report's `now` is the start of the graph cycle;
/// `delay` and `buffered` count ticks to the device, and `queued` counts bytes
/// this stream has already queued.
fn heard_in_ns(shared: &Shared, stream: *mut PwStream) -> Option<i64> {
    const NANOS_PER_SECOND: i128 = 1_000_000_000;
    let get_time = shared.api.pw_stream_get_time_n?;
    let mut time = PwTime::default();
    // SAFETY: `time` is a writable `pw_time` of the size passed.
    let result = unsafe { get_time(stream, &mut time, mem::size_of::<PwTime>()) };
    if result < 0 || time.now <= 0 || time.rate.num == 0 || time.rate.denom == 0 {
        return None;
    }
    let now = sys::monotonic_nanos()?;
    let ticks = i128::from(time.delay) + i128::from(time.buffered);
    let frame_bytes = u64::from(shared.channels) * mem::size_of::<f32>() as u64;
    let queued_frames = i128::from(time.queued / frame_bytes);
    let heard_at = i128::from(time.now)
        + ticks * i128::from(time.rate.num) * NANOS_PER_SECOND / i128::from(time.rate.denom)
        + queued_frames * NANOS_PER_SECOND / i128::from(shared.sample_rate_hz);
    i64::try_from(heard_at - i128::from(now)).ok()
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
    publish_output_timing_quality(OutputTimingQuality::Trusted);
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
    // SAFETY: a NUL-terminated property list.
    let properties = unsafe {
        (api.pw_properties_new_string)(
            c"media.type=Audio media.category=Playback media.role=Music".as_ptr(),
        )
    };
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
fn frames_to_nanos(sample_rate_hz: u32, frames: u32) -> u64 {
    if sample_rate_hz == 0 {
        return 0;
    }
    (u64::from(frames) * 1_000_000_000) / u64::from(sample_rate_hz.max(1))
}

#[cfg(test)]
mod tests {
    use super::is_available;

    #[test]
    fn availability_probe_is_stable_without_reconnecting() {
        let available = is_available();
        assert_eq!(is_available(), available);
    }
}
