use deadlib_audio_decode::{DecodeOptions, Reader, file_length_seconds, open_file};
use deadlib_audio_decode_ogg::{IndexOptions, OggIndex};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const CHANNELS: usize = 2;
const SAMPLE_RATE: u32 = 48_000;
const PACKET_FRAMES: u64 = 960;
const PRE_SKIP: u64 = 312;
const RAW_FRAMES: u64 = 26 * PACKET_FRAMES;
const SIGNAL_START: u64 = 20 * PACKET_FRAMES - PRE_SKIP;
const STREAM_SERIAL: u32 = 0x5345_454b;
const FOREIGN_SERIAL: u32 = 0x464f_524e;
const SILENCE_PACKET: &[u8] = &[0xf8, 0xff, 0xfe];

// Encoded by libopus 1.6.1: 48 kHz mono, restricted-lowdelay CELT, fullband,
// 24 kbit/s VBR, complexity 10, music signal, 960 samples/packet. Twenty silent
// packets precede six signal packets. For signal sample i in 0..5760:
// phase = (i * 977 + i * i / 24) % 48000;
// pcm = min(phase, 48000 - phase) / 2 - 6000 (integer arithmetic).
// Encoder input PCM16LE SHA-256:
// a6fed35389e3fc2fc5436eda98187764ea0216aa8c230bd018b582686f4058df
// Pinned floating-point encoder DLL SHA-256:
// 79f1a43639755e898268776150a7d4689e3f190ad18e11427d0ffed60cec3d98
// Embedded packets make normal tests independent of the encoder and corpus.
const SIGNAL_PACKET_0: &[u8] = &[
    0xf8, 0x9f, 0xf3, 0x4e, 0xfb, 0x77, 0xf4, 0xd1, 0x80, 0x4c, 0x0e, 0x37, 0x09, 0x5b, 0x19, 0xc0,
    0x43, 0x8c, 0x5b, 0xed, 0x6b, 0x8a, 0x5e, 0xea, 0x18, 0xc7, 0x45, 0x64, 0x90, 0xaa, 0xcc, 0x2c,
    0x3c, 0xfb, 0xa5, 0x3d, 0x6f, 0xee, 0x93, 0xba, 0xad, 0xff, 0x5d, 0x28, 0x02, 0xae, 0x1a, 0xa4,
    0x53, 0x46, 0xb2, 0x6e, 0x60, 0x42, 0x48, 0x84, 0x36, 0x10, 0xa7, 0x03, 0x85, 0xb6, 0xa6, 0x35,
    0x3c, 0xca, 0xb0, 0xf9, 0xd3, 0xc1, 0x1c, 0xef, 0xbd, 0x15, 0x37, 0xf3, 0xdd, 0x70, 0x20, 0x83,
    0x46, 0xf1, 0x65, 0x3e, 0x99, 0x59, 0x34, 0x00, 0x90, 0x54, 0x3b, 0xe1, 0xb2, 0x78, 0x3f, 0x58,
    0x2d, 0xbb, 0xe9, 0xf9, 0xdd, 0x40, 0xeb, 0x70,
];

const SIGNAL_PACKET_1: &[u8] = &[
    0xf8, 0x9d, 0x3a, 0x78, 0x33, 0x74, 0x77, 0xa9, 0x28, 0x90, 0xcf, 0xf3, 0xe1, 0x02, 0x6d, 0x8e,
    0x15, 0xff, 0x06, 0x79, 0x94, 0x53, 0x6b, 0x8b, 0xda, 0x53, 0x5b, 0xd0, 0x54, 0x67, 0x0f, 0x64,
    0x9b, 0xdc, 0x13, 0x05, 0xfc, 0x67, 0x44, 0xa5, 0xb2, 0x4c, 0x4f, 0xff, 0x00, 0x47, 0x5c, 0x07,
    0xac, 0x92, 0x42, 0xd2, 0x1a, 0xd0, 0xc4, 0x2b, 0xa7, 0x85, 0x5e, 0x34, 0xb0, 0x3f, 0x6b, 0x98,
    0x8e, 0xa2, 0x2c, 0xe9, 0xc6, 0x12, 0x9b, 0xd2, 0xc7, 0xad, 0x45, 0xaa, 0x18, 0x8d,
];

const SIGNAL_PACKET_2: &[u8] = &[
    0xf8, 0x9d, 0x35, 0xfd, 0x5c, 0xc7, 0xf5, 0x75, 0x39, 0xeb, 0x14, 0x1a, 0x89, 0x9e, 0x5c, 0x07,
    0xa3, 0xec, 0xca, 0xc5, 0xca, 0xd5, 0x29, 0x33, 0x7e, 0xf8, 0x4a, 0x0b, 0x9d, 0x43, 0x0a, 0xfd,
    0xea, 0xae, 0xb6, 0x64, 0x14, 0x4b, 0x39, 0xf5, 0x37, 0xf0, 0x6e, 0x4a, 0xac, 0x69, 0x19, 0xb1,
    0x4f, 0xda, 0xc9, 0xd5, 0x72, 0xfa, 0x26, 0xa1, 0xb9, 0xe4, 0x2c, 0x18, 0x8a,
];

const SIGNAL_PACKET_3: &[u8] = &[
    0xf8, 0x9c, 0xe0, 0xbb, 0x46, 0x08, 0xde, 0x44, 0x54, 0x1a, 0xbf, 0xbd, 0x64, 0x89, 0xa8, 0xb1,
    0x80, 0xe8, 0x24, 0xda, 0x5f, 0x2c, 0xd7, 0x92, 0xf2, 0x7c, 0x9f, 0x0e, 0xf4, 0xdb, 0xe7, 0x91,
    0xee, 0x5d, 0xb6, 0xde, 0x45, 0xfb, 0x2d, 0x05, 0x41, 0xf2, 0x3f, 0x82, 0x34, 0x98, 0xa3, 0x23,
    0x2a, 0xc9, 0xae, 0xf1, 0xb2, 0xb4, 0x15, 0xd8, 0xb8, 0x46, 0xa3, 0x7f, 0x87,
];

const SIGNAL_PACKET_4: &[u8] = &[
    0xf8, 0x9d, 0x33, 0xac, 0xbc, 0xd4, 0xa3, 0x7c, 0xcb, 0x36, 0x5b, 0x8a, 0xf0, 0xb6, 0xdb, 0x38,
    0xb1, 0x2d, 0xd9, 0x1e, 0xcf, 0x7a, 0xd3, 0x37, 0xcc, 0xf5, 0x08, 0xae, 0x55, 0xd5, 0x5f, 0x55,
    0x0c, 0x6d, 0x9a, 0xdd, 0xbf, 0xae, 0x7e, 0x72, 0x54, 0xb0, 0x48, 0x0c, 0xd1, 0x85, 0x0e, 0x5c,
    0xbd, 0x12, 0x9b, 0x3f, 0x76, 0xff, 0x65, 0x58, 0x9d, 0x4e, 0xd4, 0x47, 0x85,
];

const SIGNAL_PACKET_5: &[u8] = &[
    0xf8, 0xa3, 0xbc, 0xd4, 0x3a, 0x70, 0xe3, 0xab, 0xaf, 0x6a, 0xe3, 0xf8, 0xb0, 0x23, 0x83, 0x6f,
    0x52, 0xfd, 0x1c, 0x6a, 0xbf, 0x5d, 0x98, 0x5a, 0xc7, 0xdc, 0x5c, 0x26, 0xba, 0xe8, 0xe2, 0xa4,
    0x6b, 0x86, 0x57, 0x20, 0x4b, 0x00, 0x28, 0x01, 0xf4, 0x8c, 0xf1, 0xc9, 0xde, 0x31, 0x3a, 0x0f,
    0x19, 0x1a, 0x98, 0x49, 0x9d, 0xb1, 0x4c, 0xe8, 0x9d, 0x37, 0xbf, 0x37, 0xa3,
];

const SIGNAL_PACKETS: &[&[u8]] = &[
    SIGNAL_PACKET_0,
    SIGNAL_PACKET_1,
    SIGNAL_PACKET_2,
    SIGNAL_PACKET_3,
    SIGNAL_PACKET_4,
    SIGNAL_PACKET_5,
];

struct TempOpus(PathBuf);

impl TempOpus {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "deadsync-opus-seek-{}-{stamp}-{}.opus",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Self(path);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&fixture.0)
            .unwrap();
        file.write_all(bytes).unwrap();
        fixture
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempOpus {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn page(sequence: u32, flags: u8, granule: u64, packets: &[&[u8]]) -> Vec<u8> {
    page_for_serial(STREAM_SERIAL, sequence, flags, granule, packets)
}

fn page_for_serial(
    serial: u32,
    sequence: u32,
    flags: u8,
    granule: u64,
    packets: &[&[u8]],
) -> Vec<u8> {
    let mut lacing = Vec::new();
    let mut body = Vec::new();
    for packet in packets {
        lacing.extend(std::iter::repeat_n(255, packet.len() / 255));
        lacing.push((packet.len() % 255) as u8);
        body.extend_from_slice(packet);
    }
    page_with_lacing_for_serial(serial, sequence, flags, granule, &lacing, &body)
}

fn page_with_lacing(sequence: u32, flags: u8, granule: u64, lacing: &[u8], body: &[u8]) -> Vec<u8> {
    page_with_lacing_for_serial(STREAM_SERIAL, sequence, flags, granule, lacing, body)
}

fn page_with_lacing_for_serial(
    serial: u32,
    sequence: u32,
    flags: u8,
    granule: u64,
    lacing: &[u8],
    body: &[u8],
) -> Vec<u8> {
    assert!(lacing.len() <= 255);
    assert_eq!(
        lacing.iter().map(|&size| usize::from(size)).sum::<usize>(),
        body.len()
    );
    let mut bytes = b"OggS".to_vec();
    bytes.extend([0, flags]);
    bytes.extend(granule.to_le_bytes());
    bytes.extend(serial.to_le_bytes());
    bytes.extend(sequence.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.push(lacing.len() as u8);
    bytes.extend_from_slice(lacing);
    bytes.extend_from_slice(body);
    let mut crc = 0u32;
    for &byte in &bytes {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1)
                ^ if crc & 0x8000_0000 != 0 {
                    0x04c1_1db7
                } else {
                    0
                };
        }
    }
    bytes[22..26].copy_from_slice(&crc.to_le_bytes());
    bytes
}

fn header_packets() -> (Vec<u8>, Vec<u8>) {
    let mut head = b"OpusHead".to_vec();
    head.extend([1, CHANNELS as u8]);
    head.extend((PRE_SKIP as u16).to_le_bytes());
    head.extend(SAMPLE_RATE.to_le_bytes());
    head.extend([0, 0, 0]); // No gain; mapping family zero.
    let mut tags = b"OpusTags".to_vec();
    tags.extend([0; 8]); // Empty vendor and comment list.
    (head, tags)
}

fn fixture_headers() -> Vec<u8> {
    let (head, tags) = header_packets();
    let mut bytes = page(0, 2, 0, &[&head]);
    bytes.extend(page(1, 0, 0, &[&tags]));
    bytes
}

fn fixture_bytes(trim: u64, prior_page: bool) -> Vec<u8> {
    assert!(trim < 6 * PACKET_FRAMES);
    let mut bytes = fixture_headers();
    if prior_page {
        bytes.extend(page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]));
    }

    // Both possible seek starting pages have at least 200 ms of silence before
    // the signal. This isolates container positioning from decoder warm-up.
    // The split layout has sixteen final-page packets, an explicit preceding
    // granule, and more than 80 ms of audio. The requested trim stays inside
    // the six signal packets, possibly discarding more than the last packet.
    let mut final_packets = vec![SILENCE_PACKET; if prior_page { 10 } else { 20 }];
    final_packets.extend_from_slice(SIGNAL_PACKETS);
    bytes.extend(page(
        2 + u32::from(prior_page),
        4,
        RAW_FRAMES - trim,
        &final_packets,
    ));
    bytes
}

fn continued_fixture_bytes(trim: u64) -> Vec<u8> {
    assert!(trim < 6 * PACKET_FRAMES);
    let mut bytes = fixture_headers();
    // RFC 6716 code 3: one CBR frame, with 254 + 40 padding bytes.
    // The ff fe frame is the same silence payload as SILENCE_PACKET.
    let mut padded_silence = vec![0xfb, 0x41, 0xff, 40, 0xff, 0xfe];
    padded_silence.resize(300, 0);
    let mut lacing = vec![3; 10];
    lacing.push(255); // The eleventh packet begins but does not finish here.
    let mut body = SILENCE_PACKET.repeat(10);
    body.extend_from_slice(&padded_silence[..255]);
    bytes.extend(page_with_lacing(2, 0, 10 * PACKET_FRAMES, &lacing, &body));
    // This page completes only the packet begun on the preceding page. It
    // cannot independently supply that packet to a reader starting here.
    bytes.extend(page_with_lacing(
        3,
        1,
        11 * PACKET_FRAMES,
        &[45],
        &padded_silence[255..],
    ));
    let mut final_packets = vec![SILENCE_PACKET; 9];
    final_packets.extend_from_slice(SIGNAL_PACKETS);
    bytes.extend(page(4, 4, RAW_FRAMES - trim, &final_packets));
    bytes
}

fn untrimmed_without_eos() -> Vec<u8> {
    let mut bytes = fixture_headers();
    bytes.extend(page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]));
    let mut packets = vec![SILENCE_PACKET; 10];
    packets.extend_from_slice(SIGNAL_PACKETS);
    bytes.extend(page(3, 0, RAW_FRAMES, &packets));
    bytes
}

// These fixtures have separate sequence-0/1 headers. Rebuild only selected
// audio granules and the ID header's pre-skip; encoded audio bytes stay intact.
fn with_initial_clock(bytes: &[u8], origin: u64, pre_skip: u16) -> Vec<u8> {
    let mut result = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        assert_eq!(&rest[..5], b"OggS\0");
        let segments = usize::from(rest[26]);
        let lacing = &rest[27..27 + segments];
        let body_len = lacing.iter().map(|&size| usize::from(size)).sum::<usize>();
        let end = 27 + segments + body_len;
        let serial = u32::from_le_bytes(rest[14..18].try_into().unwrap());
        let sequence = u32::from_le_bytes(rest[18..22].try_into().unwrap());
        let mut granule = u64::from_le_bytes(rest[6..14].try_into().unwrap());
        let mut body = rest[27 + segments..end].to_vec();
        if serial == STREAM_SERIAL {
            if sequence == 0 {
                assert!(body.starts_with(b"OpusHead"));
                body[10..12].copy_from_slice(&pre_skip.to_le_bytes());
            } else if sequence >= 2 && granule != u64::MAX {
                granule = granule.checked_add(origin).unwrap();
            }
        }
        result.extend(page_with_lacing_for_serial(
            serial, sequence, rest[5], granule, lacing, &body,
        ));
        rest = &rest[end..];
    }
    result
}

fn assert_normalized_pcm_and_seeks(bytes: &[u8], expected: &[i16], targets: &[u64], label: &str) {
    let fixture = TempOpus::new(bytes);
    let frames = (expected.len() / CHANNELS) as u64;
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    assert!(matches!(&opened.reader, Reader::Opus(_)), "{label}");
    assert_eq!(opened.channels, CHANNELS);
    assert_eq!(opened.sample_rate_hz, SAMPLE_RATE);
    assert_eq!(opened.reader.current_frame(), 0, "{label}");
    assert_same_pcm(&collect(&mut opened.reader), expected, label);
    assert_eq!(opened.reader.current_frame(), frames, "{label}");
    assert_eq!(
        file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
        (frames as f64 / f64::from(SAMPLE_RATE)) as f32,
        "{label}"
    );
    for target in targets.iter().copied().chain([frames, u64::MAX, 0]) {
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(
            opened.reader.current_frame(),
            target.min(frames),
            "{label}, target={target}"
        );
        let actual = collect(&mut opened.reader);
        assert_same_pcm(
            &actual,
            &expected[target.min(frames) as usize * CHANNELS..],
            label,
        );
        assert_eq!(
            opened.reader.current_frame(),
            frames,
            "{label}, target={target}"
        );
    }
}

fn assert_same_pcm(actual: &[i16], expected: &[i16], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}");
    let first_difference = actual.iter().zip(expected).position(|(a, b)| a != b);
    assert!(
        first_difference.is_none(),
        "{label}: first different sample={first_difference:?}"
    );
}

fn assert_selected_container(bytes: &[u8], trim: u64, expected: &[i16], label: &str) {
    let fixture = TempOpus::new(bytes);
    let actual = full_reference(fixture.path(), trim);
    assert_same_pcm(&actual, expected, label);
    assert_fixture_seek_windows(bytes, trim);
}

fn collect(reader: &mut Reader) -> Vec<i16> {
    collect_channels(reader, CHANNELS, 64)
}

fn collect_channels(reader: &mut Reader, channels: usize, packet_limit: usize) -> Vec<i16> {
    let mut result = Vec::new();
    let mut packet = vec![12_345, -12_345];
    let mut cursor = reader.current_frame();
    for _ in 0..packet_limit {
        if !reader.read_dec_packet_into(&mut packet).unwrap() {
            assert!(packet.is_empty(), "EOF clears the caller's packet");
            return result;
        }
        assert!(!packet.is_empty());
        assert_eq!(packet.len() % channels, 0);
        cursor += (packet.len() / channels) as u64;
        assert_eq!(reader.current_frame(), cursor);
        result.extend_from_slice(&packet);
    }
    panic!("the bounded fixture must reach EOF");
}

#[test]
fn buffered_forward_seek_preserves_live_silk_history() {
    let fixture = TempOpus::new(include_bytes!("fixtures/silk-history.opus"));
    let mut reference = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    assert_eq!(reference.channels, 1);
    let expected = collect_channels(&mut reference.reader, 1, 512);
    assert_eq!(expected.len(), 287_657);

    // The current non-EOS page spans raw frames 96_000..144_000. Each
    // forward target is more than 120 ms away, but already buffered. Include
    // a partially consumed PCM packet and the exact end of the buffered page.
    for (partial, target) in [(false, 129_325), (true, 129_325), (true, 143_688)] {
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        let mut packet = Vec::new();
        for _ in 0..115 {
            assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
        }
        assert_eq!(opened.reader.current_frame(), 110_088);
        if partial {
            opened.reader.seek_frame(110_125).unwrap();
        }
        assert!(target - opened.reader.current_frame() > 5_760);
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(opened.reader.current_frame(), target);
        let actual = collect_channels(&mut opened.reader, 1, 512);
        assert_same_pcm(
            &actual,
            &expected[target as usize..],
            &format!("live SILK history, partial={partial}, target={target}"),
        );
        assert_eq!(opened.reader.current_frame(), expected.len() as u64);
    }
}

#[test]
fn buffered_forward_seek_preserves_packets_queued_by_a_cold_seek() {
    let fixture = TempOpus::new(include_bytes!("fixtures/silk-history.opus"));
    let start = 100_037;
    let mut reference = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    reference.reader.seek_frame(start).unwrap();
    // Compare with this cold seek's live continuation. Preserving its history
    // does not recover the history already discarded by the initial seek.
    let expected = collect_channels(&mut reference.reader, 1, 512);
    assert_eq!(expected.len(), (287_657 - start) as usize);

    for target in [129_325, 143_688] {
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        opened.reader.seek_frame(start).unwrap();
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(opened.reader.current_frame(), target);
        assert_same_pcm(
            &collect_channels(&mut opened.reader, 1, 512),
            &expected[(target - start) as usize..],
            &format!("queued SILK packets, target={target}"),
        );
        assert_eq!(opened.reader.current_frame(), 287_657);
    }
}

#[test]
fn buffered_forward_seek_after_rewind_applies_preskip_once() {
    let control = TempOpus::new(&fixture_bytes(317, true));
    let ordinary = full_reference(control.path(), 317);
    for pre_skip in [PRE_SKIP, 6_000] {
        let (mut head, tags) = header_packets();
        head[10..12].copy_from_slice(&(pre_skip as u16).to_le_bytes());
        let mut bytes = page(0, 2, 0, &[&head]);
        // This is the existing permissive, nonconforming header co-location
        // path. Normal Ogg Opus streams end the Tags page before audio begins.
        let mut packets = vec![tags.as_slice()];
        packets.extend([SILENCE_PACKET; 20]);
        bytes.extend(page(1, 0, 20 * PACKET_FRAMES, &packets));
        bytes.extend(page(2, 4, RAW_FRAMES - 317, SIGNAL_PACKETS));
        let fixture = TempOpus::new(&bytes);
        let expected = &ordinary[(pre_skip - PRE_SKIP) as usize * CHANNELS..];
        let boundary = 20 * PACKET_FRAMES - pre_skip;
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        assert_same_pcm(&collect(&mut opened.reader), expected, "shared Tags page");
        for target in [boundary - 1, boundary] {
            // After rewind, Tags has been consumed on the buffered audio page,
            // but no audio has been decoded and all pre-skip is still pending.
            opened.reader.seek_frame(0).unwrap();
            opened.reader.seek_frame(target).unwrap();
            assert_eq!(opened.reader.current_frame(), target);
            assert_same_pcm(
                &collect(&mut opened.reader),
                &expected[target as usize * CHANNELS..],
                &format!("rewind pre-skip={pre_skip}, target={target}"),
            );
            assert_eq!(
                opened.reader.current_frame(),
                (expected.len() / CHANNELS) as u64
            );
        }
    }
}

#[test]
fn buffered_forward_seek_stops_before_a_corrupt_next_page() {
    let mut bytes = fixture_headers();
    bytes.extend(page(2, 0, 20 * PACKET_FRAMES, &[SILENCE_PACKET; 20]));
    let mut damaged = page(3, 4, RAW_FRAMES, SIGNAL_PACKETS);
    damaged[22] ^= 1;
    bytes.extend(damaged);
    let fixture = TempOpus::new(&bytes);
    let boundary = 20 * PACKET_FRAMES - PRE_SKIP;

    for target in [boundary - 37, boundary] {
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(opened.reader.current_frame(), target);
        let mut packet = Vec::new();
        if target < boundary {
            assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
            assert_eq!(packet, vec![0; (boundary - target) as usize * CHANNELS]);
            assert_eq!(opened.reader.current_frame(), boundary);
        }
        let error = opened.reader.read_dec_packet_into(&mut packet).unwrap_err();
        assert!(error.to_string().contains("Ogg CRC mismatch"), "{error}");
        assert_eq!(opened.reader.current_frame(), boundary);
    }
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    let error = opened.reader.seek_frame(boundary + 1).unwrap_err();
    assert!(error.to_string().contains("Ogg CRC mismatch"), "{error}");
}

fn full_reference(path: &Path, trim: u64) -> Vec<i16> {
    let mut opened = open_file(path, DecodeOptions::default()).unwrap();
    assert!(matches!(&opened.reader, Reader::Opus(_)));
    assert_eq!(opened.channels, CHANNELS);
    assert_eq!(opened.sample_rate_hz, SAMPLE_RATE);
    assert_eq!(opened.reader.current_frame(), 0);
    let pcm = collect(&mut opened.reader);
    let frames = RAW_FRAMES - trim - PRE_SKIP;
    assert_eq!(pcm.len(), frames as usize * CHANNELS);
    assert_eq!(opened.reader.current_frame(), frames);
    assert_eq!(
        file_length_seconds(path, DecodeOptions::default()).unwrap(),
        (frames as f64 / f64::from(SAMPLE_RATE)) as f32
    );
    let signal = &pcm[SIGNAL_START as usize * CHANNELS..];
    assert!(signal.iter().any(|&sample| sample != 0));
    assert!(
        signal
            .windows(2 * CHANNELS)
            .any(|pair| pair[..CHANNELS] != pair[CHANNELS..])
    );
    pcm
}

fn assert_seek_windows(trim: u64, prior_page: bool) {
    assert_fixture_seek_windows(&fixture_bytes(trim, prior_page), trim);
}

fn assert_fixture_seek_windows(bytes: &[u8], trim: u64) {
    let fixture = TempOpus::new(bytes);
    let expected = full_reference(fixture.path(), trim);
    let frames = (expected.len() / CHANNELS) as u64;
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    // Reuse the same reader through forward, backward, repeated and EOS seeks.
    // Compare each entire retained window, including the final trim, against a
    // fresh sequential decode, not against the adapter's packet-time arithmetic.
    for target in [
        SIGNAL_START + 37,
        frames - 1_024,
        0,
        SIGNAL_START - 1,
        frames - 1,
        SIGNAL_START + 37,
        frames,
        0,
    ] {
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(
            opened.reader.current_frame(),
            target,
            "trim={trim}, target={target}"
        );
        let actual = collect(&mut opened.reader);
        let wanted = &expected[target as usize * CHANNELS..];
        let first_difference = actual.iter().zip(wanted).position(|(a, b)| a != b);
        assert!(
            first_difference.is_none(),
            "trim={trim}, target={target}, first different sample={first_difference:?}"
        );
        assert_eq!(actual.len(), wanted.len(), "trim={trim}, target={target}");
        assert_eq!(opened.reader.current_frame(), frames);
    }
}

#[test]
fn seek_retains_remaining_packets_of_an_untrimmed_final_page() {
    assert_seek_windows(0, true);
}

#[test]
fn seek_into_trimmed_final_page_matches_sequential_windows() {
    assert_seek_windows(317, true);
}

#[test]
fn first_audio_page_eos_seeks_preserve_the_sequential_origin() {
    for trim in [0, 317] {
        assert_seek_windows(trim, false);
    }
}

#[test]
fn continued_packet_completion_is_not_an_independent_seek_anchor() {
    for trim in [0, 317] {
        assert_fixture_seek_windows(&continued_fixture_bytes(trim), trim);
    }
}

#[test]
fn eos_trim_can_discard_more_than_one_packet() {
    // RFC 7845 allows the final granule to discard multiple packets from the
    // last page. One whole packet plus 317 frames exercises the earlier packet
    // that must be shortened, as well as a completely discarded final packet.
    let trim = PACKET_FRAMES + 317;
    for bytes in [
        fixture_bytes(trim, true),
        fixture_bytes(trim, false),
        continued_fixture_bytes(trim),
    ] {
        assert_fixture_seek_windows(&bytes, trim);
    }
}

#[test]
fn seeking_beyond_eof_does_not_poison_a_later_seek_to_zero() {
    let fixture = TempOpus::new(&fixture_bytes(317, true));
    let expected = full_reference(fixture.path(), 317);
    for target in [RAW_FRAMES + 10 * u64::from(SAMPLE_RATE), u64::MAX] {
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        opened.reader.seek_frame(target).unwrap();
        let mut packet = vec![12_345, -12_345];
        assert!(!opened.reader.read_dec_packet_into(&mut packet).unwrap());
        assert!(packet.is_empty());
        assert_eq!(
            opened.reader.current_frame(),
            (expected.len() / CHANNELS) as u64,
            "target={target}"
        );
        opened.reader.seek_frame(0).unwrap();
        assert_eq!(opened.reader.current_frame(), 0);
        let actual = collect(&mut opened.reader);
        assert_eq!(actual.len(), expected.len(), "target={target}");
        assert!(
            actual.iter().zip(&expected).all(|(a, b)| a == b),
            "target={target}"
        );
    }
}

#[test]
fn multiplexed_pages_preserve_selected_opus_pcm_and_seeks() {
    let trim = 317;
    let control = TempOpus::new(&fixture_bytes(trim, true));
    let expected = full_reference(control.path(), trim);
    let (head, tags) = header_packets();
    let own_head = page(0, 2, 0, &[&head]);
    let own_tags = page(1, 0, 0, &[&tags]);
    let prefix = page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]);
    let mut tail_packets = vec![SILENCE_PACKET; 10];
    tail_packets.extend_from_slice(SIGNAL_PACKETS);
    let tail = page(3, 4, RAW_FRAMES - trim, &tail_packets);
    let foreign_head = page_for_serial(FOREIGN_SERIAL, 0, 2, 0, &[b"future codec"]);
    let foreign_end = page_for_serial(FOREIGN_SERIAL, 1, 4, 0, &[b"foreign payload"]);
    let opus_first = [
        &own_head[..],
        &foreign_head,
        &own_tags,
        &prefix,
        &foreign_end,
        &tail,
    ]
    .concat();
    let unknown_first = [
        &foreign_head[..],
        &own_head,
        &own_tags,
        &prefix,
        &foreign_end,
        &tail,
    ]
    .concat();

    // The second Opus track is silent, so choosing or mixing it cannot satisfy
    // the intact audible control's PCM comparison.
    let second_head = page_for_serial(FOREIGN_SERIAL, 0, 2, 0, &[&head]);
    let second_tags = page_for_serial(FOREIGN_SERIAL, 1, 0, 0, &[&tags]);
    let second_audio = page_for_serial(
        FOREIGN_SERIAL,
        2,
        4,
        RAW_FRAMES - trim,
        &[SILENCE_PACKET; 26],
    );
    let two_opus = [
        &own_head[..],
        &second_head,
        &own_tags,
        &second_tags,
        &prefix,
        &tail,
        &second_audio,
    ]
    .concat();

    let mut long_tags = b"OpusTags".to_vec();
    long_tags.extend(284u32.to_le_bytes());
    long_tags.extend(std::iter::repeat_n(b'v', 284));
    long_tags.extend(0u32.to_le_bytes());
    assert_eq!(long_tags.len(), 300);
    let mut padded_silence = vec![0xfb, 0x41, 0xff, 40, 0xff, 0xfe];
    padded_silence.resize(300, 0);
    let mut split = [&own_head[..], &foreign_head].concat();
    split.extend(page_with_lacing(1, 0, u64::MAX, &[255], &long_tags[..255]));
    split.extend(page_for_serial(
        FOREIGN_SERIAL,
        1,
        0,
        0,
        &[b"header interleave"],
    ));
    split.extend(page_with_lacing(2, 1, 0, &[45], &long_tags[255..]));
    let mut lacing = vec![3; 10];
    lacing.push(255);
    let mut body = SILENCE_PACKET.repeat(10);
    body.extend_from_slice(&padded_silence[..255]);
    split.extend(page_with_lacing(3, 0, 10 * PACKET_FRAMES, &lacing, &body));
    split.extend(page_for_serial(
        FOREIGN_SERIAL,
        2,
        4,
        0,
        &[b"data interleave"],
    ));
    split.extend(page_with_lacing(
        4,
        1,
        11 * PACKET_FRAMES,
        &[45],
        &padded_silence[255..],
    ));
    let mut final_packets = vec![SILENCE_PACKET; 9];
    final_packets.extend_from_slice(SIGNAL_PACKETS);
    split.extend(page(5, 4, RAW_FRAMES - trim, &final_packets));

    for (name, bytes) in [
        ("Opus BOS first", opus_first),
        ("unknown BOS first", unknown_first),
        ("two Opus tracks", two_opus),
        ("foreign pages during Tags and audio assembly", split),
    ] {
        let index = OggIndex::read(bytes.as_slice(), IndexOptions::default()).unwrap();
        assert_eq!(index.streams().len(), 2, "{name}");
        assert_selected_container(&bytes, trim, &expected, name);
    }
}

#[test]
fn selected_nil_eos_stops_before_a_following_ignored_chain() {
    let control = TempOpus::new(&fixture_bytes(0, true));
    let expected = full_reference(control.path(), 0);
    let mut nil_eos = untrimmed_without_eos();
    nil_eos.extend(page(4, 4, RAW_FRAMES, &[]));
    for following_chain in [false, true] {
        let mut bytes = nil_eos.clone();
        if following_chain {
            bytes.extend(page_for_serial(FOREIGN_SERIAL, 0, 6, 0, &[b"future codec"]));
        }
        let index = OggIndex::read(bytes.as_slice(), IndexOptions::default()).unwrap();
        assert_eq!(index.streams().len(), 1 + usize::from(following_chain));
        assert_selected_container(&bytes, 0, &expected, "selected nil EOS");
    }
}

#[test]
fn missing_eos_preserves_the_complete_prefix_and_discards_only_unfinished_packet() {
    let control = TempOpus::new(&fixture_bytes(0, true));
    let expected = full_reference(control.path(), 0);
    let complete = untrimmed_without_eos();
    assert_selected_container(&complete, 0, &expected, "complete pages without EOS");

    let last = SIGNAL_PACKETS[5];
    let padding = 298 - last.len();
    assert!(padding < 255);
    let mut padded = vec![last[0] | 3, 0x41, padding as u8];
    padded.extend_from_slice(&last[1..]);
    padded.resize(300, 0);
    let mut packets = vec![SILENCE_PACKET; 10];
    packets.extend_from_slice(&SIGNAL_PACKETS[..5]);
    let mut lacing = packets
        .iter()
        .map(|packet| packet.len() as u8)
        .collect::<Vec<_>>();
    lacing.push(255);
    let mut body = packets.concat();
    body.extend_from_slice(&padded[..255]);
    let mut partial = fixture_headers();
    partial.extend(page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]));
    partial.extend(page_with_lacing(3, 0, 25 * PACKET_FRAMES, &lacing, &body));
    let kept_samples = ((25 * PACKET_FRAMES - PRE_SKIP) as usize) * CHANNELS;
    assert_selected_container(
        &partial,
        PACKET_FRAMES,
        &expected[..kept_samples],
        "unfinished final packet",
    );
}

#[test]
fn incomplete_selected_tags_and_physical_tail_keep_existing_errors() {
    let (head, _) = header_packets();
    let mut tags = b"OpusTags".to_vec();
    tags.extend(284u32.to_le_bytes());
    tags.extend(std::iter::repeat_n(b'v', 284));
    tags.extend(0u32.to_le_bytes());
    let mut incomplete_tags = page(0, 2, 0, &[&head]);
    incomplete_tags.extend(page_with_lacing(1, 0, u64::MAX, &[255], &tags[..255]));
    let fixture = TempOpus::new(&incomplete_tags);
    assert!(open_file(fixture.path(), DecodeOptions::default()).is_err());
    assert!(file_length_seconds(fixture.path(), DecodeOptions::default()).is_err());

    let control = TempOpus::new(&fixture_bytes(317, true));
    let expected = full_reference(control.path(), 317);
    let mut bytes = fixture_headers();
    bytes.extend(page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]));
    bytes.extend_from_slice(&page(3, 4, RAW_FRAMES - 317, &[SILENCE_PACKET])[..13]);
    let fixture = TempOpus::new(&bytes);
    assert!(file_length_seconds(fixture.path(), DecodeOptions::default()).is_err());
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    let mut actual = Vec::new();
    let mut packet = Vec::new();
    let mut saw_error = false;
    for _ in 0..64 {
        match opened.reader.read_dec_packet_into(&mut packet) {
            Ok(true) => actual.extend_from_slice(&packet),
            Ok(false) => panic!("a partial physical page must retain its decode error"),
            Err(error) => {
                assert!(error.to_string().contains("truncated Ogg stream"));
                saw_error = true;
                break;
            }
        }
    }
    assert!(saw_error);
    let frames = 10 * PACKET_FRAMES - PRE_SKIP;
    assert_eq!(opened.reader.current_frame(), frames);
    assert_same_pcm(
        &actual,
        &expected[..frames as usize * CHANNELS],
        "prefix before truncated physical page",
    );
}

#[test]
fn opus_selection_stays_within_the_initial_bos_group() {
    let (head, tags) = header_packets();
    // The old first-page path accepted a missing BOS bit. Selecting around
    // unrelated streams must not impose a new header strictness policy here.
    let mut legacy = page(0, 0, 0, &[&head]);
    legacy.extend(page(1, 0, 0, &[&tags]));
    legacy.extend(page(2, 0, 10 * PACKET_FRAMES, &[SILENCE_PACKET; 10]));
    let mut packets = vec![SILENCE_PACKET; 10];
    packets.extend_from_slice(SIGNAL_PACKETS);
    legacy.extend(page(3, 4, RAW_FRAMES - 317, &packets));
    let control = TempOpus::new(&fixture_bytes(317, true));
    let expected = full_reference(control.path(), 317);
    assert_selected_container(&legacy, 317, &expected, "existing first-page header path");

    // Matching bytes in another stream's data are not an identification packet.
    let mut data_only = page_for_serial(FOREIGN_SERIAL, 0, 2, 0, &[b"future codec"]);
    data_only.extend(page_for_serial(FOREIGN_SERIAL, 1, 0, 0, &[&head]));
    data_only.extend(page_for_serial(FOREIGN_SERIAL, 2, 4, 0, &[&tags]));
    let fixture = TempOpus::new(&data_only);
    assert!(open_file(fixture.path(), DecodeOptions::default()).is_err());
    assert!(file_length_seconds(fixture.path(), DecodeOptions::default()).is_err());
}

#[test]
fn positive_initial_granule_normalizes_pcm_duration_and_repeated_seeks() {
    let bytes = fixture_bytes(317, true);
    let control = TempOpus::new(&bytes);
    let expected = full_reference(control.path(), 317);
    for origin in [48_000, (1 << 40) + 48_000] {
        let candidate = with_initial_clock(&bytes, origin, PRE_SKIP as u16);
        assert_normalized_pcm_and_seeks(
            &candidate,
            &expected,
            &[
                0,
                1,
                9288,
                SIGNAL_START + 37,
                RAW_FRAMES - PRE_SKIP - 318,
                0,
            ],
            &format!("initial origin {origin}"),
        );
    }

    // Retain the existing permissive header co-location path. The already
    // consumed Tags packet is not part of this page's completed audio span.
    let (head, tags) = header_packets();
    let origin = 48_000;
    let mut shared_page = page(0, 2, 0, &[&head]);
    let mut packets = vec![tags.as_slice()];
    packets.extend([SILENCE_PACKET; 10]);
    shared_page.extend(page(1, 0, origin + 10 * PACKET_FRAMES, &packets));
    let mut tail = vec![SILENCE_PACKET; 10];
    tail.extend_from_slice(SIGNAL_PACKETS);
    shared_page.extend(page(2, 4, origin + RAW_FRAMES - 317, &tail));
    let fixture = TempOpus::new(&shared_page);
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    assert_same_pcm(
        &collect(&mut opened.reader),
        &expected,
        "audio after Tags on the same page",
    );
    assert_eq!(
        opened.reader.current_frame(),
        (expected.len() / CHANNELS) as u64
    );
    assert_eq!(
        file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
        ((expected.len() / CHANNELS) as f64 / f64::from(SAMPLE_RATE)) as f32,
    );
}

#[test]
fn initial_eos_granule_uses_its_packet_span_for_origin() {
    for (trim, origin) in [(317, 0), (0, 0), (0, 48_000), (0, (1 << 40) + 48_000)] {
        let bytes = fixture_bytes(trim, false);
        let control = TempOpus::new(&bytes);
        let expected = full_reference(control.path(), trim);
        let candidate = with_initial_clock(&bytes, origin, PRE_SKIP as u16);
        // A first EOS above the whole packet span proves a positive origin,
        // not an additional independent final trim.
        assert_normalized_pcm_and_seeks(
            &candidate,
            &expected,
            &[0, 1, SIGNAL_START + 37, RAW_FRAMES - PRE_SKIP - trim - 1],
            &format!("first EOS trim={trim}, origin={origin}"),
        );
    }
}

#[test]
fn initial_origin_retains_preskip_and_decoder_history_across_pages() {
    let trim = 317;
    let pre_skip = 21 * PACKET_FRAMES + 37;
    let control = TempOpus::new(&fixture_bytes(trim, true));
    let ordinary = full_reference(control.path(), trim);
    let expected = &ordinary[(pre_skip - PRE_SKIP) as usize * CHANNELS..];
    let mut bytes = fixture_headers();
    bytes.extend(page(2, 0, 20 * PACKET_FRAMES, &[SILENCE_PACKET; 20]));
    bytes.extend(page(3, 0, 21 * PACKET_FRAMES, &SIGNAL_PACKETS[..1]));
    bytes.extend(page(4, 0, 22 * PACKET_FRAMES, &SIGNAL_PACKETS[1..2]));
    bytes.extend(page(5, 4, RAW_FRAMES - trim, &SIGNAL_PACKETS[2..]));
    for origin in [0, 48_000] {
        let candidate = with_initial_clock(&bytes, origin, pre_skip as u16);
        // Backward near-start seeks need the beginning history. Starting at
        // SIGNAL_PACKET_1 and skipping only 37 samples loses its overlap with
        // SIGNAL_PACKET_0. Assert exact PCM only where preroll reaches start;
        // finite preroll later in predictive audio has a separate contract.
        assert_normalized_pcm_and_seeks(
            &candidate,
            expected,
            &[0, 1, 37, 511, 3839, 3840, 0],
            &format!("pre-skip spans nonconstant audio, origin={origin}"),
        );
    }
}

#[test]
fn initial_origin_counts_a_continued_first_audio_packet_once() {
    let control = TempOpus::new(&fixture_bytes(317, true));
    let expected = full_reference(control.path(), 317);
    let mut padded_silence = vec![0xfb, 0x41, 0xff, 40, 0xff, 0xfe];
    padded_silence.resize(300, 0);
    for interleaved in [false, true] {
        let (head, tags) = header_packets();
        let mut bytes = page(0, 2, 0, &[&head]);
        if interleaved {
            bytes.extend(page_for_serial(FOREIGN_SERIAL, 0, 2, 0, &[b"future codec"]));
        }
        bytes.extend(page(1, 0, 0, &[&tags]));
        bytes.extend(page_with_lacing(
            2,
            0,
            u64::MAX,
            &[255],
            &padded_silence[..255],
        ));
        if interleaved {
            bytes.extend(page_for_serial(
                FOREIGN_SERIAL,
                1,
                4,
                0,
                &[b"foreign payload"],
            ));
        }
        let mut lacing = vec![45];
        lacing.extend([3; 9]);
        let mut body = padded_silence[255..].to_vec();
        body.extend(SILENCE_PACKET.repeat(9));
        bytes.extend(page_with_lacing(3, 1, 10 * PACKET_FRAMES, &lacing, &body));
        let mut tail = vec![SILENCE_PACKET; 10];
        tail.extend_from_slice(SIGNAL_PACKETS);
        bytes.extend(page(4, 4, RAW_FRAMES - 317, &tail));
        let candidate = with_initial_clock(&bytes, 48_000, PRE_SKIP as u16);
        assert_normalized_pcm_and_seeks(
            &candidate,
            &expected,
            &[0, 1, SIGNAL_START + 37],
            &format!("continued first audio, foreign interleave={interleaved}"),
        );
    }
}

#[test]
fn origin_probe_preserves_valid_prefix_before_later_toc_error() {
    for origin in [0, 48_000] {
        let mut bytes = fixture_headers();
        // Code 3 without its frame-count byte. Inspecting its TOC while
        // opening must not prevent the preceding two valid packets playing.
        bytes.extend(page(
            2,
            0,
            origin + 3 * PACKET_FRAMES,
            &[SILENCE_PACKET, SILENCE_PACKET, &[0xfb]],
        ));
        let fixture = TempOpus::new(&bytes);
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        let mut packet = Vec::new();
        for frames in [PACKET_FRAMES - PRE_SKIP, PACKET_FRAMES] {
            assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
            assert_eq!(packet.len(), frames as usize * CHANNELS);
        }
        assert_eq!(opened.reader.current_frame(), 2 * PACKET_FRAMES - PRE_SKIP);
        let error = opened.reader.read_dec_packet_into(&mut packet).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("code 3 packet has no frame count"),
            "{error}"
        );
    }
}

#[test]
fn positive_origin_preserves_missing_and_nil_eos_prefixes() {
    let control = TempOpus::new(&fixture_bytes(0, true));
    let expected = full_reference(control.path(), 0);
    for nil_eos in [false, true] {
        let mut bytes = untrimmed_without_eos();
        if nil_eos {
            bytes.extend(page(4, 4, RAW_FRAMES, &[]));
        }
        let candidate = with_initial_clock(&bytes, 48_000, PRE_SKIP as u16);
        assert_normalized_pcm_and_seeks(
            &candidate,
            &expected,
            &[0, 1, SIGNAL_START + 37, RAW_FRAMES - PRE_SKIP - 1],
            &format!("positive origin, nil EOS={nil_eos}"),
        );
    }
}
