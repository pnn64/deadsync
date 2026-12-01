#![cfg(windows)]

//! Event-driven WASAPI output with Windows 10 low-period shared streams and Windows 7 fallback.

mod clock;
mod init;

use clock::SharedPlaybackClock;

use deadlib_audio_core::{
    AudioOutputMode, CallbackClockSource, CallbackInfo, OutputBackendReady, OutputBufferMut,
    OutputTelemetryClock, OutputTimingQuality, RenderState, SfxReceiver, publish_output_timing,
    report_audio_render_callback,
};
use deadlib_platform::{
    host_time::now_nanos,
    windows_rt::{ThreadRole, boost_current_thread},
};
use log::{debug, error, info, warn};
use std::ffi::c_void;
use std::slice;
use std::sync::mpsc::{SendError, Sender, channel};
use std::thread::{self, JoinHandle};
use windows::Win32::Devices::FunctionDiscovery;
use windows::Win32::Foundation::{self, CloseHandle, HANDLE, WAIT_FAILED};
use windows::Win32::Media::{Audio, KernelStreaming, Multimedia};
use windows::Win32::System::Com::StructuredStorage;
use windows::Win32::System::{Com, Threading, Variant};
use windows::core::{PCWSTR, PWSTR};

const DEVICE_HEALTH_CHECK_MS: u32 = 1_000;
const DEVICE_RECOVERY_RETRY_MS: u32 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasapiAccessMode {
    Shared,
    Exclusive,
}

impl WasapiAccessMode {
    #[inline(always)]
    const fn backend_name(self) -> &'static str {
        match self {
            Self::Shared => "wasapi-shared",
            Self::Exclusive => "wasapi-exclusive",
        }
    }
}

#[derive(Clone, Copy)]
enum WasapiSampleFormat {
    I16,
    F32,
}

impl WasapiSampleFormat {
    #[inline(always)]
    const fn sample_size(self) -> usize {
        match self {
            Self::I16 => std::mem::size_of::<i16>(),
            Self::F32 => std::mem::size_of::<f32>(),
        }
    }
}

pub struct WasapiOutputPrep {
    device_id: Option<String>,
    device_name: String,
    format: Vec<u8>,
    sample_rate_hz: u32,
    frame_time: FramesToNanos,
    channels: usize,
    samples_per_frame: usize,
    sample_format: WasapiSampleFormat,
    mode: WasapiAccessMode,
}

#[derive(Clone, Copy)]
struct FramesToNanos {
    reciprocal: u64,
    divisor: u32,
    shift: u32,
}

impl FramesToNanos {
    const NANOS_PER_SECOND: u64 = 1_000_000_000;

    const fn new(sample_rate_hz: u32) -> Self {
        let divisor = sample_rate_hz;
        let shift = if divisor > 1 {
            (u32::BITS - (divisor - 1).leading_zeros()).saturating_sub(2)
        } else {
            0
        };
        let reciprocal = if divisor > 1 {
            // 2^64 = quotient * divisor + remainder, with 0 < remainder <= divisor.
            // Split the shifted numerator to use only 64-bit divisions.
            let divisor = divisor as u64;
            let quotient = u64::MAX / divisor;
            let remainder = u64::MAX % divisor + 1;
            (quotient << shift) + (remainder << shift).div_ceil(divisor)
        } else {
            0
        };
        Self {
            divisor,
            reciprocal,
            shift,
        }
    }

    #[inline(always)]
    const fn convert(self, frames: u32) -> u64 {
        if self.divisor == 0 || frames == 0 {
            return 0;
        }
        let numerator = frames as u64 * Self::NANOS_PER_SECOND;
        if self.divisor == 1 {
            return numerator;
        }
        // u32 frames * 1e9 is below 2^62. With 2^(64+shift) >= 2^62 * divisor,
        // rounding the reciprocal up adds less than 1/divisor to the quotient:
        // it cannot cross the next integer. No remainder correction is needed.
        (((numerator as u128 * self.reciprocal as u128) >> 64) as u64) >> self.shift
    }
}

impl WasapiOutputPrep {
    #[must_use]
    pub fn ready(&self) -> OutputBackendReady {
        OutputBackendReady {
            device_sample_rate: self.sample_rate_hz,
            device_channels: self.channels,
            device_name: self.device_name.clone(),
            backend_name: self.mode.backend_name(),
            requested_output_mode: match self.mode {
                WasapiAccessMode::Shared => AudioOutputMode::Shared,
                WasapiAccessMode::Exclusive => AudioOutputMode::Exclusive,
            },
            fallback_from_native: false,
            timing_clock: OutputTelemetryClock::DeviceQpc,
            timing_quality: OutputTimingQuality::Trusted,
        }
    }
}

pub struct WasapiOutputStream {
    thread: Option<JoinHandle<()>>,
    stop_event: HANDLE,
}

struct WasapiEvent(HANDLE);

impl Drop for WasapiEvent {
    fn drop(&mut self) {
        // SAFETY: this guard exclusively owns the event handle and closes it
        // exactly once when the surrounding WASAPI session ends.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct StartedAudioClient<'a>(&'a Audio::IAudioClient);

impl Drop for StartedAudioClient<'_> {
    fn drop(&mut self) {
        // SAFETY: the guard is only constructed after `IAudioClient::Start`
        // succeeds and cannot outlive the client it borrows.
        unsafe {
            let _ = self.0.Stop();
        }
    }
}

impl Drop for WasapiOutputStream {
    fn drop(&mut self) {
        // SAFETY: `stop_event` is a live event handle owned by this stream until
        // drop. Signaling it is the shutdown path for the render thread.
        unsafe {
            let _ = Threading::SetEvent(self.stop_event);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: `stop_event` is still owned by this stream and is closed exactly
        // once here after the render thread has exited.
        unsafe {
            let _ = CloseHandle(self.stop_event);
        }
    }
}

pub struct WasapiOutputDevice {
    pub id: String,
    pub name: String,
    pub sample_rates_hz: Vec<u32>,
    pub mix_rate_hz: u32,
    pub channels: usize,
    pub is_default: bool,
}

pub fn enumerate_output_devices() -> Result<Vec<WasapiOutputDevice>, String> {
    let _com = ComGuard::new()?;
    let enumerator = create_device_enumerator()?;
    // SAFETY: COM is initialized for this thread, `enumerator` is a live COM
    // object, and the returned endpoint/device interfaces are owned values.
    let default_device_id = unsafe {
        enumerator
            .GetDefaultAudioEndpoint(Audio::eRender, Audio::eConsole)
            .ok()
            .and_then(|device| device_id_string(&device).ok())
    };
    // SAFETY: COM is initialized for this thread and `enumerator` is a live COM
    // object. The collection object owns the returned endpoint list.
    let collection = unsafe {
        enumerator
            .EnumAudioEndpoints(Audio::eRender, Audio::DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("failed to enumerate WASAPI output devices: {e}"))?
    };
    // SAFETY: `collection` is a live COM object returned above, and the out value
    // is managed internally by the windows crate.
    let count = unsafe {
        collection
            .GetCount()
            .map_err(|e| format!("failed to query WASAPI output device count: {e}"))?
    };
    let mut devices = Vec::with_capacity(count as usize);
    for index in 0..count {
        // SAFETY: `index` is within `0..count`, and `collection` remains live for
        // the duration of the call.
        let device = unsafe {
            collection
                .Item(index)
                .map_err(|e| format!("failed to open WASAPI output device {index}: {e}"))?
        };
        let id = device_id_string(&device)?;
        let name = device_friendly_name(&device).unwrap_or_else(|err| {
            warn!("failed to query WASAPI device name for '{id}': {err}");
            id.clone()
        });
        let (mix_rate_hz, channels) = device_mix_format(&device).unwrap_or_else(|err| {
            warn!("failed to probe WASAPI mix format for '{name}': {err}");
            (48_000, 2)
        });
        devices.push(WasapiOutputDevice {
            is_default: default_device_id.as_deref() == Some(id.as_str()),
            id,
            name,
            sample_rates_hz: vec![mix_rate_hz],
            mix_rate_hz,
            channels,
        });
    }
    if !devices.iter().any(|device| device.is_default)
        && let Some(device) = devices.first_mut()
    {
        device.is_default = true;
    }
    Ok(devices)
}

pub fn prepare(
    device_id: Option<String>,
    device_name: String,
    requested_rate_hz: Option<u32>,
    mode: WasapiAccessMode,
) -> Result<WasapiOutputPrep, String> {
    let _com = ComGuard::new()?;
    let device = open_output_device(device_id.as_deref())?;
    let audio_client = build_audio_client(&device)?;
    let mut chosen_format = get_mix_format_bytes(&audio_client)?;
    let mix_wave = *waveformat(&chosen_format);
    let requested_rate_hz = requested_rate_hz.filter(|rate| *rate > 0);
    if let Some(rate_hz) = requested_rate_hz {
        set_waveformat_sample_rate(&mut chosen_format, rate_hz);
    }
    match mode {
        WasapiAccessMode::Shared => {
            if let Some(rate_hz) = requested_rate_hz
                && let Err(err) = init::validate_shared_format(&audio_client, &chosen_format)
            {
                warn!(
                    "WASAPI shared sample rate override {rate_hz} Hz rejected for '{device_name}': {err}. Using mix format."
                );
                *waveformat_mut(&mut chosen_format) = mix_wave;
            }
        }
        WasapiAccessMode::Exclusive => {
            chosen_format = init::exclusive_format(&audio_client, chosen_format, &device_name)?;
        }
    }

    let sample_format = sample_format_from_waveformat(&chosen_format)
        .ok_or_else(|| format!("unsupported WASAPI mix format for '{device_name}'"))?;
    let sample_rate_hz = waveformat(&chosen_format).nSamplesPerSec;
    let frame_time = FramesToNanos::new(sample_rate_hz);
    let channels = waveformat(&chosen_format).nChannels as usize;
    let samples_per_frame =
        usize::from(waveformat(&chosen_format).nBlockAlign) / sample_format.sample_size();
    Ok(WasapiOutputPrep {
        device_id,
        device_name,
        format: chosen_format,
        sample_rate_hz,
        frame_time,
        channels,
        samples_per_frame,
        sample_format,
        mode,
    })
}

pub fn start(
    prep: WasapiOutputPrep,
    render: RenderState,
    sfx_receiver: SfxReceiver,
) -> Result<WasapiOutputStream, String> {
    // SAFETY: creating an unnamed auto-reset event requires no borrowed Rust
    // memory; the returned handle is owned by the caller and closed on all exit
    // paths below.
    let stop_event = unsafe { Threading::CreateEventW(None, false, false, PCWSTR::null()) }
        .map_err(|e| format!("failed to create WASAPI stop event: {e}"))?;
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let stop_event_thread = stop_event.0 as isize;
    let thread = thread::Builder::new()
        .name("wasapi_out".to_string())
        .spawn(move || {
            render_thread(
                prep,
                render,
                sfx_receiver,
                HANDLE(stop_event_thread as *mut _),
                ready_tx,
            );
        })
        .map_err(|e| {
            // SAFETY: thread spawn failed, so ownership of `stop_event` never left
            // this function and it must be closed here.
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            format!("failed to spawn WASAPI render thread: {e}")
        })?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(WasapiOutputStream {
            thread: Some(thread),
            stop_event,
        }),
        Ok(Err(err)) => {
            let _ = thread.join();
            // SAFETY: startup failed, so this function still owns `stop_event` and
            // closes it before returning the error.
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            Err(err)
        }
        Err(_) => {
            let _ = thread.join();
            // SAFETY: the render thread exited before taking over steady-state
            // ownership, so this function closes the event handle on the error path.
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            Err("WASAPI render thread exited during startup".to_string())
        }
    }
}

fn render_thread(
    prep: WasapiOutputPrep,
    mut render: RenderState,
    mut sfx_receiver: SfxReceiver,
    stop_event: HANDLE,
    ready_tx: Sender<Result<(), String>>,
) {
    let _thread_policy = boost_current_thread(ThreadRole::AudioRender);
    let mut startup_reported = false;
    let mut recovering = false;
    loop {
        match render_thread_inner(
            &prep,
            &mut render,
            &mut sfx_receiver,
            stop_event,
            &ready_tx,
            &mut startup_reported,
            &mut recovering,
        ) {
            Ok(()) => return,
            Err(err) if !startup_reported => {
                if let Err(SendError(Err(err))) = ready_tx.send(Err(err)) {
                    error!("WASAPI render thread failed during startup: {err}");
                }
                return;
            }
            Err(err) => {
                if recovering {
                    debug!(
                        "WASAPI output for '{}' is still unavailable: {err}",
                        prep.device_name
                    );
                } else {
                    warn!(
                        "WASAPI output for '{}' was interrupted: {err}. Waiting for the device to return.",
                        prep.device_name
                    );
                    recovering = true;
                }
                // A timed wait doubles as an interruptible recovery backoff, so
                // dropping the output stream never has to wait for a sleep.
                // SAFETY: `stop_event` remains owned by `WasapiOutputStream`
                // until this render thread has been joined.
                let wait =
                    unsafe { Threading::WaitForSingleObject(stop_event, DEVICE_RECOVERY_RETRY_MS) };
                if wait == Foundation::WAIT_OBJECT_0 {
                    return;
                }
                if wait == WAIT_FAILED {
                    // SAFETY: `GetLastError` reads this thread's error state.
                    let wait_err = unsafe { Foundation::GetLastError() };
                    error!("WASAPI recovery wait failed: {wait_err:?}");
                    return;
                }
            }
        }
    }
}

fn render_thread_inner(
    prep: &WasapiOutputPrep,
    render: &mut RenderState,
    sfx_receiver: &mut SfxReceiver,
    stop_event: HANDLE,
    ready_tx: &Sender<Result<(), String>>,
    startup_reported: &mut bool,
    recovering: &mut bool,
) -> Result<(), String> {
    let _com = ComGuard::new()?;
    let device = open_output_device(prep.device_id.as_deref())?;
    // SAFETY: creating an unnamed auto-reset event requires no borrowed Rust
    // memory; the returned handle is owned within this function and closed on all
    // exit paths below.
    let event = WasapiEvent(
        unsafe { Threading::CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|e| format!("failed to create WASAPI event handle: {e}"))?,
    );
    // The client must be released before its callback event is closed.
    let initialized = init::initialize_client(&device, prep)?;
    let audio_client = initialized.client;
    // SAFETY: `event` is a live event handle created above, and `audio_client` is
    // a live initialized WASAPI client that accepts an event callback handle.
    unsafe {
        audio_client
            .SetEventHandle(event.0)
            .map_err(|e| format!("failed to set WASAPI event handle: {e}"))?;
    }
    // SAFETY: `audio_client` is initialized and alive, so requesting its render
    // service yields a live COM interface owned by this function.
    let render_client = unsafe {
        audio_client
            .GetService::<Audio::IAudioRenderClient>()
            .map_err(|e| format!("failed to acquire WASAPI render client: {e}"))?
    };
    // SAFETY: `audio_client` is initialized and alive, so requesting its clock
    // service yields a live COM interface owned by this function.
    let audio_clock = unsafe {
        audio_client
            .GetService::<Audio::IAudioClock>()
            .map_err(|e| format!("failed to acquire WASAPI audio clock: {e}"))?
    };
    let mut shared_clock = if prep.mode == WasapiAccessMode::Shared {
        // SAFETY: this clock belongs to the initialized client on this thread.
        let frequency = unsafe { audio_clock.GetFrequency() }
            .map_err(|e| format!("failed to query WASAPI audio clock frequency: {e}"))?;
        Some(SharedPlaybackClock::new(prep.sample_rate_hz, frequency)?)
    } else {
        None
    };
    let stream_latency_ns = match query_stream_latency_ns(&audio_client) {
        Ok(latency_ns) => latency_ns,
        Err(err) => {
            warn!(
                "failed to query WASAPI stream latency for '{}': {err}",
                prep.device_name
            );
            0
        }
    };
    // SAFETY: `audio_client` is initialized and alive, and `GetBufferSize` only
    // writes to caller-managed stack locals through the windows bindings.
    let max_frames_in_buffer = unsafe {
        audio_client
            .GetBufferSize()
            .map_err(|e| format!("failed to query WASAPI buffer size: {e}"))?
    };
    let device_period_ns = if prep.mode == WasapiAccessMode::Exclusive {
        // The driver can round the requested exclusive period to whole frames.
        prep.frame_time.convert(max_frames_in_buffer)
    } else if let Some(period_frames) = initialized.period_frames {
        prep.frame_time.convert(period_frames)
    } else {
        match query_device_periods_hns(&audio_client) {
            Ok((default_period_hns, _)) => reference_time_to_nanos(default_period_hns),
            Err(err) => {
                warn!(
                    "failed to query WASAPI device period for '{}': {err}",
                    prep.device_name
                );
                0
            }
        }
    };
    info!(
        "WASAPI output for '{}': {}, {} Hz, {} ch, {} frames, period {:.3} ms",
        prep.device_name,
        initialized.path,
        prep.sample_rate_hz,
        prep.channels,
        max_frames_in_buffer,
        device_period_ns as f64 / 1_000_000.0,
    );

    let playback_delay_ns = prep.frame_time.convert(max_frames_in_buffer);
    write_frames(
        &audio_clock,
        &render_client,
        render,
        sfx_receiver,
        prep,
        max_frames_in_buffer,
        playback_delay_ns,
        &mut shared_clock,
    )?;
    publish_output_timing(
        prep.sample_rate_hz,
        device_period_ns,
        stream_latency_ns,
        max_frames_in_buffer,
        max_frames_in_buffer,
        max_frames_in_buffer,
        estimated_output_delay_ns(playback_delay_ns, device_period_ns, stream_latency_ns),
    );
    // SAFETY: `audio_client` is fully initialized and primed with one buffer fill
    // above, so starting the stream is valid here.
    unsafe {
        audio_client
            .Start()
            .map_err(|e| format!("failed to start WASAPI output: {e}"))?;
    }
    let _started_client = StartedAudioClient(&audio_client);
    if !*startup_reported {
        if ready_tx.send(Ok(())).is_err() {
            return Ok(());
        }
        *startup_reported = true;
    } else {
        info!(
            "WASAPI output for '{}' recovered after a device interruption.",
            prep.device_name
        );
        *recovering = false;
    }

    let handles = [stop_event, event.0];
    loop {
        // SAFETY: both handles in `handles` are valid event handles that remain
        // alive for the duration of this wait call.
        let wait = unsafe {
            Threading::WaitForMultipleObjectsEx(&handles, false, DEVICE_HEALTH_CHECK_MS, false)
        };
        if wait == WAIT_FAILED {
            // SAFETY: `GetLastError` reads the thread-local Windows error state and
            // takes no borrowed Rust memory.
            let err = unsafe { Foundation::GetLastError() };
            return Err(format!("WaitForMultipleObjectsEx failed: {err:?}"));
        }
        if wait == Foundation::WAIT_OBJECT_0 {
            return Ok(());
        }
        if wait == Foundation::WAIT_TIMEOUT {
            // Probe liveness without treating a timeout as a buffer-ready event.
            // In particular, exclusive streams may only submit complete packets
            // after the driver signals that a buffer is available.
            playback_anchor_nanos_after_delay(&audio_clock, 0, None)?;
            continue;
        }
        let (frames_available, padding) = match prep.mode {
            WasapiAccessMode::Shared => {
                // SAFETY: the initialized client remains alive and started.
                let padding = unsafe { audio_client.GetCurrentPadding() }
                    .map_err(|e| format!("failed to query WASAPI padding: {e}"))?;
                (max_frames_in_buffer.saturating_sub(padding), padding)
            }
            // Exclusive event streams use two alternating full buffers. The
            // other buffer is playing while this one is filled; padding does
            // not describe packet availability in this mode.
            WasapiAccessMode::Exclusive => (max_frames_in_buffer, max_frames_in_buffer),
        };
        let playback_delay_ns = prep.frame_time.convert(padding);
        publish_output_timing(
            prep.sample_rate_hz,
            device_period_ns,
            stream_latency_ns,
            max_frames_in_buffer,
            padding,
            padding,
            estimated_output_delay_ns(playback_delay_ns, device_period_ns, stream_latency_ns),
        );
        if frames_available == 0 {
            continue;
        }
        write_frames(
            &audio_clock,
            &render_client,
            render,
            sfx_receiver,
            prep,
            frames_available,
            playback_delay_ns,
            &mut shared_clock,
        )?;
    }
}

fn write_frames(
    audio_clock: &Audio::IAudioClock,
    render_client: &Audio::IAudioRenderClient,
    render: &mut RenderState,
    sfx_receiver: &mut SfxReceiver,
    prep: &WasapiOutputPrep,
    frames_available: u32,
    playback_delay_ns: u64,
    shared_clock: &mut Option<SharedPlaybackClock>,
) -> Result<(), String> {
    if frames_available == 0 {
        return Ok(());
    }
    // Query the clock before acquiring the packet so a clock failure cannot
    // leave a successful GetBuffer without its matching ReleaseBuffer.
    let anchor =
        playback_anchor_nanos_after_delay(audio_clock, playback_delay_ns, shared_clock.as_ref())?;
    // SAFETY: `render_client` owns the buffer returned by `GetBuffer` for exactly
    // `frames_available` frames. We reinterpret that memory according to the
    // negotiated sample format and release the same frame count before returning.
    unsafe {
        let buffer = render_client
            .GetBuffer(frames_available)
            .map_err(|e| format!("failed to get WASAPI output buffer: {e}"))?;
        let samples = samples_for_frames(frames_available, prep.samples_per_frame);
        let out = match prep.sample_format {
            WasapiSampleFormat::I16 => {
                OutputBufferMut::I16(slice::from_raw_parts_mut(buffer as *mut i16, samples))
            }
            WasapiSampleFormat::F32 => {
                OutputBufferMut::F32(slice::from_raw_parts_mut(buffer as *mut f32, samples))
            }
        };
        let callback = CallbackInfo {
            anchor_nanos: anchor.nanos,
            clock: CallbackClockSource::Qpc,
        };
        let result = if anchor.device_correlated {
            render.render_with_device_clock(out, callback, sfx_receiver.try_iter())
        } else {
            render.render(out, callback, sfx_receiver.try_iter())
        };
        report_audio_render_callback(result, log::log_enabled!(log::Level::Trace), now_nanos);
        render_client
            .ReleaseBuffer(frames_available, 0)
            .map_err(|e| format!("failed to release WASAPI output buffer: {e}"))?;
    }
    if let Some(clock) = shared_clock {
        clock.submitted(frames_available);
    }
    Ok(())
}

struct PlaybackAnchor {
    nanos: u64,
    device_correlated: bool,
}

#[inline(always)]
fn playback_anchor_nanos_after_delay(
    audio_clock: &Audio::IAudioClock,
    playback_delay_ns: u64,
    shared_clock: Option<&SharedPlaybackClock>,
) -> Result<PlaybackAnchor, String> {
    let mut position = 0u64;
    let mut qpc_position = 0u64;
    // SAFETY: `audio_clock` is a live WASAPI clock interface, and both out
    // pointers reference writable stack locals for the duration of the call.
    unsafe {
        audio_clock
            .GetPosition(&mut position, Some(&mut qpc_position))
            .map_err(|e| format!("failed to query WASAPI audio clock position: {e}"))?;
    }
    if position != 0
        && let Some(clock) = shared_clock
    {
        return Ok(PlaybackAnchor {
            nanos: clock.anchor_nanos(position, qpc_position),
            device_correlated: true,
        });
    }
    // Before the device begins advancing, the zero-position timestamp cannot
    // establish its playback origin. Retain the startup estimate; exclusive
    // event streams also keep their existing alternating-buffer timing policy.
    Ok(PlaybackAnchor {
        nanos: qpc_position
            .saturating_mul(100)
            .saturating_add(playback_delay_ns)
            .min(u64::MAX - 1),
        device_correlated: false,
    })
}

#[inline(always)]
const fn samples_for_frames(frames: u32, samples_per_frame: usize) -> usize {
    frames as usize * samples_per_frame
}

#[inline(always)]
fn reference_time_to_nanos(hns: i64) -> u64 {
    hns.max(0) as u64 * 100
}

#[inline(always)]
fn query_stream_latency_ns(audio_client: &Audio::IAudioClient) -> Result<u64, String> {
    // SAFETY: `audio_client` is a live initialized WASAPI client, and
    // `GetStreamLatency` returns a plain scalar value through the windows bindings.
    unsafe {
        audio_client
            .GetStreamLatency()
            .map(reference_time_to_nanos)
            .map_err(|e| format!("GetStreamLatency failed: {e}"))
    }
}

#[inline(always)]
fn estimated_output_delay_ns(
    queue_delay_ns: u64,
    device_period_ns: u64,
    stream_latency_ns: u64,
) -> u64 {
    let downstream_ns = if stream_latency_ns != 0 {
        stream_latency_ns
    } else {
        device_period_ns
    };
    queue_delay_ns.saturating_add(downstream_ns)
}

#[inline(always)]
fn query_device_periods_hns(audio_client: &Audio::IAudioClient) -> Result<(i64, i64), String> {
    let mut default_period = 0i64;
    let mut min_period = 0i64;
    // SAFETY: `audio_client` is a live COM interface, and both out pointers refer
    // to writable stack locals for the duration of the call.
    unsafe {
        audio_client
            .GetDevicePeriod(Some(&mut default_period), Some(&mut min_period))
            .map_err(|e| format!("GetDevicePeriod failed: {e}"))?;
    }
    Ok((default_period, min_period))
}

#[inline(always)]
fn selected_device_period_hns(mode: WasapiAccessMode, default_hns: i64, min_hns: i64) -> i64 {
    match mode {
        WasapiAccessMode::Shared => default_hns.max(0),
        WasapiAccessMode::Exclusive => {
            let preferred = if min_hns > 0 { min_hns } else { default_hns };
            preferred.max(0)
        }
    }
}

struct ComGuard;

impl ComGuard {
    fn new() -> Result<Self, String> {
        // SAFETY: this thread owns its COM initialization state. We initialize it
        // once for multithreaded use and balance it with `CoUninitialize` in Drop.
        unsafe {
            Com::CoInitializeEx(None, Com::COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| format!("failed to initialize COM for WASAPI: {e}"))?;
        }
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: this balances the successful `CoInitializeEx` call in `new()`
        // for the same thread.
        unsafe {
            Com::CoUninitialize();
        }
    }
}

fn create_device_enumerator() -> Result<Audio::IMMDeviceEnumerator, String> {
    // SAFETY: COM is initialized on this thread, and `CoCreateInstance` returns a
    // COM interface object whose lifetime is managed by the windows crate.
    unsafe {
        Com::CoCreateInstance::<_, Audio::IMMDeviceEnumerator>(
            &Audio::MMDeviceEnumerator,
            None,
            Com::CLSCTX_ALL,
        )
        .map_err(|e| format!("failed to create WASAPI device enumerator: {e}"))
    }
}

fn open_output_device(device_id: Option<&str>) -> Result<Audio::IMMDevice, String> {
    // SAFETY: COM is initialized on this thread. Any UTF-16 buffer we build for
    // `device_id` stays alive for the duration of the call.
    unsafe {
        let enumerator = create_device_enumerator()?;
        match device_id {
            Some(device_id) => {
                let wide = wide_null(device_id);
                enumerator
                    .GetDevice(PCWSTR(wide.as_ptr()))
                    .map_err(|e| format!("failed to open WASAPI output device '{device_id}': {e}"))
            }
            None => enumerator
                .GetDefaultAudioEndpoint(Audio::eRender, Audio::eConsole)
                .map_err(|e| format!("failed to open default WASAPI output device: {e}")),
        }
    }
}

fn device_id_string(device: &Audio::IMMDevice) -> Result<String, String> {
    // SAFETY: `device` is a live COM object. `GetId` returns CoTaskMem-allocated
    // memory that we free exactly once with `CoTaskMemFree` after converting it.
    unsafe {
        let id = device
            .GetId()
            .map_err(|e| format!("failed to query WASAPI device id: {e}"))?;
        let text = pwstr_to_string(id);
        free_com_task_mem(id.0.cast());
        text.map_err(|e| format!("failed to decode WASAPI device id: {e}"))
    }
}

fn device_friendly_name(device: &Audio::IMMDevice) -> Result<String, String> {
    // SAFETY: `device` and the property store it returns are live COM objects.
    // `PropVariantClear` is called exactly once to release any owned variant
    // storage before returning.
    unsafe {
        let store = device
            .OpenPropertyStore(Com::STGM_READ)
            .map_err(|e| format!("OpenPropertyStore failed: {e}"))?;
        let mut value = store
            .GetValue(&FunctionDiscovery::PKEY_Device_FriendlyName)
            .map_err(|e| format!("GetValue(PKEY_Device_FriendlyName) failed: {e}"))?;
        let name = propvariant_lpwstr(&value)
            .ok_or_else(|| "device friendly name was not a UTF-16 string".to_string());
        let _ = StructuredStorage::PropVariantClear(&mut value);
        name
    }
}

fn device_mix_format(device: &Audio::IMMDevice) -> Result<(u32, usize), String> {
    let audio_client = build_audio_client(device)?;
    // SAFETY: GetMixFormat returns a live COM-task allocation containing a
    // WAVEFORMATEX. Copy only the two scalars needed here, then free it once.
    unsafe {
        let mix = audio_client
            .GetMixFormat()
            .map_err(|e| format!("failed to query WASAPI mix format: {e}"))?;
        let result = (
            (*mix).nSamplesPerSec.max(1),
            (*mix).nChannels.max(1) as usize,
        );
        free_com_task_mem(mix.cast());
        Ok(result)
    }
}

fn build_audio_client(device: &Audio::IMMDevice) -> Result<Audio::IAudioClient, String> {
    // SAFETY: `device` is a live WASAPI endpoint COM object, and activation
    // returns an owned `IAudioClient` interface.
    unsafe {
        device
            .Activate::<Audio::IAudioClient>(Com::CLSCTX_ALL, None)
            .map_err(|e| format!("failed to activate WASAPI audio client: {e}"))
    }
}

fn initialize_shared(audio_client: &Audio::IAudioClient, format: &[u8]) -> Result<(), String> {
    // SAFETY: `audio_client` is a live COM interface, and `format` points to a
    // valid `WAVEFORMATEX`/`WAVEFORMATEXTENSIBLE` byte buffer owned by the caller.
    unsafe {
        audio_client
            .Initialize(
                Audio::AUDCLNT_SHAREMODE_SHARED,
                Audio::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                0,
                0,
                waveformat(format),
                None,
            )
            .map_err(|e| format!("failed to initialize WASAPI shared stream: {e}"))
    }
}

fn get_mix_format_bytes(audio_client: &Audio::IAudioClient) -> Result<Vec<u8>, String> {
    // SAFETY: `audio_client` is a live COM interface. `GetMixFormat` returns a
    // CoTaskMem-allocated waveform structure that we copy into a Rust `Vec<u8>`
    // and then free exactly once with `CoTaskMemFree`.
    unsafe {
        let mix = audio_client
            .GetMixFormat()
            .map_err(|e| format!("failed to query WASAPI mix format: {e}"))?;
        let len = size_of::<Audio::WAVEFORMATEX>() + usize::from((*mix).cbSize);
        let bytes = slice::from_raw_parts(mix as *const u8, len).to_vec();
        free_com_task_mem(mix.cast());
        Ok(bytes)
    }
}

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
    // `windows` also declares this symbol from combase.dll. A normal ole32
    // library link can resolve to that import, so bind the DLL explicitly to
    // keep CoTaskMemFree available on Windows 7.
    #[link_name = "CoTaskMemFree"]
    fn free_com_task_mem(ptr: *const c_void);
}

#[inline(always)]
const fn waveformat(bytes: &[u8]) -> &Audio::WAVEFORMATEX {
    // SAFETY: all callers pass byte buffers originating from WASAPI waveform
    // structures, so the prefix is a valid `WAVEFORMATEX` for the lifetime of the
    // slice borrow.
    unsafe { &*(bytes.as_ptr() as *const Audio::WAVEFORMATEX) }
}

#[inline(always)]
fn waveformat_mut(bytes: &mut [u8]) -> &mut Audio::WAVEFORMATEX {
    // SAFETY: all callers pass mutable byte buffers containing a writable WASAPI
    // waveform structure, so the prefix may be viewed as `WAVEFORMATEX`.
    unsafe { &mut *(bytes.as_mut_ptr() as *mut Audio::WAVEFORMATEX) }
}

fn set_waveformat_sample_rate(bytes: &mut [u8], rate_hz: u32) {
    let wave = waveformat_mut(bytes);
    wave.nSamplesPerSec = rate_hz;
    wave.nAvgBytesPerSec = rate_hz.saturating_mul(u32::from(wave.nBlockAlign));
}

fn sample_format_from_waveformat(bytes: &[u8]) -> Option<WasapiSampleFormat> {
    // WAVEFORMATEX is packed: its tag starts at byte 0 and sample bits at byte 14.
    let wave = bytes.get(..size_of::<Audio::WAVEFORMATEX>())?;
    let tag = u32::from(u16::from_le_bytes([wave[0], wave[1]]));
    let bits = u16::from_le_bytes([wave[14], wave[15]]);
    let (format, expected) = match (tag, bits) {
        (Audio::WAVE_FORMAT_PCM, 16) => return Some(WasapiSampleFormat::I16),
        (Multimedia::WAVE_FORMAT_IEEE_FLOAT, 32) => return Some(WasapiSampleFormat::F32),
        (KernelStreaming::WAVE_FORMAT_EXTENSIBLE, 16) => (
            WasapiSampleFormat::I16,
            KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM,
        ),
        (KernelStreaming::WAVE_FORMAT_EXTENSIBLE, 32) => (
            WasapiSampleFormat::F32,
            Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        ),
        _ => return None,
    };
    let sub = bytes
        .get(std::mem::offset_of!(Audio::WAVEFORMATEXTENSIBLE, SubFormat)..)?
        .first_chunk::<16>()?;
    let sub = windows::core::GUID::from_values(
        u32::from_le_bytes([sub[0], sub[1], sub[2], sub[3]]),
        u16::from_le_bytes([sub[4], sub[5]]),
        u16::from_le_bytes([sub[6], sub[7]]),
        sub[8..].try_into().ok()?,
    );
    (sub == expected).then_some(format)
}

fn wide_null(s: &str) -> Vec<u16> {
    // UTF-16 uses at most one code unit per UTF-8 byte, plus the terminator.
    let mut wide = Vec::with_capacity(s.len() + 1);
    if s.is_ascii() {
        wide.extend(s.as_bytes().iter().map(|&byte| u16::from(byte)));
    } else {
        wide.extend(s.encode_utf16());
    }
    wide.push(0);
    wide
}

fn pwstr_to_string(value: PWSTR) -> Result<String, std::string::FromUtf16Error> {
    // SAFETY: callers only pass live Windows-owned UTF-16 strings and the windows
    // crate performs the length scan/conversion before the backing allocation is
    // freed by the caller.
    unsafe { value.to_string() }
}

fn propvariant_lpwstr(value: &StructuredStorage::PROPVARIANT) -> Option<String> {
    // SAFETY: `value` is a live `PROPVARIANT` owned by the caller. We inspect its
    // tagged union only after checking `vt`, and convert the contained pointer only
    // when it is non-null.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        if inner.vt != Variant::VT_LPWSTR {
            return None;
        }
        let text = inner.Anonymous.pwszVal;
        if text.is_null() {
            return None;
        }
        text.to_string().ok()
    }
}

#[cfg(test)]
#[path = "../tests/native/mod.rs"]
mod native_tests;

#[cfg(test)]
#[path = "../tests/performance/mod.rs"]
mod performance_tests;

#[cfg(test)]
mod tests {
    use super::{FramesToNanos, estimated_output_delay_ns, samples_for_frames};

    #[test]
    fn queued_delay_conversion_handles_common_rates() {
        assert_eq!(FramesToNanos::new(48_000).convert(480), 10_000_000);
        assert_eq!(FramesToNanos::new(44_100).convert(441), 10_000_000);
        assert_eq!(FramesToNanos::new(0).convert(480), 0);
        assert_eq!(FramesToNanos::new(48_000).convert(0), 0);
        assert_eq!(
            estimated_output_delay_ns(10_000_000, 3_000_000, 0),
            13_000_000
        );
        assert_eq!(
            estimated_output_delay_ns(10_000_000, 3_000_000, 7_000_000),
            17_000_000
        );
    }

    #[test]
    fn precomputed_samples_per_frame_matches_negotiated_format_math() {
        assert_eq!(samples_for_frames(0, 2), 0);
        assert_eq!(samples_for_frames(480, 2), 960);
        assert_eq!(samples_for_frames(127, 6), 762);
    }
}
