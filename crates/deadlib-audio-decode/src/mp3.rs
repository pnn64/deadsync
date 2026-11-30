use crate::DecodeOptions;
use deadlib_audio_decode_mp3::tags::VbrHeader;
use deadlib_audio_decode_mp3::{
    DECODER_DELAY, FrameHeader, IndexedDecoder, PacketReader, Pcm, PcmProfile, RawSeekDecoder,
    ReaderOptions, Recovery, StreamDecoder, StreamOptions, TruncatedPolicy,
};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

mod bulk;

type Mp3Input = BufReader<File>;
type Mp3Result<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

pub struct Reader {
    source: Source<Mp3Input>,
    path: PathBuf,
    timeline: Timeline,
    pending: Option<Vec<i16>>,
    cursor_frames: u64,
}

enum Source<R> {
    Streaming(Box<StreamDecoder<R>>),
    Indexed(Box<IndexedDecoder<R>>),
    Seekable(Box<RawSeekDecoder<R>>),
}

#[derive(PartialEq, Eq)]
struct Timeline {
    audio_offset: u64,
    header: FrameHeader,
    info_frames: u64,
    raw_start: u64,
    raw_end: u64,
    frames_total: u64,
}

#[inline(always)]
pub(crate) fn path_is_mp3(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
}

pub(crate) fn skip_id3v2(file: &mut (impl Read + Seek)) -> std::io::Result<u64> {
    let mut offset = 0u64;
    loop {
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 10];
        if let Err(error) = file.read_exact(&mut header) {
            return if error.kind() == std::io::ErrorKind::UnexpectedEof {
                Ok(offset)
            } else {
                Err(error)
            };
        }
        if &header[..3] != b"ID3" {
            return Ok(offset);
        }
        if header[6..10].iter().any(|byte| byte & 0x80 != 0) {
            return Ok(offset);
        }
        let size = header[6..10]
            .iter()
            .fold(0u64, |size, byte| (size << 7) | u64::from(*byte));
        let footer = u64::from(header[3] == 4 && header[5] & 0x10 != 0) * 10;
        offset = offset
            .saturating_add(10)
            .saturating_add(size)
            .saturating_add(footer);
    }
}

fn stream_options() -> StreamOptions {
    StreamOptions {
        decode: deadlib_audio_decode_mp3::DecodeOptions {
            pcm_profile: PcmProfile::Itgmania,
            ..Default::default()
        },
        recovery: Recovery::Conceal,
        truncated: TruncatedPolicy::Discard,
        ..StreamOptions::default()
    }
}

fn probe(path: &Path, options: DecodeOptions) -> Mp3Result<(Mp3Input, Timeline)> {
    let mut file = File::open(path)?;
    let start = skip_id3v2(&mut file)?;
    file.seek(SeekFrom::Start(start))?;
    probe_at(BufReader::new(file), start, options)
}

fn probe_at<R: Read + Seek>(
    mut input: R,
    start: u64,
    options: DecodeOptions,
) -> Mp3Result<(R, Timeline)> {
    let mut packets = PacketReader::with_options(
        &mut input,
        ReaderOptions {
            truncated: TruncatedPolicy::Discard,
            ..ReaderOptions::default()
        },
    );

    let first = packets
        .next_packet()?
        .ok_or("MP3 contains no Layer III frames")?;
    let tag = VbrHeader::parse(first.header, first.data).ok().flatten();
    let tagged = tag.is_some();
    let mut info_frames = 0;
    let mut trim = None;
    let packet_samples = first.header.samples() as u64;
    let declared_frames = match tag {
        Some(VbrHeader::Xing(tag)) => {
            if tag.cbr_info && options.mp3_info_silence {
                info_frames = packet_samples;
            }
            if options.mp3_gapless && tag.encoder.is_some_and(|name| &name[..4] != b"GOGO") {
                trim = tag.gapless;
            }
            tag.frames.map(|frames| u64::from(frames) * packet_samples)
        }
        Some(VbrHeader::Vbri(tag)) => Some(u64::from(tag.frames) * packet_samples),
        None => None,
    };
    let audio = if tagged {
        packets
            .next_packet()?
            .ok_or("MP3 contains only a metadata frame")?
    } else {
        first
    };
    let header = audio.header;
    let audio_offset = start + audio.byte_offset;

    let raw_frames = match declared_frames {
        Some(frames) => frames,
        None => {
            let mut frames = header.samples() as u64;
            while let Some(packet) = packets.next_packet()? {
                if packet.header.channels() != header.channels()
                    || packet.header.sample_rate() != header.sample_rate()
                {
                    break;
                }
                frames += packet.header.samples() as u64;
            }
            frames
        }
    };

    let (raw_start, tail) = trim.map_or((0, 0), |tag| {
        (
            u64::from(tag.encoder_delay) + DECODER_DELAY,
            u64::from(tag.encoder_padding).saturating_sub(DECODER_DELAY),
        )
    });
    let trimmed_end = raw_frames.saturating_sub(tail).max(raw_start);
    let frames_total = info_frames + trimmed_end - raw_start;
    input.seek(SeekFrom::Start(audio_offset))?;
    Ok((
        input,
        Timeline {
            audio_offset,
            header,
            info_frames,
            raw_start,
            // A count in an untrimmed file is a duration hint. Read through
            // physical EOF even if an encoder or tagging tool left it stale.
            raw_end: if options.mp3_gapless {
                trimmed_end
            } else {
                u64::MAX
            },
            frames_total,
        },
    ))
}

pub(crate) fn open_file(path: &Path, options: DecodeOptions) -> Mp3Result<OpenFile> {
    let (input, timeline) = probe(path, options)
        .map_err(|error| format!("Cannot open MP3 '{}': {error}", path.display()))?;
    let channels = timeline.header.channels();
    let sample_rate_hz = timeline.header.sample_rate();
    let frames_total_hint = Some(timeline.frames_total);
    let mut reader = Reader {
        source: Source::Streaming(Box::new(StreamDecoder::with_options(
            input,
            stream_options(),
        ))),
        path: path.to_owned(),
        timeline,
        pending: None,
        cursor_frames: 0,
    };
    let mut first = Vec::new();
    if !reader
        .source
        .read_audio_packet(&reader.timeline, &mut first)?
    {
        return Err(format!(
            "MP3 '{}' contained no decodable audio frames",
            path.display()
        )
        .into());
    }
    reader.pending = Some(first);
    Ok(OpenFile {
        reader,
        channels,
        sample_rate_hz,
        frames_total_hint,
    })
}

pub(crate) fn file_length_seconds(path: &Path, options: DecodeOptions) -> Result<f32, String> {
    let (_, timeline) = probe(path, options)
        .map_err(|error| format!("Cannot inspect MP3 '{}': {error}", path.display()))?;
    Ok((timeline.frames_total as f64 / f64::from(timeline.header.sample_rate())) as f32)
}

impl<R: Read + Seek> Source<R> {
    fn next_frame(&mut self) -> Mp3Result<Option<(FrameHeader, Pcm<'_>, u64)>> {
        Ok(match self {
            Self::Streaming(decoder) => decoder
                .next_frame()?
                .map(|frame| (frame.header, frame.pcm, frame.position)),
            Self::Indexed(decoder) => decoder
                .next_frame()?
                .map(|frame| (frame.header, frame.pcm, frame.raw_position)),
            Self::Seekable(decoder) => decoder
                .next_frame()?
                .map(|frame| (frame.header, frame.pcm, frame.raw_position)),
        })
    }

    fn read_audio_packet(&mut self, timeline: &Timeline, out: &mut Vec<i16>) -> Mp3Result<bool> {
        while let Some((header, pcm, position)) = self.next_frame()? {
            if header.channels() != timeline.header.channels()
                || header.sample_rate() != timeline.header.sample_rate()
                || position >= timeline.raw_end
            {
                return Ok(false);
            }
            let start = timeline.raw_start.saturating_sub(position) as usize;
            let end = (pcm.samples() as u64).min(timeline.raw_end - position) as usize;
            if start >= end {
                continue;
            }
            let left = &pcm.plane(0).unwrap()[start..end];
            if let Some(right) = pcm.plane(1) {
                out.resize(left.len() * 2, 0);
                #[cfg(target_arch = "x86_64")]
                crate::pcm::write_stereo_pcm16(
                    left,
                    &right[start..end],
                    out,
                    crate::pcm::StereoRounding::Truncate,
                    pcm_to_i16,
                );
                #[cfg(not(target_arch = "x86_64"))]
                for ((pair, &left), &right) in out
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(left)
                    .zip(&right[start..end])
                {
                    *pair = [pcm_to_i16(left), pcm_to_i16(right)];
                }
            } else {
                out.clear();
                out.extend(left.iter().copied().map(pcm_to_i16));
            }
            return Ok(true);
        }
        Ok(false)
    }
}

impl Reader {
    pub(crate) fn read_dec_packet_into(&mut self, out: &mut Vec<i16>) -> Mp3Result<bool> {
        let channels = self.timeline.header.channels();
        if self.cursor_frames < self.timeline.info_frames {
            let frames = self.timeline.info_frames - self.cursor_frames;
            out.clear();
            out.resize(frames as usize * channels, 0);
        } else if let Some(mut first) = self.pending.take() {
            std::mem::swap(out, &mut first);
        } else if !self.source.read_audio_packet(&self.timeline, out)? {
            out.clear();
            return Ok(false);
        }
        self.cursor_frames += (out.len() / channels) as u64;
        Ok(true)
    }

    pub(crate) fn seek_frame(&mut self, target_frame: u64) -> Mp3Result<()> {
        if target_frame <= self.timeline.info_frames
            && self.cursor_frames <= self.timeline.info_frames
        {
            // The source is still at the first audio sample.
            self.cursor_frames = target_frame;
            return Ok(());
        }
        if matches!(self.source, Source::Streaming(_))
            && target_frame > self.cursor_frames
            && target_frame - self.cursor_frames <= 2 * self.timeline.header.samples() as u64
            && target_frame < self.timeline.frames_total
        {
            // Small forward seeks can reuse the current DSP history.
            let mut packet = Vec::new();
            while self.cursor_frames < target_frame && self.read_dec_packet_into(&mut packet)? {}
            if self.cursor_frames > target_frame {
                let channels = self.timeline.header.channels();
                let keep = (self.cursor_frames - target_frame) as usize * channels;
                let drop = packet.len() - keep;
                crate::resample::drop_front_samples(&mut packet, drop);
                self.pending = Some(packet);
            }
        } else if target_frame != self.cursor_frames {
            // The virtual Info frame belongs to the output timeline only. Never
            // feed it to the Layer III reservoir or DSP when decoding or seeking.
            let audio_frame = target_frame.saturating_sub(self.timeline.info_frames);
            let raw_target = self.timeline.raw_start.saturating_add(audio_frame);
            let clamp = target_frame <= self.timeline.frames_total;
            if !clamp && raw_target > self.timeline.raw_end {
                return Err("MP3 seek exceeds sample count".into());
            }
            let wanted = raw_target.min(self.timeline.raw_end);
            if let Source::Seekable(decoder) = &mut self.source {
                decoder.seek_sample(wanted, clamp)?;
            } else {
                let mut input = BufReader::with_capacity(128 * 1024, File::open(&self.path)?);
                input.seek(SeekFrom::Start(self.timeline.audio_offset))?;
                let mut decoder = RawSeekDecoder::with_options(input, stream_options())?;
                decoder.seek_sample(wanted, clamp)?;
                self.source = Source::Seekable(Box::new(decoder));
            }
            self.pending = None;
        }
        self.cursor_frames = target_frame;
        Ok(())
    }

    #[inline(always)]
    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor_frames
    }
}

#[inline]
fn pcm_to_i16(sample: f32) -> i16 {
    (sample * 32_768.0) as i16
}

#[cfg(test)]
mod tests {
    use super::{file_length_seconds, open_file, probe};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    const UNTRIMMED_INFO: crate::DecodeOptions = crate::DecodeOptions {
        mp3_gapless: false,
        mp3_info_silence: true,
    };

    const MPEG_FRAME_BYTES: usize = 417;
    const MPEG_FRAME_SAMPLES: u64 = 1_152;
    const AUDIO_FRAMES: u32 = 8;

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn stereo_packet_pcm_preserves_scalar_truncation_and_saturation() {
        let left = [
            f32::NEG_INFINITY,
            -1.25,
            -1.75 / 32_768.0,
            2.75 / 32_768.0,
            0.75,
        ];
        let right = [
            f32::INFINITY,
            f32::NAN,
            -2.75 / 32_768.0,
            1.75 / 32_768.0,
            -0.75,
        ];
        let mut actual = [0; 10];
        crate::pcm::write_stereo_pcm16(
            &left,
            &right,
            &mut actual,
            crate::pcm::StereoRounding::Truncate,
            super::pcm_to_i16,
        );
        for (pair, (&left, &right)) in actual
            .as_chunks::<2>()
            .0
            .iter()
            .zip(left.iter().zip(&right))
        {
            assert_eq!(*pair, [super::pcm_to_i16(left), super::pcm_to_i16(right)]);
        }
    }

    struct TempMp3(PathBuf);

    impl TempMp3 {
        fn new(bytes: &[u8]) -> Self {
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("deadlib-mp3-{}-{id}.mp3", std::process::id()));
            std::fs::write(&path, bytes).expect("write synthetic MP3 fixture");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempMp3 {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn mpeg_frame() -> Vec<u8> {
        let mut frame = vec![0u8; MPEG_FRAME_BYTES];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        frame
    }

    fn tagged_mp3(tag: &[u8; 4], with_id3: bool) -> Vec<u8> {
        let mut bytes = if with_id3 {
            let mut id3 = vec![0u8; 15];
            id3[..10].copy_from_slice(&[b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, 5]);
            id3
        } else {
            Vec::new()
        };
        let mut header = mpeg_frame();
        let tag_offset = 4 + 32;
        header[tag_offset..tag_offset + 4].copy_from_slice(tag);
        header[tag_offset + 4..tag_offset + 8].copy_from_slice(&1u32.to_be_bytes());
        header[tag_offset + 8..tag_offset + 12].copy_from_slice(&AUDIO_FRAMES.to_be_bytes());

        // A valid zero-CRC LAME extension with 576 frames each of encoder delay
        // and padding. Symphonia expands those values to 1,105 + 47 frames.
        let lame_offset = tag_offset + 12;
        header[lame_offset..lame_offset + 9].copy_from_slice(b"LAME3.100");
        let trim = (576u32 << 12) | 576;
        header[lame_offset + 21..lame_offset + 24].copy_from_slice(&trim.to_be_bytes()[1..]);
        bytes.extend_from_slice(&header);
        for _ in 0..AUDIO_FRAMES {
            bytes.extend_from_slice(&mpeg_frame());
        }
        bytes
    }

    fn remaining_frames(reader: &mut super::Reader, channels: usize) -> u64 {
        let mut packet = Vec::new();
        let mut frames = 0u64;
        while reader
            .read_dec_packet_into(&mut packet)
            .expect("decode synthetic MP3")
        {
            frames += (packet.len() / channels) as u64;
        }
        frames
    }

    #[test]
    fn info_header_restores_one_frame_but_xing_does_not() {
        let info = TempMp3::new(&tagged_mp3(b"Info", false));
        let xing = TempMp3::new(&tagged_mp3(b"Xing", false));
        let (_, info) = probe(info.path(), UNTRIMMED_INFO).expect("probe Info");
        let (_, xing) = probe(xing.path(), UNTRIMMED_INFO).expect("probe Xing");
        assert_eq!(info.info_frames, MPEG_FRAME_SAMPLES);
        assert_eq!(xing.info_frames, 0);
    }

    #[test]
    fn info_header_after_id3_restores_one_frame() {
        let fixture = TempMp3::new(&tagged_mp3(b"Info", true));
        let mut opened = open_file(fixture.path(), UNTRIMMED_INFO).expect("open Info MP3 fixture");
        let expected = (u64::from(AUDIO_FRAMES) + 1) * MPEG_FRAME_SAMPLES;
        assert_eq!(opened.frames_total_hint, Some(expected));
        let expected_sec = expected as f32 / 44_100.0;
        assert!(
            (file_length_seconds(fixture.path(), UNTRIMMED_INFO).expect("read MP3 length")
                - expected_sec)
                .abs()
                < 1e-6
        );

        let mut first = Vec::new();
        assert!(
            opened
                .reader
                .read_dec_packet_into(&mut first)
                .expect("decode restored Info frame")
        );
        assert_eq!(first.len() / opened.channels, MPEG_FRAME_SAMPLES as usize);
        assert!(first.iter().all(|sample| *sample == 0));
        assert_eq!(
            MPEG_FRAME_SAMPLES + remaining_frames(&mut opened.reader, opened.channels),
            expected
        );
    }

    #[test]
    fn untrimmed_playback_and_seeks_extend_past_an_underreported_info_count() {
        let mut bytes = tagged_mp3(b"Info", false);
        bytes[44..48].copy_from_slice(&1u32.to_be_bytes());
        let fixture = TempMp3::new(&bytes);
        let mut opened = open_file(fixture.path(), UNTRIMMED_INFO).expect("open MP3");
        let actual = (u64::from(AUDIO_FRAMES) + 1) * MPEG_FRAME_SAMPLES;
        let target = 3 * MPEG_FRAME_SAMPLES + 11;
        assert_eq!(opened.frames_total_hint, Some(2 * MPEG_FRAME_SAMPLES));
        assert_eq!(
            remaining_frames(&mut opened.reader, opened.channels),
            actual
        );
        opened
            .reader
            .seek_frame(target)
            .expect("seek past the hint");
        assert_eq!(opened.reader.current_frame(), target);
        assert_eq!(
            remaining_frames(&mut opened.reader, opened.channels),
            actual - target
        );
    }

    #[test]
    fn info_seeks_use_the_restored_timeline() {
        let fixture = TempMp3::new(&tagged_mp3(b"Info", false));
        let expected = (u64::from(AUDIO_FRAMES) + 1) * MPEG_FRAME_SAMPLES;
        for target in [0, 100, MPEG_FRAME_SAMPLES - 1, MPEG_FRAME_SAMPLES, 4_000] {
            let mut opened =
                open_file(fixture.path(), UNTRIMMED_INFO).expect("open Info MP3 fixture");
            opened.reader.seek_frame(target).expect("seek Info fixture");
            assert_eq!(opened.reader.current_frame(), target);
            assert_eq!(
                remaining_frames(&mut opened.reader, opened.channels),
                expected - target
            );
        }
    }

    #[test]
    fn xing_seeks_keep_untrimmed_decoder_delay() {
        let fixture = TempMp3::new(&tagged_mp3(b"Xing", false));
        let expected = u64::from(AUDIO_FRAMES) * MPEG_FRAME_SAMPLES;
        let mut opened = open_file(fixture.path(), UNTRIMMED_INFO).expect("open Xing MP3 fixture");
        assert_eq!(opened.frames_total_hint, Some(expected));
        assert_eq!(
            remaining_frames(&mut opened.reader, opened.channels),
            expected
        );

        for target in [0, 1, 2_000, 7_000] {
            opened.reader.seek_frame(target).expect("seek Xing fixture");
            assert_eq!(opened.reader.current_frame(), target);
            assert_eq!(
                remaining_frames(&mut opened.reader, opened.channels),
                expected - target
            );
        }
    }

    fn decoded_samples(reader: &mut crate::Reader) -> Vec<i16> {
        let mut samples = Vec::new();
        let mut packet = Vec::new();
        while reader
            .read_dec_packet_into(&mut packet)
            .expect("decode fixture")
        {
            samples.extend_from_slice(&packet);
        }
        samples
    }

    fn pcm_hash(samples: &[i16]) -> u64 {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .fold(0xcbf29ce484222325, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            })
    }

    #[test]
    fn untrimmed_pcm_and_seeks_match_itgmania() {
        // Pinned libmad FPM_64BIT PCM with ITGmania's Info/Xing timeline.
        let info_hashes = [
            14548136162421029862,
            16892632616734940662,
            11282553775495946918,
            5427064756142068758,
            9573040790798750694,
            3059263640682013245,
            14463162794953754707,
            6229941370723692103,
            10210996987700793394,
            5120040219059192920,
        ];
        let audio_hashes = [
            9573040790798750694,
            2633796725405382134,
            16929305333128182438,
            16034741857406200548,
            4825269850521608939,
            15695073526203456226,
            4619935780874106230,
            7778442597443398838,
            11804785131467726669,
            11709003199114353987,
        ];
        let info = include_bytes!("../tests/fixtures/timeline.mp3");
        let mut xing = info.to_vec();
        xing[36..40].copy_from_slice(b"Xing");
        let mut id3 = vec![b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, 5];
        id3.extend_from_slice(&[0; 5]);
        id3.extend_from_slice(info);
        for (bytes, frames, duration_bits, hashes) in [
            (info.as_slice(), 108_288, 0x401d2714, info_hashes),
            (xing.as_slice(), 107_136, 0x401b7b17, audio_hashes),
            (&info[313..], 107_136, 0x401b7b17, audio_hashes),
            (id3.as_slice(), 108_288, 0x401d2714, info_hashes),
        ] {
            let fixture = TempMp3::new(bytes);
            let mut opened =
                crate::open_file(fixture.path(), UNTRIMMED_INFO).expect("open fixture");
            assert_eq!((opened.channels, opened.sample_rate_hz), (2, 44_100));
            assert_eq!(opened.frames_total_hint, Some(frames));
            assert_eq!(
                crate::file_length_seconds(fixture.path(), UNTRIMMED_INFO)
                    .expect("duration")
                    .to_bits(),
                duration_bits
            );
            let linear = decoded_samples(&mut opened.reader);
            assert_eq!(linear.len() as u64, frames * 2);
            let silence_frames = frames - 107_136;
            assert_eq!(pcm_hash(&linear), hashes[0]);
            assert!(
                linear[..silence_frames as usize * 2]
                    .iter()
                    .all(|&sample| sample == 0)
            );
            let mut fresh =
                crate::open_file(fixture.path(), UNTRIMMED_INFO).expect("reopen fixture");
            let early_seek = silence_frames + 1;
            fresh.reader.seek_frame(early_seek).expect("early seek");
            assert_eq!(fresh.reader.current_frame(), early_seek);
            assert!(decoded_samples(&mut fresh.reader) == linear[early_seek as usize * 2..]);
            for (target, expected_hash) in
                [0, 1, 100, 1151, 1152, 2000, 16383, 40000, 80000, 100000]
                    .into_iter()
                    .zip(hashes)
            {
                opened.reader.seek_frame(target).expect("seek fixture");
                assert_eq!(opened.reader.current_frame(), target);
                let samples = decoded_samples(&mut opened.reader);
                assert_eq!(samples.len() as u64, (frames - target) * 2);
                let start = target as usize * 2;
                assert_eq!(pcm_hash(&samples), expected_hash, "target {target}");
                assert!(
                    samples == linear[start..],
                    "native seek mismatch at {target}"
                );
                assert_eq!(opened.reader.current_frame(), frames);
            }
        }
    }

    #[test]
    fn timeline_options_preserve_samples_and_seek_in_emitted_frames() {
        let bytes = include_bytes!("../tests/fixtures/timeline.mp3");
        let mut xing = bytes.to_vec();
        xing[36..40].copy_from_slice(b"Xing");
        for (bytes, has_info) in [(bytes.as_slice(), true), (xing.as_slice(), false)] {
            let fixture = TempMp3::new(bytes);
            let raw_options = crate::DecodeOptions {
                mp3_gapless: false,
                mp3_info_silence: false,
            };
            let mut raw = crate::open_file(fixture.path(), raw_options).expect("open raw");
            let raw = decoded_samples(&mut raw.reader);
            // The generated 2.4s stereo fixture has 1,105 delay + 191 padding frames.
            assert_eq!(raw.len(), 107_136 * 2);
            for gapless in [false, true] {
                for info_silence in [false, true] {
                    let options = crate::DecodeOptions {
                        mp3_gapless: gapless,
                        mp3_info_silence: info_silence,
                    };
                    let mut opened =
                        crate::open_file(fixture.path(), options).expect("open options");
                    let mut expected = vec![
                        0;
                        if has_info && info_silence {
                            1152 * 2
                        } else {
                            0
                        }
                    ];
                    expected.extend_from_slice(if gapless {
                        &raw[1105 * 2..raw.len() - 191 * 2]
                    } else {
                        &raw
                    });
                    let frames = (expected.len() / 2) as u64;
                    assert_eq!(opened.frames_total_hint, Some(frames));
                    assert_eq!(
                        crate::file_length_seconds(fixture.path(), options).expect("duration"),
                        (frames as f64 / 44_100.0) as f32
                    );
                    assert!(
                        decoded_samples(&mut opened.reader) == expected,
                        "linear PCM mismatch"
                    );
                    for target in [
                        0,
                        1,
                        100,
                        1151,
                        1152,
                        2000,
                        16383,
                        40000,
                        80000,
                        frames - 1,
                        frames,
                    ] {
                        opened
                            .reader
                            .seek_frame(target)
                            .expect("seek option timeline");
                        assert_eq!(opened.reader.current_frame(), target);
                        assert!(
                            decoded_samples(&mut opened.reader) == expected[target as usize * 2..],
                            "gapless={gapless} info={info_silence} target={target}"
                        );
                        assert_eq!(opened.reader.current_frame(), frames);
                    }
                }
            }
        }
    }

    #[test]
    fn gapless_seeks_skip_fully_trimmed_mpeg2_packets() {
        // MPEG-2 mono, 64 kbps at 22,050 Hz: 576 samples per frame.
        let mut frame = vec![0; 208];
        frame[..4].copy_from_slice(&[0xff, 0xf3, 0x80, 0xc0]);
        let mut bytes = frame.clone();
        bytes[13..17].copy_from_slice(b"Info");
        bytes[17..21].copy_from_slice(&1_u32.to_be_bytes());
        bytes[21..25].copy_from_slice(&AUDIO_FRAMES.to_be_bytes());
        bytes[25..34].copy_from_slice(b"LAME3.100");
        let trim = (576_u32 << 12) | 576;
        bytes[46..49].copy_from_slice(&trim.to_be_bytes()[1..]);
        for _ in 0..AUDIO_FRAMES {
            bytes.extend_from_slice(&frame);
        }
        let fixture = TempMp3::new(&bytes);
        for gapless in [false, true] {
            for info_silence in [false, true] {
                let options = crate::DecodeOptions {
                    mp3_gapless: gapless,
                    mp3_info_silence: info_silence,
                };
                let expected =
                    8 * 576 - if gapless { 1152 } else { 0 } + if info_silence { 576 } else { 0 };
                let mut opened = open_file(fixture.path(), options).expect("open MPEG-2");
                assert_eq!(opened.frames_total_hint, Some(expected));
                assert_eq!(
                    remaining_frames(&mut opened.reader, opened.channels),
                    expected
                );
                for target in [0, 1, 575, 576, 1152, expected - 1, expected] {
                    opened.reader.seek_frame(target).expect("seek MPEG-2");
                    assert_eq!(opened.reader.current_frame(), target);
                    assert_eq!(
                        remaining_frames(&mut opened.reader, opened.channels),
                        expected - target
                    );
                }
            }
        }
    }
}
