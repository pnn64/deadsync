use deadlib_audio_decode_wav as native;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

#[cfg(test)]
#[path = "wav_float_performance.rs"]
mod float_performance;

const WAV_PACKET_FRAMES: usize = 4096;
const WAV_FILE_BUFFER_BYTES: usize = 32 * 1024;

type DecodeError = Box<dyn std::error::Error + Send + Sync>;

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

enum Decoder<R> {
    Pcm {
        reader: native::Reader<BufReader<R>>,
        encoding: Encoding,
        endian: native::Endian,
    },
    Adpcm(native::AdpcmReader<BufReader<R>>),
}

pub struct Reader<R = File> {
    decoder: Decoder<R>,
    spec: Spec,
    packet_buf: Vec<u8>,
    sample_buf: Vec<i16>,
    pending: Option<Vec<i16>>,
    cursor_frames: u64,
}

#[derive(Clone, Copy)]
struct Spec {
    channels: usize,
    sample_rate_hz: u32,
    frames_total: u64,
}

#[derive(Clone, Copy)]
enum Encoding {
    Pcm8,
    Pcm16,
    Pcm24,
    Pcm32,
    Float32,
    Float64,
}

impl Encoding {
    const fn from_native(format: native::SampleFormat) -> Self {
        match format {
            native::SampleFormat::U8 => Self::Pcm8,
            native::SampleFormat::I16 => Self::Pcm16,
            native::SampleFormat::I24 => Self::Pcm24,
            native::SampleFormat::I32 => Self::Pcm32,
            native::SampleFormat::F32 => Self::Float32,
            native::SampleFormat::F64 => Self::Float64,
        }
    }

    const fn sample_bytes(self) -> usize {
        match self {
            Self::Pcm8 => 1,
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            Self::Pcm32 | Self::Float32 => 4,
            Self::Float64 => 8,
        }
    }
}

#[inline(always)]
pub(crate) fn path_is_wav(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("wave"))
}

pub(crate) fn open_file(path: &Path) -> Result<OpenFile, DecodeError> {
    let reader = open_buffered(BufReader::new(File::open(path)?), path.display())?;
    Ok(OpenFile {
        channels: reader.channels(),
        sample_rate_hz: reader.sample_rate_hz(),
        frames_total_hint: Some(reader.frames_total()),
        reader,
    })
}

/// Opens embedded WAVE audio through the same native decoder as a file.
pub fn open_bytes(bytes: &[u8]) -> Result<Reader<Cursor<&[u8]>>, DecodeError> {
    open_buffered(BufReader::new(Cursor::new(bytes)), "embedded audio")
}

// Keep the engine's I/O error contract at the adapter boundary. The native
// container deliberately represents short reads with its own Truncated error.
fn playback_error(error: native::Error) -> DecodeError {
    match error {
        native::Error::Truncated => std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "failed to fill whole buffer",
        )
        .into(),
        native::Error::Io(error) => error.into(),
        error => error.into(),
    }
}

fn open_decoder<R: Read + Seek>(input: BufReader<R>) -> Result<(Decoder<R>, Spec), DecodeError> {
    let reader = native::Reader::with_options(
        input,
        native::ReaderOptions {
            allow_truncated_final_data: true,
            ..Default::default()
        },
    )
    .map_err(playback_error)?;
    let format = reader.format();
    let channels = usize::from(format.channels);
    let sample_rate_hz = format.sample_rate;
    let (decoder, frames_total) = match format.encoding {
        native::Encoding::Pcm | native::Encoding::Float => {
            let encoding = Encoding::from_native(format.sample_format().map_err(playback_error)?);
            let endian = format.endian;
            let frames_total = reader.frames().map_err(playback_error)?;
            (
                Decoder::Pcm {
                    reader,
                    encoding,
                    endian,
                },
                frames_total,
            )
        }
        native::Encoding::MsAdpcm | native::Encoding::ImaAdpcm => {
            let reader = native::AdpcmReader::from_reader(reader).map_err(playback_error)?;
            let frames_total = reader.frames();
            (Decoder::Adpcm(reader), frames_total)
        }
        encoding => return Err(format!("unsupported WAV encoding {encoding:?}").into()),
    };
    Ok((
        decoder,
        Spec {
            channels,
            sample_rate_hz,
            frames_total,
        },
    ))
}

fn open_buffered<R: Read + Seek>(
    input: BufReader<R>,
    source: impl std::fmt::Display,
) -> Result<Reader<R>, DecodeError> {
    let (decoder, spec) = open_decoder(input)?;
    let decoder = match decoder {
        Decoder::Pcm {
            reader,
            encoding,
            endian,
        } if spec.frames_total > WAV_PACKET_FRAMES as u64 => {
            // Align the buffer at the audio cursor and hold a whole number of
            // packets, so header read-ahead cannot force repeated packet copies.
            let packet_bytes = WAV_PACKET_FRAMES * spec.channels * encoding.sample_bytes();
            let capacity = packet_bytes * (WAV_FILE_BUFFER_BYTES / packet_bytes).max(1);
            Decoder::Pcm {
                reader: reader
                    .with_buffer_capacity(capacity)
                    .map_err(playback_error)?,
                encoding,
                endian,
            }
        }
        decoder => decoder,
    };
    let mut reader = Reader {
        decoder,
        spec,
        packet_buf: Vec::new(),
        sample_buf: Vec::new(),
        pending: None,
        cursor_frames: 0,
    };
    let mut first_packet = Vec::new();
    if !reader.decode_next_packet_into(&mut first_packet)? {
        return Err(format!("WAV '{source}' contained no decodable audio frames").into());
    }
    reader.pending = Some(first_packet);
    Ok(reader)
}

pub(crate) fn file_length_seconds(path: &Path) -> Result<f32, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open WAV file: {e}"))?;
    let (_, spec) = open_decoder(BufReader::new(file)).map_err(|e| e.to_string())?;
    Ok((spec.frames_total as f64 / f64::from(spec.sample_rate_hz)) as f32)
}

impl<R: Read + Seek> Reader<R> {
    pub const fn channels(&self) -> usize {
        self.spec.channels
    }

    pub const fn sample_rate_hz(&self) -> u32 {
        self.spec.sample_rate_hz
    }

    pub const fn frames_total(&self) -> u64 {
        self.spec.frames_total
    }

    pub fn read_dec_packet_into(&mut self, out: &mut Vec<i16>) -> Result<bool, DecodeError> {
        if let Some(mut packet) = self.pending.take() {
            self.cursor_frames = self
                .cursor_frames
                .saturating_add((packet.len() / self.spec.channels) as u64);
            std::mem::swap(out, &mut packet);
            return Ok(true);
        }
        if !self.decode_next_packet_into(out)? {
            return Ok(false);
        }
        self.cursor_frames = self
            .cursor_frames
            .saturating_add((out.len() / self.spec.channels) as u64);
        Ok(true)
    }

    pub(crate) fn seek_frame(&mut self, target_frame: u64) -> Result<(), DecodeError> {
        let clamped = target_frame.min(self.spec.frames_total);
        match &mut self.decoder {
            Decoder::Pcm { reader, .. } => reader.seek_frame(clamped),
            Decoder::Adpcm(reader) => reader.seek_frame(clamped),
        }
        .map_err(playback_error)?;
        self.pending = None;
        self.cursor_frames = clamped;
        Ok(())
    }

    #[inline(always)]
    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor_frames
    }

    fn decode_next_packet_into(&mut self, out: &mut Vec<i16>) -> Result<bool, DecodeError> {
        let frames_left = self.spec.frames_total.saturating_sub(self.cursor_frames);
        if frames_left == 0 {
            out.clear();
            return Ok(false);
        }
        let frames = frames_left.min(WAV_PACKET_FRAMES as u64) as usize;
        match &mut self.decoder {
            Decoder::Pcm {
                reader,
                encoding,
                endian,
            } => {
                // Convert only a complete successful packet. A failed native
                // read may modify scratch, but never the caller's prior output.
                // Contiguous buffered PCM is converted without copying it first.
                reader
                    .read_frames_with(frames, &mut self.packet_buf, |bytes| match endian {
                        native::Endian::Little => decode_packet_into(bytes, *encoding, out),
                        native::Endian::Big => decode_big_endian_packet_into(bytes, *encoding, out),
                    })
                    .map_err(playback_error)??;
            }
            Decoder::Adpcm(reader) => {
                self.sample_buf.resize(frames * self.spec.channels, 0);
                let samples = reader
                    .read_i16(&mut self.sample_buf)
                    .map_err(playback_error)?;
                self.sample_buf.truncate(samples);
                std::mem::swap(out, &mut self.sample_buf);
            }
        }
        Ok(!out.is_empty())
    }
}

fn decode_packet_into(
    bytes: &[u8],
    encoding: Encoding,
    out: &mut Vec<i16>,
) -> Result<(), &'static str> {
    if !bytes.len().is_multiple_of(encoding.sample_bytes()) {
        return Err("WAV packet ended mid-sample");
    }
    out.clear();
    match encoding {
        Encoding::Pcm8 => out.extend(bytes.iter().map(|sample| (i16::from(*sample) - 128) << 8)),
        Encoding::Pcm16 => out.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| i16::from_le_bytes(*sample)),
        ),
        Encoding::Pcm24 => out.extend(bytes.as_chunks::<3>().0.iter().map(pcm24_to_i16)),
        Encoding::Pcm32 => out.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|sample| (i32::from_le_bytes(*sample) >> 16) as i16),
        ),
        Encoding::Float32 => decode_float32_packet(bytes, out),
        Encoding::Float64 => decode_float64_packet(bytes, out),
    }
    Ok(())
}

fn decode_big_endian_packet_into(
    bytes: &[u8],
    encoding: Encoding,
    out: &mut Vec<i16>,
) -> Result<(), &'static str> {
    if !bytes.len().is_multiple_of(encoding.sample_bytes()) {
        return Err("WAV packet ended mid-sample");
    }
    out.clear();
    match encoding {
        Encoding::Pcm8 => out.extend(bytes.iter().map(|sample| (i16::from(*sample) - 128) << 8)),
        Encoding::Pcm16 => out.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| i16::from_be_bytes(*sample)),
        ),
        Encoding::Pcm24 => out.extend(
            bytes
                .as_chunks::<3>()
                .0
                .iter()
                .map(|sample| i16::from_be_bytes([sample[0], sample[1]])),
        ),
        Encoding::Pcm32 => out.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|sample| (i32::from_be_bytes(*sample) >> 16) as i16),
        ),
        Encoding::Float32 => out.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|sample| float32_to_i16(f32::from_be_bytes(*sample))),
        ),
        Encoding::Float64 => out.extend(
            bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|sample| float_to_i16(f64::from_be_bytes(*sample))),
        ),
    }
    Ok(())
}

// Keep the vectorized float loops out of the integer decoder's prologue.
#[inline(never)]
fn decode_float32_packet(bytes: &[u8], out: &mut Vec<i16>) {
    out.extend(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|sample| float32_to_i16(f32::from_le_bytes(*sample))),
    );
}

#[inline(never)]
fn decode_float64_packet(bytes: &[u8], out: &mut Vec<i16>) {
    out.extend(
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|sample| float_to_i16(f64::from_le_bytes(*sample))),
    );
}

#[inline(always)]
const fn pcm24_to_i16(sample: &[u8; 3]) -> i16 {
    i16::from_le_bytes([sample[1], sample[2]])
}

#[inline(always)]
#[allow(
    clippy::manual_clamp,
    reason = "clamp preserves NaN, which cannot be converted unchecked"
)]
fn bounded_i16(value: f64) -> i16 {
    let value = value.max(-32768.0).min(32767.0);
    // SAFETY: min/max also replace NaN and infinities, so the result is
    // always finite and in the i16 range, which is representable in i32.
    unsafe { value.to_int_unchecked::<i32>() as i16 }
}

#[inline(always)]
fn float_to_i16(value: f64) -> i16 {
    let scaled = value * 32767.0;
    if !value.is_finite() || scaled.abs() < 0.5 {
        return 0;
    }
    // Below one half, adding a half could round up to one. Above that guard,
    // the bias cannot round across an integer boundary in the i16 range.
    bounded_i16(scaled + 0.5f64.copysign(value))
}

#[inline(always)]
fn float32_to_i16(value: f32) -> i16 {
    if !value.is_finite() {
        return 0;
    }
    let value = f64::from(value);
    // The 24-bit input times a 15-bit integer is exact in f64. Near the
    // i16 range, adding a signed half cannot cross a rounding boundary.
    bounded_i16(value * 32767.0 + 0.5f64.copysign(value))
}

#[cfg(test)]
mod tests {
    use super::{Encoding, decode_packet_into};

    #[test]
    fn fixed_width_decode_rejects_partial_samples() {
        for encoding in [
            Encoding::Pcm16,
            Encoding::Pcm24,
            Encoding::Pcm32,
            Encoding::Float32,
            Encoding::Float64,
        ] {
            let bytes = vec![0; encoding.sample_bytes() + 1];
            let mut out = vec![123];

            assert_eq!(
                decode_packet_into(&bytes, encoding, &mut out),
                Err("WAV packet ended mid-sample")
            );
            assert_eq!(out, [123]);
        }
    }

    #[test]
    fn fixed_width_decode_preserves_known_edges() {
        let cases = [
            (Encoding::Pcm8, vec![0, 128, 255], vec![i16::MIN, 0, 32_512]),
            (
                Encoding::Pcm16,
                [i16::MIN, -1, 0, i16::MAX]
                    .into_iter()
                    .flat_map(i16::to_le_bytes)
                    .collect(),
                vec![i16::MIN, -1, 0, i16::MAX],
            ),
            (
                Encoding::Pcm24,
                vec![
                    0x00, 0x00, 0x80, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0xff, 0xff, 0x7f,
                ],
                vec![i16::MIN, -1, 0, i16::MAX],
            ),
            (
                Encoding::Pcm32,
                [i32::MIN, -65_536, 0, i32::MAX]
                    .into_iter()
                    .flat_map(i32::to_le_bytes)
                    .collect(),
                vec![i16::MIN, -1, 0, i16::MAX],
            ),
        ];
        for (encoding, bytes, expected) in cases {
            let mut actual = Vec::new();
            decode_packet_into(&bytes, encoding, &mut actual).expect("test packet is aligned");
            assert_eq!(actual, expected);
        }

        let float_edges = [
            f32::NEG_INFINITY,
            -2.0,
            -1.0,
            0.0,
            0.5,
            1.0,
            2.0,
            f32::INFINITY,
            f32::NAN,
        ]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
        let mut actual = Vec::new();
        decode_packet_into(&float_edges, Encoding::Float32, &mut actual)
            .expect("test packet is aligned");
        assert_eq!(
            actual,
            [0, i16::MIN, -32_767, 0, 16_384, i16::MAX, i16::MAX, 0, 0]
        );
    }
}
