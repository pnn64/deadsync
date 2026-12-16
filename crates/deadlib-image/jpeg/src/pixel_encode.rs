use crate::decode::allocate_components;
use crate::huffman_encode::Codebook;
use crate::output::{BitStream, Output, Sink};
use crate::transform::{
    FdctQuant, fdct_reciprocals, fdct_with_reciprocals, fdct8_strided, fdct12_strided,
};
use crate::{
    CmykPolarity, CodingOptions, CoefficientImage, ColorSpace, ComponentSpec, EntropyCoding, Error,
    FrameHeader, HeightDeclaration, HuffmanClass, Limits, MetadataOptions, MetadataSegment,
    Process, Result,
};
use deadlib_image::{ColorType, Image, Samples};

/// Interleaved source samples at the declared original precision.
#[derive(Clone, Copy, Debug)]
pub enum SampleData<'a> {
    U8(&'a [u8]),
    U16(&'a [u16]),
}

#[derive(Clone, Copy, Debug)]
pub struct EncodeInput<'a> {
    pub width: u16,
    pub height: u16,
    /// Source precision, 1..16. DCT output scales to its selected precision;
    /// lossless output requires 2..16 and preserves native integers.
    pub precision: u8,
    pub color_space: ColorSpace,
    pub samples: SampleData<'a>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Subsampling {
    S444,
    S422,
    #[default]
    S420,
    S440,
    S411,
    S410,
    /// Per-component (H,V) factors in frame order. Each factor is 1..4;
    /// Each interleaved scan must contain at most ten blocks per MCU.
    Custom([(u8, u8); 4]),
}

impl Subsampling {
    pub(crate) fn factors(self) -> [(u8, u8); 4] {
        let first = match self {
            Self::S444 => (1, 1),
            Self::S422 => (2, 1),
            Self::S420 => (2, 2),
            Self::S440 => (1, 2),
            Self::S411 => (4, 1),
            Self::S410 => (4, 2),
            Self::Custom(v) => return v,
        };
        [first, (1, 1), (1, 1), (1, 1)]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EncodeOptions<'a> {
    pub quality: u8,
    /// JPEG DCT output precision: 8 or 12 bits.
    pub precision: u8,
    pub subsampling: Subsampling,
    /// RGB input uses the JFIF YCbCr transform by default; false retains RGB.
    pub rgb_to_ycbcr: bool,
    /// Meaning of source CMYK samples. Adobe-complemented values preserve the
    /// original raw-input convention; conventional ink values are normalized
    /// during sampling, without allocating a converted source image.
    pub cmyk_polarity: CmykPolarity,
    /// Transform source CMYK to YCCK; false writes complemented CMYK directly.
    pub cmyk_to_ycck: bool,
    /// Clamp scaled Annex K quantizers to 255; false permits extended tables.
    pub baseline_quantization: bool,
    pub coding: CodingOptions<'a>,
    pub limits: Limits,
}

impl Default for EncodeOptions<'_> {
    fn default() -> Self {
        Self {
            quality: 75,
            precision: 8,
            subsampling: Subsampling::S420,
            rgb_to_ycbcr: true,
            cmyk_polarity: CmykPolarity::AdobeInverted,
            cmyk_to_ycck: false,
            baseline_quantization: true,
            coding: CodingOptions::default(),
            limits: Limits::default(),
        }
    }
}

// T.81 Tables K.1/K.2 in natural frequency order. Quality scaling follows the
// conventional 50-based scale, with an explicit baseline quantizer cap.
const LUMA: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];
const JFIF: &[u8] = b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0";
const ADOBE0: &[u8] = b"Adobe\0\x64\0\0\0\0\0";
const ADOBE2: &[u8] = b"Adobe\0\x64\0\0\0\0\x02";

/// Encode the shared grayscale or RGB image model. Alpha and indexed input
/// require an explicit conversion by the caller. 16-bit sources are scaled to
/// the selected 8/12-bit JPEG precision; no temporary widened source is made.
pub fn encode(image: &Image, options: EncodeOptions) -> Result<Vec<u8>> {
    encode_with_metadata(image, options, MetadataOptions::default())
}

pub fn encode_with_metadata(
    image: &Image,
    options: EncodeOptions,
    metadata: MetadataOptions<'_>,
) -> Result<Vec<u8>> {
    encode_samples_with_metadata(&shared_input(image)?, options, metadata)
}
pub(crate) fn shared_input(image: &Image) -> Result<EncodeInput<'_>> {
    image
        .validate()
        .map_err(|_| Error::Invalid("encoder shared image"))?;
    let color_space = match image.color_type {
        ColorType::Grayscale => ColorSpace::Grayscale,
        ColorType::Rgb => ColorSpace::Rgb,
        _ => return Err(Error::Unsupported("encoder shared image color type")),
    };
    Ok(EncodeInput {
        width: u16::try_from(image.width)
            .map_err(|_| Error::Invalid("encoder width exceeds 65535"))?,
        height: u16::try_from(image.height)
            .map_err(|_| Error::Invalid("encoder height exceeds 65535"))?,
        precision: image.bit_depth,
        color_space,
        samples: match &image.samples {
            Samples::U8(v) => SampleData::U8(v),
            Samples::U16(v) => SampleData::U16(v),
        },
    })
}

/// Native interleaved sample encoding. CMYK polarity and CMYK-to-YCCK are
/// explicit options; YCCK input already contains encoded component values.
pub fn encode_samples(input: &EncodeInput<'_>, options: EncodeOptions) -> Result<Vec<u8>> {
    encode_samples_with_metadata(input, options, MetadataOptions::default())
}

pub fn encode_samples_with_metadata(
    input: &EncodeInput<'_>,
    options: EncodeOptions,
    metadata: MetadataOptions<'_>,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write_samples_with_sink(input, options, metadata, &mut bytes)?;
    Ok(bytes)
}

pub(crate) fn write_samples_with_sink<S: Sink>(
    input: &EncodeInput<'_>,
    options: EncodeOptions,
    metadata: MetadataOptions<'_>,
    sink: &mut S,
) -> Result<()> {
    if try_write_samples_streaming(input, options, metadata, sink)? {
        return Ok(());
    }
    let coefficients = quantize(input, options)?;
    crate::encode::write_with_sink(
        &coefficients,
        options.coding,
        metadata,
        &mut crate::abbreviated::TableWriter::interchange(),
        sink,
    )
}

/// Produce native quantized coefficients without emitting a JPEG. This permits
/// coefficient inspection and metadata attachment before entropy coding.
pub fn quantize(
    input: &EncodeInput<'_>,
    options: EncodeOptions,
) -> Result<CoefficientImage<'static>> {
    if !matches!(options.precision, 8 | 12) || !(1..=100).contains(&options.quality) {
        return Err(Error::Invalid("encoder dimensions, quality or precision"));
    }
    let channels = validate_raster(input, options.precision, options.limits)?;
    let output_space = if input.color_space == ColorSpace::Rgb && options.rgb_to_ycbcr {
        ColorSpace::YCbCr
    } else if input.color_space == ColorSpace::Cmyk && options.cmyk_to_ycck {
        ColorSpace::Ycck
    } else {
        input.color_space
    };
    let mut factors = if channels == 1 {
        [(1, 1); 4]
    } else {
        options.subsampling.factors()
    };
    if output_space == ColorSpace::Ycck && !matches!(options.subsampling, Subsampling::Custom(_)) {
        factors[3] = factors[0]; // Y and K retain matching spatial resolution.
    }
    let mut blocks_per_mcu = 0;
    for &(h, v) in &factors[..channels] {
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(Error::Invalid("encoder sampling factors"));
        }
        blocks_per_mcu += h as usize * v as usize;
    }
    if channels > 1 && blocks_per_mcu > 10 && options.coding.scan_script.is_empty() {
        return Err(Error::Invalid("encoder MCU exceeds ten blocks"));
    }
    let ids = match output_space {
        ColorSpace::Rgb => *b"RGB\0",
        ColorSpace::Cmyk => *b"CMYK",
        _ => [1, 2, 3, 4],
    };
    let mut specs = Vec::new();
    specs
        .try_reserve_exact(channels)
        .map_err(|_| Error::Allocation)?;
    for i in 0..channels {
        specs.push(ComponentSpec {
            id: ids[i],
            horizontal_sampling: factors[i].0,
            vertical_sampling: factors[i].1,
            quantization_table: u8::from(
                i > 0 && i < 3 && matches!(output_space, ColorSpace::YCbCr | ColorSpace::Ycck),
            ),
        });
    }
    let mut frame = FrameHeader {
        process: if options.precision == 8 {
            Process::Baseline
        } else {
            Process::ExtendedSequential
        },
        precision: options.precision,
        width: input.width,
        height: input.height,
        components: specs,
    };
    let (marker, data) = match output_space {
        ColorSpace::Grayscale | ColorSpace::YCbCr => (0xe0, JFIF),
        ColorSpace::Ycck => (0xee, ADOBE2),
        _ => (0xee, ADOBE0),
    };
    let metadata_bytes = data.len() + core::mem::size_of::<MetadataSegment<'_>>();
    if metadata_bytes > options.limits.max_metadata_bytes {
        return Err(Error::LimitExceeded("encoder metadata"));
    }
    let remaining = options
        .limits
        .max_memory_bytes
        .checked_sub(metadata_bytes)
        .ok_or(Error::LimitExceeded("encoder metadata and coefficients"))?;
    let (mut components, memory_bytes) = allocate_components(
        &frame,
        Limits {
            max_memory_bytes: remaining,
            ..options.limits
        },
    )?;
    let tables = quantization_tables(options.quality, options.baseline_quantization)?;
    if options.precision == 8 && tables.iter().any(|q| q.iter().any(|&v| v > 255)) {
        frame.process = Process::ExtendedSequential;
    }
    let max_h = factors[..channels]
        .iter()
        .map(|f| f.0 as usize)
        .max()
        .unwrap();
    let max_v = factors[..channels]
        .iter()
        .map(|f| f.1 as usize)
        .max()
        .unwrap();
    for c in &mut components {
        c.quantization = tables[c.spec.quantization_table as usize];
        c.successive_approximation.fill(0);
    }
    let fast_done = quantize_fast(
        input,
        output_space,
        options.precision,
        channels,
        max_h,
        max_v,
        remaining.saturating_sub(memory_bytes),
        &mut components,
    )?;
    if !fast_done {
        for (i, c) in components.iter_mut().enumerate() {
            let reciprocals = fdct_reciprocals(&c.quantization);
            for by in 0..c.blocks_high {
                for bx in 0..c.blocks_wide {
                    let mut block = [0u16; 64];
                    for y in 0..8 {
                        for x in 0..8 {
                            let sx = (bx * 8 + x).min(c.width - 1);
                            let sy = (by * 8 + y).min(c.height - 1);
                            block[y * 8 + x] = resample(
                                input,
                                ColorTransform {
                                    precision: options.precision,
                                    space: output_space,
                                    cmyk_polarity: options.cmyk_polarity,
                                },
                                i,
                                sx,
                                sy,
                                channels,
                                c.spec.horizontal_sampling as usize,
                                c.spec.vertical_sampling as usize,
                                max_h,
                                max_v,
                            );
                        }
                    }
                    c.blocks[by * c.blocks_wide + bx] = fdct_with_reciprocals(
                        &block,
                        &c.quantization,
                        &reciprocals,
                        options.precision,
                    );
                }
            }
        }
    }
    let mut metadata = Vec::new();
    metadata
        .try_reserve_exact(1)
        .map_err(|_| Error::Allocation)?;
    metadata.push(MetadataSegment {
        marker,
        data,
        offset: 0,
        preceding_scans: 0,
    });
    Ok(CoefficientImage {
        frame,
        components,
        metadata,
        scans: 0,
        consumed: 0,
        memory_bytes: memory_bytes + metadata_bytes,
        limits: options.limits,
    })
}

pub(crate) fn validate_raster(
    input: &EncodeInput<'_>,
    precision: u8,
    limits: Limits,
) -> Result<usize> {
    let channels = match input.color_space {
        ColorSpace::Grayscale => 1,
        ColorSpace::Rgb | ColorSpace::YCbCr => 3,
        ColorSpace::Cmyk | ColorSpace::Ycck => 4,
        _ => return Err(Error::Unsupported("encoder input color space")),
    };
    if input.width == 0
        || input.height == 0
        || !(1..=16).contains(&input.precision)
        || !(1..=16).contains(&precision)
    {
        return Err(Error::Invalid("encoder dimensions or precision"));
    }
    let pixels = input.width as usize * input.height as usize;
    if pixels > limits.max_pixels {
        return Err(Error::LimitExceeded("encoder pixels"));
    }
    let count = pixels
        .checked_mul(channels)
        .ok_or(Error::LimitExceeded("encoder source samples"))?;
    let maximum = (1u32 << input.precision) - 1;
    let valid = match input.samples {
        SampleData::U8(v) => {
            input.precision <= 8
                && v.len() == count
                && (input.precision == 8 || v.iter().fold(0u8, |acc, &s| acc | s) <= maximum as u8)
        }
        SampleData::U16(v) => {
            v.len() == count
                && (input.precision == 16
                    || v.iter().fold(0u16, |acc, &s| acc | s) <= maximum as u16)
        }
    };
    if !valid {
        return Err(Error::Invalid("encoder source sample count or range"));
    }
    Ok(channels)
}

pub(crate) fn quantization_tables(quality: u8, baseline: bool) -> Result<[[u16; 64]; 2]> {
    if !(1..=100).contains(&quality) {
        return Err(Error::Invalid("encoder quality"));
    }
    let scale = if quality < 50 {
        5000 / u32::from(quality)
    } else {
        200 - 2 * u32::from(quality)
    };
    let cap = if baseline { 255 } else { 65535 };
    Ok([
        LUMA.map(|v| ((u32::from(v) * scale + 50) / 100).clamp(1, cap) as u16),
        CHROMA.map(|v| ((u32::from(v) * scale + 50) / 100).clamp(1, cap) as u16),
    ])
}

#[derive(Clone, Copy)]
pub(crate) struct ColorTransform {
    pub precision: u8,
    pub space: ColorSpace,
    pub cmyk_polarity: CmykPolarity,
}

impl ColorTransform {
    #[cfg(test)]
    fn new(precision: u8, space: ColorSpace) -> Self {
        Self {
            precision,
            space,
            cmyk_polarity: CmykPolarity::AdobeInverted,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resample(
    input: &EncodeInput<'_>,
    transform: ColorTransform,
    component: usize,
    x: usize,
    y: usize,
    channels: usize,
    h: usize,
    v: usize,
    max_h: usize,
    max_v: usize,
) -> u16 {
    let ColorTransform {
        precision,
        space,
        cmyk_polarity,
    } = transform;
    let maximum = (1i64 << precision) - 1;
    let sample = |sx: usize, sy: usize| {
        let index = (sy.min(input.height as usize - 1) * input.width as usize
            + sx.min(input.width as usize - 1))
            * channels;
        let read = |channel: usize| {
            let value = match input.samples {
                SampleData::U8(v) => u32::from(v[index + channel]),
                SampleData::U16(v) => u32::from(v[index + channel]),
            };
            // Equal precision makes the rounded scale exactly the original
            // sample; avoid a division for every channel of every footprint.
            if input.precision == precision {
                return i64::from(value);
            }
            let source_max = (1u32 << input.precision) - 1;
            ((value * ((1u32 << precision) - 1) + source_max / 2) / source_max) as i64
        };
        let to_ycc = (input.color_space == ColorSpace::Rgb && space == ColorSpace::YCbCr)
            || (input.color_space == ColorSpace::Cmyk
                && space == ColorSpace::Ycck
                && component < 3);
        let value = if to_ycc {
            let mut rgb = [read(0), read(1), read(2)];
            // YCCK applies the same matrix to conventional CMY values;
            // the complemented K component passes through separately.
            if input.color_space == ColorSpace::Cmyk && cmyk_polarity == CmykPolarity::AdobeInverted
            {
                rgb = rgb.map(|v| maximum - v);
            }
            let [r, g, b] = rgb;
            let center = 1i64 << (precision - 1);
            let value = match component {
                0 => (19595 * r + 38470 * g + 7471 * b + 32768) >> 16,
                1 => ((-11059 * r - 21709 * g + 32768 * b + 32768) >> 16) + center,
                _ => ((32768 * r - 27439 * g - 5329 * b + 32768) >> 16) + center,
            };
            value.clamp(0, (1 << precision) - 1)
        } else if input.color_space == ColorSpace::Cmyk
            && cmyk_polarity == CmykPolarity::Conventional
        {
            maximum - read(component)
        } else {
            read(component)
        };
        value as u32
    };
    // A full-resolution component has exactly one source pixel per footprint;
    // its overlap weight cancels the area, including factors greater than one.
    if h == max_h && v == max_v {
        return sample(x, y) as u16;
    }
    // Integrate the rectangular source footprint using integer overlap weights.
    // This also handles legal fractional sampling ratios such as H=3 and H=2.
    let (left, right, top, bottom) = (x * max_h, (x + 1) * max_h, y * max_v, (y + 1) * max_v);
    let mut total = 0u32;
    for sy in top / v..bottom.div_ceil(v) {
        let wy = bottom.min((sy + 1) * v) - top.max(sy * v);
        for sx in left / h..right.div_ceil(h) {
            let wx = right.min((sx + 1) * h) - left.max(sx * h);
            total += sample(sx, sy) * (wx * wy) as u32;
        }
    }
    let area = (max_h * max_v) as u32;
    ((total + area / 2) / area) as u16
}

#[inline(always)]
pub(crate) fn convert_rgb_to_ycbcr_row(rgb: &[u8], y: &mut [u8], cb: &mut [u8], cr: &mut [u8]) {
    let w = y.len();
    let done = crate::simd::rgb_to_ycbcr_row(rgb, y, cb, cr);
    for i in done..w {
        let p = i * 3;
        let r = i32::from(rgb[p]);
        let g = i32::from(rgb[p + 1]);
        let b = i32::from(rgb[p + 2]);
        y[i] = ((19_595 * r + 38_470 * g + 7_471 * b + 32_768) >> 16) as u8;
        cb[i] =
            (((-11_059 * r - 21_709 * g + 32_768 * b + 32_768) >> 16) + 128).clamp(0, 255) as u8;
        cr[i] = (((32_768 * r - 27_439 * g - 5_329 * b + 32_768) >> 16) + 128).clamp(0, 255) as u8;
    }
}

#[inline(always)]
pub(crate) fn split_rgb_row(rgb: &[u8], c0: &mut [u8], c1: &mut [u8], c2: &mut [u8]) {
    let w = c0.len();
    let done = crate::simd::rgb_deinterleave_row(rgb, c0, c1, c2);
    for i in done..w {
        let p = i * 3;
        c0[i] = rgb[p];
        c1[i] = rgb[p + 1];
        c2[i] = rgb[p + 2];
    }
}

#[inline(always)]
pub(crate) fn downsample_chroma_row(
    rows: [&[u8]; 2],
    dst: &mut [u8],
    count: usize,
    ratio_h: usize,
    ratio_v: usize,
) {
    match (ratio_h, ratio_v) {
        (2, 2) => {
            let done = crate::simd::downsample_2x2_row(rows[0], rows[1], &mut dst[..count]);
            for x in done..count {
                let s = u32::from(rows[0][2 * x])
                    + u32::from(rows[0][2 * x + 1])
                    + u32::from(rows[1][2 * x])
                    + u32::from(rows[1][2 * x + 1]);
                dst[x] = ((s + 2) >> 2) as u8;
            }
        }
        (2, 1) => {
            let done = crate::simd::downsample_2x1_row(rows[0], &mut dst[..count]);
            for x in done..count {
                let s = u32::from(rows[0][2 * x]) + u32::from(rows[0][2 * x + 1]);
                dst[x] = ((s + 1) >> 1) as u8;
            }
        }
        (1, 2) => {
            let done = crate::simd::downsample_1x2_row(rows[0], rows[1], &mut dst[..count]);
            for x in done..count {
                let s = u32::from(rows[0][x]) + u32::from(rows[1][x]);
                dst[x] = ((s + 1) >> 1) as u8;
            }
        }
        (4, 1) => {
            for (x, out) in dst.iter_mut().enumerate().take(count) {
                let p = 4 * x;
                let s = u32::from(rows[0][p])
                    + u32::from(rows[0][p + 1])
                    + u32::from(rows[0][p + 2])
                    + u32::from(rows[0][p + 3]);
                *out = ((s + 2) >> 2) as u8;
            }
        }
        (4, 2) => {
            for (x, out) in dst.iter_mut().enumerate().take(count) {
                let p = 4 * x;
                let s = u32::from(rows[0][p])
                    + u32::from(rows[0][p + 1])
                    + u32::from(rows[0][p + 2])
                    + u32::from(rows[0][p + 3])
                    + u32::from(rows[1][p])
                    + u32::from(rows[1][p + 1])
                    + u32::from(rows[1][p + 2])
                    + u32::from(rows[1][p + 3]);
                *out = ((s + 4) >> 3) as u8;
            }
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
fn quantize_fast(
    input: &EncodeInput<'_>,
    output_space: ColorSpace,
    precision: u8,
    channels: usize,
    max_h: usize,
    max_v: usize,
    scratch_budget: usize,
    components: &mut [crate::CoefficientComponent],
) -> Result<bool> {
    if input.precision != precision {
        return Ok(false);
    }
    let w = input.width as usize;
    let h = input.height as usize;

    // 8-bit grayscale: zero-copy directly from source rows on interior blocks.
    if precision == 8 && channels == 1 {
        let SampleData::U8(src) = input.samples else {
            return Ok(false);
        };
        let c = &mut components[0];
        let fq = FdctQuant::new(&c.quantization);
        let full_cols = w / 8;
        let full_rows = h / 8;
        for by in 0..c.blocks_high {
            if by < full_rows {
                let row_base = by * 8 * w;
                for bx in 0..full_cols {
                    c.blocks[by * c.blocks_wide + bx] =
                        fdct8_strided(&src[row_base + bx * 8..], w, &fq);
                }
                for bx in full_cols..c.blocks_wide {
                    let mut block = [0u8; 64];
                    for y in 0..8 {
                        let sy = by * 8 + y;
                        let src_row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            block[y * 8 + x] = src_row[(bx * 8 + x).min(w - 1)];
                        }
                    }
                    c.blocks[by * c.blocks_wide + bx] = fdct8_strided(&block, 8, &fq);
                }
            } else {
                for bx in 0..c.blocks_wide {
                    let mut block = [0u8; 64];
                    for y in 0..8 {
                        let sy = (by * 8 + y).min(h - 1);
                        let src_row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            block[y * 8 + x] = src_row[(bx * 8 + x).min(w - 1)];
                        }
                    }
                    c.blocks[by * c.blocks_wide + bx] = fdct8_strided(&block, 8, &fq);
                }
            }
        }
        return Ok(true);
    }

    // 12-bit grayscale: zero-copy directly from u16 source rows on interior blocks.
    if precision == 12 && channels == 1 {
        let SampleData::U16(src) = input.samples else {
            return Ok(false);
        };
        let c = &mut components[0];
        let fq = FdctQuant::new(&c.quantization);
        let full_cols = w / 8;
        let full_rows = h / 8;
        for by in 0..c.blocks_high {
            if by < full_rows {
                let row_base = by * 8 * w;
                for bx in 0..full_cols {
                    c.blocks[by * c.blocks_wide + bx] =
                        fdct12_strided(&src[row_base + bx * 8..], w, &fq);
                }
                for bx in full_cols..c.blocks_wide {
                    let mut block = [0u16; 64];
                    for y in 0..8 {
                        let sy = by * 8 + y;
                        let src_row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            block[y * 8 + x] = src_row[(bx * 8 + x).min(w - 1)];
                        }
                    }
                    c.blocks[by * c.blocks_wide + bx] = fdct12_strided(&block, 8, &fq);
                }
            } else {
                for bx in 0..c.blocks_wide {
                    let mut block = [0u16; 64];
                    for y in 0..8 {
                        let sy = (by * 8 + y).min(h - 1);
                        let src_row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            block[y * 8 + x] = src_row[(bx * 8 + x).min(w - 1)];
                        }
                    }
                    c.blocks[by * c.blocks_wide + bx] = fdct12_strided(&block, 8, &fq);
                }
            }
        }
        return Ok(true);
    }

    // 8-bit 3-channel (RGB->YCbCr, RGB->RGB, YCbCr->YCbCr) with standard chroma factors.
    if precision != 8 || channels != 3 {
        return Ok(false);
    }
    let SampleData::U8(src) = input.samples else {
        return Ok(false);
    };
    let to_ycbcr = input.color_space == ColorSpace::Rgb && output_space == ColorSpace::YCbCr;
    let passthrough = input.color_space == output_space
        && matches!(input.color_space, ColorSpace::Rgb | ColorSpace::YCbCr);
    if !to_ycbcr && !passthrough {
        return Ok(false);
    }
    let s0 = components[0].spec;
    let s1 = components[1].spec;
    let s2 = components[2].spec;
    if s0.horizontal_sampling as usize != max_h
        || s0.vertical_sampling as usize != max_v
        || s1.horizontal_sampling != 1
        || s1.vertical_sampling != 1
        || s2.horizontal_sampling != 1
        || s2.vertical_sampling != 1
        || !matches!(
            (max_h, max_v),
            (1, 1) | (2, 2) | (2, 1) | (1, 2) | (4, 1) | (4, 2)
        )
    {
        return Ok(false);
    }

    let y_blocks_wide = components[0].blocks_wide;
    let c_blocks_wide = components[1].blocks_wide;
    let c_width = components[1].width;
    let c_height = components[1].height;
    let mcu_rows = components[1].blocks_high;
    let y_stride = y_blocks_wide * 8;
    let c_stride = c_blocks_wide * 8;
    let subsampled = max_h > 1 || max_v > 1;
    let y_strip_len = max_v * 8 * y_stride;
    let c_strip_len = 8 * c_stride;
    let tmp_len = if subsampled { max_v * y_stride } else { 0 };
    let total_scratch = y_strip_len + 2 * c_strip_len + 2 * tmp_len;
    if total_scratch > scratch_budget {
        return Ok(false);
    }
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(total_scratch)
        .map_err(|_| Error::Allocation)?;
    scratch.resize(total_scratch, 0);

    let (y_strip, rest) = scratch.split_at_mut(y_strip_len);
    let (cb_strip, rest) = rest.split_at_mut(c_strip_len);
    let (cr_strip, rest) = rest.split_at_mut(c_strip_len);
    let (tmp_cb, tmp_cr) = rest.split_at_mut(tmp_len);

    let fq0 = FdctQuant::new(&components[0].quantization);
    let fq1 = FdctQuant::new(&components[1].quantization);
    let fq2 = FdctQuant::new(&components[2].quantization);
    let [comp0, comp1, comp2] = &mut components[..3] else {
        unreachable!()
    };

    for my in 0..mcu_rows {
        fill_mcu_row_rgb(
            src, w, h, my, c_width, c_height, max_h, max_v, y_stride, c_stride, to_ycbcr, y_strip,
            cb_strip, cr_strip, tmp_cb, tmp_cr,
        );
        // Run exact FDCT + quantization over the MCU row while hot in L1.
        for vy in 0..max_v {
            let block_row = my * max_v + vy;
            let row_slice = &y_strip[vy * 8 * y_stride..];
            let dst_row =
                &mut comp0.blocks[block_row * y_blocks_wide..(block_row + 1) * y_blocks_wide];
            for (bx, dst) in dst_row.iter_mut().enumerate() {
                *dst = fdct8_strided(&row_slice[bx * 8..], y_stride, &fq0);
            }
        }
        let cb_dst = &mut comp1.blocks[my * c_blocks_wide..(my + 1) * c_blocks_wide];
        for (bx, dst) in cb_dst.iter_mut().enumerate() {
            *dst = fdct8_strided(&cb_strip[bx * 8..], c_stride, &fq1);
        }
        let cr_dst = &mut comp2.blocks[my * c_blocks_wide..(my + 1) * c_blocks_wide];
        for (bx, dst) in cr_dst.iter_mut().enumerate() {
            *dst = fdct8_strided(&cr_strip[bx * 8..], c_stride, &fq2);
        }
    }
    Ok(true)
}

/// Unused DC-table symbol range reserved for restart marker tokens (`0x0F0..=0x0F7`).
const RESTART_IDX_BASE: u16 = 0x0f0;

/// Compact `u16` Huffman token encoding:
/// - Bits `6..16` (10 bits): `idx = (table << 8) | symbol` (`0..1024`).
/// - Bits `0..6` (6 bits): inline `amp` when `amp_bits <= 6`; otherwise `0` and
///   a second `u16` immediately follows holding the full amplitude (`7..=15` bits).
/// - Restart markers use unused DC indices `0x0F0 | (restart & 7)`.
#[inline(always)]
fn push_block_tokens(
    block: &[i16; 64],
    group: usize,
    predictor: &mut i32,
    histograms: &mut [[u64; 256]; 4],
    tokens: &mut Vec<u16>,
) {
    let dc_base = (group as u16) << 14;
    let ac_base = ((group + 2) as u16) << 14;
    let dc = i32::from(block[0]);
    let diff = dc - *predictor;
    *predictor = dc;
    let (dc_size, dc_amp) = crate::encode::cat_amp(diff);
    histograms[group][dc_size as usize] += 1;
    if dc_size <= 6 {
        tokens.push(dc_base | (u16::from(dc_size) << 6) | (dc_amp as u16));
    } else {
        tokens.push(dc_base | (u16::from(dc_size) << 6));
        tokens.push(dc_amp as u16);
    }

    let ac_hist = &mut histograms[group + 2];
    let mut mask = crate::simd::ac_nonzero_mask(block);
    if mask == 0 {
        ac_hist[0] += 1;
        tokens.push(ac_base);
        return;
    }
    let mut prev = 0usize;
    while mask != 0 {
        let k = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let mut run = (k - prev - 1) as u8;
        prev = k;
        while run >= 16 {
            ac_hist[0xf0] += 1;
            tokens.push(ac_base | (0xf0 << 6));
            run -= 16;
        }
        let (size, amp) = crate::encode::cat_amp(i32::from(block[crate::ZIGZAG[k]]));
        let sym = (run << 4) | size;
        ac_hist[sym as usize] += 1;
        if size <= 6 {
            tokens.push(ac_base | (u16::from(sym) << 6) | (amp as u16));
        } else {
            tokens.push(ac_base | (u16::from(sym) << 6));
            tokens.push(amp as u16);
        }
    }
    if prev < 63 {
        ac_hist[0] += 1;
        tokens.push(ac_base);
    }
}

#[inline(always)]
fn emit_block_direct<S: Sink>(
    block: &[i16; 64],
    predictor: &mut i32,
    dc_book: &Codebook,
    ac_book: &Codebook,
    stream: &mut BitStream<'_, S>,
) -> Result<()> {
    let dc = i32::from(block[0]);
    let diff = dc - *predictor;
    *predictor = dc;
    let (dc_size, dc_amp) = crate::encode::cat_amp(diff);
    dc_book.write_symbol_amp(stream, dc_size, dc_amp)?;

    let mut mask = crate::simd::ac_nonzero_mask(block);
    if mask == 0 {
        return ac_book.write_stream(stream, 0);
    }
    let mut prev = 0usize;
    while mask != 0 {
        let k = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let mut run = (k - prev - 1) as u8;
        prev = k;
        while run >= 16 {
            ac_book.write_stream(stream, 0xf0)?;
            run -= 16;
        }
        let (size, amp) = crate::encode::cat_amp(i32::from(block[crate::ZIGZAG[k]]));
        ac_book.write_symbol_amp(stream, (run << 4) | size, amp)?;
    }
    if prev < 63 {
        ac_book.write_stream(stream, 0)?;
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn grow_tokens(tokens: &mut Vec<u16>, needed_free: usize, cap_limit: usize) -> Result<bool> {
    let min_cap = match tokens.len().checked_add(needed_free) {
        Some(n) if n <= cap_limit => n,
        _ => return Ok(false),
    };
    let target = tokens
        .capacity()
        .saturating_mul(2)
        .max(min_cap)
        .min(cap_limit);
    tokens
        .try_reserve_exact(target - tokens.len())
        .map_err(|_| Error::Allocation)?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn fill_mcu_row_rgb(
    src: &[u8],
    w: usize,
    h: usize,
    my: usize,
    c_width: usize,
    c_height: usize,
    max_h: usize,
    max_v: usize,
    y_stride: usize,
    c_stride: usize,
    to_ycbcr: bool,
    y_strip: &mut [u8],
    cb_strip: &mut [u8],
    cr_strip: &mut [u8],
    tmp_cb: &mut [u8],
    tmp_cr: &mut [u8],
) {
    let subsampled = max_h > 1 || max_v > 1;
    let convert_row = |src_row: &[u8], y_out: &mut [u8], cb_out: &mut [u8], cr_out: &mut [u8]| {
        if to_ycbcr {
            convert_rgb_to_ycbcr_row(src_row, y_out, cb_out, cr_out);
        } else {
            split_rgb_row(src_row, y_out, cb_out, cr_out);
        }
    };
    let mut last_y_row = 0usize;
    for cy in 0..8 {
        let sy = my * 8 + cy;
        if sy >= c_height {
            let prev_c = (cy - 1) * c_stride;
            cb_strip.copy_within(prev_c..prev_c + c_stride, cy * c_stride);
            cr_strip.copy_within(prev_c..prev_c + c_stride, cy * c_stride);
            let prev_y = last_y_row * y_stride;
            for dy in 0..max_v {
                let dst_y = (cy * max_v + dy) * y_stride;
                y_strip.copy_within(prev_y..prev_y + y_stride, dst_y);
            }
        } else if !subsampled {
            let src_row = &src[sy * w * 3..(sy + 1) * w * 3];
            let y_off = cy * y_stride;
            let c_off = cy * c_stride;
            convert_row(
                src_row,
                &mut y_strip[y_off..y_off + w],
                &mut cb_strip[c_off..c_off + w],
                &mut cr_strip[c_off..c_off + w],
            );
            if w < y_stride {
                let yl = y_strip[y_off + w - 1];
                let cbl = cb_strip[c_off + w - 1];
                let crl = cr_strip[c_off + w - 1];
                y_strip[y_off + w..y_off + y_stride].fill(yl);
                cb_strip[c_off + w..c_off + c_stride].fill(cbl);
                cr_strip[c_off + w..c_off + c_stride].fill(crl);
            }
            last_y_row = cy;
        } else {
            let full_needed = c_width * max_h;
            let mut prev_src_y = usize::MAX;
            for dy in 0..max_v {
                let dst_y_idx = cy * max_v + dy;
                let y_off = dst_y_idx * y_stride;
                let t_off = dy * y_stride;
                let src_y = (sy * max_v + dy).min(h - 1);
                if src_y == prev_src_y {
                    let py = (dst_y_idx - 1) * y_stride;
                    y_strip.copy_within(py..py + y_stride, y_off);
                    let pt = (dy - 1) * y_stride;
                    tmp_cb.copy_within(pt..pt + full_needed, t_off);
                    tmp_cr.copy_within(pt..pt + full_needed, t_off);
                } else {
                    let src_row = &src[src_y * w * 3..(src_y + 1) * w * 3];
                    convert_row(
                        src_row,
                        &mut y_strip[y_off..y_off + w],
                        &mut tmp_cb[t_off..t_off + w],
                        &mut tmp_cr[t_off..t_off + w],
                    );
                    if w < y_stride {
                        let yl = y_strip[y_off + w - 1];
                        y_strip[y_off + w..y_off + y_stride].fill(yl);
                    }
                    if w < full_needed {
                        let cbl = tmp_cb[t_off + w - 1];
                        let crl = tmp_cr[t_off + w - 1];
                        tmp_cb[t_off + w..t_off + full_needed].fill(cbl);
                        tmp_cr[t_off + w..t_off + full_needed].fill(crl);
                    }
                    prev_src_y = src_y;
                    last_y_row = dst_y_idx;
                }
            }
            let c_off = cy * c_stride;
            let (cb0, cb1) = if max_v == 2 {
                let (a, b) = tmp_cb.split_at(y_stride);
                (&a[..full_needed], &b[..full_needed])
            } else {
                (&tmp_cb[..full_needed], &tmp_cb[..full_needed])
            };
            let (cr0, cr1) = if max_v == 2 {
                let (a, b) = tmp_cr.split_at(y_stride);
                (&a[..full_needed], &b[..full_needed])
            } else {
                (&tmp_cr[..full_needed], &tmp_cr[..full_needed])
            };
            downsample_chroma_row(
                [cb0, cb1],
                &mut cb_strip[c_off..c_off + c_stride],
                c_width,
                max_h,
                max_v,
            );
            downsample_chroma_row(
                [cr0, cr1],
                &mut cr_strip[c_off..c_off + c_stride],
                c_width,
                max_h,
                max_v,
            );
            if c_width < c_stride {
                let cbl = cb_strip[c_off + c_width - 1];
                let crl = cr_strip[c_off + c_width - 1];
                cb_strip[c_off + c_width..c_off + c_stride].fill(cbl);
                cr_strip[c_off + c_width..c_off + c_stride].fill(crl);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_streaming_headers<S: Sink>(
    out: &mut Output<&mut S>,
    app_segment: MetadataSegment<'_>,
    metadata: MetadataOptions<'_>,
    quantizers: &[[u16; 64]],
    qslots: &[u8],
    process: Process,
    precision: u8,
    width: u16,
    height: u16,
    ids: &[u8],
    factors: &[(u8, u8)],
    books: &[Codebook; 4],
    restart_interval: u16,
) -> Result<()> {
    let channels = ids.len();
    let mut table_writer = crate::abbreviated::TableWriter::interchange();
    table_writer.prepare(out)?;
    out.marker(0xd8)?;
    let app = [app_segment];
    let mut meta_idx = 0;
    crate::encode::emit_metadata(out, &app, &mut meta_idx, 0, metadata.icc)?;
    crate::encode::emit_additional(out, metadata)?;
    for (i, q) in quantizers.iter().enumerate() {
        let wide = q.iter().any(|&v| v > 255);
        table_writer.quantization(out, i as u8, q, wide)?;
    }
    let mut sof = [0u8; 6 + 3 * 4];
    sof[0] = precision;
    sof[1..3].copy_from_slice(&height.to_be_bytes());
    sof[3..5].copy_from_slice(&width.to_be_bytes());
    sof[5] = channels as u8;
    for i in 0..channels {
        sof[6 + 3 * i] = ids[i];
        sof[7 + 3 * i] = (factors[i].0 << 4) | factors[i].1;
        sof[8 + 3 * i] = qslots[i];
    }
    out.segment(process as u8, &sof[..6 + 3 * channels])?;
    let groups = if channels == 1 { 1 } else { 2 };
    for i in 0..groups {
        table_writer.huffman(
            out,
            HuffmanClass::Dc,
            i as u8,
            &books[i].counts,
            books[i].symbols(),
        )?;
        table_writer.huffman(
            out,
            HuffmanClass::Ac,
            i as u8,
            &books[2 + i].counts,
            books[2 + i].symbols(),
        )?;
    }
    if restart_interval != 0 {
        out.segment(0xdd, &restart_interval.to_be_bytes())?;
    }
    table_writer.scan_started();
    let mut sos = [0u8; 12];
    sos[0] = channels as u8;
    for (pos, &id) in ids.iter().enumerate() {
        sos[1 + 2 * pos] = id;
        sos[2 + 2 * pos] = if pos == 0 { 0 } else { 0x11 };
    }
    sos[1 + 2 * channels..4 + 2 * channels].copy_from_slice(&[0, 63, 0]);
    out.segment(0xda, &sos[..4 + 2 * channels])?;
    Ok(())
}

/// Direct MCU-row streaming encoder for 8-bit/12-bit sequential Huffman rasters.
/// Avoids allocating and zero-filling a full `CoefficientImage`:
/// - `optimize_huffman == false`: encodes MCU rows straight to `BitStream` (zero token buffer).
/// - `optimize_huffman == true`: collects compact `u32` tokens + histograms in one MCU-row
///   pass, builds optimal tables, pre-reserves the exact output size before `SOI`, and streams
///   tokens via a flat 5 KiB LUT.
fn try_write_samples_streaming<S: Sink>(
    input: &EncodeInput<'_>,
    options: EncodeOptions,
    metadata: MetadataOptions<'_>,
    sink: &mut S,
) -> Result<bool> {
    if options.coding.entropy_coding != EntropyCoding::Huffman
        || options.coding.progressive
        || !options.coding.scan_script.is_empty()
        || options.coding.height_declaration != HeightDeclaration::FrameHeader
        || !matches!(options.precision, 8 | 12)
        || !(1..=100).contains(&options.quality)
        || input.precision != options.precision
    {
        return Ok(false);
    }
    let channels = validate_raster(input, options.precision, options.limits)?;
    if options.limits.max_scans == 0 {
        return Err(Error::LimitExceeded("encoder scan count"));
    }
    let output_space = if input.color_space == ColorSpace::Rgb && options.rgb_to_ycbcr {
        ColorSpace::YCbCr
    } else if input.color_space == ColorSpace::Cmyk && options.cmyk_to_ycck {
        ColorSpace::Ycck
    } else {
        input.color_space
    };
    let factors = if channels == 1 {
        [(1u8, 1u8); 4]
    } else {
        options.subsampling.factors()
    };
    let mut blocks_per_mcu = 0usize;
    for &(h, v) in &factors[..channels] {
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(Error::Invalid("encoder sampling factors"));
        }
        blocks_per_mcu += h as usize * v as usize;
    }
    if channels > 1 && blocks_per_mcu > 10 {
        return Err(Error::Invalid("encoder MCU exceeds ten blocks"));
    }

    let is_gray8 =
        channels == 1 && options.precision == 8 && matches!(input.samples, SampleData::U8(_));
    let is_gray12 =
        channels == 1 && options.precision == 12 && matches!(input.samples, SampleData::U16(_));
    let to_ycbcr = input.color_space == ColorSpace::Rgb && output_space == ColorSpace::YCbCr;
    let passthrough_rgb = input.color_space == output_space
        && matches!(input.color_space, ColorSpace::Rgb | ColorSpace::YCbCr);
    let max_h = factors[0].0 as usize;
    let max_v = factors[0].1 as usize;
    let is_rgb8 = channels == 3
        && options.precision == 8
        && matches!(input.samples, SampleData::U8(_))
        && (to_ycbcr || passthrough_rgb)
        && factors[1] == (1, 1)
        && factors[2] == (1, 1)
        && matches!(
            (max_h, max_v),
            (1, 1) | (2, 2) | (2, 1) | (1, 2) | (4, 1) | (4, 2)
        );

    if !is_gray8 && !is_gray12 && !is_rgb8 {
        return Ok(false);
    }

    let (app_marker, app_data) = match output_space {
        ColorSpace::Grayscale | ColorSpace::YCbCr => (0xe0u8, JFIF),
        _ => (0xeeu8, ADOBE0),
    };
    let app_segment = MetadataSegment {
        marker: app_marker,
        data: app_data,
        offset: 0,
        preceding_scans: 0,
    };
    let base_meta = app_data.len() + core::mem::size_of::<MetadataSegment<'_>>();
    if base_meta > options.limits.max_metadata_bytes {
        return Err(Error::LimitExceeded("encoder metadata"));
    }
    let meta_total = crate::encode::validate_metadata(&[app_segment], options.limits, metadata)?;
    let additional = crate::encode::validate_metadata(&[], options.limits, metadata)?;
    let available = options
        .limits
        .max_memory_bytes
        .checked_sub(base_meta.max(meta_total))
        .and_then(|n| n.checked_sub(additional))
        .and_then(|n| n.checked_sub(1024))
        .ok_or(Error::LimitExceeded("encoder metadata and coefficients"))?;

    let tables = quantization_tables(options.quality, options.baseline_quantization)?;
    let ids = match output_space {
        ColorSpace::Rgb => *b"RGB\0",
        _ => [1, 2, 3, 4],
    };
    let comp_quants: [[u16; 64]; 3] = core::array::from_fn(|i| {
        let qidx = usize::from(i > 0 && i < 3 && output_space == ColorSpace::YCbCr);
        tables[qidx]
    });
    let mut quantizers = [[0u16; 64]; 2];
    let mut quantizer_count = 0usize;
    let mut qslots = [0u8; 3];
    for i in 0..channels {
        let slot = if let Some(j) = quantizers[..quantizer_count]
            .iter()
            .position(|q| q == &comp_quants[i])
        {
            j
        } else {
            quantizers[quantizer_count] = comp_quants[i];
            quantizer_count += 1;
            quantizer_count - 1
        };
        qslots[i] = slot as u8;
    }
    let wide_q = quantizers[..quantizer_count]
        .iter()
        .any(|q| q.iter().any(|&v| v > 255));
    let process = if options.precision == 8 && !wide_q {
        Process::Baseline
    } else {
        Process::ExtendedSequential
    };

    let w = input.width as usize;
    let h = input.height as usize;
    let mcu_cols = w.div_ceil(max_h * 8);
    let mcu_rows = h.div_ceil(max_v * 8);
    let total_blocks = mcu_cols * mcu_rows * blocks_per_mcu;
    let interval = options.coding.restart_interval;

    // Prepare tiny L1-resident MCU strip only for 3-channel RGB/YCbCr.
    let c_width = w.div_ceil(max_h);
    let c_height = h.div_ceil(max_v);
    let y_stride = mcu_cols * max_h * 8;
    let c_stride = mcu_cols * 8;
    let subsampled = max_h > 1 || max_v > 1;
    let y_strip_len = if is_rgb8 { max_v * 8 * y_stride } else { 0 };
    let c_strip_len = if is_rgb8 { 8 * c_stride } else { 0 };
    let tmp_len = if is_rgb8 && subsampled {
        max_v * y_stride
    } else {
        0
    };
    let strip_bytes = y_strip_len + 2 * c_strip_len + 2 * tmp_len;
    if strip_bytes > available {
        return Ok(false);
    }
    let mut scratch = Vec::new();
    if strip_bytes != 0 {
        scratch
            .try_reserve_exact(strip_bytes)
            .map_err(|_| Error::Allocation)?;
        scratch.resize(strip_bytes, 0);
    }

    let fq0 = FdctQuant::new(&comp_quants[0]);
    let fq1 = FdctQuant::new(&comp_quants[1]);
    let fq2 = FdctQuant::new(&comp_quants[2]);

    if !options.coding.optimize_huffman {
        // Fixed-Huffman single-pass streaming: zero CoefficientImage and zero token buffer.
        let books = [
            Codebook::fixed(false, options.precision, false, false)?,
            Codebook::fixed(false, options.precision, false, false)?,
            Codebook::fixed(true, options.precision, false, false)?,
            Codebook::fixed(true, options.precision, false, false)?,
        ];
        let mut out = Output::with_sink(
            sink,
            options.coding.max_output_bytes,
            available - strip_bytes,
        )?;
        out.reserve_hint(total_blocks.saturating_mul(10).saturating_add(1024))?;
        write_streaming_headers(
            &mut out,
            app_segment,
            metadata,
            &quantizers[..quantizer_count],
            &qslots[..channels],
            process,
            options.precision,
            input.width,
            input.height,
            &ids[..channels],
            &factors[..channels],
            &books,
            interval,
        )?;
        let mut stream = out.bit_stream();
        let mut predictors = [0i32; 3];
        let mut restart = 0u8;
        let mut restart_left = usize::from(interval);

        if is_gray8 {
            let SampleData::U8(src) = input.samples else {
                unreachable!()
            };
            let full_cols = w / 8;
            let full_rows = h / 8;
            for my in 0..mcu_rows {
                for mx in 0..mcu_cols {
                    if interval != 0 {
                        if restart_left == 0 {
                            stream.restart(restart)?;
                            restart = (restart + 1) & 7;
                            predictors[0] = 0;
                            restart_left = usize::from(interval);
                        }
                        restart_left -= 1;
                    }
                    let block = if my < full_rows && mx < full_cols {
                        fdct8_strided(&src[my * 8 * w + mx * 8..], w, &fq0)
                    } else {
                        let mut b = [0u8; 64];
                        for y in 0..8 {
                            let sy = (my * 8 + y).min(h - 1);
                            let row = &src[sy * w..sy * w + w];
                            for x in 0..8 {
                                b[y * 8 + x] = row[(mx * 8 + x).min(w - 1)];
                            }
                        }
                        fdct8_strided(&b, 8, &fq0)
                    };
                    emit_block_direct(
                        &block,
                        &mut predictors[0],
                        &books[0],
                        &books[2],
                        &mut stream,
                    )?;
                }
            }
        } else if is_gray12 {
            let SampleData::U16(src) = input.samples else {
                unreachable!()
            };
            let full_cols = w / 8;
            let full_rows = h / 8;
            for my in 0..mcu_rows {
                for mx in 0..mcu_cols {
                    if interval != 0 {
                        if restart_left == 0 {
                            stream.restart(restart)?;
                            restart = (restart + 1) & 7;
                            predictors[0] = 0;
                            restart_left = usize::from(interval);
                        }
                        restart_left -= 1;
                    }
                    let block = if my < full_rows && mx < full_cols {
                        fdct12_strided(&src[my * 8 * w + mx * 8..], w, &fq0)
                    } else {
                        let mut b = [0u16; 64];
                        for y in 0..8 {
                            let sy = (my * 8 + y).min(h - 1);
                            let row = &src[sy * w..sy * w + w];
                            for x in 0..8 {
                                b[y * 8 + x] = row[(mx * 8 + x).min(w - 1)];
                            }
                        }
                        fdct12_strided(&b, 8, &fq0)
                    };
                    emit_block_direct(
                        &block,
                        &mut predictors[0],
                        &books[0],
                        &books[2],
                        &mut stream,
                    )?;
                }
            }
        } else {
            let SampleData::U8(src) = input.samples else {
                unreachable!()
            };
            let (y_strip, rest) = scratch.split_at_mut(y_strip_len);
            let (cb_strip, rest) = rest.split_at_mut(c_strip_len);
            let (cr_strip, rest) = rest.split_at_mut(c_strip_len);
            let (tmp_cb, tmp_cr) = rest.split_at_mut(tmp_len);
            for my in 0..mcu_rows {
                fill_mcu_row_rgb(
                    src, w, h, my, c_width, c_height, max_h, max_v, y_stride, c_stride, to_ycbcr,
                    y_strip, cb_strip, cr_strip, tmp_cb, tmp_cr,
                );
                for mx in 0..mcu_cols {
                    if interval != 0 {
                        if restart_left == 0 {
                            stream.restart(restart)?;
                            restart = (restart + 1) & 7;
                            predictors.fill(0);
                            restart_left = usize::from(interval);
                        }
                        restart_left -= 1;
                    }
                    for vy in 0..max_v {
                        let y_base = vy * 8 * y_stride + mx * max_h * 8;
                        for vx in 0..max_h {
                            let block = fdct8_strided(&y_strip[y_base + vx * 8..], y_stride, &fq0);
                            emit_block_direct(
                                &block,
                                &mut predictors[0],
                                &books[0],
                                &books[2],
                                &mut stream,
                            )?;
                        }
                    }
                    let cb_block = fdct8_strided(&cb_strip[mx * 8..], c_stride, &fq1);
                    emit_block_direct(
                        &cb_block,
                        &mut predictors[1],
                        &books[1],
                        &books[3],
                        &mut stream,
                    )?;
                    let cr_block = fdct8_strided(&cr_strip[mx * 8..], c_stride, &fq2);
                    emit_block_direct(
                        &cr_block,
                        &mut predictors[2],
                        &books[1],
                        &books[3],
                        &mut stream,
                    )?;
                }
            }
        }
        stream.finish()?;
        out.marker(0xd9)?;
        return Ok(true);
    }

    // Optimized-Huffman single MCU-row pass -> compact u16 token stream + live histogram.
    let token_budget_bytes = available - strip_bytes;
    let token_cap_limit = token_budget_bytes / 2;
    if token_cap_limit < total_blocks.saturating_mul(2) {
        return Ok(false);
    }
    let est_per_block = if options.precision == 12 {
        64usize
    } else if options.quality <= 75 {
        12
    } else if options.quality <= 85 {
        22
    } else {
        26
    };
    let init_tokens = total_blocks
        .saturating_mul(est_per_block)
        .max(132)
        .min(token_cap_limit);
    let mut tokens = Vec::<u16>::new();
    tokens
        .try_reserve_exact(init_tokens)
        .map_err(|_| Error::Allocation)?;

    let mut histograms = [[0u64; 256]; 4];
    let mut predictors = [0i32; 3];
    let mut restart = 0u8;
    let mut restart_left = usize::from(interval);

    if is_gray8 {
        let SampleData::U8(src) = input.samples else {
            unreachable!()
        };
        let full_cols = w / 8;
        let full_rows = h / 8;
        for my in 0..mcu_rows {
            for mx in 0..mcu_cols {
                if tokens.capacity() - tokens.len() < 131
                    && !grow_tokens(&mut tokens, 131, token_cap_limit)?
                {
                    return Ok(false);
                }
                if interval != 0 {
                    if restart_left == 0 {
                        tokens.push((RESTART_IDX_BASE | u16::from(restart)) << 6);
                        restart = (restart + 1) & 7;
                        predictors[0] = 0;
                        restart_left = usize::from(interval);
                    }
                    restart_left -= 1;
                }
                let block = if my < full_rows && mx < full_cols {
                    fdct8_strided(&src[my * 8 * w + mx * 8..], w, &fq0)
                } else {
                    let mut b = [0u8; 64];
                    for y in 0..8 {
                        let sy = (my * 8 + y).min(h - 1);
                        let row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            b[y * 8 + x] = row[(mx * 8 + x).min(w - 1)];
                        }
                    }
                    fdct8_strided(&b, 8, &fq0)
                };
                push_block_tokens(&block, 0, &mut predictors[0], &mut histograms, &mut tokens);
            }
        }
    } else if is_gray12 {
        let SampleData::U16(src) = input.samples else {
            unreachable!()
        };
        let full_cols = w / 8;
        let full_rows = h / 8;
        for my in 0..mcu_rows {
            for mx in 0..mcu_cols {
                if tokens.capacity() - tokens.len() < 131
                    && !grow_tokens(&mut tokens, 131, token_cap_limit)?
                {
                    return Ok(false);
                }
                if interval != 0 {
                    if restart_left == 0 {
                        tokens.push((RESTART_IDX_BASE | u16::from(restart)) << 6);
                        restart = (restart + 1) & 7;
                        predictors[0] = 0;
                        restart_left = usize::from(interval);
                    }
                    restart_left -= 1;
                }
                let block = if my < full_rows && mx < full_cols {
                    fdct12_strided(&src[my * 8 * w + mx * 8..], w, &fq0)
                } else {
                    let mut b = [0u16; 64];
                    for y in 0..8 {
                        let sy = (my * 8 + y).min(h - 1);
                        let row = &src[sy * w..sy * w + w];
                        for x in 0..8 {
                            b[y * 8 + x] = row[(mx * 8 + x).min(w - 1)];
                        }
                    }
                    fdct12_strided(&b, 8, &fq0)
                };
                push_block_tokens(&block, 0, &mut predictors[0], &mut histograms, &mut tokens);
            }
        }
    } else {
        let SampleData::U8(src) = input.samples else {
            unreachable!()
        };
        let mcu_max_tokens = blocks_per_mcu * 130 + 1;
        let (y_strip, rest) = scratch.split_at_mut(y_strip_len);
        let (cb_strip, rest) = rest.split_at_mut(c_strip_len);
        let (cr_strip, rest) = rest.split_at_mut(c_strip_len);
        let (tmp_cb, tmp_cr) = rest.split_at_mut(tmp_len);
        for my in 0..mcu_rows {
            fill_mcu_row_rgb(
                src, w, h, my, c_width, c_height, max_h, max_v, y_stride, c_stride, to_ycbcr,
                y_strip, cb_strip, cr_strip, tmp_cb, tmp_cr,
            );
            for mx in 0..mcu_cols {
                if tokens.capacity() - tokens.len() < mcu_max_tokens
                    && !grow_tokens(&mut tokens, mcu_max_tokens, token_cap_limit)?
                {
                    return Ok(false);
                }
                if interval != 0 {
                    if restart_left == 0 {
                        tokens.push((RESTART_IDX_BASE | u16::from(restart)) << 6);
                        restart = (restart + 1) & 7;
                        predictors.fill(0);
                        restart_left = usize::from(interval);
                    }
                    restart_left -= 1;
                }
                for vy in 0..max_v {
                    let y_base = vy * 8 * y_stride + mx * max_h * 8;
                    for vx in 0..max_h {
                        let block = fdct8_strided(&y_strip[y_base + vx * 8..], y_stride, &fq0);
                        push_block_tokens(
                            &block,
                            0,
                            &mut predictors[0],
                            &mut histograms,
                            &mut tokens,
                        );
                    }
                }
                let cb_block = fdct8_strided(&cb_strip[mx * 8..], c_stride, &fq1);
                push_block_tokens(
                    &cb_block,
                    1,
                    &mut predictors[1],
                    &mut histograms,
                    &mut tokens,
                );
                let cr_block = fdct8_strided(&cr_strip[mx * 8..], c_stride, &fq2);
                push_block_tokens(
                    &cr_block,
                    1,
                    &mut predictors[2],
                    &mut histograms,
                    &mut tokens,
                );
            }
        }
    }
    drop(scratch);

    let make = |i: usize| {
        if histograms[i].iter().any(|&v| v != 0) {
            Codebook::optimized(&histograms[i], i >= 2)
        } else {
            Codebook::fixed(i >= 2, options.precision, false, false)
        }
    };
    let books = [make(0)?, make(1)?, make(2)?, make(3)?];

    // Flat 5 KiB L1 lookup table indexed by `(table << 8) | symbol`.
    // Bit 7 of `lut_len[idx]` flags two-word tokens (`amp_bits >= 7`).
    let mut lut_code = [0u32; 1024];
    let mut lut_len = [0u8; 1024];
    let mut est_bits = 0u64;
    for (t, book) in books.iter().enumerate() {
        let ac = t >= 2;
        lut_code[t * 256..(t + 1) * 256].copy_from_slice(&book.packed_codes);
        for sym in 0..256 {
            let plen = book.packed_lengths[sym];
            if plen != 0 {
                let extra = if ac { sym & 15 } else { sym };
                lut_len[t * 256 + sym] = plen | if extra > 6 { 0x80 } else { 0 };
            }
            let freq = histograms[t][sym];
            if freq != 0 {
                est_bits = est_bits.saturating_add(freq.saturating_mul(u64::from(plen)));
            }
        }
    }
    let est_scan = (est_bits / 8) as usize;
    let est_total = est_scan
        .saturating_add(est_scan / 40)
        .saturating_add(additional)
        .saturating_add(1024);

    let output_budget = available.saturating_sub(tokens.capacity() * 2);
    let mut out = Output::with_sink(sink, options.coding.max_output_bytes, output_budget)?;
    out.reserve_hint(est_total)?;
    write_streaming_headers(
        &mut out,
        app_segment,
        metadata,
        &quantizers[..quantizer_count],
        &qslots[..channels],
        process,
        options.precision,
        input.width,
        input.height,
        &ids[..channels],
        &factors[..channels],
        &books,
        interval,
    )?;

    let mut stream = out.bit_stream();
    let tok_slice = tokens.as_slice();
    let mut ti = 0usize;
    if interval == 0 {
        while ti < tok_slice.len() {
            let tok = tok_slice[ti];
            ti += 1;
            let idx = (tok >> 6) as usize;
            let raw = lut_len[idx];
            let (amp, n) = if raw < 0x80 {
                (u32::from(tok & 0x3f), u32::from(raw))
            } else {
                let extra = u32::from(tok_slice[ti]);
                ti += 1;
                (extra, u32::from(raw & 0x7f))
            };
            stream.put_bits(u64::from(lut_code[idx] | amp), n)?;
        }
    } else {
        while ti < tok_slice.len() {
            let tok = tok_slice[ti];
            ti += 1;
            let idx = (tok >> 6) as usize;
            let raw = lut_len[idx];
            if raw == 0 {
                stream.restart((idx & 7) as u8)?;
                continue;
            }
            let (amp, n) = if raw < 0x80 {
                (u32::from(tok & 0x3f), u32::from(raw))
            } else {
                let extra = u32::from(tok_slice[ti]);
                ti += 1;
                (extra, u32::from(raw & 0x7f))
            };
            stream.put_bits(u64::from(lut_code[idx] | amp), n)?;
        }
    }
    stream.finish()?;
    out.marker(0xd9)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_resolution_matches_replicated_footprints_and_edges() {
        for source_precision in [1, 8, 12, 16] {
            let maximum = (1u32 << source_precision) - 1;
            for (source_space, space, channels) in [
                (ColorSpace::Grayscale, ColorSpace::Grayscale, 1),
                (ColorSpace::Rgb, ColorSpace::Rgb, 3),
                (ColorSpace::Rgb, ColorSpace::YCbCr, 3),
                (ColorSpace::YCbCr, ColorSpace::YCbCr, 3),
                (ColorSpace::Cmyk, ColorSpace::Cmyk, 4),
                (ColorSpace::Cmyk, ColorSpace::Ycck, 4),
                (ColorSpace::Ycck, ColorSpace::Ycck, 4),
            ] {
                let samples: Vec<u16> = (0..3 * 2 * channels)
                    .map(|i| match i % 5 {
                        0 => 0,
                        1 => maximum as u16,
                        _ => ((i as u32 * 73 + 17) & maximum) as u16,
                    })
                    .collect();
                for (dx, dy) in [(2, 1), (1, 2), (2, 2)] {
                    let mut repeated = Vec::new();
                    for y in 0..2 * dy {
                        for x in 0..3 * dx {
                            let index = (y / dy * 3 + x / dx) * channels;
                            repeated.extend_from_slice(&samples[index..index + channels]);
                        }
                    }
                    let narrow: Vec<u8> = samples.iter().map(|&v| v as u8).collect();
                    let repeated_narrow: Vec<u8> = repeated.iter().map(|&v| v as u8).collect();
                    for use_u8 in [false, true] {
                        if use_u8 && source_precision > 8 {
                            continue;
                        }
                        let input = EncodeInput {
                            width: 3,
                            height: 2,
                            precision: source_precision,
                            color_space: source_space,
                            samples: if use_u8 {
                                SampleData::U8(&narrow)
                            } else {
                                SampleData::U16(&samples)
                            },
                        };
                        let expanded = EncodeInput {
                            width: (3 * dx) as u16,
                            height: (2 * dy) as u16,
                            samples: if use_u8 {
                                SampleData::U8(&repeated_narrow)
                            } else {
                                SampleData::U16(&repeated)
                            },
                            ..input
                        };
                        // Pyramid raster sampling also uses precisions 2..16.
                        for precision in 2..=16 {
                            for cmyk_polarity in
                                [CmykPolarity::AdobeInverted, CmykPolarity::Conventional]
                            {
                                let transform = ColorTransform {
                                    precision,
                                    space,
                                    cmyk_polarity,
                                };
                                for component in 0..channels {
                                    for (x, y) in [(0, 0), (1, 0), (2, 1), (4, 0), (1, 3), (5, 3)] {
                                        // Each general-path footprint contains
                                        // copies of exactly one source pixel.
                                        let expected = resample(
                                            &expanded, transform, component, x, y, channels, 1, 1,
                                            dx, dy,
                                        );
                                        for (h, v) in [(1, 1), (2, 2), (3, 1), (4, 4)] {
                                            assert_eq!(
                                                resample(
                                                    &input, transform, component, x, y, channels,
                                                    h, v, h, v
                                                ),
                                                expected
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fractional_area_footprints_and_edge_replication() {
        let input = EncodeInput {
            width: 3,
            height: 1,
            precision: 8,
            color_space: ColorSpace::YCbCr,
            samples: SampleData::U8(&[128, 0, 128, 128, 30, 128, 128, 90, 128]),
        };
        assert_eq!(
            resample(
                &input,
                ColorTransform::new(8, ColorSpace::YCbCr),
                1,
                0,
                0,
                3,
                2,
                1,
                3,
                1
            ),
            10
        );
        assert_eq!(
            resample(
                &input,
                ColorTransform::new(8, ColorSpace::YCbCr),
                1,
                1,
                0,
                3,
                2,
                1,
                3,
                1
            ),
            70
        );
        assert_eq!(
            resample(
                &input,
                ColorTransform::new(8, ColorSpace::YCbCr),
                1,
                0,
                0,
                3,
                1,
                1,
                2,
                1
            ),
            15
        );
        assert_eq!(
            resample(
                &input,
                ColorTransform::new(8, ColorSpace::YCbCr),
                1,
                1,
                0,
                3,
                1,
                1,
                2,
                1
            ),
            90
        );
        let input = EncodeInput {
            width: 4,
            height: 2,
            precision: 8,
            color_space: ColorSpace::Grayscale,
            samples: SampleData::U8(&[0, 10, 20, 30, 40, 50, 60, 70]),
        };
        assert_eq!(
            resample(
                &input,
                ColorTransform::new(8, ColorSpace::Grayscale),
                0,
                0,
                0,
                1,
                1,
                1,
                4,
                2
            ),
            35
        );
    }

    #[test]
    fn jfif_primary_colors_and_neutral_chroma() {
        for (rgb, want) in [
            ([0, 0, 0], [0, 128, 128]),
            ([255, 255, 255], [255, 128, 128]),
            ([255, 0, 0], [76, 85, 255]),
            ([0, 255, 0], [150, 44, 21]),
            ([0, 0, 255], [29, 255, 107]),
        ] {
            let input = EncodeInput {
                width: 1,
                height: 1,
                precision: 8,
                color_space: ColorSpace::Rgb,
                samples: SampleData::U8(&rgb),
            };
            for (c, expected) in want.into_iter().enumerate() {
                assert_eq!(
                    resample(
                        &input,
                        ColorTransform::new(8, ColorSpace::YCbCr),
                        c,
                        0,
                        0,
                        3,
                        1,
                        1,
                        1,
                        1
                    ),
                    expected
                );
            }
        }
    }

    #[test]
    fn fast_quantize_matches_scalar_resample_across_subsamplings_and_odd_sizes() {
        let mut seed = 0x4f1b_9c23u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        for (w, h) in [
            (1u16, 1u16),
            (2, 2),
            (3, 5),
            (10, 10),
            (11, 13),
            (17, 19),
            (33, 25),
        ] {
            let pixels: Vec<u8> = (0..w as usize * h as usize * 3)
                .map(|i| match i % 17 {
                    0 => 0,
                    1 => 255,
                    _ => (next() >> 24) as u8,
                })
                .collect();
            let input = EncodeInput {
                width: w,
                height: h,
                precision: 8,
                color_space: ColorSpace::Rgb,
                samples: SampleData::U8(&pixels),
            };
            for subsampling in [
                Subsampling::S444,
                Subsampling::S422,
                Subsampling::S420,
                Subsampling::S440,
                Subsampling::S411,
                Subsampling::S410,
            ] {
                for rgb_to_ycbcr in [true, false] {
                    let options = EncodeOptions {
                        quality: 75,
                        subsampling,
                        rgb_to_ycbcr,
                        ..Default::default()
                    };
                    let fast = quantize(&input, options).unwrap();
                    let portable = crate::simd::portable(|| quantize(&input, options).unwrap());
                    // Reference via zero scratch budget forces the scalar `resample` fallback.
                    let mut ref_components = fast.components.clone();
                    let max_h = ref_components
                        .iter()
                        .map(|c| c.spec.horizontal_sampling as usize)
                        .max()
                        .unwrap();
                    let max_v = ref_components
                        .iter()
                        .map(|c| c.spec.vertical_sampling as usize)
                        .max()
                        .unwrap();
                    let space = if rgb_to_ycbcr {
                        ColorSpace::YCbCr
                    } else {
                        ColorSpace::Rgb
                    };
                    for (i, c) in ref_components.iter_mut().enumerate() {
                        let recip = fdct_reciprocals(&c.quantization);
                        for by in 0..c.blocks_high {
                            for bx in 0..c.blocks_wide {
                                let mut block = [0u16; 64];
                                for y in 0..8 {
                                    for x in 0..8 {
                                        let sx = (bx * 8 + x).min(c.width - 1);
                                        let sy = (by * 8 + y).min(c.height - 1);
                                        block[y * 8 + x] = resample(
                                            &input,
                                            ColorTransform::new(8, space),
                                            i,
                                            sx,
                                            sy,
                                            3,
                                            c.spec.horizontal_sampling as usize,
                                            c.spec.vertical_sampling as usize,
                                            max_h,
                                            max_v,
                                        );
                                    }
                                }
                                c.blocks[by * c.blocks_wide + bx] =
                                    fdct_with_reciprocals(&block, &c.quantization, &recip, 8);
                            }
                        }
                    }
                    for ch in 0..3 {
                        assert_eq!(
                            fast.components[ch].blocks, ref_components[ch].blocks,
                            "AVX2 mismatch {w}x{h} {subsampling:?} ycc={rgb_to_ycbcr} ch={ch}"
                        );
                        assert_eq!(
                            portable.components[ch].blocks, ref_components[ch].blocks,
                            "portable mismatch {w}x{h} {subsampling:?} ycc={rgb_to_ycbcr} ch={ch}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn streaming_pixel_encoder_matches_quantize_plus_encode_coefficients_byte_for_byte() {
        let mut seed = 0x92d6_8ca1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        for (w, h) in [(1u16, 1u16), (7, 9), (17, 19), (33, 25)] {
            let rgb: Vec<u8> = (0..w as usize * h as usize * 3)
                .map(|_| (next() >> 24) as u8)
                .collect();
            let input_rgb = EncodeInput {
                width: w,
                height: h,
                precision: 8,
                color_space: ColorSpace::Rgb,
                samples: SampleData::U8(&rgb),
            };
            for subsampling in [
                Subsampling::S444,
                Subsampling::S422,
                Subsampling::S420,
                Subsampling::S440,
                Subsampling::S411,
                Subsampling::S410,
            ] {
                for (quality, rgb_to_ycbcr, optimize_huffman, restart_interval) in [
                    (75u8, true, true, 0u16),
                    (100, true, true, 3),
                    (85, false, true, 0),
                    (75, true, false, 2),
                ] {
                    let options = EncodeOptions {
                        quality,
                        subsampling,
                        rgb_to_ycbcr,
                        coding: CodingOptions {
                            optimize_huffman,
                            restart_interval,
                            ..CodingOptions::default()
                        },
                        ..EncodeOptions::default()
                    };
                    let direct = encode_samples(&input_rgb, options).unwrap();
                    let coeffs = quantize(&input_rgb, options).unwrap();
                    let reference = crate::encode_coefficients(&coeffs, options.coding).unwrap();
                    assert_eq!(
                        direct, reference,
                        "rgb {w}x{h} {subsampling:?} q={quality} ycc={rgb_to_ycbcr} opt={optimize_huffman} dri={restart_interval}"
                    );
                }
            }
            // 8-bit and 12-bit grayscale (including wide >6-bit amplitudes).
            let g8: Vec<u8> = (0..w as usize * h as usize)
                .map(|_| (next() >> 24) as u8)
                .collect();
            let g12: Vec<u16> = (0..w as usize * h as usize)
                .map(|_| ((next() >> 20) & 0xfff) as u16)
                .collect();
            for (prec, data) in [(8u8, SampleData::U8(&g8)), (12u8, SampleData::U16(&g12))] {
                let input_g = EncodeInput {
                    width: w,
                    height: h,
                    precision: prec,
                    color_space: ColorSpace::Grayscale,
                    samples: data,
                };
                for (optimize_huffman, restart_interval) in [(true, 0u16), (true, 2), (false, 1)] {
                    let options = EncodeOptions {
                        quality: 85,
                        precision: prec,
                        coding: CodingOptions {
                            optimize_huffman,
                            restart_interval,
                            ..CodingOptions::default()
                        },
                        ..EncodeOptions::default()
                    };
                    let direct = encode_samples(&input_g, options).unwrap();
                    let coeffs = quantize(&input_g, options).unwrap();
                    let reference = crate::encode_coefficients(&coeffs, options.coding).unwrap();
                    assert_eq!(
                        direct, reference,
                        "gray{prec} {w}x{h} opt={optimize_huffman} dri={restart_interval}"
                    );
                }
            }
        }
    }
}
