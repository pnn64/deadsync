//! Format and period negotiation runs only when opening or recovering an endpoint.

use super::com::{
    self, AudioClientProperties, Com, IAudioClient, IAudioClient3, IMMDevice,
    WaveFormatExtensible,
};
use super::{
    WasapiAccessMode, WasapiOutputPrep, build_audio_client, initialize_shared,
    query_device_periods_hns, sample_format_from_waveformat, selected_device_period_hns,
    waveformat, waveformat_mut,
};
use deadlib_audio_core::{debug, warn};
use deadlib_os::win32::HResult;

pub(super) struct InitializedClient {
    pub client: Com<IAudioClient>,
    pub period_frames: Option<u32>,
    pub path: &'static str,
}

pub(super) fn initialize_client(
    device: &Com<IMMDevice>,
    prep: &WasapiOutputPrep,
) -> Result<InitializedClient, String> {
    let client = build_audio_client(device)?;
    match prep.mode {
        WasapiAccessMode::Shared => {
            initialize_shared_client(client, &prep.format, || build_audio_client(device))
        }
        WasapiAccessMode::Exclusive => {
            initialize_exclusive(client, &prep.format, || build_audio_client(device))
        }
    }
}

fn initialize_shared_client(
    mut client: Com<IAudioClient>,
    format: &[u8],
    mut activate: impl FnMut() -> Result<Com<IAudioClient>, String>,
) -> Result<InitializedClient, String> {
    // QueryInterface is available on Windows 7; the newer interface is reached
    // through its COM vtable, without importing any Windows 10 DLL entry points.
    let attempt = match client.cast::<IAudioClient3>() {
        Ok(client3) => Some(initialize_low_period(&client3, format)),
        Err(err) if err == HResult::E_NOINTERFACE => None,
        Err(err) => Some(Err(format!("IAudioClient3 query failed: {err}"))),
    };
    match attempt {
        Some(Ok(period_frames)) => {
            return Ok(InitializedClient {
                client,
                period_frames: Some(period_frames),
                path: "IAudioClient3 shared",
            });
        }
        Some(Err(err)) => {
            warn!(
                "WASAPI low-period shared initialization unavailable: {err}. Using legacy shared mode."
            );
            // Failed initialization can leave a client unusable. All interface
            // references must be released before activating the fallback client.
            drop(client);
            client = activate()?;
        }
        None => debug!("WASAPI IAudioClient3 unavailable; using legacy shared mode."),
    }
    initialize_shared(&client, format)?;
    Ok(InitializedClient {
        client,
        period_frames: None,
        path: "IAudioClient shared (legacy)",
    })
}

fn initialize_low_period(client: &Com<IAudioClient3>, format: &[u8]) -> Result<u32, String> {
    let properties = AudioClientProperties {
        cbSize: size_of::<AudioClientProperties>() as u32,
        bIsOffload: 0,
        eCategory: com::AUDIO_CATEGORY_GAME_MEDIA,
        Options: com::AUDCLNT_STREAMOPTIONS_NONE,
    };
    client
        .set_client_properties(&properties)
        .map_err(|e| format!("SetClientProperties failed: {e}"))?;
    let periods = client
        .shared_mode_engine_period(format)
        .map_err(|e| format!("GetSharedModeEnginePeriod failed: {e}"))?;
    let (fundamental, min, max) = (periods.fundamental, periods.min, periods.max);
    let period = minimum_period(fundamental, min, max).ok_or_else(|| {
        format!("invalid shared periods: fundamental={fundamental}, min={min}, max={max}")
    })?;
    // The period is within the reported bounds and is a multiple of the
    // fundamental period. The format is the one used for the period query.
    client
        .initialize_shared_audio_stream(com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, format)
        .map_err(|e| format!("InitializeSharedAudioStream ({period} frames) failed: {e}"))?;
    Ok(period)
}

fn minimum_period(fundamental: u32, min: u32, max: u32) -> Option<u32> {
    if fundamental == 0 || min == 0 || min > max {
        return None;
    }
    let remainder = min % fundamental;
    let padding = if remainder == 0 {
        0
    } else {
        fundamental - remainder
    };
    let period = min.checked_add(padding)?;
    (period <= max).then_some(period)
}

fn initialize_exclusive(
    mut client: Com<IAudioClient>,
    format: &[u8],
    mut activate: impl FnMut() -> Result<Com<IAudioClient>, String>,
) -> Result<InitializedClient, String> {
    let (default, min) = query_device_periods_hns(&client)?;
    let period = selected_device_period_hns(WasapiAccessMode::Exclusive, default, min);
    match initialize_exclusive_period(&client, format, period) {
        Ok(()) => {}
        Err(err) if err == com::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
            // Microsoft's documented alignment dance: query the failed client,
            // release it, then retry once with equal aligned duration/period.
            // GetBufferSize is explicitly valid after this HRESULT.
            let frames = client
                .buffer_size()
                .map_err(|e| format!("failed to query aligned WASAPI buffer size: {e}"))?;
            let period = aligned_period_hns(frames, waveformat(format).nSamplesPerSec)
                .ok_or_else(|| "invalid aligned WASAPI buffer size or sample rate".to_string())?;
            drop(client);
            client = activate()?;
            initialize_exclusive_period(&client, format, period).map_err(|e| {
                format!("failed to initialize aligned WASAPI exclusive stream: {e}")
            })?;
        }
        Err(err) => {
            return Err(format!(
                "failed to initialize WASAPI exclusive stream: {err}"
            ));
        }
    }
    Ok(InitializedClient {
        client,
        period_frames: None,
        path: "IAudioClient exclusive",
    })
}

fn initialize_exclusive_period(
    client: &Com<IAudioClient>,
    format: &[u8],
    period: i64,
) -> Result<(), HResult> {
    // Exclusive event streams require equal nonzero duration and periodicity.
    client.initialize(
        com::AUDCLNT_SHAREMODE_EXCLUSIVE,
        com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        period,
        period,
        format,
    )
}

fn aligned_period_hns(frames: u32, rate: u32) -> Option<i64> {
    if frames == 0 || rate == 0 {
        return None;
    }
    // REFERENCE_TIME uses 100 ns units. Round to nearest, as in Microsoft's
    // alignment example; u64 also covers the largest u32 frame count.
    Some(((u64::from(frames) * 10_000_000 + u64::from(rate) / 2) / u64::from(rate)) as i64)
}

pub(super) fn validate_shared_format(
    client: &Com<IAudioClient>,
    format: &[u8],
) -> Result<(), String> {
    let status = client.is_format_supported(com::AUDCLNT_SHAREMODE_SHARED, format);
    if status == HResult::S_OK {
        Ok(())
    } else {
        Err(format!("shared format not supported exactly: {status:?}"))
    }
}

pub(super) fn exclusive_format(
    client: &Com<IAudioClient>,
    format: Vec<u8>,
    device_name: &str,
) -> Result<Vec<u8>, String> {
    let rate = waveformat(&format).nSamplesPerSec;
    let channels = waveformat(&format).nChannels;
    select_exclusive_format(format, |candidate| {
        let status = client.is_format_supported(com::AUDCLNT_SHAREMODE_EXCLUSIVE, candidate);
        if status == HResult::S_OK {
            Ok(true)
        } else if status == com::AUDCLNT_E_UNSUPPORTED_FORMAT {
            Ok(false)
        } else {
            Err(format!("WASAPI exclusive IsFormatSupported failed: {status:?}"))
        }
    })?.ok_or_else(|| format!(
        "No supported WASAPI exclusive float32/PCM16 format for '{device_name}': {rate} Hz, {channels} ch"
    ))
}

fn select_exclusive_format(
    mut format: Vec<u8>,
    mut supported: impl FnMut(&[u8]) -> Result<bool, String>,
) -> Result<Option<Vec<u8>>, String> {
    if sample_format_from_waveformat(&format).is_some() && supported(&format)? {
        return Ok(Some(format));
    }
    // Shared mix formats are commonly float32 even on integer-only hardware.
    // Keep the rate/channel layout, using the mixer's existing PCM16 output.
    let wave = waveformat_mut(&mut format);
    wave.wBitsPerSample = 16;
    wave.nBlockAlign = wave
        .nChannels
        .checked_mul(2)
        .ok_or_else(|| "too many channels in WASAPI format".to_string())?;
    wave.nAvgBytesPerSec = wave
        .nSamplesPerSec
        .checked_mul(u32::from(wave.nBlockAlign))
        .ok_or_else(|| "WASAPI format byte rate overflow".to_string())?;
    if wave.wFormatTag == com::WAVE_FORMAT_EXTENSIBLE {
        assert!(format.len() >= size_of::<WaveFormatExtensible>());
        // SAFETY: the extensible format is a packed structure copied from
        // GetMixFormat, with its channel mask and all extension bytes retained.
        let ext = unsafe { &mut *(format.as_mut_ptr().cast::<WaveFormatExtensible>()) };
        ext.wValidBitsPerSample = 16;
        ext.SubFormat = com::KSDATAFORMAT_SUBTYPE_PCM;
    } else {
        wave.wFormatTag = com::WAVE_FORMAT_PCM;
        wave.cbSize = 0;
        format.truncate(size_of::<com::WaveFormatEx>());
    }
    if supported(&format)? {
        return Ok(Some(format));
    }
    // Some mono/stereo drivers accept PCM WAVEFORMATEX but reject the equivalent
    // extensible descriptor. Multichannel layouts must retain their channel mask.
    if waveformat(&format).nChannels <= 2
        && waveformat(&format).wFormatTag == com::WAVE_FORMAT_EXTENSIBLE
    {
        let wave = waveformat_mut(&mut format);
        wave.wFormatTag = com::WAVE_FORMAT_PCM;
        wave.cbSize = 0;
        format.truncate(size_of::<com::WaveFormatEx>());
        if supported(&format)? {
            return Ok(Some(format));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "../tests/negotiation/mod.rs"]
mod tests;
