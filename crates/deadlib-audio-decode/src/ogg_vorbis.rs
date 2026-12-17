use std::io::Read;

mod native;

pub use native::Reader;
pub(crate) use native::{
    file_length_seconds, open_file, open_file_from, snap_start_forward_to_packet,
    snap_start_forward_to_packet_from,
};

const OGG_PAGE_HEADER_LEN: usize = 27;
const OGG_CAPTURE_PATTERN: &[u8; 4] = b"OggS";

// The legacy encoder leaves completed audio pages unmarked in the opening
// region. Keep the original bounded probe and its preview policy.
const LEGACY_GRANULE_PROBE_LEN: usize = 64 * 1024;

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
    #[cfg(feature = "reference-tests")]
    use super::{OGG_CAPTURE_PATTERN, OGG_PAGE_HEADER_LEN, has_legacy_missing_granules};
    use super::{Reader, open_file, snap_start_forward_to_packet};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(feature = "reference-tests")]
    use symphonia::core::checksum::Crc32;
    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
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

    #[cfg(feature = "reference-tests")]
    #[test]
    fn ffmpeg_style_positive_first_page_offset_keeps_pcm_and_seeks() {
        use deadlib_audio_decode_ogg::{EOS, Page, encode_page};
        use deadlib_audio_decode_vorbis::{SeekOptions, VorbisIndex};
        use std::io::Cursor;

        // Reproduce the framing without redistributing the original song:
        // add its 360-frame timestamp offset to every audio page of existing
        // assets. Leave the packet data (including EOS padding) unchanged.
        const OFFSET: u64 = 360;
        let sources = [
            fixture_path()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("sounds/boom.ogg"),
            fixture_path(),
        ];
        for (source, sparse) in sources.into_iter().zip([false, true]) {
            let source = fs::read(source).unwrap();
            let mut remaining = source.as_slice();
            let mut clean = Vec::new();
            let mut shifted = Vec::new();
            let mut later_page = None;
            let mut eos_start = 0;
            while !remaining.is_empty() {
                let (page, length) = Page::parse(remaining).unwrap();
                remaining = &remaining[length..];
                let mut header = page.header();
                if header.sequence == 2 {
                    assert!(page.completed_packets() > 2);
                }
                // Keep the large fixture just above the sparse threshold.
                // A complete packet at this boundary needs no extra trim.
                if sparse
                    && clean.len() + length >= 1024 * 1024
                    && page.completed_packets() != 0
                    && page.lacing().last() != Some(&255)
                    && header.granule_position != u64::MAX
                {
                    header.flags |= EOS;
                }
                clean.extend(encode_page(header, page.lacing(), page.body()).unwrap());
                if header.sequence >= 2 && header.granule_position != u64::MAX {
                    header.granule_position += OFFSET;
                }
                if header.sequence == 3 && !header.is_eos() {
                    later_page = Some(shifted.len());
                }
                eos_start = shifted.len();
                shifted.extend(encode_page(header, page.lacing(), page.body()).unwrap());
                if header.is_eos() {
                    break;
                }
            }
            assert_eq!(shifted.len() >= 1024 * 1024, sparse);
            assert!(VorbisIndex::read(&mut Cursor::new(&shifted), SeekOptions::default()).is_err());
            let options = SeekOptions {
                allow_initial_page_offset: true,
                ..SeekOptions::default()
            };
            let index = VorbisIndex::read(&mut Cursor::new(&shifted), options).unwrap();
            assert_eq!(index.streams()[0].end.emitted_start_granule, OFFSET);
            if let Some(start) = later_page {
                // A second marked audio page must confirm the initial
                // offset; accepting positive origins must not mask drift.
                let mut bad = shifted.clone();
                let (page, length) = Page::parse(&bad[start..]).unwrap();
                let mut header = page.header();
                header.granule_position += 1;
                let replacement = encode_page(header, page.lacing(), page.body()).unwrap();
                bad[start..start + length].copy_from_slice(&replacement);
                assert!(VorbisIndex::read(&mut Cursor::new(&bad), options).is_err());
                assert!(
                    VorbisIndex::probe_recovered_duration(&mut Cursor::new(&bad), options).is_err()
                );
            }

            let id = TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed);
            let clean_file = TempFixture(std::env::temp_dir().join(format!(
                "deadlib-vorbis-offset-clean-{}-{id}.ogg",
                std::process::id()
            )));
            let shifted_file = TempFixture(std::env::temp_dir().join(format!(
                "deadlib-vorbis-offset-shifted-{}-{id}.ogg",
                std::process::id()
            )));
            fs::write(clean_file.path(), &clean).unwrap();
            fs::write(shifted_file.path(), &shifted).unwrap();

            let mut expected = open_file(clean_file.path()).unwrap();
            let expected_pcm = read_all_samples(&mut expected.reader);
            let mut actual = open_file(shifted_file.path()).unwrap();
            let channels = actual.channels;
            let frames = expected_pcm.len() as u64 / channels as u64;
            let rate = f64::from(actual.sample_rate_hz);
            assert_eq!(actual.frames_total_hint, Some(frames));
            assert_eq!(actual.frames_total_hint, expected.frames_total_hint);
            assert_eq!(
                file_length_seconds(shifted_file.path()).unwrap(),
                (frames as f64 / rate) as f32
            );
            if let Some(parallel) = actual.reader.try_load_parallel() {
                assert_eq!(parallel.as_ref(), expected_pcm.as_slice());
            }
            assert_eq!(read_all_samples(&mut actual.reader), expected_pcm);

            // Timed music playback and exact PCM-relative seeks must not
            // insert the timestamp offset as silence or lose any overlap.
            for target in [0, 1, 350, frames / 2, frames - 513, frames - 1] {
                actual.reader.seek_frame(target).unwrap();
                let mut packet = Vec::new();
                let mut received = Vec::new();
                while received.len() < 512 * channels {
                    let Some(start) = actual
                        .reader
                        .read_playback_packet_into(&mut packet)
                        .unwrap()
                    else {
                        break;
                    };
                    assert_eq!(start, target + (received.len() / channels) as u64);
                    received.extend_from_slice(&packet);
                }
                received.truncate(512 * channels);
                let begin = target as usize * channels;
                let end = (begin + 512 * channels).min(expected_pcm.len());
                assert_eq!(received, expected_pcm[begin..end]);
            }
            for target in [1.0, 360.25, frames as f64 / 2.0, frames as f64 - 512.0] {
                let seconds = target / rate;
                assert_eq!(
                    snap_start_forward_to_packet(shifted_file.path(), seconds).unwrap(),
                    previous_preview_start(shifted_file.path(), seconds, rate)
                );
            }
            compare_reference_pcm(shifted_file.path(), &expected_pcm, channels, OFFSET, 0);

            // Missing EOS recovery must keep the same initial origin rather
            // than treating it as extra decoded samples.
            let truncated = TempFixture(std::env::temp_dir().join(format!(
                "deadlib-vorbis-offset-truncated-{}-{id}.ogg",
                std::process::id()
            )));
            fs::write(truncated.path(), &shifted[..eos_start]).unwrap();
            let mut recovered = open_file(truncated.path()).unwrap();
            let retained = recovered.frames_total_hint.unwrap();
            assert!(retained < frames);
            assert_eq!(
                file_length_seconds(truncated.path()).unwrap(),
                (retained as f64 / rate) as f32
            );
            assert_eq!(
                read_all_samples(&mut recovered.reader),
                expected_pcm[..retained as usize * channels]
            );
        }
    }

    #[cfg(feature = "reference-tests")]
    fn compare_reference_pcm(
        path: &Path,
        pcm: &[i16],
        channels: usize,
        offset: u64,
        vlc_shift: i64,
    ) {
        use symphonia::core::audio::{Audio, GenericAudioBufferRef};
        use symphonia::core::codecs::audio::AudioDecoderOptions;

        let mut reference = previous_demuxer(path);
        let track = &reference.tracks()[0];
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(
                track.codec_params.as_ref().unwrap().audio().unwrap(),
                &AudioDecoderOptions::default(),
            )
            .unwrap();
        let mut position = 0;
        while let Some(packet) = reference.next_packet().unwrap() {
            let GenericAudioBufferRef::F32(audio) = decoder.decode(&packet).unwrap() else {
                panic!("expected float Vorbis PCM");
            };
            let frames = audio.frames();
            if frames == 0 {
                continue;
            }
            let pts = packet.pts.get() + packet.trim_start.get() as i64;
            let expected = (offset + position as u64) as i64;
            // Symphonia starts each page at the previous VLC timestamp and
            // trims a frame whenever the offset drops from 64 to 63. That
            // can happen on entry to a rounded page or on return from it.
            if pts != expected {
                assert_eq!(pts, expected + vlc_shift);
            }
            assert_eq!(frames as u64, packet.dur.get());
            for channel in 0..channels {
                for (frame, &sample) in audio.plane(channel).unwrap().iter().enumerate() {
                    let sample = (sample * 32_768.0).round_ties_even() as i16;
                    let native = pcm[(position + frame) * channels + channel];
                    assert!(
                        native.abs_diff(sample) <= 1,
                        "PCM mismatch at {position}+{frame}"
                    );
                }
            }
            position += frames;
            // Skip only the missing interior sample. FFmpeg checks every frame.
            if vlc_shift != 0 && packet.trim_end.get() == 1 && position * channels < pcm.len() {
                position += 1;
            }
        }
        assert_eq!(position * channels, pcm.len());
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    #[ignore = "requires DEADLIB_VORBIS_OFFSET_FILE and ffmpeg on PATH"]
    fn positive_offset_external_file_matches_reference_decoders() {
        use deadlib_audio_decode_vorbis::{SeekOptions, VorbisIndex};
        use std::io::BufReader;

        let path = PathBuf::from(std::env::var_os("DEADLIB_VORBIS_OFFSET_FILE").unwrap());
        let index = VorbisIndex::read(
            &mut BufReader::new(fs::File::open(&path).unwrap()),
            SeekOptions {
                allow_initial_page_offset: true,
                ..SeekOptions::default()
            },
        )
        .unwrap();
        let offset = index.streams()[0].end.emitted_start_granule;
        assert!(offset > 0);
        let mut opened = open_file(&path).unwrap();
        let channels = opened.channels;
        let rate = f64::from(opened.sample_rate_hz);
        let parallel = opened.reader.try_load_parallel();
        let pcm = read_all_samples(&mut opened.reader);
        if let Some(parallel) = parallel {
            assert_eq!(parallel.as_ref(), pcm.as_slice());
        }
        let frames = (pcm.len() / channels) as u64;
        assert_eq!(opened.frames_total_hint, Some(frames));
        assert_eq!(
            file_length_seconds(&path).unwrap(),
            (frames as f64 / rate) as f32
        );
        let stream = &index.streams()[0];
        let vlc = stream
            .info
            .metadata
            .values(b"ENCODER")
            .any(|value| value.eq_ignore_ascii_case(b"VLC media player"));
        let quarter = (stream.info.identification.block_sizes[0] / 4) as u64;
        let vlc_shift = if vlc && offset == quarter {
            -1
        } else if vlc && offset + 1 == quarter {
            1
        } else {
            0
        };
        compare_reference_pcm(&path, &pcm, channels, offset, vlc_shift);

        let reference = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&path)
            .args(["-map", "0:a:0", "-f", "s16le", "-"])
            .output()
            .unwrap();
        assert!(reference.status.success(), "{:?}", reference.stderr);
        assert_eq!(reference.stdout.len(), pcm.len() * 2);
        let max_difference = reference
            .stdout
            .chunks_exact(2)
            .zip(&pcm)
            .map(|(bytes, &sample)| sample.abs_diff(i16::from_le_bytes(bytes.try_into().unwrap())))
            .max()
            .unwrap();
        assert!(
            max_difference <= 1,
            "FFmpeg PCM difference: {max_difference}"
        );
        for target in [1, frames / 5, frames / 2, frames - 1] {
            opened.reader.seek_frame(target).unwrap();
            let start = target as usize * channels;
            let end = (start + SEEK_COMPARE_FRAMES * channels).min(pcm.len());
            assert_eq!(
                read_frames(&mut opened.reader, SEEK_COMPARE_FRAMES),
                pcm[start..end]
            );
            let seconds = target as f64 / rate;
            // Sparse previews must match the full packet index exactly.
            // Symphonia may still report the original rounded page clock.
            let actual = snap_start_forward_to_packet(&path, seconds).unwrap();
            let priming = stream.priming_frames();
            let cut = ((seconds * rate).ceil() as u64).saturating_sub(priming);
            let indexed = stream.packet_start_at_or_after(cut).unwrap();
            assert_eq!(actual, indexed.map(|f| (f + priming) as f64 / rate));
            let previous = previous_preview_start(&path, seconds, rate);
            if previous != actual {
                assert_ne!(vlc_shift, 0);
                let frame = (indexed.unwrap() + priming) as i64;
                assert_eq!(previous, Some((frame + vlc_shift) as f64 / rate));
            }
        }
        eprintln!(
            "{}: {frames} PCM frames, offset {offset}, {rate} Hz; max FFmpeg i16 difference {max_difference}",
            path.display()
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
