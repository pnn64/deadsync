//! ITGmania libmad FPM_64BIT requantization.
//! Requantization and stereo coefficients adapted from libmad layer3.c.
//! Copyright (C) 2000-2004 Underbit Technologies, Inc.
//! SPDX-License-Identifier: GPL-2.0-or-later
use super::fixed_polyphase::{Q28, multiply};
use crate::{
    ChannelMode, Error, FrameHeader, GranuleChannel, MpegVersion, bands::Bands,
    scalefactors::ScaleFactors,
};

const PRETAB: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];
const ROOT: [Q28; 7] = [
    Q28(0x09837f05),
    Q28(0x0b504f33),
    Q28(0x0d744fcd),
    Q28(0x10000000),
    Q28(0x1306fe0a),
    Q28(0x16a09e66),
    Q28(0x1ae89f99),
];
const PAN: [Q28; 7] = [
    Q28(0x00000000),
    Q28(0x0361962f),
    Q28(0x05db3d74),
    Q28(0x08000000),
    Q28(0x0a24c28c),
    Q28(0x0c9e69d1),
    Q28(0x10000000),
];
const INTENSITY_LSF: [[Q28; 15]; 2] = [
    [
        Q28(0x0d744fcd),
        Q28(0x0b504f33),
        Q28(0x09837f05),
        Q28(0x08000000),
        Q28(0x06ba27e6),
        Q28(0x05a8279a),
        Q28(0x04c1bf83),
        Q28(0x04000000),
        Q28(0x035d13f3),
        Q28(0x02d413cd),
        Q28(0x0260dfc1),
        Q28(0x02000000),
        Q28(0x01ae89fa),
        Q28(0x016a09e6),
        Q28(0x01306fe1),
    ],
    [
        Q28(0x0b504f33),
        Q28(0x08000000),
        Q28(0x05a8279a),
        Q28(0x04000000),
        Q28(0x02d413cd),
        Q28(0x02000000),
        Q28(0x016a09e6),
        Q28(0x01000000),
        Q28(0x00b504f3),
        Q28(0x00800000),
        Q28(0x005a827a),
        Q28(0x00400000),
        Q28(0x002d413d),
        Q28(0x00200000),
        Q28(0x0016a09e),
    ],
];

const POWERS: &[[u8; 4]] = include_bytes!("requant.fpm-64bit.le").as_chunks::<4>().0;
const ONE: Q28 = Q28(1 << 28);

#[inline(always)]
const fn requant_power(value: i16, exponent: i32) -> Q28 {
    if value == 0 {
        return Q28(0);
    }
    let entry = u32::from_le_bytes(POWERS[value.unsigned_abs() as usize]);
    let sign = (value >> 15) as i32;
    let basis = (entry & ((1 << 27) - 1)) as i32;
    let shift = (entry >> 27) as i32 + exponent / 4;
    let fraction = exponent % 4;
    let scaled = match shift {
        ..=-32 => 0,
        -31..0 => basis.wrapping_add(1 << (-shift - 1)) >> -shift,
        0..5 => basis << shift,
        _ => i32::MAX,
    };
    let result = if fraction == 0 {
        scaled
    } else {
        multiply(Q28(scaled), ROOT[(fraction + 3) as usize]).0
    };
    Q28((result ^ sign).wrapping_sub(sign))
}

const FIRST_CACHED_GAIN: i32 = -144;
static SMALL_GAINS: [[Q28; 256]; 190] = {
    let mut cache = [[Q28(0); 256]; 190];
    let mut gain = 0;
    while gain < cache.len() {
        let mut index = 0;
        while index < cache[gain].len() {
            cache[gain][index] = requant_power(index as i16 - 128, FIRST_CACHED_GAIN + gain as i32);
            index += 1;
        }
        gain += 1;
    }
    cache
};

#[inline(always)]
fn small_gain(exponent: i32) -> Option<&'static [Q28; 256]> {
    SMALL_GAINS.get((exponent - FIRST_CACHED_GAIN) as usize)
}

#[inline(always)]
fn apply_cached(value: i16, exponent: i32, row: &[Q28; 256]) -> Q28 {
    let index = (i32::from(value) + 128) as usize;
    if let Some(&sample) = row.get(index) {
        sample
    } else {
        requant_power(value, exponent)
    }
}
fn intensity(
    version: MpegVersion,
    position: u8,
    width: Option<u8>,
    scale: bool,
) -> Option<(Q28, Q28)> {
    if version == MpegVersion::Mpeg1 {
        let i = usize::from(position);
        (i <= 6).then(|| (PAN[i], PAN[6 - i]))
    } else if width.is_some_and(|width| width > 7 || position as u16 == ((1u16 << width) - 1)) {
        None
    } else if position == 0 {
        Some((ONE, ONE))
    } else {
        let i = usize::from((position - 1) / 2);
        let intensity = *INTENSITY_LSF[usize::from(scale)].get(i)?;
        Some(if position & 1 != 0 {
            (intensity, ONE)
        } else {
            (ONE, intensity)
        })
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx2")]
unsafe fn mid_side_q28_avx2(left: &mut [Q28; 576], right: &mut [Q28; 576]) {
    use core::arch::x86_64::*;
    let factor = _mm256_set1_epi32(ROOT[1].0);
    let lp = left.as_mut_ptr().cast::<i32>();
    let rp = right.as_mut_ptr().cast::<i32>();
    let mut i = 0usize;
    while i < 576 {
        // SAFETY: `i <= 568`, so 8 `i32` (`Q28`) values are in bounds for both arrays.
        unsafe {
            let m = _mm256_loadu_si256(lp.add(i).cast());
            let s = _mm256_loadu_si256(rp.add(i).cast());
            let sum = _mm256_add_epi32(m, s);
            let diff = _mm256_sub_epi32(m, s);

            let sum_e = _mm256_srli_epi64::<28>(_mm256_mul_epi32(sum, factor));
            let sum_o = _mm256_srli_epi64::<28>(_mm256_mul_epi32(_mm256_srli_epi64::<32>(sum), factor));
            let out_l = _mm256_blend_epi32::<0xaa>(sum_e, _mm256_slli_epi64::<32>(sum_o));

            let diff_e = _mm256_srli_epi64::<28>(_mm256_mul_epi32(diff, factor));
            let diff_o = _mm256_srli_epi64::<28>(_mm256_mul_epi32(_mm256_srli_epi64::<32>(diff), factor));
            let out_r = _mm256_blend_epi32::<0xaa>(diff_e, _mm256_slli_epi64::<32>(diff_o));

            _mm256_storeu_si256(lp.add(i).cast(), out_l);
            _mm256_storeu_si256(rp.add(i).cast(), out_r);
        }
        i += 8;
    }
}

pub(super) fn adjust_mixed_factors(factors: &mut ScaleFactors) {
    // LSF transmitted 6 followed by 27 scalefactors. In this profile the
    // first 3 are long and the remaining 30 address short windows.
    let short = factors.short;
    let widths = factors.short_width;
    factors.short[1] = factors.long[3..6].try_into().unwrap();
    factors.short_width[1] = factors.long_width[3..6].try_into().unwrap();
    factors.short[2..12].copy_from_slice(&short[3..]);
    factors.short_width[2..12].copy_from_slice(&widths[3..]);
    factors.short[12] = [0; 3];
    factors.short_width[12] = [0; 3];
}

pub(super) fn requantize(
    input: &[i16; 576],
    info: &GranuleChannel,
    factors: &ScaleFactors,
    bands: Bands,
    output: &mut [Q28; 576],
) -> Result<(), Error> {
    if info.block_type > 3 {
        return Err(Error::Invalid("requantization block shape"));
    }
    let blocks = input.as_chunks::<16>().0;
    let Some(last) = blocks
        .iter()
        .rposition(|block| block.iter().fold(0, |bits, &value| bits | value) != 0)
    else {
        output.fill(Q28(0));
        return Ok(());
    };
    let last_in_block = blocks[last].iter().rposition(|&value| value != 0).unwrap();
    let active_end = last * 16 + last_in_block + 1;
    let gain = i32::from(info.global_gain) - 210;
    let scale = 2 << u8::from(info.scalefac_scale);
    let short = info.block_type == 2;
    if short {
        output.fill(Q28(0));
    } else {
        output[active_end..].fill(Q28(0));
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
        let exponent = gain - exponent;
        let samples = output[start..end].iter_mut().zip(&input[start..end]);
        if let Some(row) = small_gain(exponent) {
            for (sample, &value) in samples {
                *sample = apply_cached(value, exponent, row);
            }
        } else {
            for (sample, &value) in samples {
                *sample = requant_power(value, exponent);
            }
        }
    }
    if short {
        let mut source = if info.mixed_block {
            bands.mixed_lines()
        } else {
            0
        };
        for band in if info.mixed_block {
            bands.mixed_short_start()
        } else {
            0
        }..13
        {
            let start = bands.short()[band] as usize;
            let end = bands.short()[band + 1] as usize;
            for window in 0..3 {
                let values = &input[source..source + end - start];
                source += values.len();
                if values.iter().all(|&value| value == 0) {
                    continue;
                }
                let exponent = scale * factors.short[band][window] as i32
                    + 8 * info.subblock_gain[window] as i32;
                for (line, &value) in (start..end).zip(values) {
                    output[3 * line + window] = requant_power(value, gain - exponent);
                }
            }
        }
        debug_assert_eq!(source, 576);
    }
    Ok(())
}

pub(super) fn stereo(
    header: FrameHeader,
    info: &[GranuleChannel; 2],
    factors: &[ScaleFactors; 2],
    bands: Bands,
    spectra: &mut [[Q28; 576]; 2],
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
        if crate::fixed_polyphase::has_avx2() {
            #[allow(unsafe_code)]
            // SAFETY: AVX2 availability is checked above.
            unsafe { mid_side_q28_avx2(left, right) };
            return Ok(());
        }
        for (left, right) in left.iter_mut().zip(right) {
            let mid = *left;
            let side = *right;
            *left = multiply(mid + side, ROOT[1]);
            *right = multiply(mid - side, ROOT[1]);
        }
        return Ok(());
    }
    let [left, right] = spectra;
    let short = info[1].block_type == 2;
    let mixed = info[1].mixed_block;
    let mid_side = mode & 2 != 0;
    let mut short_bounds = [if mixed { bands.mixed_short_start() } else { 0 }; 3];
    let mut short_nonzero = false;
    if short {
        for (window, bound) in short_bounds.iter_mut().enumerate() {
            for band in (if mixed { bands.mixed_short_start() } else { 0 }..13).rev() {
                if (bands.short()[band] as usize..bands.short()[band + 1] as usize)
                    .any(|n| right[3 * n + window] != Q28(0))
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
            .any(|&v| v != Q28(0))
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
            intensity(
                header.version(),
                factors[1].long[band],
                (band < 21).then_some(factors[1].long_width[band]),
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
                *left = multiply(value, left_gain);
                *right = multiply(value, right_gain);
            }
        } else if mid_side {
            for (left, right) in left.iter_mut().zip(right) {
                let mid = *left;
                let side = *right;
                *left = multiply(mid + side, ROOT[1]);
                *right = multiply(mid - side, ROOT[1]);
            }
        }
    }
    if short {
        for (window, &bound) in short_bounds.iter().enumerate() {
            let first = if mid_side {
                if mixed { bands.mixed_short_start() } else { 0 }
            } else {
                bound
            };
            for band in first..13 {
                let gains = if band >= bound {
                    intensity(
                        header.version(),
                        factors[1].short[band][window],
                        (band
                            < if mixed && bands.mixed_short_start() == 1 {
                                11
                            } else {
                                12
                            })
                        .then_some(factors[1].short_width[band][window]),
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
                        left[line] = multiply(value, left_gain);
                        right[line] = multiply(value, right_gain);
                    }
                } else if mid_side {
                    for frequency in bands.short()[band] as usize..bands.short()[band + 1] as usize
                    {
                        let line = 3 * frequency + window;
                        let mid = left[line];
                        let side = right[line];
                        left[line] = multiply(mid + side, ROOT[1]);
                        right[line] = multiply(mid - side, ROOT[1]);
                    }
                }
            }
        }
    }
    Ok(())
}
