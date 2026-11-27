#![cfg(target_os = "macos")]

mod sys;

use deadlib_audio_core::diag::Level;
use deadlib_audio_core::{
    AudioOutputMode, CallbackClockSource, CallbackInfo, OutputBackendReady, OutputBufferMut,
    OutputTelemetryClock, OutputTimingQuality, RenderState, SfxReceiver, info, log_enabled,
    note_output_clock_fallback, publish_output_timing, publish_output_timing_quality,
    report_audio_render_callback, warn,
};
use deadlib_os::host_time::now_nanos;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use sys::{
    AudioBufferList, AudioDeviceID, AudioObjectPropertyAddress, AudioStreamBasicDescription,
    AudioTimeStamp, AudioUnit, AudioValueRange, OSStatus, status_text,
};

pub struct CoreAudioOutputPrep {
    audio_unit: AudioUnit,
    device_name: String,
    sample_rate_hz: u32,
    channels: usize,
    buffer_frames: u32,
    latency: OutputLatency,
    device_id: AudioDeviceID,
}

impl CoreAudioOutputPrep {
    pub fn ready(&self) -> OutputBackendReady {
        OutputBackendReady {
            device_sample_rate: self.sample_rate_hz,
            device_channels: self.channels,
            device_name: self.device_name.clone(),
            backend_name: "coreaudio-shared",
            requested_output_mode: AudioOutputMode::Shared,
            fallback_from_native: false,
            timing_clock: OutputTelemetryClock::HostTime,
            timing_quality: OutputTimingQuality::Trusted,
        }
    }
}

pub struct CoreAudioOutputStream {
    audio_unit: Option<AudioUnit>,
    listener: Option<Box<OutputChangeListener>>,
}

struct OutputChangeListener {
    device_id: AtomicU32,
    latency_frames: AtomicU32,
    latency_rate_hz: AtomicU32,
    latency_ns: Arc<AtomicU64>,
}

#[derive(Clone, Copy)]
struct OutputLatency {
    frames: u32,
    rate_hz: u32,
    nanos: u64,
}

impl Drop for CoreAudioOutputStream {
    fn drop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.unregister();
        }
        if let Some(audio_unit) = self.audio_unit.as_mut() {
            let _ = audio_unit.stop();
        }
    }
}

pub struct CoreAudioOutputDevice {
    pub uid: String,
    pub name: String,
    pub sample_rates_hz: Vec<u32>,
    pub default_rate_hz: u32,
    pub channels: usize,
    pub is_default: bool,
}

const COMMON_SAMPLE_RATES_HZ: [u32; 11] = [
    48_000, 44_100, 96_000, 88_200, 192_000, 176_400, 32_000, 22_050, 16_000, 11_025, 384_000,
];

pub fn enumerate_output_devices() -> Vec<CoreAudioOutputDevice> {
    let default_device_id = sys::default_output_device();
    let Ok(device_ids) = sys::output_devices() else {
        warn!("failed to enumerate CoreAudio output devices at startup");
        return Vec::new();
    };
    let mut devices = Vec::with_capacity(device_ids.len());
    for device_id in device_ids {
        let uid = match device_uid(device_id) {
            Ok(uid) => uid,
            Err(err) => {
                warn!("skipping CoreAudio device {device_id}: {err}");
                continue;
            }
        };
        let name = sys::device_name(device_id)
            .unwrap_or_else(|| format!("CoreAudio Device {device_id}"));
        let (sample_rates_hz, default_rate_hz, channels) = match probe_output_device(device_id) {
            Ok(probed) => probed,
            Err(err) => {
                warn!("failed to probe CoreAudio device '{name}': {err}");
                (vec![48_000], 48_000, 2)
            }
        };
        devices.push(CoreAudioOutputDevice {
            uid,
            name,
            sample_rates_hz,
            default_rate_hz,
            channels,
            is_default: default_device_id == Some(device_id),
        });
    }
    if !devices.iter().any(|device| device.is_default)
        && let Some(device) = devices.first_mut()
    {
        device.is_default = true;
    }
    devices
}

#[derive(Clone, Copy)]
struct CoreAudioHostClock {
    numer: u32,
    denom: u32,
    offset_nanos: u64,
    mach_ahead: bool,
}

impl CoreAudioHostClock {
    fn calibrate() -> Result<Self, String> {
        let (numer, denom) = match sys::mach_timebase() {
            Ok((numer, denom)) if denom != 0 => (numer, denom),
            Ok((_, denom)) => {
                return Err(format!(
                    "failed to query mach timebase info (status=0, denom={denom})."
                ));
            }
            Err(status) => {
                return Err(format!(
                    "failed to query mach timebase info (status={status}, denom=0)."
                ));
            }
        };
        let host_before = now_nanos();
        let mach_now = sys::mach_now();
        let host_after = now_nanos();
        let host_mid =
            host_before / 2 + host_after / 2 + ((host_before & 1) + (host_after & 1)) / 2;
        let mach_nanos = scale_mach_time(mach_now, numer, denom);
        Ok(Self {
            numer,
            denom,
            offset_nanos: mach_nanos.abs_diff(host_mid),
            mach_ahead: mach_nanos >= host_mid,
        })
    }

    #[inline(always)]
    fn callback_nanos(self, mach_time: u64) -> (u64, OutputTimingQuality) {
        if mach_time == 0 {
            note_output_clock_fallback(now_nanos(), log_enabled!(Level::Trace));
            return (now_nanos(), OutputTimingQuality::Fallback);
        }
        let mach_nanos = scale_mach_time(mach_time, self.numer, self.denom);
        let host_nanos = if self.mach_ahead {
            mach_nanos.saturating_sub(self.offset_nanos)
        } else {
            mach_nanos.saturating_add(self.offset_nanos)
        };
        (host_nanos, OutputTimingQuality::Trusted)
    }
}

struct ConfiguredUnit {
    sample_rate_hz: u32,
    channels: usize,
    buffer_frames: u32,
}

pub fn prepare(
    device_uid: Option<String>,
    device_name: String,
    requested_rate_hz: Option<u32>,
    channels: usize,
) -> Result<CoreAudioOutputPrep, String> {
    let device_id = select_device_id(device_uid.as_deref(), &device_name)?;
    let resolved_name = sys::device_name(device_id).unwrap_or(device_name);
    let sample_rate_hz = requested_rate_hz
        .filter(|rate| *rate > 0)
        .map_or_else(|| device_nominal_sample_rate_hz(device_id), Ok)?;
    let mut audio_unit = AudioUnit::for_output_device(device_id).map_err(|status| {
        format!(
            "failed to create CoreAudio HAL output unit: {}",
            status_text(status)
        )
    })?;
    let actual = configure_output_unit(&mut audio_unit, sample_rate_hz, channels)?;
    let latency = try_output_latency(device_id).unwrap_or_else(|| {
        warn!("failed to query CoreAudio output latency; assuming zero");
        OutputLatency {
            frames: 0,
            rate_hz: actual.sample_rate_hz,
            nanos: 0,
        }
    });
    Ok(CoreAudioOutputPrep {
        audio_unit,
        device_name: resolved_name,
        sample_rate_hz: actual.sample_rate_hz,
        channels: actual.channels,
        buffer_frames: actual.buffer_frames,
        latency,
        device_id,
    })
}

/// What the render callback owns. It runs only on CoreAudio's I/O thread.
struct CallbackState {
    render: RenderState,
    sfx_receiver: SfxReceiver,
    host_clock: CoreAudioHostClock,
    downstream_latency_ns: Arc<AtomicU64>,
    sample_rate_hz: u32,
    buffer_frames: u32,
    buffer_ns: u64,
}

impl CallbackState {
    fn render_period(&mut self, output: &mut [f32], host_time: u64, frames: u32) {
        let downstream_latency_ns = self.downstream_latency_ns.load(Ordering::Acquire);
        let (callback_nanos, quality) = self.host_clock.callback_nanos(host_time);
        let anchor_nanos = callback_nanos.saturating_add(downstream_latency_ns);
        let result = self.render.render(
            OutputBufferMut::F32(output),
            CallbackInfo {
                anchor_nanos,
                clock: CallbackClockSource::Instant,
            },
            self.sfx_receiver.try_iter(),
        );
        report_audio_render_callback(result, log_enabled!(Level::Trace), now_nanos);
        let sample_rate_hz = self.sample_rate_hz;
        let period_frames = frames.max(1);
        let buffered_frames = self.buffer_frames.max(period_frames);
        let latency_frames = buffered_frames
            .saturating_add(nanos_to_frames(sample_rate_hz, downstream_latency_ns));
        let period_ns = if period_frames == self.buffer_frames {
            self.buffer_ns
        } else {
            frames_to_nanos(sample_rate_hz, period_frames)
        };
        let latency_ns = self
            .buffer_ns
            .max(period_ns)
            .saturating_add(downstream_latency_ns);
        publish_output_timing(
            sample_rate_hz,
            period_ns,
            latency_ns,
            buffered_frames,
            0,
            latency_frames,
            latency_ns,
        );
        publish_output_timing_quality(quality);
    }
}

unsafe extern "C" fn render_callback(
    ref_con: *mut c_void,
    _action_flags: *mut u32,
    time_stamp: *const AudioTimeStamp,
    _bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> OSStatus {
    // SAFETY: the unit passes the `CallbackState` installed in `start`, which
    // only this I/O thread touches, plus this cycle's time stamp and one
    // interleaved buffer (the format `configure_output_unit` verified).
    unsafe {
        let state = &mut *ref_con.cast::<CallbackState>();
        let buffer = (*data).mBuffers[0];
        let samples = (frames as usize * buffer.mNumberChannels as usize)
            .min(buffer.mDataByteSize as usize / size_of::<f32>());
        let output: &mut [f32] = if buffer.mData.is_null() {
            &mut []
        } else {
            slice::from_raw_parts_mut(buffer.mData.cast::<f32>(), samples)
        };
        state.render_period(output, (*time_stamp).mHostTime, frames);
    }
    sys::kAudioHardwareNoError
}

pub fn start(
    mut prep: CoreAudioOutputPrep,
    render: RenderState,
    sfx_receiver: SfxReceiver,
) -> Result<CoreAudioOutputStream, String> {
    let host_clock = CoreAudioHostClock::calibrate()?;
    let sample_rate_hz = prep.sample_rate_hz;
    let buffer_frames = prep.buffer_frames.max(1);
    let buffer_ns = frames_to_nanos(sample_rate_hz, buffer_frames);
    let downstream_latency_ns = Arc::new(AtomicU64::new(prep.latency.nanos));
    let state = Box::new(CallbackState {
        render,
        sfx_receiver,
        host_clock,
        downstream_latency_ns: Arc::clone(&downstream_latency_ns),
        sample_rate_hz,
        buffer_frames,
        buffer_ns,
    });
    // SAFETY: `render_callback` reads its reference constant as a `CallbackState`.
    unsafe { prep.audio_unit.set_render_callback(render_callback, state) }.map_err(|status| {
        format!(
            "failed to set CoreAudio render callback: {}",
            status_text(status)
        )
    })?;

    prep.audio_unit.start().map_err(|status| {
        format!(
            "failed to start CoreAudio output unit: {}",
            status_text(status)
        )
    })?;
    let follows_default_output = sys::default_output_device() == Some(prep.device_id);
    let listener = follows_default_output.then(|| {
        let mut listener = Box::new(OutputChangeListener {
            device_id: AtomicU32::new(prep.device_id),
            latency_frames: AtomicU32::new(prep.latency.frames),
            latency_rate_hz: AtomicU32::new(prep.latency.rate_hz),
            latency_ns: Arc::clone(&downstream_latency_ns),
        });
        if listener.register() {
            // A default-device change between the latency query in `prepare`
            // and registration would otherwise go unnoticed.
            listener.refresh();
            Some(listener)
        } else {
            warn!("failed to register CoreAudio default-output listener");
            None
        }
    });
    let initial_downstream_latency_ns = downstream_latency_ns.load(Ordering::Acquire);
    let presentation_latency_frames = buffer_frames.saturating_add(nanos_to_frames(
        sample_rate_hz,
        initial_downstream_latency_ns,
    ));
    let output_latency_ns = buffer_ns.saturating_add(initial_downstream_latency_ns);
    publish_output_timing(
        sample_rate_hz,
        buffer_ns,
        output_latency_ns,
        buffer_frames,
        0,
        presentation_latency_frames,
        output_latency_ns,
    );
    publish_output_timing_quality(OutputTimingQuality::Trusted);
    info!(
        "CoreAudio '{}' using native shared output at {} Hz, {} ch (buffer={} frames, downstream latency={} frames at {} Hz, total={:.1} ms).",
        prep.device_name,
        sample_rate_hz,
        prep.channels,
        buffer_frames,
        prep.latency.frames,
        prep.latency.rate_hz,
        output_latency_ns as f64 / 1_000_000.0,
    );
    Ok(CoreAudioOutputStream {
        audio_unit: Some(prep.audio_unit),
        listener: listener.flatten(),
    })
}

impl OutputChangeListener {
    fn register(&mut self) -> bool {
        // SAFETY: `self` is boxed before registration and stays at that
        // address until `unregister` confirms removal (or leaks it).
        unsafe {
            sys::add_system_listener(
                sys::kAudioHardwarePropertyDefaultOutputDevice,
                output_change_listener,
                ptr::from_mut(self).cast(),
            )
        }
        .is_ok()
    }

    fn unregister(self: Box<Self>) {
        let listener = Box::into_raw(self);
        // SAFETY: the same selector, callback and client-data pointer as at
        // registration.
        let removed = unsafe {
            sys::remove_system_listener(
                sys::kAudioHardwarePropertyDefaultOutputDevice,
                output_change_listener,
                listener.cast(),
            )
        };
        match removed {
            // SAFETY: CoreAudio confirmed removal, so it no longer holds the
            // pointer and the box can be reclaimed exactly once.
            Ok(()) => drop(unsafe { Box::from_raw(listener) }),
            // CoreAudio may still invoke the listener, so the state must
            // outlive this stream; leaking it is the only safe option.
            Err(status) => warn!(
                "failed to remove CoreAudio default-output listener (status={status}); leaking listener state"
            ),
        }
    }

    fn refresh(&self) {
        let previous_device_id = self.device_id.load(Ordering::Acquire);
        let device_id = sys::default_output_device().unwrap_or(previous_device_id);
        let Some(current) = try_output_latency(device_id) else {
            return;
        };
        self.device_id.store(device_id, Ordering::Release);
        let previous_frames = self.latency_frames.swap(current.frames, Ordering::AcqRel);
        let previous_rate_hz = self.latency_rate_hz.swap(current.rate_hz, Ordering::AcqRel);
        let previous_ns = self.latency_ns.swap(current.nanos, Ordering::AcqRel);
        if device_id == previous_device_id && current.nanos == previous_ns {
            return;
        }
        let event = (device_id != previous_device_id)
            .then(|| sys::device_name(device_id))
            .flatten();
        let event = std::fmt::from_fn(|f| match event.as_deref() {
            Some(name) => write!(
                f,
                "CoreAudio output changed to '{name}'; latency compensation"
            ),
            None => f.write_str("CoreAudio latency compensation"),
        });
        warn!(
            "{event} changed: {:.1} ms ({previous_frames} frames at {previous_rate_hz} Hz) -> {:.1} ms ({} frames at {} Hz).",
            nanos_to_ms(previous_ns),
            nanos_to_ms(current.nanos),
            current.frames,
            current.rate_hz,
        );
    }
}

unsafe extern "C" fn output_change_listener(
    _object_id: u32,
    _address_count: u32,
    _addresses: *const AudioObjectPropertyAddress,
    context: *mut c_void,
) -> OSStatus {
    // SAFETY: CoreAudio returns the stable boxed pointer supplied by
    // `OutputChangeListener::register` and only calls it while registered.
    let listener = unsafe { &*context.cast::<OutputChangeListener>() };
    listener.refresh();
    sys::kAudioHardwareNoError
}

fn try_output_latency(device_id: AudioDeviceID) -> Option<OutputLatency> {
    let frames = u32_property(
        device_id,
        sys::kAudioDevicePropertyLatency,
        sys::kAudioObjectPropertyScopeOutput,
    )?
    .saturating_add(u32_property(
        device_id,
        sys::kAudioDevicePropertySafetyOffset,
        sys::kAudioObjectPropertyScopeOutput,
    )?)
    .saturating_add(output_stream_latency_frames(device_id).unwrap_or(0));
    let rate_hz = device_nominal_sample_rate_hz(device_id).ok()?;
    Some(OutputLatency {
        frames,
        rate_hz,
        nanos: frames_to_nanos(rate_hz, frames),
    })
}

fn output_stream_latency_frames(device_id: AudioDeviceID) -> Option<u32> {
    // CoreAudio truncates the stream list to the one ID asked for.
    let stream_id = u32_property(
        device_id,
        sys::kAudioDevicePropertyStreams,
        sys::kAudioObjectPropertyScopeOutput,
    )?;
    // Streams are scopeless objects; their properties use the global scope.
    u32_property(
        stream_id,
        sys::kAudioStreamPropertyLatency,
        sys::kAudioObjectPropertyScopeGlobal,
    )
}

fn u32_property(object_id: u32, selector: u32, scope: u32) -> Option<u32> {
    sys::property(object_id, selector, scope).ok()
}

fn nanos_to_ms(nanos: u64) -> f64 {
    nanos as f64 / 1_000_000.0
}

fn select_device_id(device_uid: Option<&str>, device_name: &str) -> Result<AudioDeviceID, String> {
    if let Some(uid) = device_uid {
        return device_id_from_uid(uid);
    }
    if let Some(device_id) = sys::output_device_named(device_name) {
        return Ok(device_id);
    }
    sys::default_output_device().ok_or_else(|| "no default CoreAudio output device".to_string())
}

fn probe_output_device(device_id: AudioDeviceID) -> Result<(Vec<u32>, u32, usize), String> {
    let default_rate_hz = device_nominal_sample_rate_hz(device_id)?;
    let audio_unit = AudioUnit::for_output_device(device_id).map_err(|status| {
        format!("failed to create HAL output unit: {}", status_text(status))
    })?;
    let actual = audio_unit.stream_format().map_err(|status| {
        format!(
            "failed to query output stream format: {}",
            status_text(status)
        )
    })?;
    Ok((
        supported_sample_rates_hz(device_id, default_rate_hz),
        default_rate_hz,
        actual.mChannelsPerFrame.max(1) as usize,
    ))
}

fn device_nominal_sample_rate_hz(device_id: AudioDeviceID) -> Result<u32, String> {
    let sample_rate_hz: f64 = sys::property(
        device_id,
        sys::kAudioDevicePropertyNominalSampleRate,
        sys::kAudioObjectPropertyScopeGlobal,
    )
    .map_err(|status| format!("failed to query CoreAudio nominal sample rate (status={status})"))?;
    if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return Err(format!(
            "CoreAudio nominal sample rate was invalid ({sample_rate_hz})."
        ));
    }
    Ok(sample_rate_hz.round().clamp(1.0, u32::MAX as f64) as u32)
}

fn supported_sample_rates_hz(device_id: AudioDeviceID, default_rate_hz: u32) -> Vec<u32> {
    let ranges: Vec<AudioValueRange> = match sys::property_list(
        device_id,
        sys::kAudioDevicePropertyAvailableNominalSampleRates,
        sys::kAudioObjectPropertyScopeGlobal,
    ) {
        Ok(ranges) => ranges,
        Err(status) => {
            warn!(
                "failed to query CoreAudio sample rates for device {device_id}: {}",
                status_text(status)
            );
            Vec::new()
        }
    };
    if ranges.is_empty() {
        return if default_rate_hz > 0 {
            vec![default_rate_hz]
        } else {
            Vec::new()
        };
    }
    let mut sample_rates_hz =
        Vec::with_capacity(ranges.len() * 2 + COMMON_SAMPLE_RATES_HZ.len() + 1);
    if default_rate_hz > 0 {
        sample_rates_hz.push(default_rate_hz);
    }
    let supported_ranges: Vec<_> = ranges
        .into_iter()
        .map(|range| (range.mMinimum, range.mMaximum))
        .collect();
    for &(min_rate_hz, max_rate_hz) in &supported_ranges {
        push_sample_rate_hz(&mut sample_rates_hz, min_rate_hz);
        if max_rate_hz != min_rate_hz {
            push_sample_rate_hz(&mut sample_rates_hz, max_rate_hz);
        }
    }
    // Skip range probes when every common rate is already an endpoint or default.
    if sample_rates_hz.len() < COMMON_SAMPLE_RATES_HZ.len()
        || !COMMON_SAMPLE_RATES_HZ
            .iter()
            .all(|rate| sample_rates_hz.contains(rate))
    {
        for sample_rate_hz in COMMON_SAMPLE_RATES_HZ {
            let rate = f64::from(sample_rate_hz);
            if supported_ranges.iter().any(|&(min_rate_hz, max_rate_hz)| {
                rate + 0.5 >= min_rate_hz && rate - 0.5 <= max_rate_hz
            }) {
                sample_rates_hz.push(sample_rate_hz);
            }
        }
    }
    sample_rates_hz.sort_unstable();
    sample_rates_hz.dedup();
    sample_rates_hz
}

fn push_sample_rate_hz(sample_rates_hz: &mut Vec<u32>, sample_rate_hz: f64) {
    if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return;
    }
    sample_rates_hz.push(sample_rate_hz.round().clamp(1.0, u32::MAX as f64) as u32);
}

/// Packed, interleaved 32-bit float linear PCM: what the render callback writes.
fn interleaved_f32(sample_rate_hz: u32, channels: u32) -> AudioStreamBasicDescription {
    let bytes_per_frame = size_of::<f32>() as u32 * channels;
    AudioStreamBasicDescription {
        mSampleRate: f64::from(sample_rate_hz),
        mFormatID: sys::kAudioFormatLinearPCM,
        mFormatFlags: sys::kAudioFormatFlagIsFloat | sys::kAudioFormatFlagIsPacked,
        mBytesPerPacket: bytes_per_frame,
        mFramesPerPacket: 1,
        mBytesPerFrame: bytes_per_frame,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

fn is_interleaved_f32(format: &AudioStreamBasicDescription) -> bool {
    let kinds = sys::kAudioFormatFlagIsFloat
        | sys::kAudioFormatFlagIsPacked
        | sys::kAudioFormatFlagIsSignedInteger
        | sys::kAudioFormatFlagIsNonInterleaved;
    format.mFormatID == sys::kAudioFormatLinearPCM
        && format.mFormatFlags & kinds == sys::kAudioFormatFlagIsFloat | sys::kAudioFormatFlagIsPacked
        && format.mBitsPerChannel == 32
}

fn configure_output_unit(
    audio_unit: &mut AudioUnit,
    sample_rate_hz: u32,
    channels: usize,
) -> Result<ConfiguredUnit, String> {
    let format = interleaved_f32(sample_rate_hz.max(1), channels.max(1) as u32);
    audio_unit.set_stream_format(&format).map_err(|status| {
        format!(
            "failed to configure CoreAudio stream format: {}",
            status_text(status)
        )
    })?;
    let actual = audio_unit.stream_format().map_err(|status| {
        format!(
            "failed to query CoreAudio stream format: {}",
            status_text(status)
        )
    })?;
    if !is_interleaved_f32(&actual) {
        return Err(format!(
            "CoreAudio stream format mismatch: expected interleaved f32 callback data, got format {} with flags {:#x} and {} bits.",
            status_text(actual.mFormatID as i32),
            actual.mFormatFlags,
            actual.mBitsPerChannel
        ));
    }
    let buffer_frames: u32 = audio_unit
        .property(
            sys::kAudioDevicePropertyBufferFrameSize,
            sys::kAudioUnitScope_Global,
            sys::kOutputElement,
        )
        .map_err(|status| {
            format!(
                "failed to query CoreAudio buffer frame size: {}",
                status_text(status)
            )
        })?;
    Ok(ConfiguredUnit {
        sample_rate_hz: actual.mSampleRate.max(1.0).round() as u32,
        channels: actual.mChannelsPerFrame.max(1) as usize,
        buffer_frames: buffer_frames.max(1),
    })
}

fn device_id_from_uid(uid: &str) -> Result<AudioDeviceID, String> {
    let devices = sys::output_devices().map_err(|status| {
        format!(
            "failed to enumerate CoreAudio output devices: {}",
            status_text(status)
        )
    })?;
    for device_id in devices {
        if device_uid(device_id)?.as_str() == uid {
            return Ok(device_id);
        }
    }
    Err(format!("no CoreAudio output device matched UID '{uid}'"))
}

fn device_uid(device_id: AudioDeviceID) -> Result<String, String> {
    sys::string_property(
        device_id,
        sys::kAudioDevicePropertyDeviceUID,
        sys::kAudioObjectPropertyScopeGlobal,
    )
    .map_err(|status| format!("failed to query CoreAudio device UID (status={status})"))
}

#[inline(always)]
fn scale_mach_time(mach_time: u64, numer: u32, denom: u32) -> u64 {
    // Constant small timebase divisors avoid hardware division.
    if denom == 1 {
        return mach_time.saturating_mul(u64::from(numer));
    }
    if let Some(nanos) = mach_time.checked_mul(u64::from(numer)) {
        return if denom == 3 {
            nanos / 3
        } else {
            nanos / u64::from(denom)
        };
    }
    ((u128::from(mach_time) * u128::from(numer)) / u128::from(denom)).min(u128::from(u64::MAX))
        as u64
}

#[inline(always)]
fn frames_to_nanos(sample_rate_hz: u32, frames: u32) -> u64 {
    if sample_rate_hz == 0 {
        return 0;
    }
    (u64::from(frames) * 1_000_000_000) / u64::from(sample_rate_hz)
}

#[inline(always)]
fn nanos_to_frames(sample_rate_hz: u32, nanos: u64) -> u32 {
    match nanos.checked_mul(u64::from(sample_rate_hz)) {
        Some(frames) => (frames / 1_000_000_000).min(u64::from(u32::MAX)) as u32,
        // An overflowing product divided by 1e9 still exceeds u32::MAX.
        None => u32::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        frames_to_nanos, interleaved_f32, is_interleaved_f32, nanos_to_frames, scale_mach_time,
    };

    #[test]
    #[should_panic]
    fn zero_timebase_denominator_panics() {
        scale_mach_time(1, 1, 0);
    }

    #[test]
    #[should_panic]
    fn zero_timebase_numerator_and_denominator_panics() {
        scale_mach_time(1, 0, 0);
    }

    #[test]
    fn device_latency_keeps_its_own_sample_rate() {
        let airpods_latency_ns = frames_to_nanos(48_000, 7_680);
        assert_eq!(airpods_latency_ns, 160_000_000);
        assert_eq!(nanos_to_frames(44_100, airpods_latency_ns), 7_056);
    }

    #[test]
    fn stream_format_describes_interleaved_float_frames() {
        let format = interleaved_f32(48_000, 2);
        assert_eq!(
            (format.mBytesPerFrame, format.mBytesPerPacket, format.mFormatFlags),
            (8, 8, 9)
        );
        assert!(is_interleaved_f32(&format));
        let planar = super::AudioStreamBasicDescription {
            mFormatFlags: format.mFormatFlags | super::sys::kAudioFormatFlagIsNonInterleaved,
            ..format
        };
        assert!(!is_interleaved_f32(&planar));
    }
}
