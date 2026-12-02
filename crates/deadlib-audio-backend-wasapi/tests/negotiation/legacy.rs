//! An endpoint exposing only IAudioClient models Windows 7 capability discovery.
use super::*;

struct LegacyClient {
    inner: Com<IAudioClient>,
}

static LEGACY_CLIENT: IAudioClientVtbl = IAudioClientVtbl {
    base: mock::unknown::<LegacyClient>(),
    Initialize: legacy_initialize,
    GetBufferSize: not_implemented!(*mut u32),
    GetStreamLatency: not_implemented!(*mut i64),
    GetCurrentPadding: not_implemented!(*mut u32),
    IsFormatSupported: not_implemented!(i32, *const WaveFormatEx, *mut *mut WaveFormatEx),
    GetMixFormat: not_implemented!(*mut *mut WaveFormatEx),
    GetDevicePeriod: not_implemented!(*mut i64, *mut i64),
    Start: not_implemented!(),
    Stop: not_implemented!(),
    Reset: 0,
    SetEventHandle: not_implemented!(*mut c_void),
    GetService: not_implemented!(*const Guid, *mut *mut c_void),
};

static LEGACY_CLIENT_IIDS: [Guid; 1] = [IAudioClient::IID];

unsafe extern "system" fn legacy_initialize(
    this: *mut c_void,
    mode: i32,
    flags: u32,
    duration: i64,
    period: i64,
    format: *const WaveFormatEx,
    session: *const Guid,
) -> HResult {
    // SAFETY: this forwards the production caller's live format/session
    // pointers to the mock without retaining them.
    unsafe {
        let inner = &mock::state::<LegacyClient>(this).inner;
        (inner.vtbl().Initialize)(
            inner.as_raw(),
            mode,
            flags,
            duration,
            period,
            format,
            session,
        )
    }
}

#[test]
fn missing_modern_interface_uses_original_win7_initialization() {
    let calls = Calls::default();
    let legacy = LegacyClient {
        inner: mock(&calls, None),
    };
    // SAFETY: `LEGACY_CLIENT` is an IAudioClient vtable for `LegacyClient`.
    let client: Com<IAudioClient> =
        unsafe { mock::object(legacy, &LEGACY_CLIENT, &LEGACY_CLIENT_IIDS) };
    let opened = initialize_shared_client(client, &float_format(2, 48_000), || {
        panic!("Windows 7 must reuse the uninitialized legacy client")
    })
    .unwrap();
    assert_eq!(opened.period_frames, None);
    assert_eq!(
        *calls.borrow(),
        [Call::Legacy(
            com::AUDCLNT_SHAREMODE_SHARED,
            com::AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            0,
            0
        )]
    );
}
