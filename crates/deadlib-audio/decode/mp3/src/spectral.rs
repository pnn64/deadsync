use crate::{
    ChannelMode, Error, FrameHeader, GranuleChannel, MpegVersion, bands::Bands, bits::BitReader,
    huffman, scalefactors::ScaleFactors,
};
const PRETAB: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];
// The largest codeword magnitude is 15 plus the 13-bit extension.
const MAX_CODED_VALUE: i32 = 15 + ((1 << 13) - 1);
const REQUANT_POWERS: usize = (2 * MAX_CODED_VALUE + 1) as usize;

struct RequantTables {
    powers: [f64; REQUANT_POWERS],
    amplitudes: [[u64; 2]; 4],
}
static REQUANT_TABLES: std::sync::LazyLock<RequantTables> = std::sync::LazyLock::new(|| {
    let half = std::hint::black_box(-0.5f64).exp2();
    RequantTables {
        // Keep the platform math rounding rather than constant-folding.
        powers: std::array::from_fn(|i| {
            let value = i as i32 - MAX_CODED_VALUE;
            let value = std::hint::black_box(f64::from(value));
            value.abs().powf(4.0 / 3.0).copysign(value)
        }),
        amplitudes: std::array::from_fn(|n| {
            let gain = std::hint::black_box((n as f64 - 210.0) * 0.25).exp2();
            [gain.to_bits(), (gain * half).to_bits()]
        }),
    }
});

static MPEG1_INTENSITY: std::sync::LazyLock<[(f64, f64); 5]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|n| {
        // Use runtime tan so cached gains retain the uncached math rounding.
        let position = std::hint::black_box((n + 1) as f64);
        let ratio = (std::f64::consts::PI * position / 12.0).tan();
        (ratio / (1.0 + ratio), 1.0 / (1.0 + ratio))
    })
});

/// Decodes big-values pairs and count1 quads. Incomplete final count1 words are
/// stuffing; incomplete big-values words are errors. On error, output is invalid
/// and the bit cursor remains at its original position.
pub fn quantized(
    bits: &mut BitReader<'_>,
    info: &GranuleChannel,
    bands: Bands,
    output: &mut [i16; 576],
) -> Result<usize, Error> {
    if info.big_values > 288 || info.block_type > 3 {
        return Err(Error::Invalid("spectral granule fields"));
    }
    let (first, second) = if info.block_type == 2 {
        let first = if info.mixed_block {
            // Mixed region zero has eight band entries. Short bands have a
            // separate entry for each of their three windows.
            let entries = 8 - bands.mixed_long_bands();
            let start = bands.mixed_short_start();
            let stop = start + entries / 3;
            let short = bands.short();
            bands.mixed_lines()
                + 3 * usize::from(short[stop] - short[start])
                + entries % 3 * usize::from(short[stop + 1] - short[stop])
        } else {
            3 * bands.short()[3] as usize
        };
        (first, 576)
    } else if info.block_type != 0 {
        (
            bands
                .long()
                .get(info.region0_count as usize + 1)
                .copied()
                .unwrap_or(576) as usize,
            576,
        )
    } else {
        (
            bands
                .long()
                .get(info.region0_count as usize + 1)
                .copied()
                .unwrap_or(576) as usize,
            bands
                .long()
                .get(info.region0_count as usize + info.region1_count as usize + 2)
                .copied()
                .unwrap_or(576) as usize,
        )
    };
    let limit = (info.big_values as usize) * 2;
    let boundaries = [0, first.min(limit), second.min(limit), limit];
    huffman::decode_granule(bits, info.table_select, boundaries, info.count1_table, output)
}

#[cold]
#[inline(never)]
fn power_slow(value: i16, scale: f64) -> f64 {
    let value = f64::from(value);
    value.abs().powf(4.0 / 3.0).copysign(value) * scale
}

#[inline(always)]
fn power(value: i16, scale: f64, powers: &[f64; REQUANT_POWERS]) -> f64 {
    if value == 0 {
        return 0.0;
    }
    let index = (i32::from(value) + MAX_CODED_VALUE) as usize;
    if let Some(&p) = powers.get(index) {
        p * scale
    } else {
        power_slow(value, scale)
    }
}

#[inline]
fn amplitude(exponent: i32, gains: &[u64; 2]) -> f64 {
    // All public inputs produce normal amplitudes. Cached products retain the
    // original gain * attenuation rounding; only the binary exponent changes.
    let base = if exponent & 1 == 0 {
        gains[0]
    } else {
        gains[1]
    };
    f64::from_bits(base - (((exponent as u64) >> 1) << 52))
}

#[inline]
fn gain_products(gain: u8, tables: &RequantTables) -> [u64; 2] {
    let shift = (u64::from(gain) >> 2) << 52;
    tables.amplitudes[usize::from(gain & 3)].map(|bits| bits + shift)
}
/// Requantization and short-block reordering into frequency order.
pub fn requantize(
    input: &[i16; 576],
    info: &GranuleChannel,
    factors: &ScaleFactors,
    bands: Bands,
    output: &mut [f64; 576],
) -> Result<(), Error> {
    if info.block_type > 3 {
        return Err(Error::Invalid("requantization block shape"));
    }
    let tables = &*REQUANT_TABLES;
    let powers = &tables.powers;
    let blocks = input.as_chunks::<16>().0;
    let Some(last) = blocks
        .iter()
        .rposition(|block| block.iter().fold(0, |bits, &value| bits | value) != 0)
    else {
        output.fill(0.0);
        return Ok(());
    };
    let last_in_block = blocks[last].iter().rposition(|&value| value != 0).unwrap();
    let active_end = last * 16 + last_in_block + 1;
    let gains = gain_products(info.global_gain, tables);
    let scale = 1 + i32::from(info.scalefac_scale);
    let short = info.block_type == 2;
    if short {
        output.fill(0.0);
    } else {
        output[active_end..].fill(0.0);
    }
    let long_bands = if !short {
        22
    } else if info.mixed_block {
        bands.mixed_long_bands()
    } else {
        0
    };
    for (band, &pre) in PRETAB.iter().enumerate().take(long_bands) {
        let start = bands.long()[band] as usize;
        if start >= active_end {
            break;
        }
        let end = (bands.long()[band + 1] as usize).min(active_end);
        let exponent =
            scale * (factors.long[band] as i32 + if factors.preflag { pre as i32 } else { 0 });
        let amplitude = amplitude(exponent, &gains);
        for (sample, &value) in output[start..end].iter_mut().zip(&input[start..end]) {
            *sample = power(value, amplitude, powers);
        }
    }
    if short {
        let mut source = if info.mixed_block {
            bands.mixed_lines()
        } else {
            0
        };
        for band in if info.mixed_block { 3 } else { 0 }..13 {
            let start = bands.short()[band] as usize;
            let end = bands.short()[band + 1] as usize;
            for window in 0..3 {
                let values = &input[source..source + end - start];
                source += values.len();
                if values.iter().all(|&value| value == 0) {
                    continue;
                }
                let exponent = scale * factors.short[band][window] as i32
                    + 4 * info.subblock_gain[window] as i32;
                let amplitude = amplitude(exponent, &gains);
                for (line, &value) in (start..end).zip(values) {
                    output[3 * line + window] = power(value, amplitude, powers);
                }
            }
        }
        debug_assert_eq!(source, 576);
    }
    Ok(())
}

fn intensity(version: MpegVersion, position: u8, width: u8, scale: bool) -> Option<(f64, f64)> {
    if version == MpegVersion::Mpeg1 {
        match position {
            0 => Some((0.0, 1.0)),
            6 => Some((1.0, 0.0)),
            1..=5 => Some(MPEG1_INTENSITY[(position - 1) as usize]),
            _ => None,
        }
    } else if width > 7 || (width != 0 && position as u16 == ((1u16 << width) - 1)) {
        None
    } else {
        let step = if scale { 0.5 } else { 0.25 };
        if position == 0 {
            Some((1.0, 1.0))
        } else if position & 1 != 0 {
            Some(((-step * f64::from(position.div_ceil(2))).exp2(), 1.0))
        } else {
            Some((1.0, (-step * f64::from(position / 2)).exp2()))
        }
    }
}
/// Applies intensity stereo above independently determined right-channel zero
/// bounds and mid/side only on lines not handled by intensity stereo.
pub fn stereo(
    header: FrameHeader,
    info: &[GranuleChannel; 2],
    factors: &[ScaleFactors; 2],
    bands: Bands,
    spectra: &mut [[f64; 576]; 2],
) -> Result<(), Error> {
    if header.channel_mode() != ChannelMode::JointStereo {
        return Ok(());
    }
    let mode = header.mode_extension();
    if mode == 0 {
        return Ok(());
    }
    if info[0].block_type != info[1].block_type || info[0].mixed_block != info[1].mixed_block {
        return Err(Error::Invalid("joint-stereo block mismatch"));
    }
    if mode == 2 {
        let [left, right] = spectra;
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            #[allow(unsafe_code)]
            // SAFETY: AVX is verified above.
            unsafe { mid_side_avx(left, right) };
            return Ok(());
        }
        for (left, right) in left.iter_mut().zip(right) {
            let mid = *left;
            let side = *right;
            *left = (mid + side) * std::f64::consts::FRAC_1_SQRT_2;
            *right = (mid - side) * std::f64::consts::FRAC_1_SQRT_2;
        }
        return Ok(());
    }
    let [left, right] = spectra;
    let short = info[1].block_type == 2;
    let mixed = info[1].mixed_block;
    let mid_side = mode & 2 != 0;
    let mut short_bounds = [if mixed { 3 } else { 0 }; 3];
    let mut short_nonzero = false;
    if short {
        for (window, bound) in short_bounds.iter_mut().enumerate() {
            for band in (if mixed { 3 } else { 0 }..13).rev() {
                if (bands.short()[band] as usize..bands.short()[band + 1] as usize)
                    .any(|n| right[3 * n + window] != 0.0)
                {
                    *bound = band + 1;
                    short_nonzero = true;
                    break;
                }
            }
        }
    }
    let long_bands = if short {
        if mixed { bands.mixed_long_bands() } else { 0 }
    } else {
        22
    };
    let long_count = if short_nonzero { 0 } else { long_bands };
    let mut long_bound = 0;
    for band in (0..long_count).rev() {
        if right[bands.long()[band] as usize..bands.long()[band + 1] as usize]
            .iter()
            .any(|&v| v != 0.0)
        {
            long_bound = band + 1;
            break;
        }
    }
    // Every line belongs to one long band or one short-window band. Select
    // its transform once, without flags or a second pass over the spectra.
    let first_long = if mid_side { 0 } else { long_bound };
    let last_long = if mid_side { long_bands } else { long_count };
    for band in first_long..last_long {
        let gains = if band >= long_bound && band < long_count {
            let sf = band.min(20);
            // The uncoded top band inherits pan only if its predecessor is
            // intensity coded; otherwise retain the ordinary top-band rule.
            let top_only = long_bound == 21;
            intensity(
                header.version(),
                if top_only {
                    if header.version() == MpegVersion::Mpeg1 {
                        3
                    } else {
                        0
                    }
                } else {
                    factors[1].long[sf]
                },
                if top_only {
                    0
                } else {
                    factors[1].long_width[sf]
                },
                factors[1].intensity_scale,
            )
        } else {
            None
        };
        let start = bands.long()[band] as usize;
        let end = bands.long()[band + 1] as usize;
        let left = &mut left[start..end];
        let right = &mut right[start..end];
        if let Some((left_gain, right_gain)) = gains {
            for (left, right) in left.iter_mut().zip(right) {
                let value = *left;
                *left = value * left_gain;
                *right = value * right_gain;
            }
        } else if mid_side {
            for (left, right) in left.iter_mut().zip(right) {
                let mid = *left;
                let side = *right;
                *left = (mid + side) * std::f64::consts::FRAC_1_SQRT_2;
                *right = (mid - side) * std::f64::consts::FRAC_1_SQRT_2;
            }
        }
    }
    if short {
        for (window, &bound) in short_bounds.iter().enumerate() {
            let first = if mid_side {
                if mixed { 3 } else { 0 }
            } else {
                bound
            };
            for band in first..13 {
                let gains = if band >= bound {
                    let sf = band.min(11);
                    let top_only = bound == 12;
                    intensity(
                        header.version(),
                        if top_only {
                            if header.version() == MpegVersion::Mpeg1 {
                                3
                            } else {
                                0
                            }
                        } else {
                            factors[1].short[sf][window]
                        },
                        if top_only {
                            0
                        } else {
                            factors[1].short_width[sf][window]
                        },
                        factors[1].intensity_scale,
                    )
                } else {
                    None
                };
                if let Some((left_gain, right_gain)) = gains {
                    for frequency in bands.short()[band] as usize..bands.short()[band + 1] as usize
                    {
                        let line = 3 * frequency + window;
                        let value = left[line];
                        left[line] = value * left_gain;
                        right[line] = value * right_gain;
                    }
                } else if mid_side {
                    for frequency in bands.short()[band] as usize..bands.short()[band + 1] as usize
                    {
                        let line = 3 * frequency + window;
                        let mid = left[line];
                        let side = right[line];
                        left[line] = (mid + side) * std::f64::consts::FRAC_1_SQRT_2;
                        right[line] = (mid - side) * std::f64::consts::FRAC_1_SQRT_2;
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx")]
unsafe fn mid_side_avx(left: &mut [f64; 576], right: &mut [f64; 576]) {
    use core::arch::x86_64::{
        _mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_storeu_pd,
        _mm256_sub_pd,
    };
    let inv_sqrt2 = _mm256_set1_pd(std::f64::consts::FRAC_1_SQRT_2);
    let lp = left.as_mut_ptr();
    let rp = right.as_mut_ptr();
    let mut i = 0usize;
    while i < 576 {
        // SAFETY: `i <= 572`, so 4 `f64`s are in bounds for both 576-element arrays.
        unsafe {
            let m = _mm256_loadu_pd(lp.add(i));
            let s = _mm256_loadu_pd(rp.add(i));
            _mm256_storeu_pd(lp.add(i), _mm256_mul_pd(_mm256_add_pd(m, s), inv_sqrt2));
            _mm256_storeu_pd(rp.add(i), _mm256_mul_pd(_mm256_sub_pd(m, s), inv_sqrt2));
        }
        i += 4;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn amplitudes_preserve_platform_math_for_every_public_gain_and_exponent() {
        for gain in 0..=u8::MAX {
            let original_gain = ((std::hint::black_box(gain) as f64 - 210.0) * 0.25).exp2();
            let gains = super::gain_products(gain, &super::REQUANT_TABLES);
            for exponent in 0..=1530 {
                let expected =
                    original_gain * (-0.5 * std::hint::black_box(exponent) as f64).exp2();
                assert_eq!(
                    super::amplitude(exponent, &gains).to_bits(),
                    expected.to_bits()
                );
            }
        }
    }
}
