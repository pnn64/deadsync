//! ITGmania libmad fixed-point Layer III hybrid reconstruction.
//! Transform schedule and coefficients adapted from libmad layer3.c.
//! Copyright (C) 2000-2004 Underbit Technologies, Inc.
//! SPDX-License-Identifier: GPL-2.0-or-later

use super::fixed_polyphase::{Q28, multiply};

const ALIAS_CS: [Q28; 8] = [
    Q28(0x0db84a81),
    Q28(0x0e1b9d7f),
    Q28(0x0f31adcf),
    Q28(0x0fbba815),
    Q28(0x0feda417),
    Q28(0x0ffc8fc8),
    Q28(0x0fff964c),
    Q28(0x0ffff8d3),
];
const ALIAS_CA: [Q28; 8] = [
    Q28(-0x083b5fe7),
    Q28(-0x078c36d2),
    Q28(-0x05039814),
    Q28(-0x02e91dd1),
    Q28(-0x0183603a),
    Q28(-0x00a7cb87),
    Q28(-0x003a2847),
    Q28(-0x000f27b4),
];
const LONG_WINDOW: [Q28; 36] = [
    Q28(0x00b2aa3e),
    Q28(0x0216a2a2),
    Q28(0x03768962),
    Q28(0x04cfb0e2),
    Q28(0x061f78aa),
    Q28(0x07635284),
    Q28(0x0898c779),
    Q28(0x09bd7ca0),
    Q28(0x0acf37ad),
    Q28(0x0bcbe352),
    Q28(0x0cb19346),
    Q28(0x0d7e8807),
    Q28(0x0e313245),
    Q28(0x0ec835e8),
    Q28(0x0f426cb5),
    Q28(0x0f9ee890),
    Q28(0x0fdcf549),
    Q28(0x0ffc19fd),
    Q28(0x0ffc19fd),
    Q28(0x0fdcf549),
    Q28(0x0f9ee890),
    Q28(0x0f426cb5),
    Q28(0x0ec835e8),
    Q28(0x0e313245),
    Q28(0x0d7e8807),
    Q28(0x0cb19346),
    Q28(0x0bcbe352),
    Q28(0x0acf37ad),
    Q28(0x09bd7ca0),
    Q28(0x0898c779),
    Q28(0x07635284),
    Q28(0x061f78aa),
    Q28(0x04cfb0e2),
    Q28(0x03768962),
    Q28(0x0216a2a2),
    Q28(0x00b2aa3e),
];
const SHORT_WINDOW: [Q28; 12] = [
    Q28(0x0216a2a2),
    Q28(0x061f78aa),
    Q28(0x09bd7ca0),
    Q28(0x0cb19346),
    Q28(0x0ec835e8),
    Q28(0x0fdcf549),
    Q28(0x0fdcf549),
    Q28(0x0ec835e8),
    Q28(0x0cb19346),
    Q28(0x09bd7ca0),
    Q28(0x061f78aa),
    Q28(0x0216a2a2),
];
const SHORT_IMDCT: [[Q28; 6]; 6] = [
    [
        Q28(0x09bd7ca0),
        Q28(-0x0ec835e8),
        Q28(-0x0216a2a2),
        Q28(0x0fdcf549),
        Q28(-0x061f78aa),
        Q28(-0x0cb19346),
    ],
    [
        Q28(-0x0cb19346),
        Q28(0x061f78aa),
        Q28(0x0fdcf549),
        Q28(0x0216a2a2),
        Q28(-0x0ec835e8),
        Q28(-0x09bd7ca0),
    ],
    [
        Q28(0x061f78aa),
        Q28(-0x0ec835e8),
        Q28(0x0ec835e8),
        Q28(-0x061f78aa),
        Q28(-0x061f78aa),
        Q28(0x0ec835e8),
    ],
    [
        Q28(-0x0ec835e8),
        Q28(-0x061f78aa),
        Q28(0x061f78aa),
        Q28(0x0ec835e8),
        Q28(0x0ec835e8),
        Q28(0x061f78aa),
    ],
    [
        Q28(0x0216a2a2),
        Q28(-0x061f78aa),
        Q28(0x09bd7ca0),
        Q28(-0x0cb19346),
        Q28(0x0ec835e8),
        Q28(-0x0fdcf549),
    ],
    [
        Q28(-0x0fdcf549),
        Q28(-0x0ec835e8),
        Q28(-0x0cb19346),
        Q28(-0x09bd7ca0),
        Q28(-0x061f78aa),
        Q28(-0x0216a2a2),
    ],
];
const SDCT: [Q28; 7] = [
    Q28(0x1f838b8d),
    Q28(0x1bb67ae8),
    Q28(0x18836fa3),
    Q28(0x1491b752),
    Q28(0x0af1d43a),
    Q28(0x058e86a0),
    Q28(-0x1e11f642),
];

macro_rules! sdct_schedule {
    ($x:ident, $multiply:ident) => {{
        let a0 = $x[3] + $x[5];
        let a1 = $x[3] - $x[5];
        let a2 = $x[6] + $x[2];
        let a3 = $x[6] - $x[2];
        let a4 = $x[1] + $x[7];
        let a5 = $x[1] - $x[7];
        let a6 = $x[8] + $x[0];
        let a7 = $x[8] - $x[0];

        let a8 = a0 + a2;
        let a9 = a0 - a2;
        let a10 = a0 - a6;
        let a11 = a2 - a6;
        let a12 = a8 + a6;
        let a13 = a1 - a3;
        let a14 = a13 + a7;
        let a15 = a3 + a7;
        let a16 = a1 - a7;
        let a17 = a1 + a3;

        let m0 = $multiply(a17, -SDCT[3]);
        let m1 = $multiply(a16, -SDCT[0]);
        let m2 = $multiply(a15, -SDCT[4]);
        let m3 = $multiply(a14, -SDCT[1]);
        let m4 = $multiply(a5, -SDCT[1]);
        let m5 = $multiply(a11, -SDCT[6]);
        let m6 = $multiply(a10, -SDCT[5]);
        let m7 = $multiply(a9, -SDCT[2]);

        let a18 = $x[4] + a4;
        let a19 = $x[4] * 2 - a4;
        let a20 = a19 + m5;
        let a21 = a19 - m5;
        let a22 = a19 + m6;
        let a23 = m4 + m2;
        let a24 = m4 - m2;
        let a25 = m4 + m1;

        [
            a18 + a12,
            m0 - a25,
            m7 - a20,
            m3,
            a21 - m6,
            a24 - m1,
            a12 - a18 * 2,
            a23 + m0,
            a22 + m7,
        ]
    }};
}

#[inline(always)]
fn fast_sdct(x: &[Q28; 9]) -> [Q28; 9] {
    sdct_schedule!(x, multiply)
}
const SDCT_II_SCALE: [Q28; 9] = [
    Q28(0x1fe0d3b4),
    Q28(0x1ee8dd47),
    Q28(0x1d007930),
    Q28(0x1a367e59),
    Q28(0x16a09e66),
    Q28(0x125abcf8),
    Q28(0x0d8616bc),
    Q28(0x08483ee1),
    Q28(0x02c9fad7),
];
const DCT_IV_SCALE: [Q28; 18] = [
    Q28(0x1ff833fa),
    Q28(0x1fb9ea93),
    Q28(0x1f3dd120),
    Q28(0x1e84d969),
    Q28(0x1d906bcf),
    Q28(0x1c62648b),
    Q28(0x1afd100f),
    Q28(0x1963268b),
    Q28(0x1797c6a4),
    Q28(0x159e6f5b),
    Q28(0x137af940),
    Q28(0x11318ef3),
    Q28(0x0ec6a507),
    Q28(0x0c3ef153),
    Q28(0x099f61c5),
    Q28(0x06ed12c5),
    Q28(0x042d4544),
    Q28(0x0165547c),
];

fn imdct_long(input: &[Q28; 18], output: &mut [Q28; 36], block_type: u32) {
    let scaled: [Q28; 18] = std::array::from_fn(|i| multiply(input[i], DCT_IV_SCALE[i]));
    let even = fast_sdct(&std::array::from_fn(|i| scaled[i] + scaled[17 - i]));
    let mut odd = fast_sdct(&std::array::from_fn(|i| {
        multiply(scaled[i] - scaled[17 - i], SDCT_II_SCALE[i])
    }));
    for i in 1..9 {
        odd[i] = odd[i] - odd[i - 1];
    }
    let mut dct = [Q28(0); 18];
    for (pair, (&even, odd)) in dct
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(even.iter().zip(odd))
    {
        *pair = [Q28(even.0 / 2), Q28(odd.0 / 2)];
    }
    for i in 1..18 {
        dct[i] = dct[i] - dct[i - 1];
    }

    output[..9].copy_from_slice(&dct[9..]);
    for (out, value) in output[9..27].iter_mut().zip(dct.iter().rev()) {
        *out = -*value;
    }
    for (out, value) in output[27..].iter_mut().zip(dct) {
        *out = -value;
    }
    let window = match block_type {
        0 => &LONG_WINDOW,
        1 => &START_WINDOW,
        3 => &STOP_WINDOW,
        _ => unreachable!(),
    };
    for (out, &weight) in output.iter_mut().zip(window) {
        *out = multiply(*out, weight);
    }
}

const START_WINDOW: [Q28; 36] = long_window(false);
const STOP_WINDOW: [Q28; 36] = long_window(true);

const fn long_window(stop: bool) -> [Q28; 36] {
    let mut weights = [Q28(0); 36];
    let mut i = 0;
    while i < 36 {
        weights[i] = if stop {
            match i {
                0..6 => Q28(0),
                6..12 => SHORT_WINDOW[i - 6],
                12..18 => Q28(1 << 28),
                _ => LONG_WINDOW[i],
            }
        } else {
            match i {
                0..18 => LONG_WINDOW[i],
                18..24 => Q28(1 << 28),
                24..30 => SHORT_WINDOW[i - 18],
                _ => Q28(0),
            }
        };
        i += 1;
    }
    weights
}

fn imdct_short(input: &[Q28; 18], output: &mut [Q28; 36]) {
    // The six frequency lines of each window are consecutive in this layout.
    for (window, samples) in input.as_chunks::<6>().0.iter().enumerate() {
        let offset = 6 + 6 * window;
        let dest = &mut output[offset..offset + 12];
        for (bin, [even_weights, odd_weights]) in SHORT_IMDCT.as_chunks::<2>().0.iter().enumerate()
        {
            let dot = |weights: &[Q28; 6]| {
                samples
                    .iter()
                    .zip(weights)
                    .fold(Q28(0), |sum, (&value, &weight)| {
                        sum + multiply(value, weight)
                    })
            };
            let even = dot(even_weights);
            let odd = dot(odd_weights);
            dest[bin] = dest[bin] + multiply(even, SHORT_WINDOW[bin]);
            dest[5 - bin] = dest[5 - bin] + multiply(-even, SHORT_WINDOW[5 - bin]);
            dest[6 + bin] = dest[6 + bin] + multiply(odd, SHORT_WINDOW[6 + bin]);
            dest[11 - bin] = dest[11 - bin] + multiply(odd, SHORT_WINDOW[11 - bin]);
        }
    }
}

pub struct Hybrid {
    overlap: [[Q28; 32]; 18],
}

impl Hybrid {
    pub fn new() -> Self {
        Self {
            overlap: [[Q28(0); 32]; 18],
        }
    }

    #[allow(unsafe_code)]
    pub fn process(
        &mut self,
        spectrum: &mut [Q28; 576],
        block_type: u32,
        mixed: bool,
        output: &mut [i32; 576],
    ) {
        let alias_boundaries = if block_type != 2 {
            31
        } else {
            usize::from(mixed)
        };
        #[cfg(target_arch = "x86_64")]
        let did_avx2_alias = if alias_boundaries != 0 && crate::fixed_polyphase::has_avx2() {
            // SAFETY: AVX2 availability is verified above.
            unsafe { vector_long::antialias(spectrum, alias_boundaries) };
            true
        } else {
            false
        };
        #[cfg(not(target_arch = "x86_64"))]
        let did_avx2_alias = false;
        if !did_avx2_alias {
            for band in 1..=alias_boundaries {
                let boundary = 18 * band;
                for i in 0..8 {
                    let a = spectrum[boundary - i - 1];
                    let b = spectrum[boundary + i];
                    spectrum[boundary - i - 1] =
                        multiply(a, ALIAS_CS[i]) + multiply(-b, ALIAS_CA[i]);
                    spectrum[boundary + i] = multiply(b, ALIAS_CS[i]) + multiply(a, ALIAS_CA[i]);
                }
            }
        }
        let bands = spectrum.as_chunks::<18>().0;
        let output = output.as_chunks_mut::<32>().0;
        #[cfg(target_arch = "x86_64")]
        if block_type != 2 && !mixed && crate::fixed_polyphase::has_avx2() {
            // SAFETY: the host CPU and OS can execute AVX2.
            unsafe { vector_long::process(self, bands, block_type, output) };
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if block_type != 2 && !mixed && crate::fixed_polyphase::has_sse41() {
            // SAFETY: the host CPU can execute SSE4.1.
            unsafe { vector_long_sse41::process(self, bands, block_type, output) };
            return;
        }
        for (band, spectrum) in bands.iter().enumerate() {
            let mut block = [Q28(0); 36];
            if spectrum.iter().any(|value| value.0 != 0) {
                if mixed && band < 2 {
                    imdct_long(spectrum, &mut block, 0);
                } else if block_type != 2 {
                    imdct_long(spectrum, &mut block, block_type);
                } else {
                    imdct_short(spectrum, &mut block);
                }
            }
            for (slot, dest) in output.iter_mut().enumerate() {
                let sum = block[slot] + self.overlap[slot][band];
                dest[band] = if (band & slot & 1) != 0 {
                    (-sum).0
                } else {
                    sum.0
                };
                self.overlap[slot][band] = block[slot + 18];
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod vector_long {
    use super::{
        ALIAS_CA, ALIAS_CS, DCT_IV_SCALE, Hybrid, LONG_WINDOW, Q28, SDCT, SDCT_II_SCALE,
        START_WINDOW, STOP_WINDOW,
    };
    use crate::fixed_polyphase::batch::{FourSlots, multiply, transpose32, unpack32};
    use core::arch::x86_64::*;

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn antialias(spectrum: &mut [Q28; 576], alias_boundaries: usize) {
        let zero = _mm256_setzero_si256();
        let ptr = spectrum.as_mut_ptr().cast::<i32>();
        // SAFETY: `ALIAS_CS` and `ALIAS_CA` have 8 elements; `18 * band` is in `18..=558`.
        unsafe {
            let cs0 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ALIAS_CS.as_ptr().cast()));
            let cs1 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ALIAS_CS.as_ptr().add(4).cast()));
            let ca0 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ALIAS_CA.as_ptr().cast()));
            let ca1 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ALIAS_CA.as_ptr().add(4).cast()));
            for band in 1..=alias_boundaries {
                let b = 18 * band;
                // i = 0..4: a = [b-1, b-2, b-3, b-4], d = [b, b+1, b+2, b+3]
                let a0_rev = _mm_shuffle_epi32::<0x1b>(_mm_loadu_si128(ptr.add(b - 4).cast()));
                let a0 = _mm256_cvtepi32_epi64(a0_rev);
                let d0 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ptr.add(b).cast()));
                let neg_d0 = _mm256_sub_epi32(zero, d0);
                let na0 = _mm256_add_epi32(
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(a0, cs0)),
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(neg_d0, ca0)),
                );
                let nd0 = _mm256_add_epi32(
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(d0, cs0)),
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(a0, ca0)),
                );
                _mm_storeu_si128(
                    ptr.add(b - 4).cast(),
                    _mm_shuffle_epi32::<0x1b>(unpack32(FourSlots(na0))),
                );
                _mm_storeu_si128(ptr.add(b).cast(), unpack32(FourSlots(nd0)));

                // i = 4..8: a = [b-5, b-6, b-7, b-8], d = [b+4, b+5, b+6, b+7]
                let a1_rev = _mm_shuffle_epi32::<0x1b>(_mm_loadu_si128(ptr.add(b - 8).cast()));
                let a1 = _mm256_cvtepi32_epi64(a1_rev);
                let d1 = _mm256_cvtepi32_epi64(_mm_loadu_si128(ptr.add(b + 4).cast()));
                let neg_d1 = _mm256_sub_epi32(zero, d1);
                let na1 = _mm256_add_epi32(
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(a1, cs1)),
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(neg_d1, ca1)),
                );
                let nd1 = _mm256_add_epi32(
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(d1, cs1)),
                    _mm256_srli_epi64::<28>(_mm256_mul_epi32(a1, ca1)),
                );
                _mm_storeu_si128(
                    ptr.add(b - 8).cast(),
                    _mm_shuffle_epi32::<0x1b>(unpack32(FourSlots(na1))),
                );
                _mm_storeu_si128(ptr.add(b + 4).cast(), unpack32(FourSlots(nd1)));
            }
        }
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn sdct(input: &[FourSlots; 9]) -> [FourSlots; 9] {
        sdct_schedule!(input, multiply)
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn half(samples: FourSlots) -> FourSlots {
        let round = _mm256_srli_epi32::<31>(samples.0);
        FourSlots(_mm256_srai_epi32::<1>(_mm256_add_epi32(samples.0, round)))
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn process(
        state: &mut Hybrid,
        spectrum: &[[Q28; 18]],
        block_type: u32,
        output: &mut [[i32; 32]],
    ) {
        let window = match block_type {
            0 => &LONG_WINDOW,
            1 => &START_WINDOW,
            3 => &STOP_WINDOW,
            _ => unreachable!(),
        };
        for (group, bands) in spectrum.as_chunks::<4>().0.iter().enumerate() {
            let start = group * 4;
            let zero = FourSlots(_mm256_setzero_si256());
            let mut dct = [zero; 18];
            if bands.iter().flatten().any(|value| value.0 != 0) {
                let mut input = [zero; 18];
                let (groups, tail) = input.as_chunks_mut::<4>();
                for (i, dest) in groups.iter_mut().enumerate() {
                    let [a, b, c, d] = bands.each_ref().map(|band| {
                        // SAFETY: i is at most 3; each load reads four Q28s.
                        unsafe { _mm_loadu_si128(band.as_ptr().add(i * 4).cast()) }
                    });
                    *dest = transpose32(a, b, c, d)
                        .map(|signal| FourSlots(_mm256_cvtepi32_epi64(signal)));
                }
                let [a, b, c, d] = bands.each_ref().map(|band| {
                    // SAFETY: the load reads the last two Q28s.
                    unsafe { _mm_loadl_epi64(band.as_ptr().add(16).cast()) }
                });
                for (dest, packed) in tail.iter_mut().zip(transpose32(a, b, c, d)) {
                    *dest = FourSlots(_mm256_cvtepi32_epi64(packed));
                }
                let scaled: [FourSlots; 18] =
                    std::array::from_fn(|i| multiply(input[i], DCT_IV_SCALE[i]));
                let even = sdct(&std::array::from_fn(|i| scaled[i] + scaled[17 - i]));
                let mut odd = sdct(&std::array::from_fn(|i| {
                    multiply(scaled[i] - scaled[17 - i], SDCT_II_SCALE[i])
                }));
                for i in 1..9 {
                    odd[i] = odd[i] - odd[i - 1];
                }
                for (pair, (even, odd)) in dct
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(even.into_iter().zip(odd))
                {
                    *pair = [half(even), half(odd)];
                }
                for i in 1..18 {
                    dct[i] = dct[i] - dct[i - 1];
                }
            }
            for (slot, (overlap, dest)) in
                state.overlap.iter_mut().zip(output.iter_mut()).enumerate()
            {
                let head = if slot < 9 {
                    dct[9 + slot]
                } else {
                    zero - dct[26 - slot]
                };
                let tail = if slot < 9 {
                    zero - dct[8 - slot]
                } else {
                    zero - dct[slot - 9]
                };
                let head = unpack32(multiply(head, window[slot]));
                let tail = unpack32(multiply(tail, window[slot + 18]));
                // SAFETY: start is at most 28 and each row has 32 entries.
                unsafe {
                    let prior = _mm_loadu_si128(overlap.as_ptr().add(start).cast());
                    let sum = _mm_add_epi32(prior, head);
                    let signal = if slot & 1 != 0 {
                        let inverted = _mm_sub_epi32(_mm_setzero_si128(), sum);
                        _mm_blend_epi16::<0xcc>(sum, inverted)
                    } else {
                        sum
                    };
                    _mm_storeu_si128(dest.as_mut_ptr().add(start).cast(), signal);
                    _mm_storeu_si128(overlap.as_mut_ptr().add(start).cast(), tail);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod vector_long_sse41 {
    use super::{
        DCT_IV_SCALE, Hybrid, LONG_WINDOW, Q28, SDCT, SDCT_II_SCALE, START_WINDOW, STOP_WINDOW,
    };
    use crate::fixed_polyphase::batch_sse41::{TwoSlots, multiply, pack, unpack};
    use core::arch::x86_64::*;

    #[target_feature(enable = "sse4.1")]
    #[inline]
    fn sdct(input: &[TwoSlots; 9]) -> [TwoSlots; 9] {
        sdct_schedule!(input, multiply)
    }

    #[target_feature(enable = "sse4.1")]
    #[inline]
    fn half(samples: TwoSlots) -> TwoSlots {
        let round = _mm_srli_epi32::<31>(samples.0);
        TwoSlots(_mm_srai_epi32::<1>(_mm_add_epi32(samples.0, round)))
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) fn process(
        state: &mut Hybrid,
        spectrum: &[[Q28; 18]],
        block_type: u32,
        output: &mut [[i32; 32]],
    ) {
        let window = match block_type {
            0 => &LONG_WINDOW,
            1 => &START_WINDOW,
            3 => &STOP_WINDOW,
            _ => unreachable!(),
        };
        for (group, bands) in spectrum.as_chunks::<2>().0.iter().enumerate() {
            let start = group * 2;
            let zero = TwoSlots(_mm_setzero_si128());
            let mut dct = [zero; 18];
            if bands.iter().flatten().any(|value| value.0 != 0) {
                let mut input = [zero; 18];
                for (i, dest) in input.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let [a, b] = bands.each_ref().map(|band| {
                        // SAFETY: i is at most 8; each load reads two Q28s.
                        unsafe { _mm_loadl_epi64(band.as_ptr().add(i * 2).cast()) }
                    });
                    *dest = pack(a, b);
                }
                let scaled: [TwoSlots; 18] =
                    std::array::from_fn(|i| multiply(input[i], DCT_IV_SCALE[i]));
                let even = sdct(&std::array::from_fn(|i| scaled[i] + scaled[17 - i]));
                let mut odd = sdct(&std::array::from_fn(|i| {
                    multiply(scaled[i] - scaled[17 - i], SDCT_II_SCALE[i])
                }));
                for i in 1..9 {
                    odd[i] = odd[i] - odd[i - 1];
                }
                for (pair, (even, odd)) in dct
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(even.into_iter().zip(odd))
                {
                    *pair = [half(even), half(odd)];
                }
                for i in 1..18 {
                    dct[i] = dct[i] - dct[i - 1];
                }
            }
            for (slot, (overlap, dest)) in
                state.overlap.iter_mut().zip(output.iter_mut()).enumerate()
            {
                let head = if slot < 9 {
                    dct[9 + slot]
                } else {
                    zero - dct[26 - slot]
                };
                let tail = if slot < 9 {
                    zero - dct[8 - slot]
                } else {
                    zero - dct[slot - 9]
                };
                let head = unpack(multiply(head, window[slot]));
                let tail = unpack(multiply(tail, window[slot + 18]));
                // SAFETY: start is at most 28 and each row has 32 entries.
                unsafe {
                    let prior = _mm_loadl_epi64(overlap.as_ptr().add(start).cast());
                    let sum = _mm_add_epi32(prior, head);
                    let signal = if slot & 1 != 0 {
                        let inverted = _mm_sub_epi32(_mm_setzero_si128(), sum);
                        _mm_blend_epi16::<0x0c>(sum, inverted)
                    } else {
                        sum
                    };
                    _mm_storel_epi64(dest.as_mut_ptr().add(start).cast(), signal);
                    _mm_storel_epi64(overlap.as_mut_ptr().add(start).cast(), tail);
                }
            }
        }
    }
}
