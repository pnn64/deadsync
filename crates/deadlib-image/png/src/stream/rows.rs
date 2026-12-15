use super::{ImageKind, Row, RowSamples};
use crate::{
    Error, Image, Samples,
    codec::Header,
    reserve, scanline,
};
use deadlib_compress::zlib::{InflateWindow, Inflater, StreamStatus};

fn unpack_row(depth: u8, row: &[u8], out: &mut [u8], step: usize) {
    match depth {
        1 => scanline::unpack::<1>(row, out, step),
        2 => scanline::unpack::<2>(row, out, step),
        4 => scanline::unpack::<4>(row, out, step),
        _ => unreachable!("validated packed PNG depth"),
    }
}

#[derive(Default)]
pub(super) struct RowBuffers {
    history: Vec<u8>,
    row: Vec<u8>,
    previous: Vec<u8>,
}

pub(super) struct ImageRows {
    header: Header,
    kind: ImageKind,
    inflater: Inflater,
    window: Option<InflateWindow>,
    row: Vec<u8>,
    previous: Vec<u8>,
    native8: Vec<u8>,
    native16: Vec<u16>,
    pass: usize,
    row_index: usize,
    width: usize,
    height: usize,
    x: u32,
    y: u32,
    dx: u32,
    dy: u32,
    have: usize,
    bpp: u8,
    strict_palette: Option<u8>,
    materialize_samples: bool,
    allow_window: bool,
    uses_image_buffer: bool,
    ready: bool,
    complete: bool,
}
impl ImageRows {
    pub(super) fn new(
        header: Header,
        kind: ImageKind,
        limit: usize,
        buffers: RowBuffers,
        full_events: bool,
        strict_palette: Option<u8>,
    ) -> Result<Self, Error> {
        let expected = scanline::filtered_size(
            header.width,
            header.height,
            header.color,
            header.depth,
            header.interlaced,
        )?;
        if expected > limit || header.sample_bytes()? > limit {
            return Err(Error::LimitExceeded);
        }
        let RowBuffers {
            history,
            mut row,
            mut previous,
        } = buffers;
        // Only reuse plain rows of the same length. A different first-pass
        // capacity would change the stream's reported peak storage.
        if header.interlaced || row.len().checked_mul(header.height as usize) != Some(expected) {
            row = Vec::new();
            previous = Vec::new();
        } else if header.height == 1 {
            previous = Vec::new();
        }
        let mut rows = Self {
            header,
            kind,
            inflater: Inflater::with_history(expected, history)?,
            window: None,
            row,
            previous,
            native8: Vec::new(),
            native16: Vec::new(),
            pass: 0,
            row_index: 0,
            width: 0,
            height: 0,
            x: 0,
            y: 0,
            dx: 0,
            dy: 0,
            have: 0,
            bpp: (header.color.channels() * header.depth as usize).div_ceil(8) as u8,
            strict_palette,
            materialize_samples: header.depth != 8 && (full_events || strict_palette.is_some()),
            allow_window: !full_events && expected >= 32 * 1024,
            uses_image_buffer: false,
            ready: false,
            complete: false,
        };
        rows.start_pass()?;
        Ok(rows)
    }
    fn start_pass(&mut self) -> Result<(), Error> {
        let passes = scanline::passes(self.header.interlaced);
        while self.pass < passes.len() {
            let (x, y, dx, dy) = passes[self.pass];
            self.width = scanline::extent(self.header.width, x, dx);
            self.height = scanline::extent(self.header.height, y, dy);
            if self.width != 0 && self.height != 0 {
                self.x = x;
                self.y = y;
                self.dx = dx;
                self.dy = dy;
                self.row_index = 0;
                let bytes = scanline::row_bytes(
                    self.width,
                    self.header.color.channels(),
                    self.header.depth,
                )?
                .checked_add(1)
                .ok_or(Error::LimitExceeded)?;
                if bytes > self.row.len() {
                    let additional = bytes - self.row.len();
                    reserve(&mut self.row, additional)?;
                }
                self.row.resize(bytes, 0);
                if self.height > 1 {
                    if bytes > self.previous.len() {
                        let additional = bytes - self.previous.len();
                        reserve(&mut self.previous, additional)?;
                    }
                    self.previous.resize(bytes, 0);
                }
                return Ok(());
            }
            self.pass += 1;
        }
        self.complete = true;
        Ok(())
    }
    pub(super) fn advance(&mut self) -> Result<(), Error> {
        if self.ready {
            self.ready = false;
            self.have = 0;
            self.row_index += 1;
            if self.row_index == self.height {
                self.pass += 1;
                self.start_pass()?;
            } else {
                core::mem::swap(&mut self.row, &mut self.previous);
            }
        }
        Ok(())
    }

    /// Keep filtered rows in the final image allocation until the zlib
    /// stream is verified, then reconstruct and compact them in place.
    pub(super) fn collect_in_image(
        &mut self,
        input: &[u8],
        pos: &mut usize,
        image: &mut Image,
    ) -> Result<bool, Error> {
        let stride = self.row.len();
        if !self.uses_image_buffer {
            let input = &input[*pos..];
            if !self.allow_window
                || self.inflater.total_in() != 0
                || self.header.interlaced
                || self.header.depth != 8
                || self.strict_palette.is_some()
                || stride < 512
                || input.len() < 1024
                || !matches!((input[2] >> 1) & 3, 1 | 2)
            {
                return Ok(false);
            }
            let Samples::U8(samples) = &mut image.samples else {
                return Ok(false);
            };
            let Some(window) = InflateWindow::from_image(&mut self.inflater, samples) else {
                return Ok(false);
            };
            self.window = Some(window);
            self.uses_image_buffer = true;
            self.allow_window = false;
        }

        let window = self.window.as_mut().unwrap();
        while !self.inflater.is_done() {
            window.grow_image(&self.inflater, stride);
            let input = &input[*pos..];
            if self.have == 0
                && !self.complete
                && input.len() >= 1024
                && let Some((used, filtered)) =
                    window.process_rows(&mut self.inflater, input, stride)?
            {
                self.row_index += filtered.len() / stride;
                self.have = filtered.len() % stride;
                *pos += used;
                continue;
            }
            let len = if self.complete { 0 } else { stride - self.have };
            let (_, progress) = window.process_span(&mut self.inflater, input, len)?;
            self.have += progress.written;
            if !self.complete && self.have == stride {
                if window.filter_at(self.row_index * stride) > 4 {
                    return Err(Error::Invalid("scanline filter"));
                }
                self.have = 0;
                self.row_index += 1;
                self.complete = self.row_index == self.height;
                *pos += progress.consumed;
                continue;
            }
            if !self.complete && progress.status == StreamStatus::Done {
                return Err(Error::Invalid("image data length"));
            }
            if progress.status == StreamStatus::NeedOutput {
                return Err(Error::Invalid("extra image data"));
            }
            *pos += progress.consumed;
            break;
        }
        if self.complete && self.inflater.is_done() {
            let raw = self.window.take().unwrap().into_image();
            let limit = raw.len();
            *image = scanline::decode(
                raw,
                self.header.width,
                self.header.height,
                self.header.color,
                self.header.depth,
                false,
                limit,
            )?;
            self.uses_image_buffer = false;
        }
        Ok(true)
    }

    /// Consume compressed bytes until one complete row is ready or input ends.
    pub(super) fn feed(&mut self, input: &[u8]) -> Result<(usize, bool), Error> {
        debug_assert!(!self.ready);
        let row_bytes = self.row.len();
        let output = if self.complete {
            &mut [][..]
        } else {
            &mut self.row[self.have..]
        };
        if self.allow_window
            && input.len() >= 1024
            && output.len() >= 512
            && self.inflater.prefer_contiguous_output()
        {
            self.allow_window = false;
            // Later Adam7 passes can have a wider scanline than this pass.
            let max_row = if self.header.interlaced {
                let width = scanline::passes(true)
                    .iter()
                    .filter(|pass| pass.1 < self.header.height)
                    .map(|&(x, _, dx, _)| scanline::extent(self.header.width, x, dx))
                    .max()
                    .unwrap_or(self.width);
                scanline::row_bytes(width, self.header.color.channels(), self.header.depth)?
                    .checked_add(1)
                    .ok_or(Error::LimitExceeded)?
            } else {
                row_bytes
            };
            self.window = Some(InflateWindow::new(&mut self.inflater, max_row)?);
        }
        let progress = if let Some(window) = &mut self.window {
            window.process(&mut self.inflater, input, output)?
        } else {
            self.inflater.process(input, output)?
        };
        self.have += progress.written;
        if !self.complete && self.have == self.row.len() {
            let filter = self.row[0];
            if filter != 0 {
                let bpp = usize::from(self.bpp);
                if self.row.len() == bpp + 1 {
                    // With no left pixel, Paeth uses the pixel above.
                    match filter {
                        1 => {}
                        2..=4 => {
                            if self.row_index != 0 {
                                let shift = u8::from(filter == 3);
                                for (value, &above) in
                                    self.row[1..].iter_mut().zip(&self.previous[1..])
                                {
                                    *value = value.wrapping_add(above >> shift);
                                }
                            }
                        }
                        _ => return Err(Error::Invalid("scanline filter")),
                    }
                } else if self.row_index == 0 {
                    scanline::unfilter_first(&mut self.row[1..], bpp, filter)?;
                } else {
                    scanline::unfilter(&mut self.row[1..], &self.previous[1..], bpp, filter)?;
                }
            }
            let depth = self.header.depth;
            if self.materialize_samples {
                if depth == 16 {
                    let count = self.width * self.header.color.channels();
                    self.native16.clear();
                    reserve(&mut self.native16, count)?;
                    self.native16.extend(
                        self.row[1..]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .copied()
                            .map(u16::from_be_bytes),
                    );
                } else {
                    let additional = self.width.saturating_sub(self.native8.len());
                    reserve(&mut self.native8, additional)?;
                    self.native8.resize(self.width, 0);
                    unpack_row(depth, &self.row[1..], &mut self.native8, 1);
                }
            }
            if let Some(palette) = self.strict_palette {
                let values = if depth == 8 {
                    &self.row[1..]
                } else {
                    &self.native8
                };
                if crate::codec::indices_outside_palette(values, usize::from(palette), depth) {
                    return Err(Error::Invalid("palette index outside PLTE"));
                }
            }
            self.ready = true;
            return Ok((progress.consumed, true));
        }
        if progress.status == StreamStatus::Done && !self.complete {
            return Err(Error::Invalid("image data length"));
        }
        if progress.status == StreamStatus::NeedOutput {
            return Err(Error::Invalid("extra image data"));
        }
        Ok((progress.consumed, false))
    }
    pub(super) fn copy_into(&self, image: &mut Image) -> Result<(), Error> {
        if let Samples::U8(out) = &mut image.samples {
            let depth = self.header.depth;
            debug_assert!(depth <= 8);
            let packed = depth < 8 && self.native8.is_empty();
            let row = if depth == 8 || packed {
                &self.row[1..]
            } else {
                &self.native8
            };
            if !self.header.interlaced && !packed {
                out.extend_from_slice(row);
                return Ok(());
            }
            let channels = self.header.color.channels();
            let stride = self.header.width as usize * channels;
            let y = self.y as usize + self.row_index * self.dy as usize;
            let start = y * stride + self.x as usize * channels;
            let end = (y + 1) * stride;
            if !self.header.interlaced {
                out.resize(end, 0);
            }
            let dst = &mut out[start..end];
            let step = self.dx as usize;
            if packed {
                unpack_row(depth, row, dst, step);
            } else if step == 1 {
                dst.copy_from_slice(row);
            } else {
                match channels {
                    1 => scanline::scatter::<_, 1>(row, dst, step),
                    2 => scanline::scatter::<_, 2>(row, dst, step),
                    3 => scanline::scatter::<_, 3>(row, dst, step),
                    _ => scanline::scatter::<_, 4>(row, dst, step),
                }
            }
            return Ok(());
        }
        let Samples::U16(out) = &mut image.samples else {
            return Err(Error::Invalid("row sample representation"));
        };
        let words = self.row[1..].as_chunks::<2>().0;
        if !self.header.interlaced {
            out.extend(words.iter().copied().map(u16::from_be_bytes));
            return Ok(());
        }
        let channels = self.header.color.channels();
        let y = self.y as usize + self.row_index * self.dy as usize;
        let start = (y * self.header.width as usize + self.x as usize) * channels;
        let out = &mut out[start..];
        let step = self.dx as usize;
        if step == 1 {
            for (out, &word) in out.iter_mut().zip(words) {
                *out = u16::from_be_bytes(word);
            }
        } else {
            match channels {
                1 => scanline::scatter_words::<1>(words, out, step),
                2 => scanline::scatter_words::<2>(words, out, step),
                3 => scanline::scatter_words::<3>(words, out, step),
                _ => scanline::scatter_words::<4>(words, out, step),
            }
        }
        Ok(())
    }
    pub(super) fn row(&self) -> Row<'_> {
        let samples = if self.header.depth == 16 {
            RowSamples::U16(&self.native16)
        } else if self.header.depth == 8 {
            RowSamples::U8(&self.row[1..])
        } else {
            RowSamples::U8(&self.native8)
        };
        Row {
            image: self.kind,
            pass: if self.header.interlaced {
                (self.pass + 1) as u8
            } else {
                0
            },
            x: self.x,
            y: self.y + self.row_index as u32 * self.dy,
            x_step: self.dx,
            width: self.width as u32,
            samples,
        }
    }
    pub(super) fn stored_remaining(&self) -> usize {
        self.inflater.stored_remaining()
    }
    pub(super) fn is_done(&self) -> bool {
        self.inflater.is_done()
    }
    pub(super) fn finish(self) -> Result<(ImageKind, RowBuffers), Error> {
        debug_assert!(!self.ready);
        self.inflater.finish()?;
        if !self.complete {
            return Err(Error::Invalid("image data length"));
        }
        let mut buffers = RowBuffers {
            history: if let Some(window) = self.window {
                window.into_history(self.inflater.total_out())
            } else {
                self.inflater.into_history()
            },
            ..RowBuffers::default()
        };
        if !self.header.interlaced {
            buffers.row = self.row;
            buffers.previous = self.previous;
        }
        Ok((self.kind, buffers))
    }
    pub(super) fn buffers_can_grow(&self) -> bool {
        // A pass can grow the filter rows at setup and the native rows when
        // its first row finishes. Later rows only overwrite or swap buffers.
        self.row_index == 0
    }
    pub(super) fn memory_bytes(&self) -> usize {
        self.inflater.working_memory_bytes()
            + self.window.as_ref().map_or(0, InflateWindow::memory_bytes)
            + self.row.capacity()
            + self.previous.capacity()
            + self.native8.capacity()
            + self.native16.capacity() * 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ColorType,
        zlib::{Compression, compress},
    };

    #[cfg(feature = "reference-tests")]
    #[test]
    fn adam7_window_keeps_history_across_passes_with_wider_rows() {
        use std::io::Write;

        let header = Header {
            width: 3073,
            height: 17,
            color: ColorType::Rgb,
            depth: 16,
            interlaced: true,
        };
        let width = header.width as usize;
        let height = header.height as usize;
        let mut samples = vec![0u16; width * height * 3];
        let mut filtered = Vec::new();
        let mut random = 0x452f_75a3u32;
        for &(x, y, dx, dy) in scanline::passes(true) {
            for row in (y as usize..height).step_by(dy as usize) {
                filtered.push(0);
                for col in (x as usize..width).step_by(dx as usize) {
                    for channel in 0..3 {
                        random ^= random << 13;
                        random ^= random >> 17;
                        random ^= random << 5;
                        let word = (random as u16) & 0x0f0f;
                        filtered.extend_from_slice(&word.to_be_bytes());
                        samples[(row * width + col) * 3 + channel] = word;
                    }
                }
            }
        }
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        encoder.write_all(&filtered).unwrap();
        let compressed = encoder.finish().unwrap();
        let mut rows = ImageRows::new(
            header,
            ImageKind::Default,
            filtered.len(),
            RowBuffers::default(),
            false,
            None,
        )
        .unwrap();
        let mut image = Image {
            width: header.width,
            height: header.height,
            color_type: header.color,
            bit_depth: header.depth,
            samples: Samples::U16(vec![0; samples.len()]),
        };
        let mut offset = 0;
        let mut used_window_in_first_pass = false;
        while !rows.is_done() {
            let end = compressed.len().min(offset + 8192);
            let (used, ready) = rows.feed(&compressed[offset..end]).unwrap();
            assert!(used != 0 || ready || rows.is_done());
            offset += used;
            used_window_in_first_pass |= rows.pass == 0 && rows.window.is_some();
            if ready {
                rows.copy_into(&mut image).unwrap();
                rows.advance().unwrap();
            }
        }
        assert!(used_window_in_first_pass);
        assert_eq!(offset, compressed.len());
        assert_eq!(image.samples, Samples::U16(samples));
        rows.finish().unwrap();
    }

    #[test]
    fn reused_row_storage_matches_fresh_rows_and_capacities() {
        let mut buffers = RowBuffers::default();
        let shapes = [
            (17, 3, 8, false),
            (17, 1, 8, false),
            (17, 5, 8, false),
            (29, 3, 8, false),
            (29, 3, 8, true),
            (29, 3, 8, false),
            (17, 3, 4, false),
            (18, 2, 4, false),
            (29, 3, 16, true),
        ];
        for (frame, (width, height, depth, interlaced)) in shapes.into_iter().enumerate() {
            let header = Header {
                width,
                height,
                color: ColorType::Grayscale,
                depth,
                interlaced,
            };
            let mut filtered = Vec::new();
            for &(x, y, dx, dy) in scanline::passes(interlaced) {
                let width = scanline::extent(width, x, dx);
                if width == 0 {
                    continue;
                }
                let bytes = scanline::row_bytes(width, 1, depth).unwrap();
                for row in 0..scanline::extent(height, y, dy) {
                    filtered.push(2);
                    filtered.resize(filtered.len() + bytes, (frame + row + 1) as u8);
                }
            }
            let encoded = compress(&filtered, Compression::Fast).unwrap();
            let kind = ImageKind::AnimationFrame(frame as u32);
            let mut reused = ImageRows::new(header, kind, 65536, buffers, true, None).unwrap();
            let mut fresh =
                ImageRows::new(header, kind, 65536, RowBuffers::default(), true, None).unwrap();
            let mut remaining = encoded.as_slice();
            loop {
                let before = reused.memory_bytes();
                reused.advance().unwrap();
                fresh.advance().unwrap();
                assert_eq!(reused.memory_bytes(), fresh.memory_bytes());
                let (used, ready) = reused.feed(remaining).unwrap();
                assert_eq!((used, ready), fresh.feed(remaining).unwrap());
                assert_eq!(reused.memory_bytes(), fresh.memory_bytes());
                if !reused.buffers_can_grow() {
                    assert_eq!(reused.memory_bytes(), before);
                }
                remaining = &remaining[used..];
                if ready {
                    assert_eq!(reused.row(), fresh.row());
                } else {
                    assert!(reused.is_done());
                    assert!(fresh.is_done());
                    assert!(remaining.is_empty());
                    break;
                }
            }
            buffers = reused.finish().unwrap().1;
        }
    }
}
