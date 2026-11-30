use deadlib_audio_decode::{DecodeOptions, Reader, file_length_seconds, open_file, wav};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SAMPLE_RATE: u32 = 8_000;

struct TempWav(PathBuf);

impl TempWav {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "deadsync-native-wav-{}-{stamp}-{}.wav",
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

impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn word(value: u16, big: bool) -> [u8; 2] {
    if big {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    }
}

fn dword(value: u32, big: bool) -> [u8; 4] {
    if big {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    }
}

fn chunk(id: &[u8; 4], bytes: &[u8], big: bool) -> Vec<u8> {
    let mut result = id.to_vec();
    result.extend(dword(bytes.len() as u32, big));
    result.extend(bytes);
    if bytes.len() & 1 != 0 {
        result.push(0);
    }
    result
}

fn riff(chunks: &[([u8; 4], Vec<u8>)], big: bool) -> Vec<u8> {
    let mut result = if big {
        b"RIFX".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    result.extend([0; 4]);
    result.extend(b"WAVE");
    for (id, payload) in chunks {
        result.extend(chunk(id, payload, big));
    }
    let length = (result.len() - 8) as u32;
    result[4..8].copy_from_slice(&dword(length, big));
    result
}

fn pcm_format(tag: u16, channels: u16, bits: u16, big: bool) -> Vec<u8> {
    let align = channels * (bits / 8);
    let mut result = Vec::new();
    result.extend(word(tag, big));
    result.extend(word(channels, big));
    result.extend(dword(SAMPLE_RATE, big));
    result.extend(dword(SAMPLE_RATE * u32::from(align), big));
    result.extend(word(align, big));
    result.extend(word(bits, big));
    result
}

fn flat_wave(format: Vec<u8>, data: Vec<u8>, big: bool) -> Vec<u8> {
    riff(&[(*b"fmt ", format), (*b"data", data)], big)
}

fn collect(reader: &mut Reader) -> Vec<i16> {
    let mut result = Vec::new();
    let mut packet = vec![12_345, -12_345];
    while reader.read_dec_packet_into(&mut packet).unwrap() {
        assert!(!packet.is_empty(), "successful packet must make progress");
        result.extend_from_slice(&packet);
    }
    assert!(packet.is_empty(), "EOF clears the caller's packet");
    result
}

fn assert_fixture(bytes: &[u8], channels: usize, expected: &[i16]) {
    assert_eq!(expected.len() % channels, 0);
    let frames = (expected.len() / channels) as u64;
    let fixture = TempWav::new(bytes);
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    assert!(matches!(&opened.reader, Reader::Wav(_)));
    assert_eq!(opened.channels, channels);
    assert_eq!(opened.sample_rate_hz, SAMPLE_RATE);
    assert_eq!(opened.frames_total_hint, Some(frames));
    assert_eq!(
        opened.reader.current_frame(),
        0,
        "opening must not consume the cached packet"
    );
    assert_eq!(collect(&mut opened.reader), expected);
    assert_eq!(opened.reader.current_frame(), frames);
    assert_eq!(
        file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
        (frames as f64 / f64::from(SAMPLE_RATE)) as f32
    );

    for target in [0, 1, frames / 2, frames.saturating_sub(1), frames, u64::MAX] {
        let clamped = target.min(frames);
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(opened.reader.current_frame(), clamped);
        assert_eq!(
            collect(&mut opened.reader),
            expected[clamped as usize * channels..],
            "seek to frame {target}"
        );
        assert_eq!(opened.reader.current_frame(), frames);
    }

    let mut embedded = wav::open_bytes(bytes).unwrap();
    assert_eq!(embedded.channels(), channels);
    assert_eq!(embedded.sample_rate_hz(), SAMPLE_RATE);
    assert_eq!(embedded.frames_total(), frames);
    let mut packet = vec![777];
    let mut actual = Vec::new();
    while embedded.read_dec_packet_into(&mut packet).unwrap() {
        assert!(!packet.is_empty());
        actual.extend_from_slice(&packet);
    }
    assert!(packet.is_empty());
    assert_eq!(actual, expected, "embedded and file-backed WAVE must agree");
}

#[test]
fn native_integer_widths_preserve_application_pcm16_conversion() {
    let cases: Vec<(u16, Vec<u8>, Vec<i16>)> = vec![
        (8, vec![0, 127, 128, 255], vec![-32_768, -256, 0, 32_512]),
        (
            16,
            [i16::MIN, -1, 0, 1, i16::MAX]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect(),
            vec![i16::MIN, -1, 0, 1, i16::MAX],
        ),
        (
            24,
            vec![
                0, 0, 0x80, 0xff, 0xff, 0xff, 0, 0, 0, 0x56, 0x34, 0x12, 0xff, 0xff, 0x7f,
            ],
            vec![i16::MIN, -1, 0, 0x1234, i16::MAX],
        ),
        (
            32,
            [i32::MIN, -65_536, -1, 0, 0x1234_5678, i32::MAX]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect(),
            vec![i16::MIN, -1, -1, 0, 0x1234, i16::MAX],
        ),
    ];
    for (bits, data, expected) in cases {
        for big in [false, true] {
            let mut encoded = data.clone();
            if big {
                for sample in encoded.chunks_exact_mut(usize::from(bits / 8)) {
                    sample.reverse();
                }
            }
            assert_fixture(
                &flat_wave(pcm_format(1, 1, bits, big), encoded, big),
                1,
                &expected,
            );
        }
    }
}

#[test]
fn native_float_widths_preserve_rounding_clipping_and_nonfinite_silence() {
    let values = [
        f64::NEG_INFINITY,
        -2.0,
        -1.0,
        -0.5,
        -0.0,
        0.0,
        0.5,
        1.0,
        2.0,
        f64::INFINITY,
        f64::NAN,
    ];
    let expected = [
        0, -32_768, -32_767, -16_384, 0, 0, 16_384, 32_767, 32_767, 0, 0,
    ];
    for big in [false, true] {
        let f32_data = values
            .iter()
            .flat_map(|&value| {
                if big {
                    (value as f32).to_be_bytes()
                } else {
                    (value as f32).to_le_bytes()
                }
            })
            .collect();
        let f64_data = values
            .into_iter()
            .flat_map(|value| {
                if big {
                    value.to_be_bytes()
                } else {
                    value.to_le_bytes()
                }
            })
            .collect();
        for (bits, data) in [(32, f32_data), (64, f64_data)] {
            assert_fixture(
                &flat_wave(pcm_format(3, 1, bits, big), data, big),
                1,
                &expected,
            );
        }
    }
}

#[test]
fn rifx_stereo_seeks_count_frames_and_decode_big_endian_samples() {
    let expected = [100_i16, -200, 300, -400, i16::MIN, i16::MAX];
    let data = expected.into_iter().flat_map(i16::to_be_bytes).collect();
    assert_fixture(
        &flat_wave(pcm_format(1, 2, 16, true), data, true),
        2,
        &expected,
    );
}

#[test]
fn extensible_pcm_retains_left_justified_valid_bits_and_channels() {
    let mut format = pcm_format(0xfffe, 2, 24, false);
    format.extend(22u16.to_le_bytes());
    format.extend(20u16.to_le_bytes());
    format.extend(3u32.to_le_bytes());
    format.extend(1u32.to_le_bytes());
    format.extend(0u16.to_le_bytes());
    format.extend(0x10u16.to_le_bytes());
    format.extend([0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    let data = vec![
        0, 0, 0x80, 0xf0, 0xff, 0x7f, 0x50, 0x34, 0x12, 0xf0, 0xff, 0xff,
    ];
    assert_fixture(
        &flat_wave(format, data, false),
        2,
        &[i16::MIN, i16::MAX, 0x1234, -1],
    );
}

#[test]
fn rf64_and_bw64_use_ds64_data_lengths_through_public_adapter() {
    let expected = [1_i16, -2, 300, -400];
    let data: Vec<u8> = expected.into_iter().flat_map(i16::to_le_bytes).collect();
    for id in [b"RF64", b"BW64"] {
        let mut body = chunk(b"fmt ", &pcm_format(1, 2, 16, false), false);
        body.extend(b"data");
        body.extend(u32::MAX.to_le_bytes());
        body.extend(&data);
        let mut ds64 = Vec::new();
        ds64.extend((4 + 36 + body.len() as u64).to_le_bytes());
        ds64.extend((data.len() as u64).to_le_bytes());
        // BW64's sample-count word is deliberately a zero dummy value.
        ds64.extend(if id == b"RF64" { 2u64 } else { 0 }.to_le_bytes());
        ds64.extend(0u32.to_le_bytes());
        let bytes = [
            id.as_slice(),
            &[0xff; 4],
            b"WAVE",
            &chunk(b"ds64", &ds64, false),
            &body,
        ]
        .concat();
        assert_fixture(&bytes, 2, &expected);
    }
}

fn adpcm_format(ima: bool, block: u16, frames: u16, bits: u16) -> Vec<u8> {
    let mut format = Vec::new();
    format.extend(if ima { 0x11u16 } else { 2 }.to_le_bytes());
    format.extend(1u16.to_le_bytes());
    format.extend(SAMPLE_RATE.to_le_bytes());
    format.extend((SAMPLE_RATE * u32::from(block) / u32::from(frames)).to_le_bytes());
    format.extend(block.to_le_bytes());
    format.extend(bits.to_le_bytes());
    format.extend(if ima { 2u16 } else { 32 }.to_le_bytes());
    format.extend(frames.to_le_bytes());
    if !ima {
        format.extend(7u16.to_le_bytes());
        for (one, two) in [
            (256i16, 0i16),
            (512, -256),
            (0, 0),
            (192, 64),
            (240, 0),
            (460, -208),
            (392, -232),
        ] {
            format.extend(one.to_le_bytes());
            format.extend(two.to_le_bytes());
        }
    }
    format
}

#[test]
fn ima_and_microsoft_adpcm_seek_exactly_and_honor_fact_end_trim() {
    // Independent block vectors also used by the native codec's conformance tests.
    let ima = vec![
        0, 0, 0, 0, 0x10, 0x32, 0x54, 0x76, 100, 0, 0, 0, 0x10, 0x32, 0x54, 0x76,
    ];
    let ms = vec![
        0, 16, 0, 100, 0, 90, 0, 0x12, 0x34, 0, 16, 0, 0x2c, 1, 0x22, 1, 0x12, 0x34,
    ];
    for (format, data, expected) in [
        (
            adpcm_format(true, 8, 9, 4),
            ima,
            vec![
                0, 0, 1, 4, 8, 15, 27, 47, 88, 100, 100, 101, 104, 108, 115, 127,
            ],
        ),
        (
            adpcm_format(false, 9, 6, 4),
            ms,
            vec![90, 100, 116, 148, 196, 260, 290, 300, 316, 348],
        ),
    ] {
        let bytes = riff(
            &[
                (*b"fmt ", format),
                (*b"fact", (expected.len() as u32).to_le_bytes().to_vec()),
                (*b"data", data),
            ],
            false,
        );
        assert_fixture(&bytes, 1, &expected);
    }
}

#[test]
fn three_bit_ima_uses_native_block_decoder() {
    let data = vec![
        0, 0, 0, 0, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa,
    ];
    let expected = [
        0, 1, 5, 13, 27, 25, 19, 9, -6, -4, 3, 14, 31, 28, 21, 9, -9, -6, 3, 16, 37, 34, 25, 10,
        -12, -8, 2, 18, 42, 38, 26, 9, -19,
    ];
    let bytes = riff(
        &[
            (*b"fmt ", adpcm_format(true, 16, 33, 3)),
            (*b"fact", 33u32.to_le_bytes().to_vec()),
            (*b"data", data),
        ],
        false,
    );
    assert_fixture(&bytes, 1, &expected);
}

#[test]
fn segmented_pcm_seeks_restore_initial_silence_and_last_stereo_frame() {
    let mut timeline = b"wavl".to_vec();
    timeline.extend(chunk(b"slnt", &2u32.to_le_bytes(), false));
    timeline.extend(chunk(
        b"data",
        &[100_i16, -200, 300, -400]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>(),
        false,
    ));
    timeline.extend(chunk(b"slnt", &3u32.to_le_bytes(), false));
    timeline.extend(chunk(
        b"data",
        &[7_i16, 9]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>(),
        false,
    ));
    let bytes = riff(
        &[
            (*b"fmt ", pcm_format(1, 2, 16, false)),
            (*b"fact", 8u32.to_le_bytes().to_vec()),
            (*b"LIST", timeline),
        ],
        false,
    );
    let expected = [
        0, 0, 0, 0, 100, -200, 300, -400, 300, -400, 300, -400, 300, -400, 7, 9,
    ];
    assert_fixture(&bytes, 2, &expected);
}

#[test]
fn segmented_adpcm_seeks_hold_last_decoded_sample_across_silence() {
    let mut timeline = b"wavl".to_vec();
    timeline.extend(chunk(b"data", &[0, 0, 0, 0, 0x10, 0x32, 0x54, 0x76], false));
    timeline.extend(chunk(b"slnt", &3u32.to_le_bytes(), false));
    timeline.extend(chunk(
        b"data",
        &[100, 0, 0, 0, 0x10, 0x32, 0x54, 0x76],
        false,
    ));
    let bytes = riff(
        &[
            (*b"fmt ", adpcm_format(true, 8, 9, 4)),
            (*b"fact", 20u32.to_le_bytes().to_vec()),
            (*b"LIST", timeline),
        ],
        false,
    );
    let expected = [
        0, 0, 1, 4, 8, 15, 27, 47, 88, 88, 88, 88, 100, 100, 101, 104, 108, 115, 127, 147,
    ];
    assert_fixture(&bytes, 1, &expected);
}

#[test]
fn truncated_final_packet_preserves_output_and_cursor_and_allows_seek_recovery() {
    const ADVERTISED: usize = 8_192;
    const PRESENT: usize = 4_113;
    let samples: Vec<i16> = (0..ADVERTISED)
        .map(|frame| ((frame % 257) as i16 - 128) * 100)
        .collect();
    let data = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let mut bytes = flat_wave(pcm_format(1, 1, 16, false), data, false);
    bytes.truncate(44 + PRESENT * 2);
    let fixture = TempWav::new(&bytes);
    let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
    assert_eq!(opened.frames_total_hint, Some(ADVERTISED as u64));
    assert_eq!(opened.reader.current_frame(), 0);
    assert_eq!(
        file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
        1.024
    );

    let mut packet = Vec::new();
    assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
    assert_eq!(packet, samples[..4_096]);
    assert_eq!(opened.reader.current_frame(), 4_096);
    packet.clear();
    packet.extend([1234, -2345]);
    let error = opened.reader.read_dec_packet_into(&mut packet).unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert_eq!(
        packet,
        [1234, -2345],
        "failed packet must not replace the caller's previous output"
    );
    assert_eq!(opened.reader.current_frame(), 4_096);

    opened.reader.seek_frame(0).unwrap();
    assert_eq!(opened.reader.current_frame(), 0);
    assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
    assert_eq!(packet, samples[..4_096]);
    assert_eq!(opened.reader.current_frame(), 4_096);
    opened.reader.seek_frame(u64::MAX).unwrap();
    assert_eq!(opened.reader.current_frame(), ADVERTISED as u64);
    assert!(!opened.reader.read_dec_packet_into(&mut packet).unwrap());
    assert!(packet.is_empty());
}
