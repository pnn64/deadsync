use super::*;
use deadlib_image::{ColorType, Image};
use deadlib_image_png::{Png, Transparency};

#[test]
fn default_png_decodes_from_a_nonseekable_reader() {
    let pixels = [255, 0, 255, 255, 12, 34, 56, 78];
    let mut encoded = Vec::new();
    deadlib_image_png::encode_rgba8_writer(2, 1, &pixels, &Default::default(), &mut encoded)
        .unwrap();
    let mut input = encoded.as_slice();
    assert_eq!(file_format(&mut input, None).unwrap(), Format::Png);
    let decoded = decode_reader(&mut input, Format::Png, Use::Artwork, None).unwrap();
    assert_eq!(decoded.dimensions(), (2, 1));
    assert_eq!(decoded.as_ref(), &pixels);
}

#[test]
fn png_limits_bound_the_expanded_rgba_raster() {
    let image = Image {
        width: 3,
        height: 1,
        color_type: ColorType::Grayscale,
        bit_depth: 8,
        samples: Samples::U8(vec![11, 22, 33]),
    };
    let encoded =
        deadlib_image_png::encode(&deadlib_image_png::Png::new(image), &Default::default())
            .unwrap();
    let limits = Limits {
        max_width: 3,
        max_height: 1,
        max_bytes: 11,
    };
    assert!(matches!(
        load_with_limits(&encoded, limits),
        Err(ImageError::LimitExceeded)
    ));
}

#[test]
fn key_preserves_edges_alpha_and_trailing_storage() {
    for width in [0, 1, 3, 17, 64] {
        for height in [0, 1, 2, 7] {
            for off_pink in [false, true] {
                let palette = [
                    [255, 0, 255, 255],
                    [248, 0, 248, 255],
                    [255, 0, 255, 254],
                    [248, 0, 248, 0],
                    [12, 34, 56, 78],
                ];
                let mut image = RgbaImage::from_fn(width, height, |x, y| {
                    deadlib_image::Rgba(palette[((x + y * width) % 5) as usize])
                });
                if off_pink && width > 0 && height > 0 {
                    image.put_pixel(width - 1, height - 1, deadlib_image::Rgba(palette[1]));
                }
                let uses_off_pink = image
                    .enumerate_pixels()
                    .any(|(_, y, p)| (y == 0 || y + 1 == height) && p.0 == palette[1]);
                let key = palette[usize::from(uses_off_pink)];
                let expected: Vec<_> = image
                    .pixels()
                    .flat_map(|p| if p.0 == key { [0; 4] } else { p.0 })
                    .chain([99; 12])
                    .collect();
                let mut bytes = image.into_raw();
                bytes.extend([99; 12]);
                let mut image = RgbaImage::from_raw(width, height, bytes).unwrap();
                key_rgba(&mut image);
                assert_eq!(image.into_raw(), expected);
            }
        }
    }
}

#[test]
fn png_layouts_expand_to_rgba8() {
    use ColorType::{Grayscale, GrayscaleAlpha, Rgb};
    for (color_type, bit_depth) in [
        (Grayscale, 1),
        (Grayscale, 2),
        (Grayscale, 4),
        (Grayscale, 8),
        (GrayscaleAlpha, 8),
        (Rgb, 8),
    ] {
        let channels = color_type.channels();
        // Sizes around the in-place steps, and rows long enough for the
        // decoder to keep its filtered data in the image allocation.
        for (width, height) in [
            (1, 1),
            (5, 3),
            (16, 1),
            (17, 1),
            (23, 9),
            (90, 7),
            (700, 60),
        ] {
            for (interlaced, keyed) in [(false, false), (false, true), (true, true)] {
                let samples: Vec<u8> = (0..width * height * channels)
                    .map(|i| ((i * 37 + i / 97) % 251) as u8 & (0xff >> (8 - bit_depth)))
                    .collect();
                let key = &samples[(width * height / 2) * channels..][..channels];
                let transparency = match color_type {
                    Grayscale if keyed => Some(Transparency::Grayscale(key[0].into())),
                    Rgb if keyed => {
                        Some(Transparency::Rgb([key[0], key[1], key[2]].map(u16::from)))
                    }
                    _ => None,
                };
                let expected: Vec<u8> = samples
                    .chunks_exact(channels)
                    .flat_map(|pixel| {
                        let alpha = if transparency.is_some() && pixel == key {
                            0
                        } else {
                            255
                        };
                        let full = |v: u8| (u32::from(v) * 255 / ((1 << bit_depth) - 1)) as u8;
                        match *pixel {
                            [v] => [full(v), full(v), full(v), alpha],
                            [v, a] => [v, v, v, a],
                            [r, g, b] => [r, g, b, alpha],
                            _ => unreachable!(),
                        }
                    })
                    .collect();
                let mut png = Png::new(Image {
                    width: width as u32,
                    height: height as u32,
                    color_type,
                    bit_depth,
                    samples: Samples::U8(samples),
                });
                png.transparency = transparency;
                let options = deadlib_image_png::EncodeOptions {
                    interlaced,
                    ..Default::default()
                };
                let encoded = deadlib_image_png::encode(&png, &options).unwrap();
                let decoded = load_png(&encoded).unwrap();
                let context = format!("{color_type:?} {bit_depth} {width}x{height} {interlaced}");
                assert_eq!(decoded.dimensions(), (width as u32, height as u32));
                assert!(decoded.as_raw() == &expected, "{context}");
                if channels > 1 {
                    let native = deadlib_image_png::decode_default_reader(
                        encoded.as_slice(),
                        &Default::default(),
                        usize::MAX,
                    )
                    .unwrap();
                    let Samples::U8(samples) = native.image.samples else {
                        panic!("{context}")
                    };
                    assert_eq!(samples.capacity(), expected.len(), "{context}");
                }
            }
        }
    }
}

#[test]
fn jpeg_pixels_match_the_native_decoder() {
    for (color_type, channels) in [(ColorType::Grayscale, 1), (ColorType::Rgb, 3)] {
        let image = Image {
            width: 97,
            height: 61,
            color_type,
            bit_depth: 8,
            samples: Samples::U8((0..97 * 61 * channels).map(|i| (i * 71) as u8).collect()),
        };
        let encoded = jpeg::encode(&image, jpeg::EncodeOptions::default()).unwrap();
        let native = jpeg::decode(&encoded, jpeg::Limits::default()).unwrap();
        let Samples::U8(samples) = native.samples else {
            panic!("8-bit JPEG")
        };
        let expected: Vec<u8> = samples
            .chunks_exact(channels)
            .flat_map(|pixel| [pixel[0], pixel[channels / 2], pixel[channels - 1], 255])
            .collect();
        let decoded = load(&encoded).unwrap();
        assert_eq!(decoded.dimensions(), (97, 61));
        assert!(decoded.as_raw() == &expected);
    }
}
