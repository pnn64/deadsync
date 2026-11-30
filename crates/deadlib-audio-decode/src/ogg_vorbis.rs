use std::io::Read;
use std::path::Path;

mod native;

pub use native::Reader;
pub(crate) use native::{file_length_seconds, open_file, snap_start_forward_to_packet};

const OGG_PAGE_HEADER_LEN: usize = 27;
const OGG_CAPTURE_PATTERN: &[u8; 4] = b"OggS";

// The legacy encoder leaves completed audio pages unmarked in the opening
// region. Keep the original bounded probe and its preview policy.
const LEGACY_GRANULE_PROBE_LEN: usize = 64 * 1024;

#[inline(always)]
pub(crate) fn path_is_ogg_vorbis(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ogg") || ext.eq_ignore_ascii_case("oga"))
}

fn has_legacy_missing_granules(input: impl Read) -> std::io::Result<bool> {
    let mut prefix = Vec::with_capacity(LEGACY_GRANULE_PROBE_LEN);
    input
        .take(LEGACY_GRANULE_PROBE_LEN as u64)
        .read_to_end(&mut prefix)?;

    let mut page_start = 0_usize;
    loop {
        let Some(header_end) = page_start.checked_add(OGG_PAGE_HEADER_LEN) else {
            return Ok(false);
        };
        let Some(header) = prefix.get(page_start..header_end) else {
            return Ok(false);
        };
        if &header[..4] != OGG_CAPTURE_PATTERN || header[4] != 0 {
            return Ok(false);
        }

        let segment_count = usize::from(header[26]);
        let Some(segment_end) = header_end.checked_add(segment_count) else {
            return Ok(false);
        };
        let Some(segments) = prefix.get(header_end..segment_end) else {
            return Ok(false);
        };
        let missing_granule = header[6..14].iter().all(|&byte| byte == u8::MAX);
        if missing_granule && segments.iter().any(|&length| length < u8::MAX) {
            return Ok(true);
        }

        let body_len = segments.iter().map(|&length| usize::from(length)).sum();
        let Some(next_page) = segment_end.checked_add(body_len) else {
            return Ok(false);
        };
        if next_page > prefix.len() {
            return Ok(false);
        }
        page_start = next_page;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OGG_CAPTURE_PATTERN, OGG_PAGE_HEADER_LEN, Reader, has_legacy_missing_granules, open_file,
        snap_start_forward_to_packet,
    };
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use symphonia::core::checksum::Crc32;
    use symphonia::core::io::Monitor;

    const SEEK_COMPARE_FRAMES: usize = 4096;
    static TEMP_FILE_ID: AtomicU64 = AtomicU64::new(0);

    struct TempFixture(PathBuf);

    impl TempFixture {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempFixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn fixture_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/music/credits.ogg")
    }

    fn file_length_seconds(path: &Path) -> Result<f32, String> {
        crate::file_length_seconds(path, crate::DecodeOptions::default())
    }

    fn read_frames(reader: &mut Reader, frames: usize) -> Vec<i16> {
        let mut packet = Vec::new();
        let channels = reader.channels;
        let mut out = Vec::with_capacity(frames * channels);
        while out.len() < frames * channels {
            let more = reader
                .read_dec_packet_into(&mut packet)
                .expect("decode packet");
            if !more {
                break;
            }
            out.extend_from_slice(&packet);
        }
        out.truncate(frames * channels);
        out
    }

    fn read_all_samples(reader: &mut Reader) -> Vec<i16> {
        let mut packet = Vec::new();
        let mut out = Vec::new();
        while reader
            .read_dec_packet_into(&mut packet)
            .expect("decode packet")
        {
            out.extend_from_slice(&packet);
        }
        out
    }

    fn missing_granule_fixture() -> TempFixture {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds/boom.ogg");
        let mut bytes = fs::read(&source).expect("read OGG fixture");
        let mut offset = 0_usize;
        let mut modified = false;

        while offset + OGG_PAGE_HEADER_LEN <= bytes.len() {
            assert_eq!(&bytes[offset..offset + 4], OGG_CAPTURE_PATTERN);
            let segment_count = usize::from(bytes[offset + 26]);
            let segment_start = offset + OGG_PAGE_HEADER_LEN;
            let segment_end = segment_start + segment_count;
            let body_len = bytes[segment_start..segment_end]
                .iter()
                .map(|&length| usize::from(length))
                .sum::<usize>();
            let page_end = segment_end + body_len;
            assert!(page_end <= bytes.len());

            let sequence = u32::from_le_bytes(
                bytes[offset + 18..offset + 22]
                    .try_into()
                    .expect("page sequence"),
            );
            if sequence == 2 {
                bytes[offset + 6..offset + 14].fill(u8::MAX);
                bytes[offset + 22..offset + 26].fill(0);
                let mut crc = Crc32::new(0);
                crc.process_buf_bytes(&bytes[offset..page_end]);
                bytes[offset + 22..offset + 26].copy_from_slice(&crc.crc().to_le_bytes());
                modified = true;
            }
            offset = page_end;
        }

        assert!(modified, "fixture has no target audio page");
        let id = TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "deadlib-missing-ogg-granule-{}-{id}.ogg",
            std::process::id()
        ));
        fs::write(&path, bytes).expect("write malformed OGG fixture");
        TempFixture(path)
    }

    #[test]
    fn seek_matches_linear_decode_after_warmup() {
        let path = fixture_path();
        assert!(
            path.is_file(),
            "missing bundled fixture: {}",
            path.display()
        );
        let opened = open_file(&path).expect("open fixture");
        let channels = opened.channels;
        let sample_rate = opened.sample_rate_hz as usize;
        let targets = [
            sample_rate * 2 + sample_rate / 17,
            sample_rate * 3 + sample_rate / 7,
            sample_rate * 5 + sample_rate / 3,
        ];

        for target in targets {
            let mut full = open_file(&path).expect("open full fixture").reader;
            let expected = read_frames(&mut full, target + SEEK_COMPARE_FRAMES);
            if expected.len() < (target + SEEK_COMPARE_FRAMES) * channels {
                continue;
            }
            let expected =
                expected[target * channels..(target + SEEK_COMPARE_FRAMES) * channels].to_vec();

            let mut seeked = open_file(&path).expect("open seek fixture").reader;
            seeked.seek_frame(target as u64).expect("seek fixture");
            assert_eq!(seeked.current_frame(), target as u64);
            let actual = read_frames(&mut seeked, SEEK_COMPARE_FRAMES);

            assert_eq!(actual, expected, "seek target frame {target}");
        }
    }

    #[test]
    fn bounded_seek_keeps_the_already_open_input() {
        let source = fixture_path();
        let id = TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("deadlib-vorbis-seek-{}-{id}", std::process::id());
        let temporary = std::env::temp_dir();
        let file = TempFixture(temporary.join(format!("{name}.ogg")));
        let moved = TempFixture(temporary.join(format!("{name}-moved.ogg")));
        fs::copy(&source, file.path()).expect("copy bundled track");
        let mut active = open_file(file.path()).expect("open copied track").reader;
        fs::rename(file.path(), moved.path()).expect("move the already-open copy");
        fs::write(file.path(), b"replacement after open").expect("replace temporary path");

        let target = 140_537;
        let mut linear = open_file(&source).expect("open bundled track").reader;
        let expected = read_frames(&mut linear, target + SEEK_COMPARE_FRAMES);
        let expected = &expected[target * active.channels..];
        active
            .seek_frame(target as u64)
            .expect("seek the already-open file");
        assert_eq!(active.current_frame(), target as u64);
        assert_eq!(read_frames(&mut active, SEEK_COMPARE_FRAMES), expected);
    }

    #[test]
    fn packet_snap_never_moves_start_earlier() {
        let path = fixture_path();
        assert!(
            path.is_file(),
            "missing bundled fixture: {}",
            path.display()
        );

        for target in [0.25, 1.0, 2.125, 3.5] {
            let snapped = snap_start_forward_to_packet(&path, target)
                .expect("snap packet start")
                .expect("packet boundary");

            assert!(snapped >= target, "target={target} snapped={snapped}");
            assert!(
                snapped - target <= 0.25,
                "target={target} snapped={snapped}"
            );
        }
    }

    fn previous_demuxer(path: &Path) -> Box<dyn symphonia::core::formats::FormatReader> {
        use symphonia::core::formats::{FormatOptions, probe::Hint};
        use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
        use symphonia::core::meta::MetadataOptions;

        let file = fs::File::open(path).unwrap();
        let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        hint.with_extension("ogg");
        symphonia::default::get_probe()
            .probe(
                &hint,
                source,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .unwrap()
    }

    fn previous_preview_start(path: &Path, seconds: f64, rate: f64) -> Option<f64> {
        use symphonia::core::formats::{SeekMode, SeekTo};
        use symphonia::core::units::Duration;

        let mut format = previous_demuxer(path);
        let track_id = format.tracks()[0].id;
        let base = format.next_packet().unwrap()?.pts;
        let target = (seconds * rate).ceil() as u64;
        let ts = base.saturating_add(Duration::new(target));
        if format
            .seek(SeekMode::Accurate, SeekTo::Timestamp { ts, track_id })
            .is_err()
        {
            format = previous_demuxer(path);
            format.next_packet().unwrap()?;
        }
        while let Some(packet) = format.next_packet().unwrap() {
            if let Some(offset) = packet.pts.duration_from(base)
                && offset.get() >= target
            {
                return Some(offset.get() as f64 / rate);
            }
        }
        None
    }

    #[test]
    fn preview_starts_and_duration_match_the_previous_demuxer() {
        let assets = fixture_path()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        for path in [fixture_path(), assets.join("sounds/start.ogg")] {
            let mut reference = previous_demuxer(&path);
            let track = &reference.tracks()[0];
            let track_id = track.id;
            let rate = f64::from(
                track
                    .codec_params
                    .as_ref()
                    .unwrap()
                    .audio()
                    .unwrap()
                    .sample_rate
                    .unwrap(),
            );
            let frames = track.num_frames.unwrap();
            let mut base = None;
            let mut starts = Vec::new();
            while let Some(packet) = reference.next_packet().unwrap() {
                assert_eq!(packet.track_id, track_id);
                if let Some(offset) = packet.pts.duration_from(*base.get_or_insert(packet.pts)) {
                    starts.push(offset.get());
                }
            }
            assert_eq!(
                file_length_seconds(&path).unwrap().to_bits(),
                ((frames as f64 / rate) as f32).to_bits()
            );
            for &frame in starts.iter().step_by((starts.len() / 12).max(1)) {
                for target in [frame as f64 - 0.75, frame as f64 + 0.25] {
                    if target <= 0.0 {
                        continue;
                    }
                    let seconds = target / rate;
                    let expected = previous_preview_start(&path, seconds, rate);
                    assert_eq!(
                        snap_start_forward_to_packet(&path, seconds).unwrap(),
                        expected,
                        "{} at {seconds}",
                        path.display()
                    );
                }
            }
        }
    }

    #[test]
    fn completed_packets_with_missing_granules_keep_audio_and_seek_exactly() {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds/boom.ogg");
        let source_file = fs::File::open(&source).expect("open source fixture");
        assert!(!has_legacy_missing_granules(source_file).expect("inspect source fixture"));

        let mut opened = open_file(&source).expect("open source fixture");
        let channels = opened.channels;
        let expected = read_all_samples(&mut opened.reader);
        assert_eq!(expected.len() / channels, 17_152);

        let malformed = missing_granule_fixture();
        let malformed_file = fs::File::open(malformed.path()).expect("open legacy fixture");
        assert!(has_legacy_missing_granules(malformed_file).expect("inspect malformed fixture"));
        assert_eq!(
            snap_start_forward_to_packet(malformed.path(), 0.1).expect("snap malformed fixture"),
            None
        );
        assert_eq!(
            file_length_seconds(malformed.path()).unwrap().to_bits(),
            file_length_seconds(&source).unwrap().to_bits()
        );

        let mut opened = open_file(malformed.path()).expect("open malformed fixture");
        let actual = read_all_samples(&mut opened.reader);
        assert_eq!(actual, expected);

        let target = 8_000_usize;
        let frames = 512_usize;
        let mut seeked = open_file(malformed.path())
            .expect("open seek fixture")
            .reader;
        // This target lands through a valid-granule page. Make reopening
        // impossible so the test also guards the fast legacy seek path.
        seeked.path = malformed.path().with_extension("unavailable");
        assert!(!seeked.path.is_file());
        seeked.seek_frame(target as u64).expect("seek fixture");
        let actual = read_frames(&mut seeked, frames);
        assert_eq!(
            actual,
            expected[target * channels..(target + frames) * channels]
        );
    }

    #[test]
    #[ignore = "requires the pinned DEADLIB_LIBVORBIS_ORACLE executable"]
    fn playback_pcm16_matches_libvorbis_at_source_rate() {
        let oracle = std::env::var_os("DEADLIB_LIBVORBIS_ORACLE").expect("set oracle path");
        let assets = fixture_path()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        for path in [fixture_path(), assets.join("sounds/start.ogg")] {
            let expected = std::process::Command::new(&oracle)
                .arg("oggpcm16")
                .arg(&path)
                .output()
                .unwrap();
            assert!(expected.status.success(), "{:?}", expected.stderr);
            let mut opened = open_file(&path).unwrap();
            let parallel = opened.reader.try_load_parallel();
            let pcm = read_all_samples(&mut opened.reader);
            if let Some(parallel) = parallel {
                assert!(parallel.as_ref() == pcm, "parallel PCM mismatch");
            }
            let actual: Vec<_> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
            assert!(
                actual == expected.stdout,
                "PCM mismatch for {}",
                path.display()
            );
        }
    }
}
