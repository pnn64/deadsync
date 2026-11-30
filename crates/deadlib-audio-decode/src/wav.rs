use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

#[cfg(test)]
#[path = "wav_float_performance.rs"]
mod float_performance;

const WAV_PACKET_FRAMES: usize = 4096;
const WAV_FILE_BUFFER_BYTES: usize = 32 * 1024;
const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;
const SUBFORMAT_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
];

pub(crate) struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

pub struct Reader<R = File> {
    reader: BufReader<R>,
    spec: Spec,
    packet_buf: Vec<u8>,
    pending: Option<Vec<i16>>,
    cursor_frames: u64,
}

#[derive(Clone, Copy)]
struct Spec {
    channels: usize,
    sample_rate_hz: u32,
    block_align: usize,
    encoding: Encoding,
    data_offset: u64,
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

pub(crate) fn open_file(path: &Path) -> Result<OpenFile, Box<dyn std::error::Error + Send + Sync>> {
    let mut reader = open_buffered(BufReader::new(File::open(path)?), path.display())?;
    if reader.spec.frames_total > WAV_PACKET_FRAMES as u64
        && reader.reader.capacity() < WAV_FILE_BUFFER_BYTES
        && reader.reader.buffer().is_empty()
    {
        // The validated first packet already used the small buffer. Group
        // more of the remaining packets per read without losing input.
        reader.reader = BufReader::with_capacity(WAV_FILE_BUFFER_BYTES, reader.reader.into_inner());
    }
    Ok(OpenFile {
        channels: reader.channels(),
        sample_rate_hz: reader.sample_rate_hz(),
        frames_total_hint: Some(reader.frames_total()),
        reader,
    })
}

/// Opens an in-memory RIFF/WAVE buffer with the same decoder as a WAV file.
pub fn open_bytes(
    bytes: &[u8],
) -> Result<Reader<Cursor<&[u8]>>, Box<dyn std::error::Error + Send + Sync>> {
    open_buffered(BufReader::new(Cursor::new(bytes)), "embedded audio")
}

fn open_buffered<R: Read + Seek>(
    mut reader: BufReader<R>,
    source: impl std::fmt::Display,
) -> Result<Reader<R>, Box<dyn std::error::Error + Send + Sync>> {
    let spec = parse_spec(&mut reader)?;
    // parse_spec seeks to the data start, leaving no buffered bytes to lose.
    // Decode whole packets from this buffer instead of keeping a second copy.
    let packet_bytes = spec.frames_total.min(WAV_PACKET_FRAMES as u64) as usize * spec.block_align;
    let reader = if packet_bytes > reader.capacity() {
        BufReader::with_capacity(packet_bytes, reader.into_inner())
    } else {
        reader
    };
    let mut reader = Reader {
        reader,
        spec,
        packet_buf: Vec::new(),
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
    let mut reader = BufReader::new(file);
    let spec = parse_spec(&mut reader).map_err(|e| e.to_string())?;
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

    pub fn read_dec_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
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

    pub(crate) fn seek_frame(
        &mut self,
        target_frame: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let clamped = target_frame.min(self.spec.frames_total);
        let byte_offset = clamped.saturating_mul(self.spec.block_align as u64);
        self.reader.seek(SeekFrom::Start(
            self.spec.data_offset.saturating_add(byte_offset),
        ))?;
        self.pending = None;
        self.cursor_frames = clamped;
        Ok(())
    }

    #[inline(always)]
    pub(crate) const fn current_frame(&self) -> u64 {
        self.cursor_frames
    }

    fn decode_next_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        let frames_left = self.spec.frames_total.saturating_sub(self.cursor_frames);
        if frames_left == 0 {
            out.clear();
            return Ok(false);
        }
        let frames = frames_left.min(WAV_PACKET_FRAMES as u64) as usize;
        let bytes = frames.saturating_mul(self.spec.block_align);
        let buffered = self.reader.fill_buf()?;
        if buffered.len() >= bytes {
            let decoded = decode_packet_into(&buffered[..bytes], self.spec.encoding, out);
            self.reader.consume(bytes);
            decoded?;
        } else {
            // Short reads may split a packet. Preserve the previous output on
            // I/O failure by collecting the complete packet before decoding.
            self.packet_buf.resize(bytes, 0);
            self.reader.read_exact(&mut self.packet_buf)?;
            decode_packet_into(&self.packet_buf, self.spec.encoding, out)?;
        }
        Ok(true)
    }
}

fn parse_spec(
    reader: &mut BufReader<impl Read + Seek>,
) -> Result<Spec, Box<dyn std::error::Error + Send + Sync>> {
    let mut riff = [0u8; 12];
    reader.read_exact(&mut riff)?;
    if &riff[..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return Err("unsupported WAV container (expected RIFF/WAVE)".into());
    }

    let mut format = None;
    let mut data = None;
    loop {
        let Some((chunk_id, chunk_size)) = read_chunk_header(reader)? else {
            break;
        };
        let payload_offset = reader.stream_position()?;
        match &chunk_id {
            b"fmt " => format = Some(parse_format_chunk(reader, chunk_size)?),
            b"data" => data = Some((payload_offset, u64::from(chunk_size))),
            _ => {}
        }
        if format.is_some() && data.is_some() {
            break;
        }
        // Format parsing consumed its payload. Skip other chunks inside the
        // existing buffer when possible, including their RIFF padding byte.
        let skip = if chunk_id == *b"fmt " {
            0
        } else {
            i64::from(chunk_size)
        };
        reader.seek_relative(skip + i64::from(chunk_size & 1))?;
    }

    let format = format.ok_or("WAV file is missing a fmt chunk")?;
    let (data_offset, data_len) = data.ok_or("WAV file is missing a data chunk")?;
    if format.block_align == 0 {
        return Err("WAV block alignment is invalid (0)".into());
    }
    let frames_total = data_len / format.block_align as u64;
    reader.seek(SeekFrom::Start(data_offset))?;
    Ok(Spec {
        data_offset,
        frames_total,
        ..format
    })
}

fn read_chunk_header(
    reader: &mut BufReader<impl Read + Seek>,
) -> Result<Option<([u8; 4], u32)>, Box<dyn std::error::Error + Send + Sync>> {
    let mut chunk = [0u8; 8];
    match reader.read_exact(&mut chunk) {
        Ok(()) => Ok(Some((
            [chunk[0], chunk[1], chunk[2], chunk[3]],
            u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
        ))),
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn parse_format_chunk(
    reader: &mut BufReader<impl Read + Seek>,
    chunk_size: u32,
) -> Result<Spec, Box<dyn std::error::Error + Send + Sync>> {
    if chunk_size < 16 {
        return Err(format!("WAV fmt chunk is too small ({chunk_size} bytes)").into());
    }
    // Only the first 40 bytes contain format fields. Consume the entire tail
    // before validation so truncated extensions retain their original error.
    let mut fixed = [0u8; 40];
    let header_len = (chunk_size as usize).min(fixed.len());
    reader.read_exact(&mut fixed[..header_len])?;
    let mut remaining = chunk_size as usize - header_len;
    while remaining > 0 {
        let buffered = remaining.min(reader.fill_buf()?.len());
        if buffered == 0 {
            // Use read_exact's standard EOF error rather than inventing one.
            reader.read_exact(&mut [0])?;
            remaining -= 1;
        } else {
            reader.consume(buffered);
            remaining -= buffered;
        }
    }
    let fmt = &fixed[..header_len];

    let format_tag = le_u16(fmt, 0)?;
    let channels = le_u16(fmt, 2)? as usize;
    let sample_rate_hz = le_u32(fmt, 4)?;
    let block_align = le_u16(fmt, 12)? as usize;
    let bits_per_sample = le_u16(fmt, 14)?;
    let bytes_per_sample = block_align
        .checked_div(channels.max(1))
        .ok_or("WAV block alignment is invalid")?;
    if channels == 0 || sample_rate_hz == 0 || bytes_per_sample == 0 || block_align == 0 {
        return Err("WAV format fields are invalid".into());
    }

    let encoding = match format_tag {
        WAVE_FORMAT_PCM => parse_pcm_format(bytes_per_sample)?,
        WAVE_FORMAT_IEEE_FLOAT => parse_float_format(bytes_per_sample)?,
        WAVE_FORMAT_EXTENSIBLE => {
            parse_extensible_encoding(fmt, bytes_per_sample, bits_per_sample)?
        }
        _ => return Err(format!("unsupported WAV format tag 0x{format_tag:04x}").into()),
    };

    Ok(Spec {
        channels,
        sample_rate_hz,
        block_align,
        encoding,
        data_offset: 0,
        frames_total: 0,
    })
}

fn parse_pcm_format(
    bytes_per_sample: usize,
) -> Result<Encoding, Box<dyn std::error::Error + Send + Sync>> {
    match bytes_per_sample {
        1 => Ok(Encoding::Pcm8),
        2 => Ok(Encoding::Pcm16),
        3 => Ok(Encoding::Pcm24),
        4 => Ok(Encoding::Pcm32),
        _ => Err(format!("unsupported WAV PCM sample width ({bytes_per_sample} bytes)").into()),
    }
}

fn parse_float_format(
    bytes_per_sample: usize,
) -> Result<Encoding, Box<dyn std::error::Error + Send + Sync>> {
    match bytes_per_sample {
        4 => Ok(Encoding::Float32),
        8 => Ok(Encoding::Float64),
        _ => Err(format!("unsupported WAV float sample width ({bytes_per_sample} bytes)").into()),
    }
}

fn parse_extensible_encoding(
    fmt: &[u8],
    bytes_per_sample: usize,
    bits_per_sample: u16,
) -> Result<Encoding, Box<dyn std::error::Error + Send + Sync>> {
    if fmt.len() < 40 || le_u16(fmt, 16)? < 22 {
        return Err("unsupported WAV extensible fmt chunk".into());
    }
    let valid_bits = le_u16(fmt, 18)?;
    if valid_bits == 0 || valid_bits > bits_per_sample {
        return Err("WAV extensible valid-bits field is invalid".into());
    }
    let subformat = &fmt[24..40];
    if subformat[2..] != SUBFORMAT_TAIL {
        return Err("unsupported WAV extensible subformat GUID".into());
    }
    match u16::from_le_bytes([subformat[0], subformat[1]]) {
        WAVE_FORMAT_PCM => parse_pcm_format(bytes_per_sample),
        WAVE_FORMAT_IEEE_FLOAT => parse_float_format(bytes_per_sample),
        other => Err(format!("unsupported WAV extensible format tag 0x{other:04x}").into()),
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

fn le_u16(data: &[u8], offset: usize) -> Result<u16, Box<dyn std::error::Error + Send + Sync>> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or("WAV chunk ended unexpectedly")?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn le_u32(data: &[u8], offset: usize) -> Result<u32, Box<dyn std::error::Error + Send + Sync>> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or("WAV chunk ended unexpectedly")?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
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
