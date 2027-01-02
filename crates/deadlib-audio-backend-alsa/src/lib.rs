#![cfg(target_os = "linux")]

#[cfg(test)]
mod perf_tests;
mod sys;

use deadlib_audio_core::diag::Level;
use deadlib_audio_core::{
    AudioOutputMode, CallbackInfo, OutputBackendReady, OutputBufferMut, OutputTelemetryClock,
    OutputTimingQuality, RenderState, SfxReceiver, debug, info, log_enabled,
    note_output_clock_fallback, note_output_underrun, publish_output_timing,
    publish_output_timing_quality, report_audio_render_callback, warn,
};
use deadlib_os::host_time::{now_nanos, timespec_nanos};
use deadlib_os::linux_rt::{AppliedPolicy, ThreadRole, boost_current_thread};
use std::ffi::{CStr, CString};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};
use sys::{Ctl, HwParams, Pcm, SwParams, UFrames};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlsaAccessMode {
    Shared,
    Exclusive,
}

impl AlsaAccessMode {
    #[inline(always)]
    const fn backend_name(self) -> &'static str {
        match self {
            Self::Shared => "alsa-shared",
            Self::Exclusive => "alsa-exclusive",
        }
    }
}

pub struct AlsaOutputPrep {
    pcm_id: CString,
    device_name: String,
    sample_rate_hz: u32,
    channels: usize,
    period_frames: u32,
    buffer_frames: u32,
    mode: AlsaAccessMode,
}

impl AlsaOutputPrep {
    pub fn ready(&self) -> OutputBackendReady {
        OutputBackendReady {
            device_sample_rate: self.sample_rate_hz,
            device_channels: self.channels,
            device_name: self.device_name.clone(),
            backend_name: self.mode.backend_name(),
            requested_output_mode: match self.mode {
                AlsaAccessMode::Shared => AudioOutputMode::Shared,
                AlsaAccessMode::Exclusive => AudioOutputMode::Exclusive,
            },
            fallback_from_native: false,
            timing_clock: OutputTelemetryClock::Monotonic,
            timing_quality: OutputTimingQuality::Trusted,
        }
    }
}

pub struct AlsaOutputStream {
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for AlsaOutputStream {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct AlsaOutputDevice {
    pub pcm_id: String,
    pub name: String,
    pub sample_rates_hz: Vec<u32>,
    pub default_rate_hz: u32,
    pub channels: usize,
    pub is_default: bool,
}

// "hw:" + ten u32 decimal digits + NUL.
fn control_pcm_name(card: u32, buffer: &mut [u8; 14]) -> &CStr {
    let end = buffer.len() - 1;
    buffer[end] = 0;
    let digits = write_decimal_suffix(card, &mut buffer[..end]);
    let start = digits - b"hw:".len();
    buffer[start..digits].copy_from_slice(b"hw:");
    CStr::from_bytes_with_nul(&buffer[start..]).unwrap()
}

fn write_decimal_suffix(mut value: u32, buffer: &mut [u8]) -> usize {
    let mut start = buffer.len();
    while value >= 10 {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    start -= 1;
    buffer[start] = b'0' + value as u8;
    start
}

// "hw:CARD=" + ten digits + ",DEV=" + ten digits + NUL.
fn device_pcm_name(card: u32, device: u32, buffer: &mut [u8; 34]) -> &CStr {
    let end = buffer.len() - 1;
    buffer[end] = 0;
    let device_start = write_decimal_suffix(device, &mut buffer[..end]);
    let separator = device_start - b",DEV=".len();
    buffer[separator..device_start].copy_from_slice(b",DEV=");
    let card_start = write_decimal_suffix(card, &mut buffer[..separator]);
    let start = card_start - b"hw:CARD=".len();
    buffer[start..card_start].copy_from_slice(b"hw:CARD=");
    CStr::from_bytes_with_nul(&buffer[start..]).unwrap()
}

pub fn enumerate_output_devices() -> Vec<AlsaOutputDevice> {
    let cards = match sys::cards() {
        Ok(cards) => cards,
        Err(err) => {
            warn!("Cannot list ALSA playback devices: {err}");
            return Vec::new();
        }
    };
    let default_address = default_hw_pcm_address();
    let mut devices = Vec::new();
    for card_index in cards {
        let mut control_name = [0; 14];
        let Ok(ctl) = Ctl::open(control_pcm_name(card_index, &mut control_name)) else {
            continue;
        };
        let card_info = ctl.card_info().ok();
        let fallback_card_name;
        let card_name = match card_info.as_ref().and_then(sys::CardInfo::name) {
            Some(name) => name,
            None => {
                fallback_card_name =
                    sys::card_name(card_index).unwrap_or_else(|| format!("Card {card_index}"));
                &fallback_card_name
            }
        };
        for device_index in ctl.pcm_devices() {
            let Ok(playback_info) = ctl.playback_info(device_index) else {
                continue;
            };
            let mut pcm_name = [0; 34];
            let pcm_id = device_pcm_name(card_index, device_index, &mut pcm_name);
            let name = match playback_info.name() {
                Some(device_name) => {
                    let mut name = String::with_capacity(card_name.len() + 2 + device_name.len());
                    name.push_str(card_name);
                    name.push_str(", ");
                    name.push_str(device_name);
                    name
                }
                None => format!("{card_name}, Device {device_index}"),
            };
            let is_default = default_address == Some((card_index, device_index));
            devices.push(build_output_device(pcm_id, name, is_default));
        }
    }
    if !devices.iter().any(|device| device.is_default)
        && let Some(device) = devices.first_mut()
    {
        device.is_default = true;
    }
    devices
}

fn default_hw_pcm_address() -> Option<(u32, u32)> {
    resolved_hw_pcm_address(c"default").or_else(|| resolved_hw_pcm_address(c"sysdefault"))
}

fn build_output_device(pcm_id: &CStr, name: String, is_default: bool) -> AlsaOutputDevice {
    let pcm_name = pcm_id.to_str().expect("generated PCM ID must be UTF-8");
    let (sample_rates_hz, default_rate_hz, channels) = match probe_output_device(pcm_id) {
        Ok(probed) => probed,
        Err((reason, source)) => {
            if let Some(source) = source {
                warn!(
                    "Failed to probe ALSA playback device '{name}' ({pcm_name}): {reason} '{pcm_name}': {source}. Listing it with fallback defaults."
                );
            } else {
                warn!(
                    "Failed to probe ALSA playback device '{name}' ({pcm_name}): {reason} '{pcm_name}'. Listing it with fallback defaults."
                );
            }
            (Vec::new(), 48_000, 2)
        }
    };
    AlsaOutputDevice {
        is_default,
        name,
        pcm_id: pcm_name.to_owned(),
        sample_rates_hz,
        default_rate_hz,
        channels,
    }
}

type DeviceProbeError = (&'static str, Option<sys::Error>);

fn probe_output_device(pcm_id: &CStr) -> Result<(Vec<u32>, u32, usize), DeviceProbeError> {
    let pcm = Pcm::open(pcm_id).map_err(|e| ("failed to open ALSA PCM", Some(e)))?;
    let hw = HwParams::any(&pcm).map_err(|e| ("failed to create ALSA hw params for", Some(e)))?;
    hw.test_access(sys::ACCESS_RW_INTERLEAVED)
        .map_err(|e| ("missing RW interleaved access for", Some(e)))?;
    hw.test_format(sys::FORMAT_S16)
        .map_err(|e| ("missing signed 16-bit format for", Some(e)))?;
    let channels = preferred_channels(&hw).ok_or((
        "failed to determine a usable channel count for ALSA PCM",
        None,
    ))?;
    let (sample_rates_hz, default_rate_hz) = sample_rate_capabilities(&hw).ok_or((
        "failed to determine a usable sample rate for ALSA PCM",
        None,
    ))?;
    Ok((sample_rates_hz, default_rate_hz, channels))
}

fn preferred_channels(hw: &HwParams<'_>) -> Option<usize> {
    for channels in [2u32, 1] {
        if hw.test_channels(channels).is_ok() {
            return Some(channels as usize);
        }
    }
    let min_channels = hw.get_channels_min().ok()?.max(1);
    hw.test_channels(min_channels).ok()?;
    Some(min_channels as usize)
}

fn sample_rate_capabilities(hw: &HwParams<'_>) -> Option<(Vec<u32>, u32)> {
    const COMMON_SAMPLE_RATES: [u32; 11] = [
        48000, 44100, 96000, 88200, 192000, 176400, 32000, 22050, 16000, 11025, 384000,
    ];
    // Keep support in priority order without repeating ALSA constraint tests.
    let mut supported = 0_u16;
    for (index, sample_rate_hz) in COMMON_SAMPLE_RATES.into_iter().enumerate() {
        if hw.test_rate(sample_rate_hz).is_ok() {
            supported |= 1 << index;
        }
    }
    let default_rate_hz = if supported != 0 {
        COMMON_SAMPLE_RATES[supported.trailing_zeros() as usize]
    } else {
        let min_rate_hz = hw.get_rate_min().ok()?.max(1);
        if hw.test_rate(min_rate_hz).is_ok() {
            min_rate_hz
        } else {
            let max_rate_hz = hw.get_rate_max().ok()?.max(min_rate_hz);
            hw.test_rate(max_rate_hz).ok()?;
            max_rate_hz
        }
    };
    let mut rates = [0; COMMON_SAMPLE_RATES.len() + 3];
    rates[0] = default_rate_hz;
    let mut len = usize::from(supported == 0);
    while supported != 0 {
        rates[len] = COMMON_SAMPLE_RATES[supported.trailing_zeros() as usize];
        len += 1;
        supported &= supported - 1;
    }
    if let Ok(min_rate_hz) = hw.get_rate_min() {
        rates[len] = min_rate_hz;
        len += 1;
    }
    if let Ok(max_rate_hz) = hw.get_rate_max() {
        rates[len] = max_rate_hz;
        len += 1;
    }
    let rates = &mut rates[..len];
    rates.sort_unstable();
    let mut unique = 1;
    for index in 1..len {
        if rates[index] != rates[unique - 1] {
            rates[unique] = rates[index];
            unique += 1;
        }
    }
    Some((rates[..unique].to_vec(), default_rate_hz))
}

pub fn prepare(
    pcm_id: Option<String>,
    device_name: String,
    sample_rate_hz: u32,
    channels: usize,
    mode: AlsaAccessMode,
) -> Result<AlsaOutputPrep, String> {
    let pcm_id = selected_pcm_id(pcm_id, &device_name, mode)?;
    let pcm_id = CString::new(pcm_id).unwrap();
    let pcm = open_pcm(&pcm_id)?;
    let actual = configure_probe(&pcm, sample_rate_hz, channels.max(1), mode)?;
    Ok(AlsaOutputPrep {
        pcm_id,
        device_name,
        sample_rate_hz: actual.sample_rate_hz,
        channels: actual.channels,
        period_frames: actual.period_frames,
        buffer_frames: actual.buffer_frames,
        mode,
    })
}

pub fn start(
    prep: AlsaOutputPrep,
    render: RenderState,
    sfx_receiver: SfxReceiver,
) -> Result<AlsaOutputStream, String> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_flag_thread = stop_flag.clone();
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let thread = thread::Builder::new()
        .name("alsa_out".to_string())
        .spawn(move || render_thread(prep, render, sfx_receiver, stop_flag_thread, ready_tx))
        .map_err(|e| format!("failed to spawn ALSA render thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AlsaOutputStream {
            stop_flag,
            thread: Some(thread),
        }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            let _ = thread.join();
            Err("ALSA render thread exited during startup".to_string())
        }
    }
}

struct AlsaParams {
    sample_rate_hz: u32,
    channels: usize,
    period_frames: u32,
    buffer_frames: u32,
}

const ALSA_STATUS_FUTURE_TOLERANCE_NS: u64 = 5_000_000;
const ALSA_STATUS_STALE_TOLERANCE_NS: u64 = 50_000_000;
const ALSA_STATUS_REGRESSION_TOLERANCE_NS: u64 = 1_000_000;
const ALSA_DEGRADED_HOLD_SAMPLES: u32 = 48;

struct AlsaClockHealth {
    last_status_host_nanos: u64,
    last_playback_host_nanos: u64,
    degraded_samples_remaining: u32,
}

impl AlsaClockHealth {
    #[inline(always)]
    const fn new() -> Self {
        Self {
            last_status_host_nanos: 0,
            last_playback_host_nanos: 0,
            degraded_samples_remaining: 0,
        }
    }

    #[inline(always)]
    fn note_fallback(&mut self) {
        self.degraded_samples_remaining = ALSA_DEGRADED_HOLD_SAMPLES;
    }

    #[inline(always)]
    fn note_success(
        &mut self,
        status_host_nanos: u64,
        playback_host_nanos: u64,
    ) -> OutputTimingQuality {
        self.last_status_host_nanos = status_host_nanos;
        self.last_playback_host_nanos = playback_host_nanos;
        if self.degraded_samples_remaining != 0 {
            self.degraded_samples_remaining -= 1;
            OutputTimingQuality::Degraded
        } else {
            OutputTimingQuality::Trusted
        }
    }
}

fn render_thread(
    prep: AlsaOutputPrep,
    render: RenderState,
    sfx_receiver: SfxReceiver,
    stop_flag: Arc<AtomicBool>,
    ready_tx: Sender<Result<(), String>>,
) {
    if let Err(err) = render_thread_inner(prep, render, sfx_receiver, &stop_flag, &ready_tx) {
        let _ = ready_tx.send(Err(err));
    }
}

fn render_thread_inner(
    prep: AlsaOutputPrep,
    mut render: RenderState,
    mut sfx_receiver: SfxReceiver,
    stop_flag: &AtomicBool,
    ready_tx: &Sender<Result<(), String>>,
) -> Result<(), String> {
    let _thread_policy = boost_current_thread(ThreadRole::AudioRender);
    let applied = _thread_policy.applied();
    if applied != AppliedPolicy::default() {
        debug!(
            "Applied Linux thread policy for audio_render (ALSA): timerslack_ns={:?} rt_prio={:?} nice={:?}",
            applied.timer_slack_ns, applied.rt_priority, applied.nice
        );
    }
    let pcm = open_pcm(&prep.pcm_id)?;
    let actual = configure_run(
        &pcm,
        prep.sample_rate_hz,
        prep.channels,
        prep.period_frames,
        prep.buffer_frames,
        prep.mode,
    )?;
    let period_ns = frames_to_nanos(actual.sample_rate_hz, actual.period_frames);
    let buffer_ns = frames_to_nanos(actual.sample_rate_hz, actual.buffer_frames);
    info!(
        "ALSA '{}' using {} output.",
        prep.device_name,
        prep.mode.backend_name()
    );
    publish_output_timing(
        actual.sample_rate_hz,
        period_ns,
        buffer_ns,
        actual.buffer_frames,
        0,
        0,
        0,
    );
    if ready_tx.send(Ok(())).is_err() {
        return Ok(());
    }

    let mut mix = vec![0i16; actual.period_frames as usize * actual.channels];
    let mut clock_health = AlsaClockHealth::new();
    let mut started = false;
    while !stop_flag.load(Ordering::Relaxed) {
        // Wait for at least one period of space before sampling status and
        // rendering so the audio buffer stays fresh and we need only one
        // `SNDRV_PCM_IOCTL_STATUS` call per period.
        if started {
            match pcm.wait(100) {
                Ok(false) => continue,
                Ok(true) => {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                }
                Err(err) => {
                    if is_interrupted(err) {
                        continue;
                    }
                    note_output_underrun(now_nanos(), log_enabled!(Level::Trace));
                    pcm.recover(err).map_err(|recover_err| {
                        format!(
                            "ALSA wait failed for '{}' and could not recover: {recover_err}",
                            prep.device_name
                        )
                    })?;
                    started = false;
                    continue;
                }
            }
        }
        let timing = playback_status_timing(&pcm, actual.sample_rate_hz, &mut clock_health);
        let callback = CallbackInfo {
            anchor_nanos: timing.playback_host_nanos,
        };
        let result = if timing.device_correlated {
            render.render_with_device_clock(
                OutputBufferMut::I16(&mut mix),
                callback,
                sfx_receiver.try_iter(),
            )
        } else {
            render.render(
                OutputBufferMut::I16(&mut mix),
                callback,
                sfx_receiver.try_iter(),
            )
        };
        report_audio_render_callback(result, log_enabled!(Level::Trace), now_nanos);
        let recovered = write_period(&pcm, &mix, actual.channels, stop_flag, &prep.device_name)?;
        started = true;
        let queued_frames = if recovered {
            actual.period_frames
        } else {
            timing.delay_frames.saturating_add(actual.period_frames)
        };
        let estimated_delay_ns = if recovered {
            period_ns
        } else {
            timing.estimated_output_delay_ns.saturating_add(period_ns)
        };
        publish_output_timing_quality(timing.timing_quality);
        publish_output_timing(
            actual.sample_rate_hz,
            period_ns,
            buffer_ns,
            actual.buffer_frames,
            queued_frames,
            queued_frames,
            estimated_delay_ns,
        );
    }
    let _ = pcm.stop();
    Ok(())
}

fn selected_pcm_id(
    pcm_id: Option<String>,
    device_name: &str,
    mode: AlsaAccessMode,
) -> Result<String, String> {
    let mut pcm_id = pcm_id.unwrap_or_else(|| "default".to_string());
    match mode {
        AlsaAccessMode::Shared => {
            if pcm_id.starts_with("hw:") {
                pcm_id.insert_str(0, "plug");
            }
        }
        AlsaAccessMode::Exclusive => {
            if pcm_id.starts_with("plughw:") {
                pcm_id.replace_range(..4, "");
            } else if !pcm_id.starts_with("hw:") {
                return resolved_hw_pcm_address(&CString::new(pcm_id.as_str()).unwrap())
                    .map(|(card, device)| format!("hw:CARD={card},DEV={device}"))
                    .ok_or_else(|| {
                    format!(
                        "ALSA exclusive output for '{}' requires a direct hw/plughw device or a resolvable hardware-backed alias, got '{}'",
                        device_name, pcm_id
                    )
                });
            }
        }
    }
    Ok(pcm_id)
}

fn resolved_hw_pcm_address(pcm_id: &CStr) -> Option<(u32, u32)> {
    let pcm = Pcm::open(pcm_id).ok()?;
    let info = pcm.info().ok()?;
    let card = info.card();
    (card >= 0).then(|| (card as u32, info.device()))
}

#[inline(always)]
fn open_pcm(pcm_id: &CStr) -> Result<Pcm, String> {
    Pcm::open(pcm_id).map_err(|e| {
        format!(
            "failed to open ALSA PCM '{}': {e}",
            pcm_id.to_string_lossy()
        )
    })
}

fn configure_probe(
    pcm: &Pcm,
    sample_rate_hz: u32,
    channels: usize,
    mode: AlsaAccessMode,
) -> Result<AlsaParams, String> {
    configure_pcm(
        pcm,
        sample_rate_hz,
        channels,
        mode,
        suggested_period_frames(sample_rate_hz),
        None,
    )
}

fn configure_run(
    pcm: &Pcm,
    sample_rate_hz: u32,
    channels: usize,
    period_frames: u32,
    buffer_frames: u32,
    mode: AlsaAccessMode,
) -> Result<AlsaParams, String> {
    configure_pcm(
        pcm,
        sample_rate_hz,
        channels,
        mode,
        period_frames,
        Some(buffer_frames),
    )
}

fn configure_pcm(
    pcm: &Pcm,
    sample_rate_hz: u32,
    channels: usize,
    mode: AlsaAccessMode,
    period_frames: u32,
    buffer_frames: Option<u32>,
) -> Result<AlsaParams, String> {
    let hw = HwParams::any(pcm).map_err(|e| format!("ALSA hw params query failed: {e}"))?;
    hw.set_access(sys::ACCESS_RW_INTERLEAVED)
        .map_err(|e| format!("ALSA interleaved access failed: {e}"))?;
    hw.set_format(sys::FORMAT_S16)
        .map_err(|e| format!("ALSA S16 format setup failed: {e}"))?;
    hw.set_rate_resample(matches!(mode, AlsaAccessMode::Shared))
        .map_err(|e| format!("ALSA rate-resample setup failed: {e}"))?;
    hw.set_channels(channels as u32)
        .map_err(|e| format!("ALSA channel setup failed: {e}"))?;
    let actual_rate_hz = match mode {
        AlsaAccessMode::Shared => hw
            .set_rate_near(sample_rate_hz.max(1))
            .map_err(|e| format!("ALSA sample-rate setup failed: {e}"))?,
        AlsaAccessMode::Exclusive => {
            hw.set_rate(sample_rate_hz.max(1))
                .map_err(|e| format!("ALSA exclusive sample-rate setup failed: {e}"))?;
            sample_rate_hz.max(1)
        }
    };
    let target_period = UFrames::from(period_frames.max(64));
    let actual_period = hw
        .set_period_size_near(target_period)
        .map_err(|e| format!("ALSA period setup failed: {e}"))?;
    let target_buffer = UFrames::from(
        buffer_frames
            .unwrap_or_else(|| (actual_period as u32).saturating_mul(2))
            .max(actual_period as u32),
    );
    let _actual_buffer = hw
        .set_buffer_size_near(target_buffer)
        .map_err(|e| format!("ALSA buffer setup failed: {e}"))?;
    pcm.hw_params(&hw)
        .map_err(|e| format!("ALSA hw params apply failed: {e}"))?;
    let hw_current = pcm
        .hw_params_current()
        .map_err(|e| format!("ALSA current hw params query failed: {e}"))?;
    let sw = pcm
        .sw_params_current()
        .map_err(|e| format!("ALSA sw params query failed: {e}"))?;
    let buffer_frames = hw_current
        .get_buffer_size()
        .map_err(|e| format!("ALSA buffer size query failed: {e}"))?
        .max(1) as u32;
    let period_frames = hw_current
        .get_period_size()
        .map_err(|e| format!("ALSA period size query failed: {e}"))?
        .max(1) as u32;
    apply_sw_params(&sw, pcm, period_frames, buffer_frames)?;
    Ok(AlsaParams {
        sample_rate_hz: hw_current
            .get_rate()
            .unwrap_or(actual_rate_hz.max(1))
            .max(1),
        channels: hw_current.get_channels().unwrap_or(channels as u32).max(1) as usize,
        period_frames,
        buffer_frames,
    })
}

fn apply_sw_params(
    sw: &SwParams<'_>,
    pcm: &Pcm,
    period_frames: u32,
    buffer_frames: u32,
) -> Result<(), String> {
    sw.set_start_threshold(UFrames::from(period_frames.max(1)))
        .map_err(|e| format!("ALSA start-threshold setup failed: {e}"))?;
    sw.set_avail_min(UFrames::from(period_frames.max(1)))
        .map_err(|e| format!("ALSA avail-min setup failed: {e}"))?;
    sw.set_stop_threshold(UFrames::from(buffer_frames.max(period_frames)))
        .map_err(|e| format!("ALSA stop-threshold setup failed: {e}"))?;
    sw.set_tstamp_mode(true)
        .map_err(|e| format!("ALSA timestamp-mode setup failed: {e}"))?;
    sw.set_tstamp_monotonic()
        .map_err(|e| format!("ALSA monotonic timestamp setup failed: {e}"))?;
    pcm.sw_params(sw)
        .map_err(|e| format!("ALSA sw params apply failed: {e}"))
}

#[inline(always)]
fn is_interrupted(err: sys::Error) -> bool {
    matches!(
        err,
        sys::Error::Call { code, .. }
            if std::io::Error::from_raw_os_error(code.saturating_neg()).kind()
                == std::io::ErrorKind::Interrupted
    )
}

fn write_period(
    pcm: &Pcm,
    mix: &[i16],
    channels: usize,
    stop_flag: &AtomicBool,
    device_name: &str,
) -> Result<bool, String> {
    let total_frames = mix.len() / channels.max(1);
    let mut written_frames = 0usize;
    let mut recovered = false;
    while written_frames < total_frames {
        if stop_flag.load(Ordering::Relaxed) {
            return Ok(recovered);
        }
        let start = written_frames * channels;
        match pcm.writei(&mix[start..], channels) {
            Ok(0) => {
                let _ = pcm.wait(100);
            }
            Ok(frames) => {
                written_frames = written_frames.saturating_add(frames);
            }
            Err(err) => {
                if is_interrupted(err) {
                    continue;
                }
                note_output_underrun(now_nanos(), log_enabled!(Level::Trace));
                pcm.recover(err).map_err(|recover_err| {
                    format!(
                        "ALSA write failed for '{device_name}' and could not recover: {recover_err}"
                    )
                })?;
                // `start_threshold == period_frames`, so the next `writei`
                // restarts DMA automatically once the period is queued.
                recovered = true;
            }
        }
    }
    Ok(recovered)
}

#[derive(Clone, Copy)]
struct PlaybackStatusTiming {
    playback_host_nanos: u64,
    delay_frames: u32,
    estimated_output_delay_ns: u64,
    timing_quality: OutputTimingQuality,
    device_correlated: bool,
}

/// When the next written frame plays, from the status report's
/// `CLOCK_MONOTONIC` stamp plus its delay. The stamp is host time as is; the
/// checks catch plugins that ignore the requested clock.
#[inline(always)]
fn playback_status_timing(
    pcm: &Pcm,
    sample_rate_hz: u32,
    clock_health: &mut AlsaClockHealth,
) -> PlaybackStatusTiming {
    let Ok(status) = pcm.status() else {
        let delay_frames_fallback = current_delay_frames_fallback(pcm);
        let delay_ns_fallback = frames_to_nanos(sample_rate_hz, delay_frames_fallback);
        return fallback_timing(
            now_nanos(),
            delay_frames_fallback,
            delay_ns_fallback,
            clock_health,
        );
    };
    let delay_frames = status.delay.max(0) as u32;
    let delay_ns = frames_to_nanos(sample_rate_hz, delay_frames);
    let Some(status_host_nanos) = timespec_nanos(status.htstamp.tv_sec, status.htstamp.tv_nsec)
    else {
        return fallback_timing(now_nanos(), delay_frames, delay_ns, clock_health);
    };
    let now = now_nanos();
    // Before the first write triggers DMA (or immediately after xrun recovery),
    // ALSA hardware PCMs are `STATE_PREPARED` with a zero `htstamp`. Treat that
    // expected pre-start state as unknown rather than tripping a sanity failure
    // and locking the stream into `Degraded` for 48 periods.
    if status.state == sys::STATE_PREPARED && status_host_nanos == 0 {
        return PlaybackStatusTiming {
            playback_host_nanos: if now == 0 {
                0
            } else {
                now.saturating_add(delay_ns)
            },
            delay_frames,
            estimated_output_delay_ns: delay_ns,
            timing_quality: OutputTimingQuality::Unknown,
            device_correlated: false,
        };
    }
    let playback_host_nanos = status_host_nanos.saturating_add(delay_ns);
    if status_host_nanos == 0
        || now == 0
        || status_host_nanos > now.saturating_add(ALSA_STATUS_FUTURE_TOLERANCE_NS)
        || now.saturating_sub(status_host_nanos) > ALSA_STATUS_STALE_TOLERANCE_NS
        || (clock_health.last_status_host_nanos != 0
            && status_host_nanos.saturating_add(ALSA_STATUS_REGRESSION_TOLERANCE_NS)
                < clock_health.last_status_host_nanos)
        || (clock_health.last_playback_host_nanos != 0
            && playback_host_nanos.saturating_add(ALSA_STATUS_REGRESSION_TOLERANCE_NS)
                < clock_health.last_playback_host_nanos)
    {
        return fallback_timing(now, delay_frames, delay_ns, clock_health);
    }
    PlaybackStatusTiming {
        playback_host_nanos,
        delay_frames,
        estimated_output_delay_ns: delay_ns,
        timing_quality: clock_health.note_success(status_host_nanos, playback_host_nanos),
        device_correlated: true,
    }
}

#[inline(always)]
fn fallback_timing(
    now: u64,
    delay_frames: u32,
    delay_ns: u64,
    clock_health: &mut AlsaClockHealth,
) -> PlaybackStatusTiming {
    note_output_clock_fallback(now, log_enabled!(Level::Trace));
    clock_health.note_fallback();
    PlaybackStatusTiming {
        playback_host_nanos: if now == 0 {
            0
        } else {
            now.saturating_add(delay_ns)
        },
        delay_frames,
        estimated_output_delay_ns: delay_ns,
        timing_quality: OutputTimingQuality::Fallback,
        device_correlated: false,
    }
}

#[inline(always)]
fn current_delay_frames_fallback(pcm: &Pcm) -> u32 {
    pcm.delay().map(|delay| delay.max(0) as u32).unwrap_or(0)
}

#[inline(always)]
fn frames_to_nanos(sample_rate_hz: u32, frames: u32) -> u64 {
    if sample_rate_hz == 0 || frames == 0 {
        return 0;
    }
    (u64::from(frames) * 1_000_000_000) / u64::from(sample_rate_hz)
}

#[inline(always)]
fn suggested_period_frames(sample_rate_hz: u32) -> u32 {
    let frames = sample_rate_hz.max(1) / 200;
    frames.clamp(128, 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_delay_does_not_replace_a_missing_host_timestamp() {
        let mut health = AlsaClockHealth::new();
        let missing = fallback_timing(0, 480, 10_000_000, &mut health);
        assert_eq!(missing.playback_host_nanos, 0);
        assert_eq!(missing.timing_quality, OutputTimingQuality::Fallback);
        assert_eq!(missing.estimated_output_delay_ns, 10_000_000);
        let available = fallback_timing(1_000_000_000, 480, 10_000_000, &mut health);
        assert_eq!(available.playback_host_nanos, 1_010_000_000);
    }

    #[test]
    fn pcm_id_policy_preserves_shared_and_exclusive_routes() {
        assert_eq!(
            selected_pcm_id(
                Some("hw:CARD=2,DEV=1".into()),
                "test device",
                AlsaAccessMode::Shared
            )
            .as_deref(),
            Ok("plughw:CARD=2,DEV=1")
        );
        assert_eq!(
            selected_pcm_id(
                Some("default".into()),
                "test device",
                AlsaAccessMode::Shared
            )
            .as_deref(),
            Ok("default")
        );
        assert_eq!(
            selected_pcm_id(
                Some("hw:CARD=2,DEV=1".into()),
                "test device",
                AlsaAccessMode::Exclusive
            )
            .as_deref(),
            Ok("hw:CARD=2,DEV=1")
        );
        assert_eq!(
            selected_pcm_id(
                Some("plughw:CARD=2,DEV=1".to_string()),
                "test device",
                AlsaAccessMode::Exclusive,
            )
            .as_deref(),
            Ok("hw:CARD=2,DEV=1")
        );
    }

    #[test]
    fn period_math_remains_stable() {
        assert_eq!(suggested_period_frames(8_000), 128);
        assert_eq!(suggested_period_frames(48_000), 240);
        assert_eq!(suggested_period_frames(192_000), 960);
        assert_eq!(suggested_period_frames(384_000), 1024);
        assert_eq!(frames_to_nanos(48_000, 480), 10_000_000);
        assert_eq!(frames_to_nanos(44_100, 441), 10_000_000);
        assert_eq!(frames_to_nanos(0, 480), 0);
    }

    #[test]
    fn clock_health_holds_degraded_quality_after_fallback() {
        let mut health = AlsaClockHealth::new();
        assert_eq!(
            health.note_success(1_000, 2_000),
            OutputTimingQuality::Trusted
        );
        health.note_fallback();
        for sample in 0..ALSA_DEGRADED_HOLD_SAMPLES {
            assert_eq!(
                health.note_success(2_000 + u64::from(sample), 3_000 + u64::from(sample)),
                OutputTimingQuality::Degraded
            );
        }
        assert_eq!(
            health.note_success(4_000, 5_000),
            OutputTimingQuality::Trusted
        );
    }

    #[test]
    fn null_pcm_preserves_requested_stream_shape() {
        let pcm =
            open_pcm(c"null").expect("ALSA null PCM should be available for regression tests");
        let actual = configure_pcm(&pcm, 48_000, 2, AlsaAccessMode::Shared, 240, Some(480))
            .expect("ALSA null PCM should accept the standard stereo stream shape");

        assert_eq!(actual.sample_rate_hz, 48_000);
        assert_eq!(actual.channels, 2);
        assert_eq!(actual.period_frames, 240);
        assert_eq!(actual.buffer_frames, 480);
    }
}
