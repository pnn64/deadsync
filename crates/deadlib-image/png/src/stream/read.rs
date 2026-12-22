use super::{DecodeEvent, DecodeStatus, ImageInfo, ImageKind, StreamDecoder};
use crate::{Animation, DecodeOptions, Error, Frame, Image, Png, Samples, reserve};
use std::io::Read;

fn allocate(info: ImageInfo, filtered_limit: usize, rgba_room: bool) -> Result<Image, Error> {
    let count = (info.width as usize)
        .checked_mul(info.height as usize)
        .and_then(|n| n.checked_mul(info.color_type.channels()))
        .ok_or(Error::LimitExceeded)?;
    let samples = if info.bit_depth == 16 {
        let mut v = Vec::new();
        reserve(&mut v, count)?;
        if info.interlaced {
            v.resize(count, 0);
        }
        Samples::U16(v)
    } else {
        let mut v = Vec::new();
        let capacity = if !info.interlaced
            && info.bit_depth == 8
            && info.width as usize * info.color_type.channels() >= 511
        {
            count
                .checked_add(info.height as usize)
                .filter(|size| (32 * 1024..=filtered_limit).contains(size))
                .unwrap_or(count)
        } else {
            count
        };
        // The room only saves the caller an allocation: do without it when
        // there is not enough memory for more than the native samples. One
        // byte per pixel is cheaper to widen into a second raster.
        let room = (info.width as usize * info.height as usize)
            .checked_mul(4)
            .filter(|_| rgba_room && matches!(info.color_type.channels(), 2 | 3));
        if room.is_none_or(|room| v.try_reserve_exact(room).is_err()) {
            reserve(&mut v, capacity)?;
        }
        if info.interlaced {
            v.resize(count, 0);
        }
        Samples::U8(v)
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        color_type: info.color_type,
        bit_depth: info.bit_depth,
        samples,
    })
}

pub(super) fn row_image(png: &mut Png, kind: ImageKind) -> Result<&mut Image, Error> {
    match kind {
        ImageKind::Default => Ok(&mut png.image),
        ImageKind::AnimationFrame(index) => png
            .animation
            .as_mut()
            .and_then(|a| a.frames.get_mut(index as usize))
            .and_then(|f| f.image.as_mut())
            .ok_or(Error::Invalid("missing frame image")),
    }
}

fn collect(
    png: &mut Option<Png>,
    decoder: &mut StreamDecoder,
    filtered_limit: usize,
    rgba_room: bool,
) -> Result<(), Error> {
    let event = decoder
        .event()
        .ok_or(Error::Invalid("missing decode event"))?;
    if let DecodeEvent::Header(info) = event {
        let mut out = Png::new(allocate(info, filtered_limit, rgba_room)?);
        out.interlaced = info.interlaced;
        *png = Some(out);
        return Ok(());
    }
    let png = png.as_mut().ok_or(Error::Invalid("missing IHDR"))?;
    match event {
        DecodeEvent::Header(_) => unreachable!(),
        DecodeEvent::Metadata { .. } => {
            reserve(&mut png.ancillary, 1)?;
            png.ancillary.push(
                decoder
                    .owned_ancillary()
                    .ok_or(Error::Invalid("missing decode event"))?,
            );
        }
        DecodeEvent::Animation { plays, .. } => {
            png.animation = Some(Animation {
                plays,
                default_is_frame: false,
                frames: Vec::new(),
            })
        }
        DecodeEvent::AnimationError(error) => {
            png.animation = None;
            png.animation_error = Some(error.clone());
        }
        DecodeEvent::FrameControl {
            index,
            control,
            uses_default_image,
        } => {
            let info = ImageInfo {
                width: control.width,
                height: control.height,
                color_type: png.image.color_type,
                bit_depth: png.image.bit_depth,
                interlaced: png.interlaced,
            };
            let image = if uses_default_image {
                None
            } else {
                Some(allocate(info, 0, false)?)
            };
            let animation = png
                .animation
                .as_mut()
                .ok_or(Error::Invalid("missing acTL"))?;
            if animation.frames.len() != index as usize {
                return Err(Error::Invalid("frame index"));
            }
            animation.default_is_frame |= uses_default_image;
            reserve(&mut animation.frames, 1)?;
            animation.frames.push(Frame { control, image });
        }
        DecodeEvent::Row(_) => return Err(Error::Invalid("missing image decoder")),
        DecodeEvent::Palette(_) | DecodeEvent::Transparency(_) | DecodeEvent::ImageEnd(_) => (),
    }
    Ok(())
}

fn read(reader: &mut impl Read, bytes: &mut [u8]) -> Result<usize, Error> {
    loop {
        match reader.read(bytes) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Ok(n) if n > bytes.len() => {
                return Err(Error::Io("reader returned invalid byte count".into()));
            }
            result => return result.map_err(Into::into),
        }
    }
}

/// Decode a complete PNG from a possibly short-reading source. Retains only
/// final native samples/metadata, a small input buffer, and the row pipeline.
/// Plain 8-bit images can also hold a filter byte per row in their sample
/// allocation until reconstruction.
/// Like `decode`, rejects bytes after IEND. Use `StreamDecoder` for prefix parsing
/// or to consume rows without retaining complete images and animation frames.
pub fn decode_reader(mut reader: impl Read, options: &DecodeOptions) -> Result<Png, Error> {
    decode_from(&mut reader, options, None)
}

/// Decode the default image, without retaining ancillary data or reading APNG frames.
/// The default image's complete IDAT stream and chunk checksums are verified.
/// `max_pixels` bounds the raster before allocating native samples.
/// 8-bit RGB and gray-alpha samples come with capacity for four bytes per
/// pixel, so that a caller can widen them to RGBA8 in place.
pub fn decode_default_reader(
    mut reader: impl Read,
    options: &DecodeOptions,
    max_pixels: usize,
) -> Result<Png, Error> {
    decode_from(&mut reader, options, Some(max_pixels))
}

fn decode_from(
    reader: &mut impl Read,
    options: &DecodeOptions,
    default_limit: Option<usize>,
) -> Result<Png, Error> {
    let mut decoder = StreamDecoder::for_reader(*options);
    let mut png = None;
    let mut input = [0; 8192];
    let (mut pos, mut end) = (0, 0);
    let default_verified = loop {
        let progress = decoder.process_into(&input[pos..end], png.as_mut())?;
        pos += progress.consumed;
        match progress.status {
            DecodeStatus::Event => match decoder.event() {
                Some(DecodeEvent::ImageEnd(ImageKind::Default)) if default_limit.is_some() => {
                    break true;
                }
                Some(DecodeEvent::Header(info)) => {
                    if default_limit.is_some_and(|max_pixels| {
                        u64::from(info.width) * u64::from(info.height) > max_pixels as u64
                    }) {
                        return Err(Error::LimitExceeded);
                    }
                    let rgba_room = default_limit.is_some();
                    collect(
                        &mut png,
                        &mut decoder,
                        options.limits.max_output_bytes,
                        rgba_room,
                    )?;
                }
                _ if default_limit.is_none() => {
                    collect(
                        &mut png,
                        &mut decoder,
                        options.limits.max_output_bytes,
                        false,
                    )?;
                }
                _ => (),
            },
            DecodeStatus::NeedInput => {
                if pos != end {
                    return Err(Error::Invalid("decoder input progress"));
                }
                end = read(reader, &mut input)?;
                pos = 0;
                if end == 0 {
                    break false;
                }
            }
            DecodeStatus::Done => {
                if pos != end || read(reader, &mut [0; 1])? != 0 {
                    return Err(Error::Invalid("data after IEND"));
                }
                break false;
            }
        }
    };
    if !default_verified {
        decoder.finish()?;
    }
    let mut png = png.ok_or(Error::Invalid("missing IHDR"))?;
    (png.palette, png.transparency) = decoder.take_palette_and_transparency();
    Ok(png)
}
