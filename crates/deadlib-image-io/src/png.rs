use crate::{Format, ImageError, ImageResult};
use crate::{Use, decode_error, key_rgba, output_buffer, output_len, rgba};
use deadlib_image::RgbaImage;
use deadlib_image::{ColorType, Image, Samples, expand_in_place, rgb_to_rgba};
use deadlib_image_png::{
    AnimationPolicy, DecodeOptions, Limits, Transparency, decode_default_reader,
};
use std::io::Read;

pub(crate) fn decode(
    input: impl Read,
    usage: Use,
    max_output_bytes: usize,
) -> ImageResult<RgbaImage> {
    let png = decode_default_reader(
        input,
        &DecodeOptions {
            animation_policy: AnimationPolicy::RecoverDefault,
            limits: Limits {
                max_output_bytes,
                ..Limits::default()
            },
            ..DecodeOptions::default()
        },
        max_output_bytes / 4,
    )
    .map_err(|error| decode_error(Format::Png, error))?;
    let Image {
        width,
        height,
        color_type,
        bit_depth,
        samples,
    } = png.image;
    let color_key = matches!(usage, Use::Texture { color_key: true });
    let mut image = match samples {
        Samples::U8(bytes) if color_type == ColorType::Rgba => rgba(width, height, bytes)?,
        Samples::U8(indices) if color_type == ColorType::Indexed => {
            let mut colors = [[0, 0, 0, 255]; 256];
            for (output, &[r, g, b]) in colors.iter_mut().zip(&png.palette) {
                *output = [r, g, b, 255];
            }
            if let Some(Transparency::Palette(alpha)) = &png.transparency {
                for (output, &alpha) in colors.iter_mut().zip(alpha) {
                    output[3] = alpha;
                }
            }
            if color_key {
                // The native palette key changes the first matching entry.
                // Duplicate RGB entries remain distinct after the key.
                for pink in [[248, 0, 248, 255], [255, 0, 255, 255]] {
                    if let Some(color) = colors.iter_mut().find(|color| **color == pink) {
                        color[3] = 0;
                    }
                }
            }
            return paint(width, height, &indices, &colors);
        }
        Samples::U8(samples) if color_type == ColorType::Grayscale => {
            let colors = gray_colors(bit_depth, png.transparency);
            paint(width, height, &samples, &colors)?
        }
        Samples::U8(mut samples) => {
            // The decoder left room for the wider raster.
            samples
                .try_reserve_exact(output_len(width, height)? - samples.len())
                .map_err(|_| ImageError::LimitExceeded)?;
            expand_color(&mut samples, color_type, png.transparency);
            rgba(width, height, samples)?
        }
        Samples::U16(samples) => {
            let mut output = output_buffer(width, height)?;
            // Gameplay texture conversion uses stb's high byte. Artwork
            // formerly passed through image's rounded full-range conversion.
            if usage == Use::Artwork {
                expand_samples(&samples, &mut output, color_type, png.transparency, |v| {
                    ((u32::from(v) + 128) / 257) as u8
                });
            } else {
                expand_samples(&samples, &mut output, color_type, png.transparency, |v| {
                    (v >> 8) as u8
                });
            }
            rgba(width, height, output)?
        }
    };
    if color_key {
        key_rgba(&mut image);
    }
    Ok(image)
}

/// Build an image from the color of every 8-bit sample.
fn paint(
    width: u32,
    height: u32,
    samples: &[u8],
    colors: &[[u8; 4]; 256],
) -> ImageResult<RgbaImage> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(output_len(width, height)? / 4)
        .map_err(|_| ImageError::LimitExceeded)?;
    let color = |v: u8| colors[usize::from(v)];
    let (groups, rest) = samples.as_chunks::<4>();
    // Four lookups per step are measurably faster than one.
    pixels.extend(groups.iter().flat_map(|group| group.map(color)));
    pixels.extend(rest.iter().copied().map(color));
    rgba(width, height, pixels.into_flattened())
}

fn gray_colors(bit_depth: u8, transparency: Option<Transparency>) -> [[u8; 4]; 256] {
    let scale = 255 / ((1usize << bit_depth) - 1);
    let mut colors = core::array::from_fn(|value| {
        let gray = (value * scale) as u8;
        [gray, gray, gray, 255]
    });
    if let Some(Transparency::Grayscale(key)) = transparency
        && let Some(color) = colors.get_mut(usize::from(key))
    {
        color[3] = 0;
    }
    colors
}

/// Widen 8-bit RGB or gray-alpha samples in place.
fn expand_color(samples: &mut Vec<u8>, color: ColorType, transparency: Option<Transparency>) {
    match (color, transparency) {
        (ColorType::Rgb, Some(Transparency::Rgb(key))) => {
            expand_in_place::<3>(samples, 0, |input, output| {
                let output = output.as_chunks_mut::<4>().0;
                for (output, &[r, g, b]) in output.iter_mut().zip(input.as_chunks::<3>().0) {
                    let clear = [r, g, b].map(u16::from) == key;
                    *output = [r, g, b, if clear { 0 } else { 255 }];
                }
            });
        }
        (ColorType::Rgb, _) => expand_in_place::<3>(samples, 0, rgb_to_rgba),
        (ColorType::GrayscaleAlpha, _) => {
            expand_in_place::<2>(samples, 0, |input, output| {
                let output = output.as_chunks_mut::<4>().0;
                for (output, &[gray, alpha]) in output.iter_mut().zip(input.as_chunks::<2>().0) {
                    let word = (u32::from(gray) * 0x01_0101) | (u32::from(alpha) << 24);
                    *output = word.to_le_bytes();
                }
            });
        }
        _ => unreachable!("other 8-bit samples are expanded separately"),
    }
}

fn expand_samples(
    samples: &[u16],
    output: &mut Vec<u8>,
    color: ColorType,
    transparency: Option<Transparency>,
    scale: impl Fn(u16) -> u8,
) {
    match (color, transparency) {
        (ColorType::Grayscale, Some(Transparency::Grayscale(key))) => {
            output.extend(samples.iter().copied().flat_map(|value| {
                let alpha = if value == key { 0 } else { 255 };
                let gray = scale(value);
                [gray, gray, gray, alpha]
            }));
        }
        (ColorType::Grayscale, _) => {
            output.extend(samples.iter().copied().flat_map(|value| {
                let gray = scale(value);
                [gray, gray, gray, 255]
            }));
        }
        (ColorType::Rgb, Some(Transparency::Rgb(key))) => {
            output.extend(samples.as_chunks::<3>().0.iter().flat_map(|&rgb| {
                let alpha = if rgb == key { 0 } else { 255 };
                let [red, green, blue] = rgb.map(&scale);
                [red, green, blue, alpha]
            }));
        }
        (ColorType::Rgb, _) => {
            output.extend(samples.as_chunks::<3>().0.iter().flat_map(|&rgb| {
                let [red, green, blue] = rgb.map(&scale);
                [red, green, blue, 255]
            }));
        }
        (ColorType::GrayscaleAlpha, _) => {
            output.extend(
                samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .flat_map(|&[gray, alpha]| {
                        let gray = scale(gray);
                        [gray, gray, gray, scale(alpha)]
                    }),
            );
        }
        (ColorType::Rgba, _) => output.extend(samples.iter().copied().map(scale)),
        (ColorType::Indexed, _) => unreachable!("indexed samples are expanded separately"),
    }
}
