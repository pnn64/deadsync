use deadlib_audio_decode::{DecodeOptions, Reader, file_length_seconds, open_file};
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
    let mut lacing = Vec::new();
    let mut body = Vec::new();
    for packet in packets {
        lacing.extend(std::iter::repeat_n(255, packet.len() / 255));
        lacing.push((packet.len() % 255) as u8);
        body.extend_from_slice(packet);
    }
    page_with_lacing(sequence, flags, granule, &lacing, &body)
}

fn page_with_lacing(sequence: u32, flags: u8, granule: u64, lacing: &[u8], body: &[u8]) -> Vec<u8> {
    assert!(lacing.len() <= 255);
    assert_eq!(
        lacing.iter().map(|&size| usize::from(size)).sum::<usize>(),
        body.len()
    );
    let mut bytes = b"OggS".to_vec();
    bytes.extend([0, flags]);
    bytes.extend(granule.to_le_bytes());
    bytes.extend(0x5345_454bu32.to_le_bytes());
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

fn fixture_headers() -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.extend([1, CHANNELS as u8]);
    head.extend((PRE_SKIP as u16).to_le_bytes());
    head.extend(SAMPLE_RATE.to_le_bytes());
    head.extend([0, 0, 0]); // No gain; mapping family zero.
    let mut tags = b"OpusTags".to_vec();
    tags.extend([0; 8]); // Empty vendor and comment list.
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

fn collect(reader: &mut Reader) -> Vec<i16> {
    let mut result = Vec::new();
    let mut packet = vec![12_345, -12_345];
    let mut cursor = reader.current_frame();
    for _ in 0..64 {
        if !reader.read_dec_packet_into(&mut packet).unwrap() {
            assert!(packet.is_empty(), "EOF clears the caller's packet");
            return result;
        }
        assert!(!packet.is_empty());
        assert_eq!(packet.len() % CHANNELS, 0);
        cursor += (packet.len() / CHANNELS) as u64;
        assert_eq!(reader.current_frame(), cursor);
        result.extend_from_slice(&packet);
    }
    panic!("the bounded fixture must reach EOF");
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
