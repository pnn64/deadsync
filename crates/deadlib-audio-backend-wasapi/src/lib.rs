#![cfg(windows)]

//! Event-driven WASAPI output with Windows 10 low-period shared streams and Windows 7 fallback.

mod clock;
mod com;
mod init;

use clock::SharedPlaybackClock;
use com::{
    Com, ComApartment, Event, IAudioClient, IAudioClock, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, WaveFormatEx, WaveFormatExtensible,
};
use deadlib_audio_core::diag::Level;
use deadlib_audio_core::{
    AudioOutputMode, CallbackInfo, OutputBackendReady, OutputBufferMut, OutputTelemetryClock,
    OutputTimingQuality, RenderState, SfxReceiver, debug, error, info, log_enabled,
    note_output_clock_fallback, publish_output_timing, publish_output_timing_quality,
    report_audio_render_callback, warn,
};
use deadlib_os::host_time::now_nanos;
use deadlib_os::win32::{
    HResult, MmcssPriority, MmcssTask, THREAD_PRIORITY_HIGHEST, set_current_thread_priority,
};
use std::slice;
use std::sync::Arc;
use std::sync::mpsc::{SendError, Sender, channel};
use std::thread::{self, JoinHandle};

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
    stop_event: Arc<Event>,
}

struct StartedAudioClient<'a>(&'a Com<IAudioClient>);

impl Drop for StartedAudioClient<'_> {
    fn drop(&mut self) {
        // The guard exists only after `Start` succeeded.
        let _ = self.0.stop();
    }
}

impl Drop for WasapiOutputStream {
    fn drop(&mut self) {
        // Signaling the event is the render thread's shutdown path.
        self.stop_event.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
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
    let _com = com_apartment()?;
    let enumerator = create_device_enumerator()?;
    let default_device_id = enumerator
        .default_render_endpoint()
        .ok()
        .and_then(|device| device_id_string(&device).ok());
    let collection = enumerator
        .active_render_endpoints()
        .map_err(|e| format!("failed to enumerate WASAPI output devices: {e}"))?;
    let count = collection
        .count()
        .map_err(|e| format!("failed to query WASAPI output device count: {e}"))?;
    let mut devices = Vec::with_capacity(count as usize);
    for index in 0..count {
        let device = collection
            .item(index)
            .map_err(|e| format!("failed to open WASAPI output device {index}: {e}"))?;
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
    let _com = com_apartment()?;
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
    let stop_event = Arc::new(
        Event::new(false, false).map_err(|e| format!("failed to create WASAPI stop event: {e}"))?,
    );
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let thread_stop_event = Arc::clone(&stop_event);
    let thread = thread::Builder::new()
        .name("wasapi_out".to_string())
        .spawn(move || render_thread(prep, render, sfx_receiver, &thread_stop_event, ready_tx))
        .map_err(|e| format!("failed to spawn WASAPI render thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(WasapiOutputStream {
            thread: Some(thread),
            stop_event,
        }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            let _ = thread.join();
            Err("WASAPI render thread exited during startup".to_string())
        }
    }
}

/// Puts the render thread in the MMCSS "Pro Audio" class at critical
/// priority, or at the highest normal priority when MMCSS is unavailable.
fn boost_render_thread() -> Option<MmcssTask> {
    match MmcssTask::join("Pro Audio") {
        Ok(task) => {
            match task.set_priority(MmcssPriority::Critical) {
                Ok(()) => debug!(
                    "Applied MMCSS thread policy for audio_render (task='Pro Audio', task_index={})",
                    task.index()
                ),
                Err(err) => {
                    warn!("Failed to set MMCSS priority for audio_render (task 'Pro Audio'): {err}")
                }
            }
            Some(task)
        }
        Err(err) => {
            warn!(
                "Failed to enter MMCSS for audio_render (task 'Pro Audio'): {err}. Falling back to THREAD_PRIORITY_HIGHEST."
            );
            match set_current_thread_priority(THREAD_PRIORITY_HIGHEST) {
                Ok(()) => debug!(
                    "Applied Windows fallback thread priority for audio_render: THREAD_PRIORITY_HIGHEST"
                ),
                Err(err) => warn!(
                    "Failed to set Windows thread priority for audio_render to THREAD_PRIORITY_HIGHEST: {err}"
                ),
            }
            None
        }
    }
}

fn render_thread(
    prep: WasapiOutputPrep,
    mut render: RenderState,
    mut sfx_receiver: SfxReceiver,
    stop_event: &Event,
    ready_tx: Sender<Result<(), String>>,
) {
    let _thread_policy = boost_render_thread();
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
                let wait = stop_event.wait(DEVICE_RECOVERY_RETRY_MS);
                if wait == com::WAIT_OBJECT_0 {
                    return;
                }
                if wait == com::WAIT_FAILED {
                    error!("WASAPI recovery wait failed: {}", HResult::last_error());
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
    stop_event: &Event,
    ready_tx: &Sender<Result<(), String>>,
    startup_reported: &mut bool,
    recovering: &mut bool,
) -> Result<(), String> {
    let _com = com_apartment()?;
    let device = open_output_device(prep.device_id.as_deref())?;
    // Declared before the client: the client must be released before its
    // callback event is closed.
    let event = Event::new(false, false)
        .map_err(|e| format!("failed to create WASAPI event handle: {e}"))?;
    let initialized = init::initialize_client(&device, prep)?;
    let audio_client = initialized.client;
    audio_client
        .set_event_handle(&event)
        .map_err(|e| format!("failed to set WASAPI event handle: {e}"))?;
    let render_client = audio_client
        .service::<IAudioRenderClient>()
        .map_err(|e| format!("failed to acquire WASAPI render client: {e}"))?;
    let audio_clock = audio_client
        .service::<IAudioClock>()
        .map_err(|e| format!("failed to acquire WASAPI audio clock: {e}"))?;
    let mut shared_clock = if prep.mode == WasapiAccessMode::Shared {
        let frequency = audio_clock
            .frequency()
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
    let max_frames_in_buffer = audio_client
        .buffer_size()
        .map_err(|e| format!("failed to query WASAPI buffer size: {e}"))?;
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
    audio_client
        .start()
        .map_err(|e| format!("failed to start WASAPI output: {e}"))?;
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

    loop {
        let wait = com::wait_any([stop_event, &event], DEVICE_HEALTH_CHECK_MS);
        if wait == com::WAIT_FAILED {
            return Err(format!(
                "WaitForMultipleObjectsEx failed: {}",
                HResult::last_error()
            ));
        }
        if wait == com::WAIT_OBJECT_0 {
            return Ok(());
        }
        if wait == com::WAIT_TIMEOUT {
            // Probe liveness without treating a timeout as a buffer-ready event.
            // In particular, exclusive streams may only submit complete packets
            // after the driver signals that a buffer is available.
            playback_anchor_nanos_after_delay(&audio_clock, 0, None)?;
            continue;
        }
        let (frames_available, padding) = match prep.mode {
            WasapiAccessMode::Shared => {
                let padding = audio_client
                    .current_padding()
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
    audio_clock: &Com<IAudioClock>,
    render_client: &Com<IAudioRenderClient>,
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
    // Query before acquiring the packet so an error cannot leave GetBuffer
    // without its matching ReleaseBuffer.
    let anchor =
        playback_anchor_nanos_after_delay(audio_clock, playback_delay_ns, shared_clock.as_ref())?;
    let quality = if anchor.nanos == 0 {
        note_output_clock_fallback(now_nanos(), log_enabled!(Level::Trace));
        OutputTimingQuality::Fallback
    } else {
        OutputTimingQuality::Trusted
    };
    publish_output_timing_quality(quality);
    let buffer = render_client
        .buffer(frames_available)
        .map_err(|e| format!("failed to get WASAPI output buffer: {e}"))?;
    let samples = samples_for_frames(frames_available, prep.samples_per_frame);
    // SAFETY: WASAPI lends `frames_available` frames of the negotiated format
    // at `buffer` until the matching `ReleaseBuffer` below.
    let out = unsafe {
        match prep.sample_format {
            WasapiSampleFormat::I16 => {
                OutputBufferMut::I16(slice::from_raw_parts_mut(buffer.cast::<i16>(), samples))
            }
            WasapiSampleFormat::F32 => {
                OutputBufferMut::F32(slice::from_raw_parts_mut(buffer.cast::<f32>(), samples))
            }
        }
    };
    let callback = CallbackInfo {
        anchor_nanos: anchor.nanos,
    };
    let result = if anchor.device_correlated {
        render.render_with_device_clock(out, callback, sfx_receiver.try_iter())
    } else {
        render.render(out, callback, sfx_receiver.try_iter())
    };
    report_audio_render_callback(result, log_enabled!(Level::Trace), now_nanos);
    render_client
        .release_buffer(frames_available, 0)
        .map_err(|e| format!("failed to release WASAPI output buffer: {e}"))?;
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
    audio_clock: &Com<IAudioClock>,
    playback_delay_ns: u64,
    shared_clock: Option<&SharedPlaybackClock>,
) -> Result<PlaybackAnchor, String> {
    let (position, qpc_position) = audio_clock
        .position()
        .map_err(|e| format!("failed to query WASAPI audio clock position: {e}"))?;
    // A missing host stamp cannot be reconstructed from a device position or
    // queued duration. Device position zero with a valid QPC remains startup.
    if qpc_position == 0 {
        return Ok(PlaybackAnchor {
            nanos: 0,
            device_correlated: false,
        });
    }
    if position != 0
        && let Some(clock) = shared_clock
    {
        return Ok(PlaybackAnchor {
            nanos: clock.anchor_nanos(position, qpc_position),
            device_correlated: true,
        });
    }
    // A zero device position cannot establish the playback origin yet.
    // Exclusive event streams retain their alternating-buffer timing policy.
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
fn query_stream_latency_ns(audio_client: &Com<IAudioClient>) -> Result<u64, String> {
    audio_client
        .stream_latency()
        .map(reference_time_to_nanos)
        .map_err(|e| format!("GetStreamLatency failed: {e}"))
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
fn query_device_periods_hns(audio_client: &Com<IAudioClient>) -> Result<(i64, i64), String> {
    audio_client
        .device_period()
        .map_err(|e| format!("GetDevicePeriod failed: {e}"))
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

fn com_apartment() -> Result<ComApartment, String> {
    ComApartment::enter().map_err(|e| format!("failed to initialize COM for WASAPI: {e}"))
}

fn create_device_enumerator() -> Result<Com<IMMDeviceEnumerator>, String> {
    Com::<IMMDeviceEnumerator>::create()
        .map_err(|e| format!("failed to create WASAPI device enumerator: {e}"))
}

fn open_output_device(device_id: Option<&str>) -> Result<Com<IMMDevice>, String> {
    let enumerator = create_device_enumerator()?;
    match device_id {
        Some(device_id) => enumerator
            .device(&wide_null(device_id))
            .map_err(|e| format!("failed to open WASAPI output device '{device_id}': {e}")),
        None => enumerator
            .default_render_endpoint()
            .map_err(|e| format!("failed to open default WASAPI output device: {e}")),
    }
}

fn device_id_string(device: &Com<IMMDevice>) -> Result<String, String> {
    device
        .id()
        .map_err(|e| format!("failed to query WASAPI device id: {e}"))?
        .decode()
        .map_err(|e| format!("failed to decode WASAPI device id: {e}"))
}

fn device_friendly_name(device: &Com<IMMDevice>) -> Result<String, String> {
    device
        .property_store()
        .map_err(|e| format!("OpenPropertyStore failed: {e}"))?
        .friendly_name()
        .map_err(|e| format!("GetValue(PKEY_Device_FriendlyName) failed: {e}"))?
        .ok_or_else(|| "device friendly name was not a UTF-16 string".to_string())
}

fn device_mix_format(device: &Com<IMMDevice>) -> Result<(u32, usize), String> {
    let audio_client = build_audio_client(device)?;
    // Copy only the two scalars needed here; the allocation is freed on drop.
    let mix = audio_client
        .mix_format()
        .map_err(|e| format!("failed to query WASAPI mix format: {e}"))?
        .wave();
    Ok((mix.nSamplesPerSec.max(1), mix.nChannels.max(1) as usize))
}

fn build_audio_client(device: &Com<IMMDevice>) -> Result<Com<IAudioClient>, String> {
    device
        .activate::<IAudioClient>()
        .map_err(|e| format!("failed to activate WASAPI audio client: {e}"))
}

fn initialize_shared(audio_client: &Com<IAudioClient>, format: &[u8]) -> Result<(), String> {
    audio_client
        .initialize(
            com::AUDCLNT_SHAREMODE_SHARED,
            com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            0,
            0,
            format,
        )
        .map_err(|e| format!("failed to initialize WASAPI shared stream: {e}"))
}

fn get_mix_format_bytes(audio_client: &Com<IAudioClient>) -> Result<Vec<u8>, String> {
    audio_client
        .mix_format()
        .map(|mix| mix.to_vec())
        .map_err(|e| format!("failed to query WASAPI mix format: {e}"))
}

#[inline(always)]
const fn waveformat(bytes: &[u8]) -> &WaveFormatEx {
    assert!(bytes.len() >= size_of::<WaveFormatEx>());
    // SAFETY: the buffer holds at least one packed (byte-aligned) WAVEFORMATEX.
    unsafe { &*(bytes.as_ptr() as *const WaveFormatEx) }
}

#[inline(always)]
fn waveformat_mut(bytes: &mut [u8]) -> &mut WaveFormatEx {
    assert!(bytes.len() >= size_of::<WaveFormatEx>());
    // SAFETY: as in `waveformat`, through an exclusive borrow.
    unsafe { &mut *(bytes.as_mut_ptr() as *mut WaveFormatEx) }
}

fn set_waveformat_sample_rate(bytes: &mut [u8], rate_hz: u32) {
    let wave = waveformat_mut(bytes);
    wave.nSamplesPerSec = rate_hz;
    wave.nAvgBytesPerSec = rate_hz.saturating_mul(u32::from(wave.nBlockAlign));
}

fn sample_format_from_waveformat(bytes: &[u8]) -> Option<WasapiSampleFormat> {
    // WAVEFORMATEX is packed: its tag starts at byte 0 and sample bits at byte 14.
    let wave = bytes.get(..size_of::<WaveFormatEx>())?;
    let tag = u16::from_le_bytes([wave[0], wave[1]]);
    let bits = u16::from_le_bytes([wave[14], wave[15]]);
    let (format, expected) = match (tag, bits) {
        (com::WAVE_FORMAT_PCM, 16) => return Some(WasapiSampleFormat::I16),
        (com::WAVE_FORMAT_IEEE_FLOAT, 32) => return Some(WasapiSampleFormat::F32),
        (com::WAVE_FORMAT_EXTENSIBLE, 16) => {
            (WasapiSampleFormat::I16, com::KSDATAFORMAT_SUBTYPE_PCM)
        }
        (com::WAVE_FORMAT_EXTENSIBLE, 32) => (
            WasapiSampleFormat::F32,
            com::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        ),
        _ => return None,
    };
    let sub = bytes
        .get(std::mem::offset_of!(WaveFormatExtensible, SubFormat)..)?
        .first_chunk::<16>()?;
    (com::Guid::from_bytes(sub) == expected).then_some(format)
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

#[cfg(test)]
#[path = "../tests/mock/mod.rs"]
mod mock;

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
