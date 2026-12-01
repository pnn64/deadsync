use deadlib_audio_decode_flac as native;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

mod ogg;

type DecodeError = Box<dyn std::error::Error + Send + Sync>;
type Source = BufReader<File>;

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

enum Decoder {
    Native(native::SeekReader<Source>),
    Ogg(Box<ogg::Reader>),
}

pub struct Reader {
    decoder: Decoder,
    info: native::StreamInfo,
    total: Option<u64>,
    pending: Option<Vec<i16>>,
    cursor: u64,
    at_end: bool,
}

pub(crate) fn path_is_flac(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
}

impl Reader {
    fn new(path: &Path, file: File) -> Result<Self, DecodeError> {
        crate::probe_context::with_probe_log_scope(path, || {
            let mut file = BufReader::new(file);
            // The playback reader checks frame CRCs. Like the previous
            // decoder, it does not perform a whole-stream MD5 pass.
            let decode = native::DecodeOptions {
                verify_md5: false,
                ..Default::default()
            };
            let offset = if file.fill_buf()?.starts_with(b"ID3") {
                let offset = crate::mp3::skip_id3v2(file.get_mut())?;
                file.seek(SeekFrom::Start(offset))?;
                offset
            } else {
                0
            };
            let decoder = if file.fill_buf()?.starts_with(b"OggS") {
                // The Ogg demuxer can locate pages on demand without scanning
                // the full stream before returning its first audio packet.
                Decoder::Ogg(Box::new(ogg::Reader::open(file.into_inner(), offset)?))
            } else {
                Decoder::Native(native::SeekReader::with_options(
                    file,
                    native::SeekOptions {
                        decode,
                        ..Default::default()
                    },
                )?)
            };
            let (info, total) = match &decoder {
                Decoder::Native(reader) => {
                    let info = reader.stream_info();
                    (
                        info,
                        (info.total_samples != 0).then_some(info.total_samples),
                    )
                }
                Decoder::Ogg(reader) => (reader.info, reader.total),
            };
            Ok(Self {
                decoder,
                info,
                total,
                pending: None,
                cursor: 0,
                at_end: false,
            })
        })
    }

    fn next(&mut self, out: &mut Vec<i16>) -> Result<bool, DecodeError> {
        out.clear();
        match &mut self.decoder {
            Decoder::Native(reader) => {
                let Some(frame) = reader.read_next()? else {
                    return Ok(false);
                };
                copy_pcm(self.info, frame.header, frame.pcm, out)?;
                Ok(true)
            }
            Decoder::Ogg(reader) => Ok(reader.read(out)?.is_some()),
        }
    }
}

fn copy_pcm(
    info: native::StreamInfo,
    header: native::FrameHeader,
    pcm: native::Pcm<'_>,
    out: &mut Vec<i16>,
) -> Result<(), native::Error> {
    if pcm.channels() != info.channels || header.sample_rate != info.sample_rate {
        return Err(native::Error::Invalid("FLAC playback format change"));
    }
    let shift = 32 - header.bits_per_sample;
    let to_i16 = |sample: i32| ((sample << shift) >> 16) as i16;
    match pcm.channels() {
        1 => out.extend(pcm.plane(0).iter().copied().map(to_i16)),
        2 => {
            let left = pcm.plane(0);
            let right = pcm.plane(1);
            out.resize(pcm.samples() * 2, 0);
            for ((frame, &l), &r) in out.as_chunks_mut::<2>().0.iter_mut().zip(left).zip(right) {
                *frame = [to_i16(l), to_i16(r)];
            }
        }
        channels => {
            out.reserve(pcm.samples() * usize::from(channels));
            let planes: [&[i32]; 8] = std::array::from_fn(|index| {
                if index < usize::from(channels) {
                    pcm.plane(index)
                } else {
                    &[]
                }
            });
            for frame in 0..pcm.samples() {
                for plane in &planes[..usize::from(channels)] {
                    out.push(to_i16(plane[frame]));
                }
            }
        }
    }
    Ok(())
}

impl Reader {
    pub(crate) fn read_dec_packet_into(&mut self, out: &mut Vec<i16>) -> Result<bool, DecodeError> {
        if self.at_end {
            out.clear();
            return Ok(false);
        }
        if let Some(mut packet) = self.pending.take() {
            std::mem::swap(out, &mut packet);
        } else if !self.next(out)? {
            return Ok(false);
        }
        self.cursor += (out.len() / usize::from(self.info.channels)) as u64;
        Ok(true)
    }

    pub(crate) fn seek_frame(&mut self, target: u64) -> Result<(), DecodeError> {
        match &mut self.decoder {
            Decoder::Native(reader) => {
                let at_end = self.total.is_some_and(|total| target >= total);
                if !at_end {
                    reader.seek_with_byte_estimate(target)?;
                }
                self.at_end = at_end;
                self.pending = None;
            }
            Decoder::Ogg(reader) => {
                let mut packet = crate::resample::take_cleared_i16(&mut self.pending);
                reader.seek(target, &mut packet)?;
                self.pending = (!packet.is_empty()).then_some(packet);
            }
        }
        self.cursor = target;
        Ok(())
    }

    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor
    }
}

pub(crate) fn open_file(path: &Path) -> Result<OpenFile, DecodeError> {
    open_file_from(path, File::open(path)?)
}

pub(crate) fn open_file_from(path: &Path, file: File) -> Result<OpenFile, DecodeError> {
    let mut reader = Reader::new(path, file)?;
    let mut first = Vec::new();
    if !reader.next(&mut first)? {
        return Err(format!(
            "FLAC '{}' contained no decodable audio frames",
            path.display()
        )
        .into());
    }
    reader.pending = Some(first);
    Ok(OpenFile {
        channels: usize::from(reader.info.channels),
        sample_rate_hz: reader.info.sample_rate,
        frames_total_hint: reader.total,
        reader,
    })
}

pub(crate) fn file_length_seconds(path: &Path) -> Result<f32, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open FLAC file: {e}"))?;
    file_length_seconds_from(path, file)
}

pub(crate) fn probe_file_length_seconds(path: &Path, file: File) -> Result<f32, String> {
    // Generic Ogg files may include an ignored FLAC identification packet.
    // Match playback's track selection before trusting that track's duration.
    let opened = open_file_from(path, file).map_err(|error| error.to_string())?;
    if let Some(frames) = opened.frames_total_hint {
        return Ok((frames as f64 / f64::from(opened.sample_rate_hz)) as f32);
    }
    drop(opened);
    file_length_seconds(path)
}

pub(crate) fn file_length_seconds_from(path: &Path, file: File) -> Result<f32, String> {
    let mut reader = Reader::new(path, file).map_err(|e| format!("Cannot open FLAC file: {e}"))?;
    let frames = if let Some(total) = reader.total {
        total
    } else {
        match &mut reader.decoder {
            Decoder::Native(decoder) => {
                while decoder
                    .read_next()
                    .map_err(|e| format!("FLAC decode failed: {e}"))?
                    .is_some()
                {}
                decoder.position()
            }
            Decoder::Ogg(decoder) => decoder
                .duration_frames()
                .map_err(|e| format!("FLAC read failed: {e}"))?,
        }
    };
    Ok((frames as f64 / f64::from(reader.info.sample_rate)) as f32)
}

#[cfg(test)]
mod tests {
    use super::native;
    use crate::{DecodeOptions, file_length_seconds, open_file};
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Fixture(PathBuf);

    impl Fixture {
        fn write(bytes: &[u8]) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("deadlib-flac-{}-{id}.flac", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn dispatch_preserves_pcm_duration_and_seeks_without_a_seektable() {
        let format = native::EncodeOptions {
            bits_per_sample: 24,
            compression_level: 0,
            block_size: 512,
            ..Default::default()
        };
        let frames = 56_123;
        let source: Vec<i32> = (0..frames * 2)
            .map(|i| ((i as u32).wrapping_mul(2_654_435_761) as i32) >> 8)
            .collect();
        let mut encoder = native::Encoder::new(Cursor::new(Vec::new()), format).unwrap();
        encoder.write_interleaved(&source).unwrap();
        let bytes = encoder.finish_seekable().unwrap().output.into_inner();
        assert!(
            native::Metadata::parse(&bytes, native::Limits::default())
                .unwrap()
                .blocks
                .iter()
                .all(|block| block.kind != 3)
        );

        // Files with a leading ID3 tag were also accepted by the old probe.
        let mut tagged = b"ID3\x04\0\0\0\0\0\x04\0\0\0\0".to_vec();
        tagged.extend_from_slice(&bytes);
        let fixture = Fixture::write(&tagged);
        let options = DecodeOptions::default();
        let mut opened = open_file(&fixture.0, options).unwrap();
        assert_eq!(opened.channels, 2);
        assert_eq!(opened.sample_rate_hz, 44_100);
        assert_eq!(opened.frames_total_hint, Some(frames as u64));
        assert_eq!(
            file_length_seconds(&fixture.0, options).unwrap(),
            (frames as f64 / 44_100.0) as f32
        );
        let mut packet = Vec::new();
        for target in [40_013, frames - 1, frames, frames + 1, 5_011, 0] {
            opened.reader.seek_frame(target as u64).unwrap();
            assert_eq!(opened.reader.current_frame(), target as u64);
            let mut sample = target.min(frames) * 2;
            while opened.reader.read_dec_packet_into(&mut packet).unwrap() {
                let end = sample + packet.len();
                assert!(
                    packet
                        .iter()
                        .copied()
                        .eq(source[sample..end].iter().map(|&value| (value >> 8) as i16)),
                    "seek target {target}, starting sample {sample}"
                );
                sample = end;
            }
            assert_eq!(sample, source.len());
            assert!(packet.is_empty());
        }

        let mut unknown = bytes;
        // STREAMINFO stores the total in the last 36 bits of this field.
        unknown[21] &= 0xf0;
        unknown[22..26].fill(0);
        let unknown = Fixture::write(&unknown);
        assert_eq!(
            file_length_seconds(&unknown.0, options).unwrap(),
            (frames as f64 / 44_100.0) as f32
        );
        let mut opened = open_file(&unknown.0, options).unwrap();
        assert_eq!(opened.frames_total_hint, None);
        let past_end = frames as u64 + 1;
        opened.reader.seek_frame(past_end).unwrap();
        assert_eq!(opened.reader.current_frame(), past_end);
        assert!(!opened.reader.read_dec_packet_into(&mut packet).unwrap());
        opened.reader.seek_frame(0).unwrap();
        assert!(opened.reader.read_dec_packet_into(&mut packet).unwrap());
        assert!(
            packet.iter().copied().eq(source[..packet.len()]
                .iter()
                .map(|&value| (value >> 8) as i16))
        );

        let mut ogg = native::OggEncoder::new(Vec::new(), format, Default::default()).unwrap();
        ogg.write_interleaved(&source).unwrap();
        let ogg = Fixture::write(&ogg.finish().unwrap().output);
        assert_eq!(
            file_length_seconds(&ogg.0, options).unwrap(),
            (frames as f64 / 44_100.0) as f32
        );
        let mut opened = open_file(&ogg.0, options).unwrap();
        assert_eq!(opened.frames_total_hint, Some(frames as u64));
        let target = 40_013;
        opened.reader.seek_frame(target).unwrap();
        assert_eq!(opened.reader.current_frame(), target);
        let mut sample = target as usize * 2;
        while opened.reader.read_dec_packet_into(&mut packet).unwrap() {
            let end = sample + packet.len();
            assert!(
                packet
                    .iter()
                    .copied()
                    .eq(source[sample..end].iter().map(|&value| (value >> 8) as i16))
            );
            sample = end;
        }
        assert_eq!(sample, source.len());
    }
}
