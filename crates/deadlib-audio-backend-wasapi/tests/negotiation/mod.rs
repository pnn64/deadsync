use super::*;
use crate::com::{
    Guid, IAudioClient2, IAudioClient2Vtbl, IAudioClient3Vtbl, IAudioClientVtbl, Interface,
    WaveFormatEx,
};
use crate::mock::{self, not_implemented};
use std::{cell::RefCell, ffi::c_void, rc::Rc};

mod legacy;

fn float_format(channels: u16, rate: u32) -> Vec<u8> {
    // Explicit bytes avoid reading padding in a Rust test fixture.
    let mut bytes = Vec::with_capacity(40);
    bytes.extend_from_slice(&com::WAVE_FORMAT_EXTENSIBLE.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * u32::from(channels) * 4).to_le_bytes());
    bytes.extend_from_slice(&(channels * 4).to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&22u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&(if channels == 2 { 3u32 } else { 0x3f }).to_le_bytes());
    bytes.extend_from_slice(&[3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    bytes
}

#[test]
fn legal_period_is_the_smallest_supported_multiple() {
    for fundamental in 1..=16 {
        for min in 1..=128 {
            for max in [min, min + 3, min + 64] {
                let expected = (min..=max).find(|p| p % fundamental == 0);
                assert_eq!(minimum_period(fundamental, min, max), expected);
            }
        }
    }
    for (fundamental, min, max) in [(0, 1, 10), (1, 0, 10), (1, 10, 1), (2, u32::MAX, u32::MAX)] {
        assert_eq!(minimum_period(fundamental, min, max), None);
    }
}

#[test]
fn legal_period_matches_wide_rounding_at_integer_boundaries() {
    for fundamental in [0, 1, 2, 3, 32, 65_537, u32::MAX] {
        for min in [0, 1, 2, 127, 128, u32::MAX - 65_536, u32::MAX - 1, u32::MAX] {
            for max in [0, min, min.saturating_add(1), u32::MAX] {
                let expected = if fundamental == 0 || min == 0 || min > max {
                    None
                } else {
                    let period =
                        u64::from(min).div_ceil(u64::from(fundamental)) * u64::from(fundamental);
                    (period <= u64::from(max)).then_some(period as u32)
                };
                assert_eq!(minimum_period(fundamental, min, max), expected);
            }
        }
    }
    let mut random = 0xb15d_7421u32;
    for _ in 0..100_000 {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let fundamental = random.max(1);
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let min = random.max(1);
        let rounded = u64::from(min).div_ceil(u64::from(fundamental)) * u64::from(fundamental);
        for max in [min, u32::MAX] {
            let expected = (rounded <= u64::from(max)).then_some(rounded as u32);
            assert_eq!(minimum_period(fundamental, min, max), expected);
        }
    }
}

#[test]
fn aligned_duration_round_trips_to_driver_frame_count() {
    for rate in [44_100u32, 48_000, 96_000, 192_000] {
        for frames in [1u32, 128, 240, 448, 512, 1024, u32::MAX] {
            let hns = aligned_period_hns(frames, rate).unwrap() as u64;
            let restored = (hns * u64::from(rate) + 5_000_000) / 10_000_000;
            assert_eq!(restored, u64::from(frames));
        }
    }
    assert_eq!(aligned_period_hns(0, 48_000), None);
    assert_eq!(aligned_period_hns(128, 0), None);
}

#[test]
fn integer_only_stereo_driver_gets_pcm_without_changing_rate() {
    let mut queries = Vec::new();
    let chosen = select_exclusive_format(float_format(2, 44_100), |bytes| {
        queries.push(bytes.to_vec());
        Ok(waveformat(bytes).wFormatTag == com::WAVE_FORMAT_PCM)
    })
    .unwrap()
    .unwrap();
    assert_eq!(queries.len(), 3);
    let wave = waveformat(&chosen);
    assert_eq!(
        (wave.nSamplesPerSec, wave.nChannels, wave.wBitsPerSample),
        (44_100, 2, 16)
    );
    assert_eq!(
        (wave.nBlockAlign, wave.nAvgBytesPerSec, wave.cbSize),
        (4, 176_400, 0)
    );
    assert_eq!(chosen.len(), size_of::<WaveFormatEx>());
    assert_eq!(&queries[1][18..24], &[16, 0, 3, 0, 0, 0]);
    assert_eq!(&queries[1][24..28], &[1, 0, 0, 0]);
}

#[test]
fn format_probing_preserves_supported_float_and_multichannel_layouts() {
    let original = float_format(6, 48_000);
    assert_eq!(
        select_exclusive_format(original.clone(), |_| Ok(true)).unwrap(),
        Some(original.clone())
    );
    let mut queries = Vec::new();
    assert!(
        select_exclusive_format(original, |bytes| {
            queries.push(bytes.to_vec());
            Ok(false)
        })
        .unwrap()
        .is_none()
    );
    assert_eq!(queries.len(), 2);
    assert_eq!(&queries[1][20..24], &0x3fu32.to_le_bytes());
    assert_eq!({ waveformat(&queries[1]).nChannels }, 6);
}

#[test]
fn device_errors_stop_format_probing() {
    let mut calls = 0;
    let error = select_exclusive_format(float_format(2, 48_000), |_| {
        calls += 1;
        Err("device invalidated".into())
    })
    .unwrap_err();
    assert_eq!(calls, 1);
    assert_eq!(error, "device invalidated");
}

#[derive(Debug, PartialEq)]
enum Call {
    Properties(i32, bool, i32),
    Periods,
    Shared(u32, u32),
    Legacy(i32, u32, i64, i64),
    BufferSize,
    Drop,
    Activate,
    FormatQuery,
}
type Calls = Rc<RefCell<Vec<Call>>>;

struct MockClient {
    calls: Calls,
    failure: Option<HResult>,
}

impl MockClient {
    /// # Safety
    ///
    /// `this` is a live object made by `mock`.
    unsafe fn of<'a>(this: *mut c_void) -> &'a Self {
        // SAFETY: as the caller guarantees.
        unsafe { mock::state(this) }
    }

    fn result(&self) -> HResult {
        self.failure.unwrap_or(HResult::S_OK)
    }
}

impl Drop for MockClient {
    fn drop(&mut self) {
        self.calls.borrow_mut().push(Call::Drop);
    }
}

static MOCK_CLIENT: IAudioClient3Vtbl = IAudioClient3Vtbl {
    base: IAudioClient2Vtbl {
        base: IAudioClientVtbl {
            base: mock::unknown::<MockClient>(),
            Initialize: mock_initialize,
            GetBufferSize: mock_buffer_size,
            GetStreamLatency: not_implemented!(*mut i64),
            GetCurrentPadding: not_implemented!(*mut u32),
            IsFormatSupported: mock_is_format_supported,
            GetMixFormat: not_implemented!(*mut *mut WaveFormatEx),
            GetDevicePeriod: mock_device_period,
            Start: not_implemented!(),
            Stop: not_implemented!(),
            Reset: 0,
            SetEventHandle: not_implemented!(*mut c_void),
            GetService: not_implemented!(*const Guid, *mut *mut c_void),
        },
        IsOffloadCapable: 0,
        SetClientProperties: mock_set_client_properties,
        GetBufferSizeLimits: 0,
    },
    GetSharedModeEnginePeriod: mock_engine_period,
    GetCurrentSharedModeEnginePeriod: 0,
    InitializeSharedAudioStream: mock_initialize_shared,
};

static MOCK_CLIENT_IIDS: [Guid; 3] = [IAudioClient::IID, IAudioClient2::IID, IAudioClient3::IID];

fn mock(calls: &Calls, failure: Option<HResult>) -> Com<IAudioClient> {
    let client = MockClient {
        calls: Rc::clone(calls),
        failure,
    };
    // SAFETY: `MOCK_CLIENT` is an IAudioClient3 vtable for `MockClient` objects.
    unsafe { mock::object(client, &MOCK_CLIENT, &MOCK_CLIENT_IIDS) }
}

unsafe extern "system" fn mock_initialize(
    this: *mut c_void,
    mode: i32,
    flags: u32,
    duration: i64,
    period: i64,
    _: *const WaveFormatEx,
    _: *const Guid,
) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let client = unsafe { MockClient::of(this) };
    client
        .calls
        .borrow_mut()
        .push(Call::Legacy(mode, flags, duration, period));
    client.result()
}

unsafe extern "system" fn mock_buffer_size(this: *mut c_void, frames: *mut u32) -> HResult {
    // SAFETY: COM passes the object and a writable output.
    unsafe {
        MockClient::of(this)
            .calls
            .borrow_mut()
            .push(Call::BufferSize);
        *frames = 448;
    }
    HResult::S_OK
}

unsafe extern "system" fn mock_device_period(
    _: *mut c_void,
    default: *mut i64,
    min: *mut i64,
) -> HResult {
    // SAFETY: the production caller supplies two writable stack locals.
    unsafe {
        *default = 100_000;
        *min = 30_000;
    }
    HResult::S_OK
}

unsafe extern "system" fn mock_is_format_supported(
    this: *mut c_void,
    _: i32,
    _: *const WaveFormatEx,
    closest: *mut *mut WaveFormatEx,
) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let client = unsafe { MockClient::of(this) };
    client.calls.borrow_mut().push(Call::FormatQuery);
    if !closest.is_null() {
        // SAFETY: shared-format queries supply a writable pointer local.
        unsafe { *closest = std::ptr::null_mut() };
    }
    client.result()
}

unsafe extern "system" fn mock_set_client_properties(
    this: *mut c_void,
    properties: *const com::AudioClientProperties,
) -> HResult {
    // SAFETY: the production caller supplies live AudioClientProperties.
    let (client, properties) = unsafe { (MockClient::of(this), &*properties) };
    client.calls.borrow_mut().push(Call::Properties(
        properties.eCategory,
        properties.bIsOffload != 0,
        properties.Options,
    ));
    HResult::S_OK
}

unsafe extern "system" fn mock_engine_period(
    this: *mut c_void,
    _: *const WaveFormatEx,
    default: *mut u32,
    fundamental: *mut u32,
    min: *mut u32,
    max: *mut u32,
) -> HResult {
    // SAFETY: the production caller supplies four writable stack locals.
    unsafe {
        MockClient::of(this).calls.borrow_mut().push(Call::Periods);
        *default = 448;
        *fundamental = 4;
        *min = 48;
        *max = 448;
    }
    HResult::S_OK
}

unsafe extern "system" fn mock_initialize_shared(
    this: *mut c_void,
    flags: u32,
    period: u32,
    _: *const WaveFormatEx,
    _: *const Guid,
) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let client = unsafe { MockClient::of(this) };
    client.calls.borrow_mut().push(Call::Shared(flags, period));
    client.result()
}

#[test]
fn modern_shared_uses_negotiated_minimum_without_legacy_initialization() {
    let calls = Calls::default();
    let opened = initialize_shared_client(mock(&calls, None), &float_format(2, 44_100), || {
        panic!("unexpected fallback")
    })
    .unwrap();
    assert_eq!(opened.period_frames, Some(48));
    assert_eq!(
        *calls.borrow(),
        [
            Call::Properties(com::AUDIO_CATEGORY_GAME_MEDIA, false, 0),
            Call::Periods,
            Call::Shared(com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 48),
        ]
    );
}

#[test]
fn locked_or_unsupported_modern_stream_releases_client_before_legacy_fallback() {
    for failure in [
        com::AUDCLNT_E_ENGINE_PERIODICITY_LOCKED,
        com::AUDCLNT_E_UNSUPPORTED_FORMAT,
        HResult::E_NOTIMPL,
    ] {
        let calls = Calls::default();
        let opened = initialize_shared_client(
            mock(&calls, Some(failure)),
            &float_format(2, 44_100),
            || {
                calls.borrow_mut().push(Call::Activate);
                Ok(mock(&calls, None))
            },
        )
        .unwrap();
        assert_eq!(opened.period_frames, None);
        assert_eq!(
            &calls.borrow()[3..],
            [
                Call::Drop,
                Call::Activate,
                Call::Legacy(
                    com::AUDCLNT_SHAREMODE_SHARED,
                    com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    0,
                    0
                ),
            ]
        );
    }
}

#[test]
fn exclusive_alignment_releases_client_and_retries_exact_driver_frame_count() {
    let calls = Calls::default();
    let _opened = initialize_exclusive(
        mock(&calls, Some(com::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED)),
        &float_format(2, 44_100),
        || {
            calls.borrow_mut().push(Call::Activate);
            Ok(mock(&calls, None))
        },
    )
    .unwrap();
    assert_eq!(
        *calls.borrow(),
        [
            Call::Legacy(
                com::AUDCLNT_SHAREMODE_EXCLUSIVE,
                com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                30_000,
                30_000
            ),
            Call::BufferSize,
            Call::Drop,
            Call::Activate,
            Call::Legacy(
                com::AUDCLNT_SHAREMODE_EXCLUSIVE,
                com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                101_587,
                101_587
            ),
        ]
    );
}

#[test]
fn exclusive_access_failure_is_reported_without_shared_fallback() {
    let calls = Calls::default();
    assert!(
        initialize_exclusive(
            mock(&calls, Some(com::AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED)),
            &float_format(2, 48_000),
            || panic!("unexpected retry")
        )
        .is_err()
    );
    assert_eq!(calls.borrow().len(), 2); // Failed exclusive Initialize, then release.
}

#[test]
fn repeated_alignment_failure_does_not_loop() {
    let calls = Calls::default();
    let mut activations = 0;
    assert!(
        initialize_exclusive(
            mock(&calls, Some(com::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED)),
            &float_format(2, 44_100),
            || {
                activations += 1;
                Ok(mock(&calls, Some(com::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED)))
            }
        )
        .is_err()
    );
    assert_eq!(activations, 1);
}

#[test]
fn shared_rate_probe_requires_exact_support_without_initializing_stream() {
    for status in [
        HResult::S_OK,
        HResult::S_FALSE,
        com::AUDCLNT_E_UNSUPPORTED_FORMAT,
    ] {
        let calls = Calls::default();
        let client = mock(&calls, Some(status));
        assert_eq!(
            validate_shared_format(&client, &float_format(2, 44_100)).is_ok(),
            status == HResult::S_OK
        );
        assert_eq!(*calls.borrow(), [Call::FormatQuery]);
    }
}
