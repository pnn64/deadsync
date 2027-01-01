use crate::{Format, ImageError, ImageResult};
use crate::{decode_error, output_buffer, output_len, rgba};
use deadlib_image::RgbaImage;
use deadlib_image_gif::{
    Background, Block, CompositeOptions, Compositor, DecodeOptions, Decoder, Event, Frame, Header,
    RenderedFrame,
};
use std::io::{BufRead, Cursor};

/// An animated GIF decoder with a reusable canvas and frame buffer.
pub struct GifFrames<'a> {
    input: Cursor<&'a [u8]>,
    decoder: Decoder,
    compositor: Option<Compositor>,
    dimensions: (u32, u32),
    ended: bool,
}

impl<'a> GifFrames<'a> {
    pub fn new(bytes: &'a [u8]) -> ImageResult<Self> {
        let mut input = Cursor::new(bytes);
        let mut decoder = Decoder::new(DecodeOptions {
            strict: false,
            check_bounds: false,
            ..DecodeOptions::default()
        });
        let dimensions = read_header(&mut input, &mut decoder)?;
        Ok(Self {
            input,
            decoder,
            compositor: None,
            dimensions,
            ended: false,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    /// The frame borrows the composited canvas until the next call.
    pub fn next_frame(&mut self) -> ImageResult<Option<RenderedFrame<'_>>> {
        if self.ended {
            return Ok(None);
        }
        while let Some(event) = next_event(&mut self.input, &mut self.decoder)? {
            if let Event::Block(Block::Frame(frame)) = event {
                if self.compositor.is_none() {
                    let header = self.decoder.header().expect("GIF header");
                    self.compositor = Some(
                        Compositor::with_options(
                            header,
                            CompositeOptions {
                                background: Background::Transparent,
                                ..CompositeOptions::default()
                            },
                        )
                        .map_err(gif_error)?,
                    );
                }
                let compositor = self.compositor.as_mut().expect("GIF canvas");
                let output = compositor.render(&frame).map_err(gif_error)?;
                self.decoder.recycle_frame(frame);
                return Ok(Some(output));
            }
        }
        self.ended = true;
        Ok(None)
    }
}

pub(crate) fn decode_first(input: &mut impl BufRead) -> ImageResult<RgbaImage> {
    let mut decoder = Decoder::new(DecodeOptions {
        strict: false,
        ..DecodeOptions::default()
    });
    while let Some(event) = next_event(input, &mut decoder)? {
        match event {
            Event::Header => {
                let header = decoder.header().expect("GIF header event");
                output_len(header.width.into(), header.height.into())?;
            }
            Event::Block(Block::Frame(frame)) => {
                return render_first(decoder.header().expect("GIF header"), frame);
            }
            _ => {}
        }
    }
    Err(decode_error(Format::Gif, "GIF has no frame"))
}

pub(crate) fn dimensions(input: &mut impl BufRead) -> ImageResult<(u32, u32)> {
    let mut decoder = Decoder::new(DecodeOptions {
        strict: false,
        ..DecodeOptions::default()
    });
    read_header(input, &mut decoder)
}

fn read_header(input: &mut impl BufRead, decoder: &mut Decoder) -> ImageResult<(u32, u32)> {
    if next_event(input, decoder)? == Some(Event::Header) {
        let header = decoder.header().expect("GIF header event");
        Ok((header.width.into(), header.height.into()))
    } else {
        Err(decode_error(Format::Gif, "missing GIF header"))
    }
}

fn next_event(input: &mut impl BufRead, decoder: &mut Decoder) -> ImageResult<Option<Event>> {
    loop {
        let bytes = input.fill_buf()?;
        if bytes.is_empty() {
            decoder.finish().map_err(gif_error)?;
            return Ok(None);
        }
        let progress = decoder.update(bytes).map_err(gif_error)?;
        input.consume(progress.consumed);
        match progress.event {
            Some(Event::End) => return Ok(None),
            Some(event) => return Ok(Some(event)),
            None => {}
        }
    }
}

fn gif_error(error: deadlib_image_gif::Error) -> ImageError {
    decode_error(Format::Gif, error)
}

fn expand_colors(palette: &[[u8; 3]], transparent: Option<u8>) -> [[u8; 4]; 256] {
    let mut colors = if let Some(full) = palette.first_chunk::<256>() {
        std::array::from_fn(|i| {
            let [red, green, blue] = full[i];
            [red, green, blue, 255]
        })
    } else {
        let mut table = [[0; 4]; 256];
        for (color, &[red, green, blue]) in table.iter_mut().zip(palette) {
            *color = [red, green, blue, 255];
        }
        table
    };
    if let Some(index) = transparent {
        colors[index as usize] = [0; 4];
    }
    colors
}

#[inline]
fn uniform_index(indices: &[u8]) -> Option<u8> {
    if indices.len() < 32 || indices[0] != indices[1] {
        return None;
    }
    let index = indices[0];
    let (chunks, tail) = indices.as_chunks::<16>();
    (chunks.iter().all(|chunk| *chunk == [index; 16]) && tail.iter().all(|&value| value == index))
        .then_some(index)
}

#[inline]
fn expand_row(dest: &mut [[u8; 4]], source: &[u8], colors: &[[u8; 4]; 256]) {
    if let Some(index) = uniform_index(source) {
        dest.fill(colors[usize::from(index)]);
        return;
    }
    let (src_chunks, src_tail) = source[..dest.len()].as_chunks::<4>();
    let (dst_chunks, dst_tail) = dest.as_chunks_mut::<4>();
    for (pixels, indices) in dst_chunks.iter_mut().zip(src_chunks) {
        *pixels = indices.map(|index| colors[usize::from(index)]);
    }
    for (pixel, &index) in dst_tail.iter_mut().zip(src_tail) {
        *pixel = colors[usize::from(index)];
    }
}

fn render_first(header: &Header, frame: Frame) -> ImageResult<RgbaImage> {
    let width = u32::from(header.width);
    let height = u32::from(header.height);
    let colors = expand_colors(
        frame.palette(header).unwrap_or_default(),
        frame.control.and_then(|control| control.transparent_index),
    );
    let byte_len = output_len(width, height)?;
    if frame.width == header.width && frame.height == header.height {
        let pixel_count = byte_len / 4;
        let mut pixels: Vec<[u8; 4]> = Vec::new();
        pixels
            .try_reserve_exact(pixel_count)
            .map_err(|_| ImageError::LimitExceeded)?;
        if let Some(index) = uniform_index(&frame.indices) {
            pixels.resize(pixel_count, colors[usize::from(index)]);
        } else {
            pixels.extend(
                frame
                    .indices
                    .iter()
                    .map(|&index| colors[usize::from(index)]),
            );
        }
        return rgba(width, height, pixels.into_flattened());
    }
    let mut output = output_buffer(width, height)?;
    // A texture's first frame starts on a transparent logical canvas.
    output.resize(byte_len, 0);
    let frame_w = usize::from(frame.width);
    let rows = output
        .chunks_exact_mut(width as usize * 4)
        .skip(usize::from(frame.top));
    for (row, source) in rows.zip(frame.indices.chunks_exact(frame_w)) {
        let start = usize::from(frame.left) * 4;
        let pixels = &mut row[start..].as_chunks_mut::<4>().0[..frame_w];
        expand_row(pixels, source, &colors);
    }
    rgba(width, height, output)
}
