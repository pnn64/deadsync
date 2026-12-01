use deadlib_audio_decode::{
    DecodeOptions, Reader, file_length_seconds, open_file, snap_start_forward_to_packet,
};
use deadlib_audio_decode_flac::{EncodeOptions, OggEncoder};
use deadlib_audio_decode_ogg::{PacketWriter, Page};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FRAMES: usize = 8_123;
const RATE: u32 = 48_000;

struct Fixture(PathBuf);

impl Fixture {
    fn write(bytes: &[u8], extension: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "deadlib-ogg-dispatch-{}-{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            extension
        ));
        let fixture = Self(path);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&fixture.0)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        fixture
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn flac_fixture() -> (Vec<u8>, Vec<i16>) {
    let source: Vec<i32> = (0..FRAMES * 2)
        .map(|index| (index as u32).wrapping_mul(2_654_435_761) as i32 >> 8)
        .collect();
    let format = EncodeOptions {
        sample_rate: RATE,
        bits_per_sample: 24,
        compression_level: 0,
        block_size: 512,
        ..Default::default()
    };
    let mut encoder = OggEncoder::new(Vec::new(), format, Default::default()).unwrap();
    encoder.write_interleaved(&source).unwrap();
    (
        encoder.finish().unwrap().output,
        source.iter().map(|&sample| (sample >> 8) as i16).collect(),
    )
}

fn with_ignored_prefix(bytes: &[u8], header: &[u8]) -> Vec<u8> {
    let mut writer = PacketWriter::new(Vec::new(), 0x4453_5052);
    writer.write_packet(header, 0, true).unwrap();
    let mut prefixed = writer.into_inner();
    prefixed.extend_from_slice(bytes);
    prefixed
}

fn read_all(reader: &mut Reader) -> Vec<i16> {
    let mut output = Vec::new();
    let mut packet = vec![123];
    while reader.read_dec_packet_into(&mut packet).unwrap() {
        assert!(!packet.is_empty());
        output.extend_from_slice(&packet);
    }
    assert!(packet.is_empty());
    output
}

fn opus_head() -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.extend([1, 2]);
    head.extend(312u16.to_le_bytes());
    head.extend(RATE.to_le_bytes());
    head.extend([0, 0, 0]);
    head
}

fn opus_fixture() -> Vec<u8> {
    let mut writer = PacketWriter::new(Vec::new(), 0x4453_4f50);
    writer.write_packet(&opus_head(), 0, false).unwrap();
    let mut tags = b"OpusTags".to_vec();
    tags.extend([0; 8]);
    writer.write_packet(&tags, 0, false).unwrap();
    writer.flush_page().unwrap();
    for packet in 1..=12 {
        writer
            .write_packet(&[0xf8, 0xff, 0xfe], packet * 960, packet == 12)
            .unwrap();
    }
    writer.into_inner()
}

#[test]
fn ogg_flac_open_preserves_pcm_and_seeks_for_container_extensions() {
    let (bytes, expected) = flac_fixture();
    for extension in ["flac", "ogg", "oga", "OGG", "OGA"] {
        let fixture = Fixture::write(&bytes, extension);
        let mut opened = open_file(fixture.path(), DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{extension} open failed: {error}"));
        assert!(matches!(opened.reader, Reader::Flac(_)));
        assert_eq!(opened.channels, 2);
        assert_eq!(opened.sample_rate_hz, RATE);
        assert_eq!(opened.frames_total_hint, Some(FRAMES as u64));
        let mut packet = vec![123];
        for target in [0, 257, 8_000, FRAMES - 1, FRAMES, FRAMES + 1, 0] {
            opened.reader.seek_frame(target as u64).unwrap();
            assert_eq!(opened.reader.current_frame(), target as u64);
            let mut cursor = target.min(FRAMES) * 2;
            while opened.reader.read_dec_packet_into(&mut packet).unwrap() {
                assert!(!packet.is_empty());
                let end = cursor + packet.len();
                assert_eq!(
                    packet,
                    expected[cursor..end],
                    "{extension}, target {target}"
                );
                cursor = end;
            }
            assert_eq!(cursor, expected.len());
            assert!(packet.is_empty());
        }
    }
}

#[test]
fn ogg_flac_duration_uses_container_codec() {
    let (bytes, _) = flac_fixture();
    for extension in ["flac", "ogg", "oga", "OGG", "OGA"] {
        let fixture = Fixture::write(&bytes, extension);
        let seconds = file_length_seconds(fixture.path(), DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{extension} duration failed: {error}"));
        assert_eq!(
            seconds.to_bits(),
            ((FRAMES as f64 / f64::from(RATE)) as f32).to_bits()
        );
        assert_eq!(
            snap_start_forward_to_packet(fixture.path(), 0.05).unwrap(),
            None
        );
    }
}

#[test]
fn ogg_flac_ignores_an_unknown_opening_stream() {
    let (bytes, expected) = flac_fixture();
    let bytes = with_ignored_prefix(&bytes, b"future codec");
    for extension in ["ogg", "oga"] {
        let fixture = Fixture::write(&bytes, extension);
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        assert!(matches!(opened.reader, Reader::Flac(_)));
        assert_eq!(opened.channels, 2);
        assert_eq!(opened.sample_rate_hz, RATE);
        assert_eq!(read_all(&mut opened.reader), expected);
        assert_eq!(opened.reader.current_frame(), FRAMES as u64);
        assert_eq!(
            file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
            (FRAMES as f64 / f64::from(RATE)) as f32
        );
    }
}

#[test]
fn opus_container_extensions_preserve_duration_pcm_and_seeks() {
    let original = opus_fixture();
    let frames = 12 * 960 - 312;
    for bytes in [
        original.clone(),
        with_ignored_prefix(&original, b"future codec"),
    ] {
        for extension in ["opus", "ogg", "oga", "OGG"] {
            let fixture = Fixture::write(&bytes, extension);
            let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
            assert!(matches!(opened.reader, Reader::Opus(_)));
            assert_eq!(opened.channels, 2);
            assert_eq!(opened.sample_rate_hz, RATE);
            assert_eq!(
                file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
                (frames as f64 / f64::from(RATE)) as f32
            );
            assert_eq!(
                snap_start_forward_to_packet(fixture.path(), 0.05).unwrap(),
                None
            );
            for target in [0, 777, frames - 1, frames + 1, 0] {
                opened.reader.seek_frame(target).unwrap();
                assert_eq!(opened.reader.current_frame(), target.min(frames));
                let pcm = read_all(&mut opened.reader);
                assert_eq!(pcm.len(), (frames.saturating_sub(target) * 2) as usize);
                assert!(pcm.iter().all(|&sample| sample == 0));
                assert_eq!(opened.reader.current_frame(), frames);
            }
        }
    }
}

#[test]
fn vorbis_keeps_duration_pcm_and_preview_after_unusable_foreign_headers() {
    let original =
        fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds/boom.ogg"))
            .unwrap();
    let control = Fixture::write(&original, "ogg");
    let options = DecodeOptions::default();
    let mut opened = open_file(control.path(), options).unwrap();
    let channels = opened.channels;
    let rate = opened.sample_rate_hz;
    let total = opened.frames_total_hint;
    let expected = read_all(&mut opened.reader);
    assert!(expected.iter().any(|&sample| sample != 0));
    let duration = file_length_seconds(control.path(), options).unwrap();
    let preview = f64::from(duration) / 4.0;
    let snapped = snap_start_forward_to_packet(control.path(), preview).unwrap();
    assert!(snapped.is_some());
    let mut invalid_version = opus_head();
    invalid_version[8] = 16;
    let (flac, _) = flac_fixture();
    let mut flac_head = Page::parse(&flac).unwrap().0.body().to_vec();
    assert_eq!(flac_head.len(), 51);
    // A plausible nonzero STREAMINFO total does not establish that this
    // foreign logical stream contains any playable FLAC audio.
    flac_head[30] &= 0xf0;
    flac_head[31..35].copy_from_slice(&(FRAMES as u32).to_be_bytes());
    for prefix in [
        b"future codec".to_vec(),
        b"OpusHead".to_vec(),
        invalid_version,
        opus_head(), // The selected foreign stream ends without an OpusTags packet.
        b"\x7fFLAC".to_vec(),
        flac_head,
    ] {
        let bytes = with_ignored_prefix(&original, &prefix);
        for extension in ["ogg", "oga"] {
            let fixture = Fixture::write(&bytes, extension);
            let mut opened = open_file(fixture.path(), options).unwrap();
            assert!(matches!(opened.reader, Reader::Ogg(_)));
            assert_eq!(opened.channels, channels);
            assert_eq!(opened.sample_rate_hz, rate);
            assert_eq!(opened.frames_total_hint, total);
            assert_eq!(read_all(&mut opened.reader), expected);
            assert_eq!(
                opened.reader.current_frame(),
                (expected.len() / channels) as u64
            );
            assert_eq!(
                file_length_seconds(fixture.path(), options).unwrap(),
                duration
            );
            assert_eq!(
                snap_start_forward_to_packet(fixture.path(), preview).unwrap(),
                snapped
            );
        }
    }
}

#[test]
fn preview_does_not_snap_selected_flac_or_opus_to_a_later_vorbis_stream() {
    let vorbis =
        fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds/boom.ogg"))
            .unwrap();
    let (flac, flac_pcm) = flac_fixture();
    let opus = opus_fixture();
    for (selected, expected, is_flac) in [
        (flac, flac_pcm, true),
        (opus, vec![0; (12 * 960 - 312) * 2], false),
    ] {
        let mut bytes = selected;
        bytes.extend_from_slice(&vorbis);
        let fixture = Fixture::write(&bytes, "oga");
        let mut opened = open_file(fixture.path(), DecodeOptions::default()).unwrap();
        assert_eq!(matches!(opened.reader, Reader::Flac(_)), is_flac);
        assert_eq!(matches!(opened.reader, Reader::Opus(_)), !is_flac);
        assert_eq!(read_all(&mut opened.reader), expected);
        assert_eq!(
            file_length_seconds(fixture.path(), DecodeOptions::default()).unwrap(),
            (expected.len() as f64 / (2.0 * f64::from(RATE))) as f32
        );
        assert_eq!(
            snap_start_forward_to_packet(fixture.path(), 0.05).unwrap(),
            None
        );
    }
}
