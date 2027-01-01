use crate::{
    Error,
    decode::{interlace_rows, validate_text},
    lzw,
    model::*,
};
use std::io::Write;

#[derive(Clone, Debug)]
pub struct EncodeOptions {
    /// 1..=255, useful for exercising streaming and sub-block boundaries.
    pub image_sub_block_size: u8,
}
impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            image_sub_block_size: 255,
        }
    }
}

/// Incremental writer. Input frames are already indexed; no quantization,
/// palette remapping or RGBA conversion ever happens. `finish` writes a trailer.
pub struct Encoder<W: Write> {
    output: EncoderOutput<W>,
    header: Header,
}
impl<W: Write> Encoder<W> {
    pub fn new(writer: W, header: Header, options: EncodeOptions) -> Result<Self, Error> {
        validate_header(&header, &options)?;
        let mut output = EncoderOutput::new(writer, options);
        output.write_header(&header)?;
        Ok(Self { output, header })
    }
    pub fn write_block(&mut self, block: &Block) -> Result<(), Error> {
        self.output.write_block(&self.header, block)
    }
    pub fn finish(mut self) -> Result<W, Error> {
        self.output.write_trailer()?;
        Ok(self.output.writer)
    }
}

struct EncoderOutput<W: Write> {
    writer: W,
    options: EncodeOptions,
    failed: bool,
}
impl<W: Write> EncoderOutput<W> {
    fn new(writer: W, options: EncodeOptions) -> Self {
        Self {
            writer,
            options,
            failed: false,
        }
    }
    fn write_header(&mut self, header: &Header) -> Result<(), Error> {
        let writer = &mut self.writer;
        let sig = match header.version {
            Version::Gif87a => b"GIF87a",
            Version::Gif89a => b"GIF89a",
        };
        let [w0, w1] = header.width.to_le_bytes();
        let [h0, h1] = header.height.to_le_bytes();
        let size = header
            .global_palette
            .as_ref()
            .map_or(0, |p| (p.len().ilog2() - 1) as u8);
        let packed = u8::from(header.global_palette.is_some()) << 7
            | (header.color_resolution - 1) << 4
            | u8::from(header.sorted) << 3
            | size;
        writer.write_all(&[
            sig[0],
            sig[1],
            sig[2],
            sig[3],
            sig[4],
            sig[5],
            w0,
            w1,
            h0,
            h1,
            packed,
            header.background_index,
            header.pixel_aspect_ratio,
        ])?;
        if let Some(p) = &header.global_palette {
            writer.write_all(p.as_flattened())?;
        }
        Ok(())
    }
    fn write_block(&mut self, header: &Header, block: &Block) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Invalid("encoder is failed"));
        }
        let result = match block {
            Block::Frame(f) => self.frame(header, f),
            Block::Extension(e) => self.extension(header, e),
        };
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn write_trailer(&mut self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Invalid("encoder is failed"));
        }
        self.writer.write_all(&[0x3b])?;
        Ok(())
    }
    fn require89(version: Version) -> Result<(), Error> {
        if version == Version::Gif87a {
            Err(Error::Invalid("GIF89a block in GIF87a stream"))
        } else {
            Ok(())
        }
    }
    fn control(&mut self, version: Version, control: Option<GraphicControl>) -> Result<(), Error> {
        if let Some(c) = control {
            Self::require89(version)?;
            self.writer.write_all(&[
                0x21,
                0xf9,
                4,
                (c.disposal as u8) << 2
                    | u8::from(c.user_input) << 1
                    | u8::from(c.transparent_index.is_some()),
                c.delay as u8,
                (c.delay >> 8) as u8,
                c.transparent_index.unwrap_or(0),
                0,
            ])?;
        }
        Ok(())
    }
    fn frame(&mut self, header: &Header, f: &Frame) -> Result<(), Error> {
        let (index_bits, repeated) = f.validate::<true>(
            (header.width, header.height),
            header.global_palette.as_ref().map(Vec::len),
            true,
        )?;
        if f.sorted || f.control.is_some() {
            Self::require89(header.version)?;
        }
        // Derive the minimum from actual indices; unused palette colors need
        // not increase the code width. No indices or palette entries change.
        let minimum = (8 - index_bits.leading_zeros() as u8).max(2);
        self.control(header.version, f.control)?;
        let [l0, l1] = f.left.to_le_bytes();
        let [t0, t1] = f.top.to_le_bytes();
        let [w0, w1] = f.width.to_le_bytes();
        let [h0, h1] = f.height.to_le_bytes();
        let size = f
            .local_palette
            .as_ref()
            .map_or(0, |p| (p.len().ilog2() - 1) as u8);
        let packed = u8::from(f.local_palette.is_some()) << 7
            | u8::from(f.interlaced) << 6
            | u8::from(f.sorted) << 5
            | size;
        if let Some(p) = &f.local_palette {
            self.writer
                .write_all(&[0x2c, l0, l1, t0, t1, w0, w1, h0, h1, packed])?;
            self.writer.write_all(p.as_flattened())?;
            self.writer.write_all(&[minimum])?;
        } else {
            self.writer
                .write_all(&[0x2c, l0, l1, t0, t1, w0, w1, h0, h1, packed, minimum])?;
        }
        let block_size = self.options.image_sub_block_size;
        if block_size == 255 {
            let mut sink = SubBlock255::new(&mut self.writer);
            if f.interlaced {
                let w = f.width as usize;
                let rows = interlace_rows(f.height as usize).map(|y| {
                    let start = y * w;
                    &f.indices[start..start + w]
                });
                lzw::Encoder::encode_rows(rows, &f.indices, minimum, repeated, &mut sink)?;
            } else {
                lzw::Encoder::encode_rows(
                    std::iter::once(f.indices.as_slice()),
                    &f.indices,
                    minimum,
                    repeated,
                    &mut sink,
                )?;
            }
            return sink.finish();
        }
        self.frame_custom_sub_blocks(f, minimum, repeated, block_size)
    }
    #[cold]
    #[inline(never)]
    fn frame_custom_sub_blocks(
        &mut self,
        f: &Frame,
        minimum: u8,
        repeated: Option<u8>,
        size: u8,
    ) -> Result<(), Error> {
        let capacity = usize::from(size);
        // Pad for whole-word stores and for loading the tail after a drain.
        let mut buffer = [0; 255 + 2 * size_of::<u64>()];
        let writer = &mut self.writer;
        let mut filled = 0;
        let mut emit = |bits: u64, count: usize| {
            let bytes = bits.to_le_bytes();
            if capacity == 1 {
                for byte in bytes[..count].as_chunks::<1>().0 {
                    writer.write_all(&[1, byte[0]])?;
                }
                return Ok(());
            }
            if capacity == 2 {
                let prefix = if filled == 0 { 0 } else { u64::from(buffer[0]) };
                let bytes = (prefix | (bits << (filled * 8))).to_le_bytes();
                let (pairs, tail) = bytes[..filled + count].as_chunks::<2>();
                for pair in pairs {
                    writer.write_all(&[2, pair[0], pair[1]])?;
                }
                if let [byte] = tail {
                    buffer[0] = *byte;
                }
                filled = tail.len();
                return Ok(());
            }
            buffer[filled..filled + size_of::<u64>()].copy_from_slice(&bytes);
            filled += count;
            if filled >= capacity {
                let mut written = 0;
                loop {
                    let end = written + capacity;
                    writer.write_all(&[size])?;
                    writer.write_all(&buffer[written..end])?;
                    written = end;
                    if filled - written < capacity {
                        break;
                    }
                }
                let tail = *buffer[written..].first_chunk::<8>().unwrap();
                buffer[..8].copy_from_slice(&tail);
                filled -= written;
            }
            Ok(())
        };
        let mut sink =
            lzw::DynSink::new(&mut emit as &mut dyn FnMut(u64, usize) -> Result<(), Error>);
        if f.interlaced {
            let w = f.width as usize;
            let rows = interlace_rows(f.height as usize).map(|y| {
                let start = y * w;
                &f.indices[start..start + w]
            });
            lzw::Encoder::encode_rows(rows, &f.indices, minimum, repeated, &mut sink)?;
        } else {
            lzw::Encoder::encode_rows(
                std::iter::once(f.indices.as_slice()),
                &f.indices,
                minimum,
                repeated,
                &mut sink,
            )?;
        }
        if filled != 0 {
            writer.write_all(&[filled as u8])?;
            writer.write_all(&buffer[..filled])?;
        }
        writer.write_all(&[0])?;
        Ok(())
    }
    fn extension(&mut self, header: &Header, extension: &Extension) -> Result<(), Error> {
        // Validate all data before writing any part of this extension.
        let data = match extension {
            Extension::Comment(data)
            | Extension::Application { data, .. }
            | Extension::Unknown { data, .. } => data,
            Extension::PlainText(text) => &text.data,
        };
        if data.iter().any(|p| p.is_empty() || p.len() > 255) {
            return Err(Error::Invalid("extension sub-block size"));
        }
        match extension {
            Extension::Comment(_) => {
                Self::require89(header.version)?;
                self.writer.write_all(&[0x21, 0xfe])?;
            }
            Extension::Application {
                identifier,
                authentication,
                ..
            } => {
                Self::require89(header.version)?;
                self.writer.write_all(&[0x21, 0xff, 11])?;
                self.writer.write_all(identifier)?;
                self.writer.write_all(authentication)?;
            }
            Extension::PlainText(text) => {
                Self::require89(header.version)?;
                validate_text(
                    text,
                    (header.width, header.height),
                    header.global_palette.as_ref().map(Vec::len),
                    true,
                )?;
                self.control(header.version, text.control)?;
                self.writer.write_all(&[0x21, 1, 12])?;
                for n in [text.left, text.top, text.width, text.height] {
                    self.writer.write_all(&n.to_le_bytes())?;
                }
                self.writer.write_all(&[
                    text.cell_width,
                    text.cell_height,
                    text.foreground_index,
                    text.background_index,
                ])?;
            }
            Extension::Unknown { label, control, .. } => {
                if matches!(label, 0xf9 | 0xfe | 0xff | 1) {
                    return Err(Error::Invalid("known extension represented as unknown"));
                }
                if control.is_some() && !is_graphic_label(*label) {
                    return Err(Error::Invalid("graphic control on non-graphic extension"));
                }
                self.control(header.version, *control)?;
                self.writer.write_all(&[0x21, *label])?;
            }
        }
        for part in data {
            self.writer.write_all(&[part.len() as u8])?;
            self.writer.write_all(part)?;
        }
        self.writer.write_all(&[0])?;
        Ok(())
    }
}
struct SubBlock255<'a, W: Write> {
    writer: &'a mut W,
    // Byte 0 holds the sub-block length (255 during streaming); payload bytes
    // live at 1..256 with 8 bytes of staging/overflow at 256..264.
    buf: [u8; 264],
    filled: u8,
}

impl<'a, W: Write> SubBlock255<'a, W> {
    #[inline]
    fn new(writer: &'a mut W) -> Self {
        let mut buf = [0u8; 264];
        buf[0] = 255;
        Self {
            writer,
            buf,
            filled: 1,
        }
    }

    #[cold]
    #[inline(never)]
    fn flush_full(&mut self, next: usize) -> Result<(), Error> {
        self.writer.write_all(&self.buf[..256])?;
        let tail = *self.buf[256..].first_chunk::<8>().unwrap();
        self.buf[1..9].copy_from_slice(&tail);
        self.filled = (next - 255) as u8;
        Ok(())
    }

    #[inline]
    fn finish(mut self) -> Result<(), Error> {
        let payload_len = usize::from(self.filled) - 1;
        if payload_len != 0 {
            self.buf[0] = payload_len as u8;
            self.buf[1 + payload_len] = 0;
            self.writer.write_all(&self.buf[..payload_len + 2])?;
        } else {
            self.writer.write_all(&[0])?;
        }
        Ok(())
    }
}

impl<W: Write> lzw::BitSink for SubBlock255<'_, W> {
    #[inline(always)]
    fn write_chunk(&mut self, bits: u64) -> Result<(), Error> {
        let pos = usize::from(self.filled);
        self.buf[pos..pos + 8].copy_from_slice(&bits.to_le_bytes());
        let next = pos + 6;
        if next >= 256 {
            self.flush_full(next)
        } else {
            self.filled = next as u8;
            Ok(())
        }
    }

    #[inline(never)]
    fn write_tail(&mut self, bits: u64, count: usize) -> Result<(), Error> {
        let pos = usize::from(self.filled);
        self.buf[pos..pos + 8].copy_from_slice(&bits.to_le_bytes());
        let next = pos + count;
        if next >= 256 {
            self.flush_full(next)
        } else {
            self.filled = next as u8;
            Ok(())
        }
    }
}

fn validate_header(header: &Header, options: &EncodeOptions) -> Result<(), Error> {
    header.validate()?;
    if options.image_sub_block_size == 0 {
        return Err(Error::Invalid("zero image sub-block size"));
    }
    if header.version == Version::Gif87a && (header.sorted || header.pixel_aspect_ratio != 0) {
        return Err(Error::Invalid("GIF89a fields in GIF87a header"));
    }
    Ok(())
}

pub fn encode(gif: &Gif, options: &EncodeOptions) -> Result<Vec<u8>, Error> {
    validate_header(&gif.header, options)?;
    let palette_bytes = gif
        .header
        .global_palette
        .as_ref()
        .map_or(0, |p| p.len() * 3);
    let header_bytes = 13 + palette_bytes;
    let capacity = if gif.blocks.is_empty() {
        header_bytes + 1
    } else {
        // Match the capacity reached by the header's separate Vec writes so
        // that later payloads keep their existing growth pattern.
        header_bytes.max(if palette_bytes == 0 { 16 } else { 32 })
    };
    encode_validated(gif, options, Vec::with_capacity(capacity))
}
pub fn encode_into<W: Write>(gif: &Gif, options: &EncodeOptions, writer: W) -> Result<W, Error> {
    validate_header(&gif.header, options)?;
    encode_validated(gif, options, writer)
}
fn encode_validated<W: Write>(gif: &Gif, options: &EncodeOptions, writer: W) -> Result<W, Error> {
    let mut encoder = EncoderOutput::new(writer, options.clone());
    encoder.write_header(&gif.header)?;
    for block in &gif.blocks {
        encoder.write_block(&gif.header, block)?;
    }
    encoder.write_trailer()?;
    Ok(encoder.writer)
}
