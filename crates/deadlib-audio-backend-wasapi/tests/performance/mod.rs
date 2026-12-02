//! Setup-path regression checks for production functions.
use super::*;
use crate::com::{
    Guid, IAudioClientVtbl, IAudioClockVtbl, IAudioRenderClientVtbl, IMMDeviceVtbl, Interface,
    PropVariant,
};
use crate::mock::{self, not_implemented};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Mutex;

#[path = "../../../../tests/support/allocations.rs"]
mod perf;

/// An endpoint whose activation hands out its one audio client.
struct MixDevice(Com<IAudioClient>);

static MIX_DEVICE: IMMDeviceVtbl = IMMDeviceVtbl {
    base: mock::unknown::<MixDevice>(),
    Activate: mix_device_activate,
    OpenPropertyStore: not_implemented!(u32, *mut *mut c_void),
    GetId: not_implemented!(*mut *mut u16),
};

static MIX_DEVICE_IIDS: [Guid; 1] = [IMMDevice::IID];

unsafe extern "system" fn mix_device_activate(
    this: *mut c_void,
    iid: *const Guid,
    _: u32,
    _: *const PropVariant,
    out: *mut *mut c_void,
) -> HResult {
    // SAFETY: Activate's caller provides the IID and writable interface output;
    // QueryInterface transfers an owned reference on success.
    unsafe { mock::state::<MixDevice>(this).0.query(iid, out) }
}

struct MixClient {
    format: Vec<u8>,
    failure: Option<HResult>,
}

static MIX_CLIENT: IAudioClientVtbl = IAudioClientVtbl {
    base: mock::unknown::<MixClient>(),
    Initialize: not_implemented!(i32, u32, i64, i64, *const WaveFormatEx, *const Guid),
    GetBufferSize: not_implemented!(*mut u32),
    GetStreamLatency: not_implemented!(*mut i64),
    GetCurrentPadding: not_implemented!(*mut u32),
    IsFormatSupported: not_implemented!(i32, *const WaveFormatEx, *mut *mut WaveFormatEx),
    GetMixFormat: mix_client_format,
    GetDevicePeriod: not_implemented!(*mut i64, *mut i64),
    Start: not_implemented!(),
    Stop: not_implemented!(),
    Reset: 0,
    SetEventHandle: not_implemented!(*mut c_void),
    GetService: not_implemented!(*const Guid, *mut *mut c_void),
};

static MIX_CLIENT_IIDS: [Guid; 1] = [IAudioClient::IID];

unsafe extern "system" fn mix_client_format(
    this: *mut c_void,
    out: *mut *mut WaveFormatEx,
) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let client = unsafe { mock::state::<MixClient>(this) };
    if let Some(error) = client.failure {
        return error;
    }
    // SAFETY: copy initialized bytes into a fresh COM-task allocation. Ownership
    // passes to the production caller, just as with the real GetMixFormat API.
    unsafe {
        let copy = com::CoTaskMemAlloc(client.format.len()).cast::<u8>();
        if copy.is_null() {
            return HResult::E_OUTOFMEMORY;
        }
        copy.copy_from_nonoverlapping(client.format.as_ptr(), client.format.len());
        *out = copy.cast();
    }
    HResult::S_OK
}

fn mix_device(
    rate: u32,
    channels: u16,
    extension: usize,
    failure: Option<HResult>,
) -> Com<IMMDevice> {
    // All bytes, including any format-specific extension, are initialized.
    let mut format = vec![0; size_of::<WaveFormatEx>() + extension];
    let wave = waveformat_mut(&mut format);
    wave.nSamplesPerSec = rate;
    wave.nChannels = channels;
    wave.cbSize = extension as u16;
    // SAFETY: each vtable matches its interface and state type.
    unsafe {
        let client = mock::object(MixClient { format, failure }, &MIX_CLIENT, &MIX_CLIENT_IIDS);
        mock::object(MixDevice(client), &MIX_DEVICE, &MIX_DEVICE_IIDS)
    }
}

#[test]
fn mix_probe_preserves_rates_channels_extensions_and_errors() {
    for rate in [0, 1, 44_100, 48_000, 192_000, u32::MAX] {
        for channels in [0, 1, 2, 6, u16::MAX] {
            for extension in [0, 22, 256, u16::MAX as usize] {
                let device = mix_device(rate, channels, extension, None);
                assert_eq!(
                    device_mix_format(&device).unwrap(),
                    (rate.max(1), usize::from(channels.max(1)))
                );
            }
        }
    }
    let error =
        device_mix_format(&mix_device(48_000, 2, 22, Some(HResult::E_ACCESSDENIED))).unwrap_err();
    assert_eq!(
        error,
        format!(
            "failed to query WASAPI mix format: {} (0x80070005)",
            HResult::E_ACCESSDENIED.message()
        )
    );
}

#[test]
fn mix_probe_needs_no_rust_heap_allocation() {
    let device = mix_device(48_000, 2, 22, None);
    perf::assert_no_churn(|| {
        assert_eq!(device_mix_format(&device).unwrap(), (48_000, 2));
    });
}

#[test]
fn device_id_encoding_preserves_every_unicode_scalar_and_embedded_nulls() {
    for text in ["", "ASCII", "åäö 日本語", "🎵😀", "a\0b"] {
        let expected: Vec<u16> = text.encode_utf16().chain([0]).collect();
        assert_eq!(wide_null(text), expected);
    }
    let all_scalars: String = (0..=0x10ffff).filter_map(char::from_u32).collect();
    let expected: Vec<u16> = all_scalars.encode_utf16().chain([0]).collect();
    assert_eq!(wide_null(&all_scalars), expected);
}

#[test]
fn device_id_encoding_does_not_reallocate() {
    for text in ["", "ASCII", "åäö 日本語 🎵😀", "a\0b"] {
        let (encoded, counts) = perf::measure(|| wide_null(text));
        assert_eq!(counts.allocs, 1);
        assert_eq!(counts.reallocs, 0);
        assert_eq!(encoded.last(), Some(&0));
    }
}

#[test]
fn device_id_encoding_preserves_ascii_boundaries_and_unicode_tails() {
    for len in 0..=513 {
        let ascii: String = (0..len).map(|i| char::from((i % 128) as u8)).collect();
        let expected: Vec<u16> = ascii.encode_utf16().chain([0]).collect();
        assert_eq!(wide_null(&ascii), expected);
        for index in [0, len / 2, len] {
            let mut text = ascii.clone();
            text.insert(index, '🎵');
            let expected: Vec<u16> = text.encode_utf16().chain([0]).collect();
            assert_eq!(wide_null(&text), expected);
        }
    }
}

#[test]
fn com_task_free_accepts_null_and_owned_memory_without_rust_allocations() {
    // SAFETY: null is accepted by CoTaskMemFree, and each non-null pointer comes
    // from CoTaskMemAlloc and is freed exactly once.
    unsafe {
        com::CoTaskMemFree(std::ptr::null());
        for size in [1, 18, 40, 4096, 65535] {
            let ptr = com::CoTaskMemAlloc(size);
            assert!(!ptr.is_null());
            perf::assert_no_churn(|| com::CoTaskMemFree(ptr));
        }
    }
}

#[test]
fn frame_time_matches_integer_division_across_rates_and_frame_counts() {
    for rate in [
        0,
        1,
        2,
        3,
        44_100,
        48_000,
        96_000,
        192_000,
        1_000_000_000,
        u32::MAX,
    ] {
        for frames in [0, 1, 2, 127, 128, 441, 480, 1024, u32::MAX - 1, u32::MAX] {
            let expected = (u64::from(frames) * 1_000_000_000)
                .checked_div(u64::from(rate))
                .unwrap_or(0);
            assert_eq!(FramesToNanos::new(rate).convert(frames), expected);
        }
    }
    for rate in 1..=65_536u32 {
        for frames in [rate - 1, rate, rate + 1, u32::MAX] {
            assert_eq!(
                FramesToNanos::new(rate).convert(frames),
                u64::from(frames) * 1_000_000_000 / u64::from(rate)
            );
        }
    }
    for power in 1..32 {
        let rate = 1u32 << power;
        for rate in [rate - 1, rate, rate + 1] {
            for frames in [1, rate, u32::MAX] {
                assert_eq!(
                    FramesToNanos::new(rate).convert(frames),
                    u64::from(frames) * 1_000_000_000 / u64::from(rate)
                );
            }
        }
    }
    let mut random = 0x7d51_24d3u32;
    for _ in 0..100_000 {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let rate = random;
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let frames = random;
        let expected = (u64::from(frames) * 1_000_000_000)
            .checked_div(u64::from(rate))
            .unwrap_or(0);
        assert_eq!(FramesToNanos::new(rate).convert(frames), expected);
    }
}

#[test]
fn reciprocal_setup_matches_wide_precision() {
    let check = |rate: u32| {
        let converter = FramesToNanos::new(rate);
        let expected = if rate > 1 {
            (1u128 << (64 + converter.shift)).div_ceil(u128::from(rate)) as u64
        } else {
            0
        };
        assert_eq!(converter.reciprocal, expected, "rate {rate}");
    };
    for rate in 0..=65_536 {
        check(rate);
    }
    for power in 1..32 {
        let rate = 1u32 << power;
        for rate in [rate - 1, rate, rate + 1] {
            check(rate);
        }
    }
    check(u32::MAX);
    let mut random = 0x4a17_c3d9u32;
    for _ in 0..100_000 {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        check(random);
    }
}

/// Reports a fixed device position (in clock units) and its QPC time (100 ns).
struct FixedClock {
    frequency: u64,
    position: u64,
    qpc: u64,
}

static FIXED_CLOCK: IAudioClockVtbl = IAudioClockVtbl {
    base: mock::unknown::<FixedClock>(),
    GetFrequency: fixed_clock_frequency,
    GetPosition: fixed_clock_position,
};

static FIXED_CLOCK_IIDS: [Guid; 1] = [IAudioClock::IID];

unsafe extern "system" fn fixed_clock_frequency(this: *mut c_void, frequency: *mut u64) -> HResult {
    // SAFETY: COM passes the object and a writable output.
    unsafe { *frequency = mock::state::<FixedClock>(this).frequency };
    HResult::S_OK
}

unsafe extern "system" fn fixed_clock_position(
    this: *mut c_void,
    position: *mut u64,
    qpc: *mut u64,
) -> HResult {
    // SAFETY: the production caller supplies writable out parameters. The
    // optional QPC pointer is checked, as required by the COM signature.
    unsafe {
        let clock = mock::state::<FixedClock>(this);
        *position = clock.position;
        if !qpc.is_null() {
            *qpc = clock.qpc;
        }
    }
    HResult::S_OK
}

fn fixed_clock(frequency: u64, position: u64, qpc: u64) -> Com<IAudioClock> {
    let clock = FixedClock {
        frequency,
        position,
        qpc,
    };
    // SAFETY: `FIXED_CLOCK` is an IAudioClock vtable for `FixedClock`.
    unsafe { mock::object(clock, &FIXED_CLOCK, &FIXED_CLOCK_IIDS) }
}

#[test]
fn playback_anchor_matches_wide_arithmetic_at_saturation_boundaries() {
    for qpc in [
        0,
        1,
        u64::MAX / 100 - 1,
        u64::MAX / 100,
        u64::MAX / 100 + 1,
        u64::MAX,
    ] {
        let clock = fixed_clock(10_000_000, 0, qpc);
        for delay in [0, 1, 99, 100, u64::MAX - 1, u64::MAX] {
            let expected = if qpc == 0 {
                0
            } else {
                (u128::from(qpc) * 100 + u128::from(delay)).min(u128::from(u64::MAX - 1)) as u64
            };
            assert_eq!(
                playback_anchor_nanos_after_delay(&clock, delay, None)
                    .unwrap()
                    .nanos,
                expected
            );
        }
    }
}

#[test]
fn shared_anchor_uses_device_position_after_startup() {
    let mut shared = SharedPlaybackClock::new(48_000, 10_000_000).unwrap();
    shared.submitted(960);
    let startup = fixed_clock(10_000_000, 0, 10_000_000);
    let running = fixed_clock(10_000_000, 100_000, 10_000_000);
    let startup = playback_anchor_nanos_after_delay(&startup, 3_000_000, Some(&shared)).unwrap();
    let shared = playback_anchor_nanos_after_delay(&running, 3_000_000, Some(&shared)).unwrap();
    let exclusive = playback_anchor_nanos_after_delay(&running, 3_000_000, None).unwrap();
    assert_eq!(startup.nanos, 1_003_000_000);
    assert_eq!(shared.nanos, 1_010_000_000);
    assert_eq!(exclusive.nanos, 1_003_000_000);
    assert!(!startup.device_correlated);
    assert!(shared.device_correlated);
    assert!(!exclusive.device_correlated);
}

#[test]
fn missing_qpc_cannot_publish_a_delay_only_or_device_only_anchor() {
    let mut shared = SharedPlaybackClock::new(48_000, 10_000_000).unwrap();
    shared.submitted(960);
    for position in [0, 100_000] {
        let clock = fixed_clock(10_000_000, position, 0);
        for state in [None, Some(&shared)] {
            let anchor = playback_anchor_nanos_after_delay(&clock, 3_000_000, state).unwrap();
            assert_eq!(anchor.nanos, 0);
            assert!(!anchor.device_correlated);
        }
    }
}

struct Packet {
    words: RefCell<Vec<u32>>,
    frames: u32,
    acquired: Cell<bool>,
    gets: Cell<usize>,
    releases: Cell<usize>,
    release_error: Cell<Option<HResult>>,
}

struct PacketRenderer(Rc<Packet>);

static PACKET_RENDERER: IAudioRenderClientVtbl = IAudioRenderClientVtbl {
    base: mock::unknown::<PacketRenderer>(),
    GetBuffer: packet_buffer,
    ReleaseBuffer: packet_release,
};

static PACKET_RENDERER_IIDS: [Guid; 1] = [IAudioRenderClient::IID];

unsafe extern "system" fn packet_buffer(
    this: *mut c_void,
    frames: u32,
    out: *mut *mut u8,
) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let packet = unsafe { &mock::state::<PacketRenderer>(this).0 };
    if frames != packet.frames || packet.acquired.replace(true) {
        return HResult::E_INVALIDARG;
    }
    packet.gets.set(packet.gets.get() + 1);
    // SAFETY: the initialized allocation has one leading guard word, enough
    // stereo samples for the negotiated format, and a trailing guard. The
    // fixture retains it throughout the packet; no Vec resize is performed.
    unsafe { *out = packet.words.borrow_mut().as_mut_ptr().add(1).cast() };
    HResult::S_OK
}

unsafe extern "system" fn packet_release(this: *mut c_void, frames: u32, flags: u32) -> HResult {
    // SAFETY: COM passes the object this vtable belongs to.
    let packet = unsafe { &mock::state::<PacketRenderer>(this).0 };
    if frames != packet.frames || flags != 0 || !packet.acquired.replace(false) {
        return HResult::E_INVALIDARG;
    }
    packet.releases.set(packet.releases.get() + 1);
    packet.release_error.get().unwrap_or(HResult::S_OK)
}

// RenderState publishes a process-wide callback clock; these tests honor its
// single-writer contract even when the test runner uses multiple threads.
static RENDER_TEST_LOCK: Mutex<()> = Mutex::new(());

struct RenderFixture {
    prep: WasapiOutputPrep,
    render: RenderState,
    receiver: SfxReceiver,
    clock: Com<IAudioClock>,
    shared_clock: Option<SharedPlaybackClock>,
    renderer: Com<IAudioRenderClient>,
    packet: Rc<Packet>,
    _stream: deadlib_audio_core::AudioStreamHandle,
    _sender: deadlib_audio_core::SfxSender,
}

impl RenderFixture {
    fn new(format: WasapiSampleFormat, frames: u32) -> Self {
        let words = frames as usize * 2 * format.sample_size() / size_of::<u32>();
        let packet = Rc::new(Packet {
            words: RefCell::new(vec![0x91ed_6a73; words + 2]),
            frames,
            acquired: Cell::new(false),
            gets: Cell::new(0),
            releases: Cell::new(0),
            release_error: Cell::new(None),
        });
        // SAFETY: `PACKET_RENDERER` is an IAudioRenderClient vtable for `PacketRenderer`.
        let renderer = unsafe {
            mock::object(
                PacketRenderer(Rc::clone(&packet)),
                &PACKET_RENDERER,
                &PACKET_RENDERER_IIDS,
            )
        };
        let (stream, handle) = deadlib_audio_core::music_transport(48_000, 2);
        let render = RenderState::new(handle, Arc::new(deadlib_audio_core::MixControls::new()), 2);
        let (sender, receiver) = deadlib_audio_core::sfx_transport(16);
        Self {
            prep: WasapiOutputPrep {
                device_id: None,
                device_name: String::new(),
                format: Vec::new(),
                sample_rate_hz: 48_000,
                frame_time: FramesToNanos::new(48_000),
                channels: 2,
                samples_per_frame: 2,
                sample_format: format,
                mode: WasapiAccessMode::Shared,
            },
            render,
            receiver,
            clock: fixed_clock(10_000_000, 8_000, 123_456_789_012),
            shared_clock: Some(SharedPlaybackClock::new(48_000, 10_000_000).unwrap()),
            renderer,
            packet,
            _stream: stream,
            _sender: sender,
        }
    }

    fn write(&mut self, frames: u32) {
        self.try_write(frames).unwrap();
    }

    fn try_write(&mut self, frames: u32) -> Result<(), String> {
        write_frames(
            &self.clock,
            &self.renderer,
            &mut self.render,
            &mut self.receiver,
            &self.prep,
            frames,
            2_666_666,
            &mut self.shared_clock,
        )
    }
}

#[test]
fn write_frames_overwrites_one_packet_without_allocating_or_touching_guards() {
    let _guard = RENDER_TEST_LOCK.lock().unwrap();
    for format in [WasapiSampleFormat::I16, WasapiSampleFormat::F32] {
        for frames in [0, 1, 127, 128, 129, 480] {
            let mut fixture = RenderFixture::new(format, frames);
            let before = deadlib_audio_core::music_total_frames();
            perf::assert_no_churn(|| fixture.write(frames));
            assert_eq!(fixture.packet.gets.get(), usize::from(frames != 0));
            assert_eq!(fixture.packet.releases.get(), usize::from(frames != 0));
            assert!(!fixture.packet.acquired.get());
            assert_eq!(
                deadlib_audio_core::music_total_frames() - before,
                u64::from(frames)
            );
            let words = fixture.packet.words.borrow();
            assert_eq!(words[0], 0x91ed_6a73);
            assert_eq!(words[words.len() - 1], 0x91ed_6a73);
            assert!(words[1..words.len() - 1].iter().all(|&word| word == 0));
        }
    }
}

#[test]
fn shared_frame_count_advances_only_after_a_successful_release() {
    let _guard = RENDER_TEST_LOCK.lock().unwrap();
    let mut fixture = RenderFixture::new(WasapiSampleFormat::F32, 128);
    fixture.write(0);
    assert!(fixture.try_write(129).is_err());
    assert_eq!(fixture.shared_clock.as_ref().unwrap().anchor_nanos(0, 0), 0);
    fixture.packet.release_error.set(Some(HResult::E_FAIL));
    assert!(fixture.try_write(128).is_err());
    assert!(!fixture.packet.acquired.get());
    assert_eq!(fixture.shared_clock.as_ref().unwrap().anchor_nanos(0, 0), 0);
    fixture.packet.release_error.set(None);
    fixture.write(128);
    assert_eq!(
        fixture.shared_clock.as_ref().unwrap().anchor_nanos(0, 0),
        2_666_666
    );
}

const MISSING_ENDPOINT: &str = "deadsync-perf-missing-endpoint";

fn startup_attempt() -> impl FnOnce(Sender<std::result::Result<(), String>>) {
    let (stream, handle) = deadlib_audio_core::music_transport(48_000, 2);
    let render = RenderState::new(handle, Arc::new(deadlib_audio_core::MixControls::new()), 2);
    let (sender, receiver) = deadlib_audio_core::sfx_transport(16);
    let mut format = format_bytes(0xfffe, 32, 3);
    format[18..20].copy_from_slice(&32u16.to_le_bytes());
    format[20..24].copy_from_slice(&3u32.to_le_bytes());
    let prep = WasapiOutputPrep {
        device_id: Some(MISSING_ENDPOINT.into()),
        device_name: String::new(),
        format,
        sample_rate_hz: 48_000,
        frame_time: FramesToNanos::new(48_000),
        channels: 2,
        samples_per_frame: 2,
        sample_format: WasapiSampleFormat::F32,
        mode: WasapiAccessMode::Shared,
    };
    // The event is pre-signaled (manual reset) so even an unexpected successful
    // endpoint open cannot leave the test waiting in the render loop.
    let stop = Event::new(true, true).unwrap();
    move |ready| {
        render_thread(prep, render, receiver, &stop, ready);
        drop((stream, sender, stop));
    }
}

#[test]
#[ignore = "requires Windows WASAPI access to exercise failed startup"]
fn startup_failure_forwards_the_error_and_handles_a_closed_ready_channel() {
    static ERRORS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    fn enabled(level: Level, _: &str) -> bool {
        level == Level::Error
    }
    fn write(level: Level, _: &str, message: std::fmt::Arguments<'_>) {
        if enabled(level, "") {
            ERRORS.lock().unwrap().push(message.to_string());
        }
    }
    assert!(deadlib_audio_core::diag::install_log_sink(
        deadlib_audio_core::diag::LogSink { enabled, write }
    ));
    let _com = com_apartment().unwrap();
    let expected = open_output_device(Some(MISSING_ENDPOINT)).unwrap_err();
    assert!(expected.contains(MISSING_ENDPOINT));
    let attempt = startup_attempt();
    let (sender, receiver) = channel();
    attempt(sender);
    let forwarded = receiver.recv().unwrap().unwrap_err();
    println!(
        "startup error storage: len {}; original capacity {}; clone capacity {}; forwarded capacity {}",
        expected.len(),
        expected.capacity(),
        expected.clone().capacity(),
        forwarded.capacity()
    );
    assert_eq!(forwarded, expected);
    assert!(
        receiver.recv().is_err(),
        "startup kept its ready sender alive"
    );
    let attempt = startup_attempt();
    let (sender, receiver) = channel();
    drop(receiver);
    attempt(sender);
    assert_eq!(
        *ERRORS.lock().unwrap(),
        [format!(
            "WASAPI render thread failed during startup: {expected}"
        )]
    );
}

fn format_bytes(tag: u16, bits: u16, subtype: u16) -> Vec<u8> {
    let mut bytes = vec![0; 40];
    let wave = waveformat_mut(&mut bytes);
    wave.wFormatTag = tag;
    wave.nChannels = 2;
    wave.nSamplesPerSec = 48_000;
    wave.nBlockAlign = bits / 4;
    wave.nAvgBytesPerSec = u32::from(wave.nBlockAlign) * 48_000;
    wave.wBitsPerSample = bits;
    wave.cbSize = 22;
    bytes[24..40].copy_from_slice(&[
        subtype as u8,
        (subtype >> 8) as u8,
        0,
        0,
        0,
        0,
        16,
        0,
        128,
        0,
        0,
        170,
        0,
        56,
        155,
        113,
    ]);
    bytes
}

#[test]
fn format_recognition_accepts_only_pcm16_and_float32() {
    for bits in 0..=u16::MAX {
        for (tag, subtype, expected) in [
            (1, 1, (bits == 16).then_some(16)),
            (3, 3, (bits == 32).then_some(32)),
            (0xfffe, 1, (bits == 16).then_some(16)),
            (0xfffe, 3, (bits == 32).then_some(32)),
            (0xffff, 1, None),
        ] {
            let bytes = format_bytes(tag, bits, subtype);
            let actual = sample_format_from_waveformat(&bytes).map(|format| match format {
                WasapiSampleFormat::I16 => 16,
                WasapiSampleFormat::F32 => 32,
            });
            assert_eq!(
                actual, expected,
                "tag {tag}, bits {bits}, subtype {subtype}"
            );
        }
    }
}

#[test]
fn format_recognition_checks_the_complete_guid_and_handles_short_buffers() {
    for (bits, subtype) in [(16, 1), (32, 3)] {
        let valid = format_bytes(0xfffe, bits, subtype);
        let mut padded = vec![0xff];
        padded.extend_from_slice(&valid);
        padded.extend_from_slice(&[0xaa; 17]);
        assert!(sample_format_from_waveformat(&padded[1..]).is_some());
        for index in 24..40 {
            for value in 0..=u8::MAX {
                let mut bytes = valid.clone();
                bytes[index] = value;
                assert_eq!(
                    sample_format_from_waveformat(&bytes).is_some(),
                    value == valid[index],
                    "GUID byte {index}, value {value}"
                );
            }
        }
        for len in 0..=40 {
            assert_eq!(
                sample_format_from_waveformat(&valid[..len]).is_some(),
                len == 40
            );
        }
        let plain = format_bytes(subtype, bits, subtype);
        for len in 0..=40 {
            assert_eq!(
                sample_format_from_waveformat(&plain[..len]).is_some(),
                len >= size_of::<WaveFormatEx>()
            );
        }
    }
}

#[test]
#[ignore = "requires an available Windows audio endpoint"]
fn preparation_keeps_mix_bytes_on_rejected_rate_and_changes_only_rate_fields() {
    let _com = com_apartment().unwrap();
    let device = open_output_device(None).unwrap();
    let client = build_audio_client(&device).unwrap();
    let mix = get_mix_format_bytes(&client).unwrap();
    for requested in [None, Some(0), Some(1)] {
        if requested == Some(1) {
            let mut invalid = mix.clone();
            set_waveformat_sample_rate(&mut invalid, 1);
            assert!(init::validate_shared_format(&client, &invalid).is_err());
        }
        let (prep, counts) = perf::measure(|| {
            prepare(None, String::new(), requested, WasapiAccessMode::Shared).unwrap()
        });
        assert_eq!(prep.format, mix);
        assert_eq!(counts.allocs, if requested == Some(1) { 2 } else { 1 });
        assert_eq!(counts.reallocs, 0);
    }
    let rate = waveformat(&mix).nSamplesPerSec;
    let mut expected = mix.clone();
    set_waveformat_sample_rate(&mut expected, rate);
    let prep = prepare(None, String::new(), Some(rate), WasapiAccessMode::Shared).unwrap();
    assert_eq!(prep.format, expected);
}
