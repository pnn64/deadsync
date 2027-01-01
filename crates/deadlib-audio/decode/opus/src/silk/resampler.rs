use crate::silk::macros::*;

const SILK_RESAMPLER_UP2_HQ_0: [i16; 3] = [1746, 14986, (39083 - 65536) as i16];
const SILK_RESAMPLER_UP2_HQ_1: [i16; 3] = [6854, 25769, (55542 - 65536) as i16];

const SILK_RESAMPLER_FRAC_FIR_12: [[i16; 4]; 12] = [
    [189, -600, 617, 30567],
    [117, -159, -1070, 29704],
    [52, 221, -2392, 28276],
    [-4, 529, -3350, 26341],
    [-48, 758, -3956, 23973],
    [-80, 905, -4235, 21254],
    [-99, 972, -4222, 18278],
    [-107, 967, -3957, 15143],
    [-103, 896, -3487, 11950],
    [-91, 773, -2865, 8798],
    [-71, 611, -2143, 5784],
    [-46, 425, -1375, 2996],
];

const RESAMPLER_MAX_BATCH_SIZE_MS: i32 = 10;
const RESAMPLER_ORDER_FIR_12: usize = 8;
const MAX_DOWN_FIR_ORDER: usize = 24;

// AR2 coefficients followed by FIR taps from libopus silk/resampler_rom.c.
const DOWN_3_4: [i16; 29] = [
    -20694, -13867, -49, 64, 17, -157, 353, -496, 163, 11047, 22205, -39, 6, 91, -170, 186, 23,
    -896, 6336, 19928, -19, -36, 102, -89, -24, 328, -951, 2568, 15909,
];
const DOWN_2_3: [i16; 20] = [
    -14457, -14019, 64, 128, -122, 36, 310, -768, 584, 9267, 17733, 12, 128, 18, -142, 288, -117,
    -865, 4123, 14459,
];
const DOWN_1_2: [i16; 14] = [
    616, -14323, -10, 39, 58, -46, -84, 120, 184, -315, -541, 1284, 5380, 9024,
];

/// Contiguous 8-tap coefficients per fractional phase, `[phase][tap]`, laid out
/// exactly as the scalar interpolator consumes them:
/// `[t[ti][0..3], t[11-ti][3], t[11-ti][2], t[11-ti][1], t[11-ti][0]]`.
/// This makes the per-sample interpolation a single 8-wide dot product.
const fn build_fir12_8() -> [[i16; 8]; 12] {
    let mut o = [[0i16; 8]; 12];
    let mut ti = 0;
    while ti < 12 {
        o[ti][0] = SILK_RESAMPLER_FRAC_FIR_12[ti][0];
        o[ti][1] = SILK_RESAMPLER_FRAC_FIR_12[ti][1];
        o[ti][2] = SILK_RESAMPLER_FRAC_FIR_12[ti][2];
        o[ti][3] = SILK_RESAMPLER_FRAC_FIR_12[ti][3];
        o[ti][4] = SILK_RESAMPLER_FRAC_FIR_12[11 - ti][3];
        o[ti][5] = SILK_RESAMPLER_FRAC_FIR_12[11 - ti][2];
        o[ti][6] = SILK_RESAMPLER_FRAC_FIR_12[11 - ti][1];
        o[ti][7] = SILK_RESAMPLER_FRAC_FIR_12[11 - ti][0];
        ti += 1;
    }
    o
}
const FIR_COEFS_12_8: [[i16; 8]; 12] = build_fir12_8();

/// Bit-exact 8-tap fractional-FIR dot product: `Σ buf[bi+j] * coef[ti][j]` in
/// wrapping i32. Matches the scalar `silk_smlabb` chain exactly (i32 addition is
/// associative under wrapping, so `madd`'s pairwise sum is identical). SSE2
/// `_mm_madd_epi16` unconditionally on x86_64 (baseline ISA), scalar elsewhere.
#[inline(always)]
fn resampler_fir12_8(buf: &[i16], bi: usize, ti: usize) -> i32 {
    let c = &FIR_COEFS_12_8[ti];
    #[cfg(target_arch = "x86_64")]
    {
        use crate::x86_intrinsics::*;
        debug_assert!(bi + 8 <= buf.len());
        // SAFETY: SSE2 is baseline on x86_64; callers guarantee `bi + 8 <= buf.len()`.
        unsafe {
            let b = _mm_loadu_si128(buf.as_ptr().add(bi) as *const __m128i);
            let cc = _mm_loadu_si128(c.as_ptr() as *const __m128i);
            let m = _mm_madd_epi16(b, cc);
            let t = _mm_add_epi32(m, _mm_shuffle_epi32(m, 0b01_00_11_10));
            let t = _mm_add_epi32(t, _mm_shuffle_epi32(t, 0b00_00_00_01));
            return _mm_cvtsi128_si32(t);
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut r = 0i32;
        for j in 0..8 {
            r = r.wrapping_add((buf[bi + j] as i32) * (c[j] as i32));
        }
        r
    }
}

const DELAY_MATRIX_DEC: [[i8; 6]; 3] =
    [[4, 0, 2, 0, 0, 0], [0, 9, 4, 7, 4, 4], [0, 3, 12, 7, 7, 7]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResamplerMode {
    Copy,
    Up2HQ,
    IirFir,
    DownFir(DownsampleFilter),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DownsampleFilter {
    coefficients: &'static [i16],
    order: usize,
    phases: usize,
}

impl DownsampleFilter {
    fn for_rates(input: i32, output: i32) -> Self {
        let (coefficients, order, phases): (&[i16], _, _) = match (input, output) {
            (16_000, 12_000) => (&DOWN_3_4, 18, 3),
            (12_000, 8_000) => (&DOWN_2_3, 18, 2),
            (16_000, 8_000) => (&DOWN_1_2, 24, 1),
            _ => unreachable!("SILK validated the downsampling rates"),
        };
        Self {
            coefficients,
            order,
            phases,
        }
    }
}

#[derive(Clone)]
pub struct SilkResampler {
    s_iir: [i32; 6],

    s_fir: [i16; RESAMPLER_ORDER_FIR_12],
    down_fir_history: [i32; MAX_DOWN_FIR_ORDER],

    delay_buf: [i16; 48],

    input_delay: i32,

    fs_in_khz: i32,

    fs_out_khz: i32,

    batch_size: i32,

    inv_ratio_q16: i32,

    mode: ResamplerMode,
}

impl Default for SilkResampler {
    fn default() -> Self {
        Self {
            s_iir: [0; 6],
            s_fir: [0; RESAMPLER_ORDER_FIR_12],
            down_fir_history: [0; MAX_DOWN_FIR_ORDER],
            delay_buf: [0; 48],
            input_delay: 0,
            fs_in_khz: 0,
            fs_out_khz: 0,
            batch_size: 0,
            inv_ratio_q16: 0,
            mode: ResamplerMode::Copy,
        }
    }
}

fn rate_id(rate_hz: i32) -> usize {
    match rate_hz {
        8000 => 0,
        12000 => 1,
        16000 => 2,
        24000 => 3,
        48000 => 4,
        _ => 5,
    }
}

impl SilkResampler {
    pub fn init(&mut self, fs_hz_in: i32, fs_hz_out: i32) -> i32 {
        *self = Self::default();

        let in_id = rate_id(fs_hz_in);
        let out_id = rate_id(fs_hz_out);

        if in_id > 2 || out_id >= 5 {
            return -1;
        }

        self.input_delay = DELAY_MATRIX_DEC[in_id][out_id] as i32;
        self.fs_in_khz = fs_hz_in / 1000;
        self.fs_out_khz = fs_hz_out / 1000;
        self.batch_size = self.fs_in_khz * RESAMPLER_MAX_BATCH_SIZE_MS;

        if fs_hz_out == fs_hz_in {
            self.mode = ResamplerMode::Copy;
        } else if fs_hz_out < fs_hz_in {
            self.mode = ResamplerMode::DownFir(DownsampleFilter::for_rates(fs_hz_in, fs_hz_out));
        } else if fs_hz_out == fs_hz_in * 2 {
            self.mode = ResamplerMode::Up2HQ;
        } else {
            self.mode = ResamplerMode::IirFir;
        }

        let up2x = if self.mode == ResamplerMode::IirFir {
            1
        } else {
            0
        };
        self.inv_ratio_q16 = ((((fs_hz_in as i64) << (14 + up2x)) / fs_hz_out as i64) << 2) as i32;

        while silk_smulww(self.inv_ratio_q16, fs_hz_out) < (fs_hz_in << up2x) {
            self.inv_ratio_q16 += 1;
        }

        0
    }

    /// Output samples `process` will write for `in_len` input samples.
    ///
    /// Returns `None` when the resampler has not been initialized, which would
    /// otherwise give a zero input rate and a nonsense length.
    pub fn output_len(&self, in_len: i32) -> Option<usize> {
        if self.fs_in_khz <= 0 || self.fs_out_khz <= 0 || in_len < 0 {
            return None;
        }
        let in_len = in_len as i64;
        Some(match self.mode {
            ResamplerMode::Copy => in_len as usize,
            ResamplerMode::Up2HQ => (in_len * 2) as usize,
            ResamplerMode::IirFir | ResamplerMode::DownFir(_) => {
                (in_len * self.fs_out_khz as i64 / self.fs_in_khz as i64) as usize
            }
        })
    }

    /// Resample `in_len` samples of `input` into `out`, returning 0 on success
    /// and -1 if the call is inconsistent.
    ///
    /// The length checks are load-bearing, not defensive padding: the decoder
    /// derives `out`'s length from the *packet's* declared bandwidth, so a
    /// malformed packet can disagree with how this resampler was configured.
    /// Before these checks that wrote past the end of the output buffer.
    pub fn process(&mut self, out: &mut [i16], input: &[i16], in_len: i32) -> i32 {
        if in_len < self.fs_in_khz {
            return -1;
        }
        if input.len() < in_len as usize {
            return -1;
        }
        match self.output_len(in_len) {
            Some(need) if out.len() >= need => {}
            _ => return -1,
        }
        // The `Copy` and `Up2HQ` paths index from `fs_out_khz`, which must be
        // inside `out` for a well-formed configuration.
        if (self.fs_out_khz as usize) > out.len() {
            return -1;
        }
        if matches!(self.mode, ResamplerMode::DownFir(_)) && in_len % self.fs_in_khz != 0 {
            return -1;
        }

        let n_samples = self.fs_in_khz - self.input_delay;

        self.delay_buf[self.input_delay as usize..self.fs_in_khz as usize]
            .copy_from_slice(&input[..n_samples as usize]);

        match self.mode {
            ResamplerMode::Copy => {
                out[..self.fs_in_khz as usize]
                    .copy_from_slice(&self.delay_buf[..self.fs_in_khz as usize]);
                let remaining = (in_len - self.fs_in_khz) as usize;
                out[self.fs_out_khz as usize..self.fs_out_khz as usize + remaining]
                    .copy_from_slice(&input[n_samples as usize..n_samples as usize + remaining]);
            }
            ResamplerMode::Up2HQ => {
                silk_resampler_private_up2_hq(
                    &mut self.s_iir,
                    &mut out[..],
                    &self.delay_buf[..self.fs_in_khz as usize],
                    self.fs_in_khz,
                );
                silk_resampler_private_up2_hq(
                    &mut self.s_iir,
                    &mut out[self.fs_out_khz as usize..],
                    &input[n_samples as usize..],
                    in_len - self.fs_in_khz,
                );
            }
            ResamplerMode::IirFir => {
                self.iir_fir_resample(
                    out,
                    &self.delay_buf.clone(),
                    self.fs_in_khz,
                    &input[n_samples as usize..],
                    in_len - self.fs_in_khz,
                );
            }
            ResamplerMode::DownFir(filter) => {
                let first = self.delay_buf;
                self.down_fir(
                    filter,
                    &mut out[..self.fs_out_khz as usize],
                    &first[..self.fs_in_khz as usize],
                );
                self.down_fir(
                    filter,
                    &mut out[self.fs_out_khz as usize..],
                    &input[n_samples as usize..(in_len - self.input_delay) as usize],
                );
            }
        }

        let delay = self.input_delay as usize;
        if delay > 0 {
            let src_start = (in_len as usize).saturating_sub(delay);
            self.delay_buf[..delay].copy_from_slice(&input[src_start..src_start + delay]);
        }

        0
    }

    fn down_fir(&mut self, filter: DownsampleFilter, out: &mut [i16], input: &[i16]) {
        let order = filter.order;
        let half = order / 2;
        let [a0, a1, taps @ ..] = filter.coefficients else {
            unreachable!("each SILK filter has two AR2 coefficients");
        };
        // The internal SILK rate is at most 16 kHz, with 10 ms batches.
        let mut filtered = [0i32; 160 + MAX_DOWN_FIR_ORDER];
        filtered[..order].copy_from_slice(&self.down_fir_history[..order]);
        let mut output_index = 0;
        for batch in input.chunks(self.batch_size as usize) {
            for (&sample, slot) in batch.iter().zip(&mut filtered[order..]) {
                let y = self.s_iir[0].wrapping_add(i32::from(sample) << 8);
                *slot = y;
                self.s_iir[0] = silk_smlawb(self.s_iir[1], y << 2, i32::from(*a0));
                self.s_iir[1] = silk_smulwb(y << 2, i32::from(*a1));
            }

            let mut phase_q16 = 0;
            while phase_q16 < (batch.len() as i32) << 16 {
                let start = (phase_q16 >> 16) as usize;
                let samples = &filtered[start..start + order];
                let mut sum = 0;
                if filter.phases == 1 {
                    for tap in 0..half {
                        let pair = samples[tap].wrapping_add(samples[order - 1 - tap]);
                        sum = silk_smlawb(sum, pair, i32::from(taps[tap]));
                    }
                } else {
                    let phase = ((phase_q16 & 0xffff) as usize * filter.phases) >> 16;
                    let left = phase * half;
                    let right = (filter.phases - 1 - phase) * half;
                    for tap in 0..half {
                        sum = silk_smlawb(sum, samples[tap], i32::from(taps[left + tap]));
                        sum = silk_smlawb(
                            sum,
                            samples[order - 1 - tap],
                            i32::from(taps[right + tap]),
                        );
                    }
                }
                out[output_index] = silk_sat16(silk_rshift_round(sum, 6)) as i16;
                output_index += 1;
                phase_q16 += self.inv_ratio_q16;
            }
            filtered.copy_within(batch.len()..batch.len() + order, 0);
        }
        self.down_fir_history[..order].copy_from_slice(&filtered[..order]);
    }

    fn iir_fir_resample(
        &mut self,
        out: &mut [i16],
        first_block: &[i16],
        first_len: i32,
        rest: &[i16],
        rest_len: i32,
    ) {
        // libopus calls silk_resampler_private_IIR_FIR once per block; so do we.
        let out_idx = self.iir_fir_block(out, 0, first_block, first_len);
        self.iir_fir_block(out, out_idx, rest, rest_len);
    }

    /// Resample one contiguous input block, appending at `out_idx` and
    /// returning the next output position.
    fn iir_fir_block(
        &mut self,
        out: &mut [i16],
        mut out_idx: usize,
        input: &[i16],
        len: i32,
    ) -> usize {
        // SILK internal input rate is at most 16 kHz, so 10 ms batch <= 160 samples.
        const MAX_BATCH_IN: usize = 160;
        const MAX_BUF: usize = 2 * MAX_BATCH_IN + RESAMPLER_ORDER_FIR_12;

        let mut in_idx = 0usize;
        let mut remaining = len;
        let mut buf_arr = [0i16; MAX_BUF];

        while remaining > 0 {
            let n_samples_in = remaining.min(self.batch_size) as usize;

            let buf_len = 2 * n_samples_in + RESAMPLER_ORDER_FIR_12;
            let buf = &mut buf_arr[..buf_len];

            buf[..RESAMPLER_ORDER_FIR_12].copy_from_slice(&self.s_fir);

            silk_resampler_private_up2_hq(
                &mut self.s_iir,
                &mut buf[RESAMPLER_ORDER_FIR_12..],
                &input[in_idx..in_idx + n_samples_in],
                n_samples_in as i32,
            );

            let max_index_q16 = (n_samples_in as i32) << 17;
            let index_increment_q16 = self.inv_ratio_q16;
            let out_len = out.len();

            let mut index_q16 = 0i32;
            #[cfg(target_arch = "x86_64")]
            // SAFETY: SSE2 is baseline on x86_64 and `out_idx + 4 <= out.len()`.
            unsafe {
                use crate::x86_intrinsics::*;
                let round = _mm_set1_epi32(1 << 14);
                let step4 = index_increment_q16.saturating_mul(4);
                while index_q16 + step4 <= max_index_q16 && out_idx + 4 <= out_len {
                    let i0 = index_q16;
                    let i1 = i0 + index_increment_q16;
                    let i2 = i1 + index_increment_q16;
                    let i3 = i2 + index_increment_q16;
                    let r0 = resampler_fir12_8(
                        buf,
                        (i0 >> 16) as usize,
                        silk_smulwb(i0 & 0xFFFF, 12) as usize,
                    );
                    let r1 = resampler_fir12_8(
                        buf,
                        (i1 >> 16) as usize,
                        silk_smulwb(i1 & 0xFFFF, 12) as usize,
                    );
                    let r2 = resampler_fir12_8(
                        buf,
                        (i2 >> 16) as usize,
                        silk_smulwb(i2 & 0xFFFF, 12) as usize,
                    );
                    let r3 = resampler_fir12_8(
                        buf,
                        (i3 >> 16) as usize,
                        silk_smulwb(i3 & 0xFFFF, 12) as usize,
                    );
                    // Exact `silk_sat16(silk_rshift_round(r, 15))`: `(r + 16384) >> 15` then pack signed i32->i16.
                    // Note: `silk_rshift_round(a, 15)` is `((a >> 14) + 1) >> 1`, identical to `(a + (1<<14)) >> 15`
                    // except if `a + 16384` overflows i32 (impossible here since 8-tap FIR sum < 2^30).
                    let v = _mm_srai_epi32(_mm_add_epi32(_mm_setr_epi32(r0, r1, r2, r3), round), 15);
                    let packed = _mm_packs_epi32(v, v);
                    _mm_storel_epi64(out.as_mut_ptr().add(out_idx) as *mut __m128i, packed);
                    out_idx += 4;
                    index_q16 = i3 + index_increment_q16;
                }
            }
            while index_q16 < max_index_q16 {
                let table_index = silk_smulwb(index_q16 & 0xFFFF, 12) as usize;
                let buf_idx = (index_q16 >> 16) as usize;

                let res_q15 = resampler_fir12_8(buf, buf_idx, table_index);

                if out_idx < out_len {
                    out[out_idx] = silk_sat16(silk_rshift_round(res_q15, 15)) as i16;
                    out_idx += 1;
                }
                index_q16 += index_increment_q16;
            }

            in_idx += n_samples_in;
            remaining -= n_samples_in as i32;

            self.s_fir
                .copy_from_slice(&buf[2 * n_samples_in..2 * n_samples_in + RESAMPLER_ORDER_FIR_12]);
        }

        out_idx
    }
}

pub fn silk_resampler_private_up2_hq(s: &mut [i32], out: &mut [i16], input: &[i16], len: i32) {
    let n = len as usize;
    let [mut s0, mut s1, mut s2, mut s3, mut s4, mut s5] = [s[0], s[1], s[2], s[3], s[4], s[5]];
    let inp = &input[..n];
    let dst = &mut out[..2 * n];
    for (k, &sample) in inp.iter().enumerate() {
        let in32 = (sample as i32) << 10;

        let y = in32 - s0;
        let x = silk_smulwb(y, SILK_RESAMPLER_UP2_HQ_0[0] as i32);
        let out32_1 = s0 + x;
        s0 = in32 + x;

        let y = out32_1 - s1;
        let x = silk_smulwb(y, SILK_RESAMPLER_UP2_HQ_0[1] as i32);
        let out32_2 = s1 + x;
        s1 = out32_1 + x;

        let y = out32_2 - s2;
        let x = silk_smlawb(y, y, SILK_RESAMPLER_UP2_HQ_0[2] as i32);
        let out32_1 = s2 + x;
        s2 = out32_2 + x;

        dst[2 * k] = silk_sat16(silk_rshift_round(out32_1, 10)) as i16;

        let y = in32 - s3;
        let x = silk_smulwb(y, SILK_RESAMPLER_UP2_HQ_1[0] as i32);
        let out32_1 = s3 + x;
        s3 = in32 + x;

        let y = out32_1 - s4;
        let x = silk_smulwb(y, SILK_RESAMPLER_UP2_HQ_1[1] as i32);
        let out32_2 = s4 + x;
        s4 = out32_1 + x;

        let y = out32_2 - s5;
        let x = silk_smlawb(y, y, SILK_RESAMPLER_UP2_HQ_1[2] as i32);
        let out32_1 = s5 + x;
        s5 = out32_2 + x;

        dst[2 * k + 1] = silk_sat16(silk_rshift_round(out32_1, 10)) as i16;
    }
    s[0] = s0;
    s[1] = s1;
    s[2] = s2;
    s[3] = s3;
    s[4] = s4;
    s[5] = s5;
}

// ---------------------------------------------------------------------------
// Encoder-side downsampling resampler (silk_resampler_private_down_FIR):
// 2nd-order AR filter followed by polyphase FIR interpolation. This is what
// silk_Encode uses internally for 48->16 (1:3, FIR2) and 24->16 (2:3, FIR0);
// the ad-hoc down_1_3/down2_3 decimators it replaces here have a different
// passband, which cost SILK quality at every >16 kHz API rate.

// Downsampling filters from libopus `silk/resampler_rom.c`. The first two
// entries of each table are the AR2 IIR coefficients; the rest are the FIR
// taps. FIR0 tables are polyphase (one bank per interpolation fraction);
// FIR1 and FIR2 tables are symmetric, holding half the taps.
