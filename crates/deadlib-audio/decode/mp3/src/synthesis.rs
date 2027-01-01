//! Stateful Layer III hybrid and polyphase reconstruction using normalized f64 values.
use crate::Error;
#[path = "dsp_tables.rs"]
mod tables;
#[path = "transform.rs"]
mod transform;

#[derive(Clone)]
pub struct Hybrid {
    /// Time-major overlap history `[slot][band]` so 4-band AVX updates are contiguous.
    overlap: [[f64; 32]; 18],
}
impl Default for Hybrid {
    fn default() -> Self {
        Self::new()
    }
}
impl Hybrid {
    pub fn new() -> Self {
        Self {
            overlap: [[0.0; 32]; 18],
        }
    }
    pub fn reset(&mut self) {
        self.overlap.fill([0.0; 32]);
    }
    /// Input is frequency order after short-block reordering. Output is
    /// time-major: 18 consecutive sets of 32 polyphase subband samples.
    /// `long_subbands` is zero for pure short blocks, two for standard mixed
    /// blocks; the MPEG-2.5 8 kHz compatibility profile may select four.
    #[allow(unsafe_code)]
    pub fn process(
        &mut self,
        input: &mut [f64; 576],
        block_type: u8,
        long_subbands: usize,
        output: &mut [f64; 576],
    ) -> Result<(), Error> {
        if block_type > 3 || long_subbands > 32 || (block_type == 0 && long_subbands != 0) {
            return Err(Error::Invalid("hybrid block shape"));
        }
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: AVX availability is verified above.
            unsafe { self.process_avx(input, block_type, long_subbands, output) };
            return Ok(());
        }
        self.process_portable(input, block_type, long_subbands, output);
        Ok(())
    }

    fn process_portable(
        &mut self,
        input: &mut [f64; 576],
        block_type: u8,
        long_subbands: usize,
        output: &mut [f64; 576],
    ) {
        let aliases = if block_type == 2 {
            long_subbands.saturating_sub(1)
        } else {
            31
        };
        for boundary in 1..=aliases {
            for n in 0..8 {
                let a = 18 * boundary - 1 - n;
                let b = 18 * boundary + n;
                let up = input[a];
                let down = input[b];
                input[a] = up * tables::ALIAS_CS[n] - down * tables::ALIAS_CA[n];
                input[b] = down * tables::ALIAS_CS[n] + up * tables::ALIAS_CA[n];
            }
        }
        for band in 0..32 {
            self.process_band_scalar(input, band, block_type, long_subbands, output);
        }
    }

    #[inline(always)]
    fn process_band_scalar(
        &mut self,
        input: &[f64; 576],
        band: usize,
        block_type: u8,
        long_subbands: usize,
        output: &mut [f64; 576],
    ) {
        let samples = &input[band * 18..band * 18 + 18];
        let mut transformed = [0.0; 36];
        if samples[0] != 0.0
            || samples[1..]
                .iter()
                .fold(0, |bits, &value| bits | value.to_bits())
                & 0x7fff_ffff_ffff_ffff
                != 0
        {
            if block_type == 2 && band >= long_subbands {
                for window in 0..3 {
                    for n in 0..12 {
                        let mut value = 0.0;
                        for k in 0..6 {
                            value += samples[3 * k + window] * tables::IMDCT_SHORT[n][k];
                        }
                        transformed[6 + 6 * window + n] += value * tables::WINDOW_SHORT[n];
                    }
                }
            } else {
                let window = if band < long_subbands {
                    0
                } else {
                    block_type as usize
                };
                transform::imdct_long(
                    samples.try_into().unwrap(),
                    &tables::WINDOW_LONG[window],
                    &mut transformed,
                );
            }
        }
        for n in 0..18 {
            let value = self.overlap[n][band] + transformed[n];
            output[n * 32 + band] = if band & 1 != 0 && n & 1 != 0 {
                -value
            } else {
                value
            };
            self.overlap[n][band] = transformed[n + 18];
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[target_feature(enable = "avx")]
    unsafe fn process_avx(
        &mut self,
        input: &mut [f64; 576],
        block_type: u8,
        long_subbands: usize,
        output: &mut [f64; 576],
    ) {
        use core::arch::x86_64::*;
        use transform::avx::{
            F64x4, antialias_avx, imdct_long_x4, imdct_short_x4, load_4_bands,
        };

        let aliases = if block_type == 2 {
            long_subbands.saturating_sub(1)
        } else {
            31
        };
        if aliases != 0 {
            unsafe { antialias_avx(input, aliases) };
        }

        let zero = unsafe { F64x4::zero() };
        let neg_zero = _mm256_set1_pd(-0.0);
        // Flip sign bit on odd subband lanes (lane 1 and lane 3) during odd time slots.
        let inv_odd = _mm256_setr_pd(0.0, -0.0, 0.0, -0.0);

        for group in 0..8 {
            let start = group * 4;
            // Handle mixed-mode boundary groups (e.g. `long_subbands == 2`) cleanly per band.
            if long_subbands > start && long_subbands < start + 4 {
                for b in start..start + 4 {
                    self.process_band_scalar(input, b, block_type, long_subbands, output);
                }
                continue;
            }
            let bands_all = input.as_chunks::<18>().0;
            let group_bands: &[[f64; 18]; 4] = (&bands_all[start..start + 4]).try_into().unwrap();
            let out_rows = output.as_chunks_mut::<32>().0;
            // Fast silence check across all 72 f64 values (ignoring sign bits).
            let mut acc = _mm256_setzero_pd();
            for band in group_bands {
                let p = band.as_ptr();
                unsafe {
                    acc = _mm256_or_pd(acc, _mm256_andnot_pd(neg_zero, _mm256_loadu_pd(p)));
                    acc = _mm256_or_pd(acc, _mm256_andnot_pd(neg_zero, _mm256_loadu_pd(p.add(4))));
                    acc = _mm256_or_pd(acc, _mm256_andnot_pd(neg_zero, _mm256_loadu_pd(p.add(8))));
                    acc = _mm256_or_pd(acc, _mm256_andnot_pd(neg_zero, _mm256_loadu_pd(p.add(12))));
                    let tail = _mm_loadu_pd(p.add(16));
                    acc = _mm256_or_pd(
                        acc,
                        _mm256_andnot_pd(neg_zero, _mm256_castpd128_pd256(tail)),
                    );
                }
            }
            let acc_bits = _mm256_castpd_si256(acc);
            if _mm256_testz_si256(acc_bits, acc_bits) != 0 {
                for (n, (ov_row, out_row)) in
                    self.overlap.iter_mut().zip(out_rows.iter_mut()).enumerate()
                {
                    unsafe {
                        let ov = _mm256_loadu_pd(ov_row.as_ptr().add(start));
                        // Preserve IEEE-754 `-0.0 + 0.0 == +0.0` rounding.
                        let sum = _mm256_add_pd(ov, zero.0);
                        let out = if n & 1 != 0 {
                            _mm256_xor_pd(sum, inv_odd)
                        } else {
                            sum
                        };
                        _mm256_storeu_pd(out_row.as_mut_ptr().add(start), out);
                        _mm256_storeu_pd(ov_row.as_mut_ptr().add(start), zero.0);
                    }
                }
                continue;
            }
            let cols = unsafe { load_4_bands(group_bands) };
            let mut transformed = [zero; 36];
            if block_type == 2 && start >= long_subbands {
                unsafe { imdct_short_x4(&cols, &mut transformed) };
            } else {
                let window = if start < long_subbands {
                    0
                } else {
                    block_type as usize
                };
                unsafe { imdct_long_x4(&cols, &tables::WINDOW_LONG[window], &mut transformed) };
            }
            for (n, (ov_row, out_row)) in
                self.overlap.iter_mut().zip(out_rows.iter_mut()).enumerate()
            {
                unsafe {
                    let ov = _mm256_loadu_pd(ov_row.as_ptr().add(start));
                    let sum = _mm256_add_pd(ov, transformed[n].0);
                    let out = if n & 1 != 0 {
                        _mm256_xor_pd(sum, inv_odd)
                    } else {
                        sum
                    };
                    _mm256_storeu_pd(out_row.as_mut_ptr().add(start), out);
                    _mm256_storeu_pd(ov_row.as_mut_ptr().add(start), transformed[n + 18].0);
                }
            }
        }
    }

    #[allow(unsafe_code)]
    pub(crate) fn process_silence(&mut self, output: &mut [f64; 576]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: AVX availability is verified above.
            unsafe { self.process_silence_avx(output) };
            return;
        }
        for (n, overlap) in self.overlap.iter().enumerate() {
            for (band, &sample) in overlap.iter().enumerate() {
                // Preserve the normal overlap-add rounding of signed zero.
                let value = sample + 0.0;
                output[n * 32 + band] = if band & 1 != 0 && n & 1 != 0 {
                    -value
                } else {
                    value
                };
            }
        }
        self.overlap.fill([0.0; 32]);
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[target_feature(enable = "avx")]
    unsafe fn process_silence_avx(&mut self, output: &mut [f64; 576]) {
        use core::arch::x86_64::*;
        let zero = _mm256_setzero_pd();
        let inv_odd = _mm256_setr_pd(0.0, -0.0, 0.0, -0.0);
        let out_rows = output.as_chunks_mut::<32>().0;
        for (n, (ov_row, out_row)) in self.overlap.iter_mut().zip(out_rows.iter_mut()).enumerate() {
            let odd = n & 1 != 0;
            let mut band = 0usize;
            while band < 32 {
                unsafe {
                    let v = _mm256_add_pd(_mm256_loadu_pd(ov_row.as_ptr().add(band)), zero);
                    let out = if odd { _mm256_xor_pd(v, inv_odd) } else { v };
                    _mm256_storeu_pd(out_row.as_mut_ptr().add(band), out);
                    _mm256_storeu_pd(ov_row.as_mut_ptr().add(band), zero);
                }
                band += 4;
            }
        }
    }
}

#[derive(Clone)]
#[repr(C, align(32))]
pub struct Synthesis {
    values: [f64; 1024],
    offset: usize,
    remaining: u8,
}
impl Default for Synthesis {
    fn default() -> Self {
        Self::new()
    }
}
impl Synthesis {
    pub fn new() -> Self {
        Self {
            values: [0.0; 1024],
            offset: 0,
            remaining: 0,
        }
    }
    pub fn reset(&mut self) {
        self.values.fill(0.0);
        self.offset = 0;
        self.remaining = 0;
    }
    /// One time slot: 32 subband values produce 32 PCM samples. The ring retains
    /// sixteen 64-value matrix outputs, avoiding a full history copy per slot.
    #[allow(unsafe_code)]
    pub fn process(&mut self, subbands: &[f64; 32], pcm: &mut [f64; 32]) {
        self.push_slot(subbands);
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: AVX is verified above.
            unsafe { self.window_avx_f64(pcm) };
            return;
        }
        self.window(pcm);
    }

    #[inline(always)]
    fn push_slot(&mut self, subbands: &[f64; 32]) {
        // Every reachable offset is a multiple of 64. Exposing those zero bits
        // preserves aligned block accesses and proves the window spans fit.
        self.offset = (self.offset + 960) & 960;
        let values = &mut self.values.as_chunks_mut::<64>().0[self.offset / 64];
        transform::synthesis(subbands, values);
        self.remaining = 16;
    }

    #[allow(unsafe_code)]
    pub(crate) fn process_granule(
        &mut self,
        subbands: &[f64; 576],
        silent: bool,
        output: &mut [f32; 576],
    ) {
        let input = subbands.as_chunks::<32>().0;
        let output = output.as_chunks_mut::<32>().0;
        #[cfg(target_arch = "x86_64")]
        if !silent && std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: AVX is available on this CPU and enabled by the OS.
            unsafe { self.process_granule_avx(input, output) };
            return;
        }
        for (bands, pcm) in input.iter().zip(output) {
            let mut samples = [0.0; 32];
            if silent {
                self.process_silence(&mut samples);
            } else {
                self.process(bands, &mut samples);
            }
            for (sample, value) in pcm.iter_mut().zip(samples) {
                *sample = value as f32;
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[target_feature(enable = "avx")]
    fn process_granule_avx(&mut self, input: &[[f64; 32]], output: &mut [[f32; 32]]) {
        let (quads_in, tail_in) = input.as_chunks::<4>();
        let (quads_out, tail_out) = output.as_chunks_mut::<4>();
        for (in4, out4) in quads_in.iter().zip(quads_out) {
            // SAFETY: AVX is enabled on this function.
            let dcts = unsafe { transform::avx::synthesis_dct32_x4(in4) };
            for (dct, pcm) in dcts.iter().zip(out4.iter_mut()) {
                self.offset = (self.offset + 960) & 960;
                let values = &mut self.values.as_chunks_mut::<64>().0[self.offset / 64];
                // SAFETY: AVX is enabled on this function.
                unsafe { transform::avx::unfold_synthesis_avx(dct, values) };
                self.remaining = 16;
                self.window_avx(pcm);
            }
        }
        let (pairs_in, rem_in) = tail_in.as_chunks::<2>();
        let (pairs_out, rem_out) = tail_out.as_chunks_mut::<2>();
        for (in2, out2) in pairs_in.iter().zip(pairs_out) {
            // SAFETY: AVX is enabled on this function.
            let dcts = unsafe { transform::avx::synthesis_dct32_x2(in2) };
            for (dct, pcm) in dcts.iter().zip(out2.iter_mut()) {
                self.offset = (self.offset + 960) & 960;
                let values = &mut self.values.as_chunks_mut::<64>().0[self.offset / 64];
                // SAFETY: AVX is enabled on this function.
                unsafe { transform::avx::unfold_synthesis_avx(dct, values) };
                self.remaining = 16;
                self.window_avx(pcm);
            }
        }
        for (bands, pcm) in rem_in.iter().zip(rem_out) {
            self.push_slot(bands);
            self.window_avx(pcm);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[inline]
    #[target_feature(enable = "avx")]
    fn window_avx_f64(&self, output: &mut [f64; 32]) {
        use std::arch::x86_64::{
            _mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_setzero_pd, _mm256_storeu_pd,
        };
        let mut pcm = [_mm256_setzero_pd(); 8];
        let blocks = self.values.as_chunks::<32>().0;
        let weights = tables::DEWINDOW.as_chunks::<32>().0;
        for (group, [a, b]) in weights.as_chunks::<2>().0.iter().enumerate() {
            let block = self.offset / 32 + 4 * group;
            let first = &blocks[block & 31];
            let second = &blocks[(block + 3) & 31];
            for (i, accumulator) in pcm.iter_mut().enumerate() {
                let lane = i * 4;
                // SAFETY: lane is at most 28 and each input has 32 elements.
                unsafe {
                    let product_a = _mm256_mul_pd(
                        _mm256_loadu_pd(a.as_ptr().add(lane)),
                        _mm256_loadu_pd(first.as_ptr().add(lane)),
                    );
                    let product_b = _mm256_mul_pd(
                        _mm256_loadu_pd(b.as_ptr().add(lane)),
                        _mm256_loadu_pd(second.as_ptr().add(lane)),
                    );
                    *accumulator = _mm256_add_pd(_mm256_add_pd(*accumulator, product_a), product_b);
                }
            }
        }
        for (i, value) in pcm.into_iter().enumerate() {
            // SAFETY: `i * 4 <= 28` inside 32-element `output`.
            unsafe { _mm256_storeu_pd(output.as_mut_ptr().add(i * 4), value) };
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[allow(unsafe_code)]
    #[inline]
    #[target_feature(enable = "avx")]
    fn window_avx(&self, output: &mut [f32; 32]) {
        use std::arch::x86_64::{
            _mm_storeu_ps, _mm256_add_pd, _mm256_cvtpd_ps, _mm256_loadu_pd, _mm256_mul_pd,
            _mm256_setzero_pd,
        };

        let mut pcm = [_mm256_setzero_pd(); 8];
        let blocks = self.values.as_chunks::<32>().0;
        let weights = tables::DEWINDOW.as_chunks::<32>().0;
        for (group, [a, b]) in weights.as_chunks::<2>().0.iter().enumerate() {
            let block = self.offset / 32 + 4 * group;
            let first = &blocks[block & 31];
            let second = &blocks[(block + 3) & 31];
            for (i, accumulator) in pcm.iter_mut().enumerate() {
                let lane = i * 4;
                // SAFETY: lane is at most 28 and each input has 32 elements.
                // The loads have no alignment requirement.
                unsafe {
                    let product_a = _mm256_mul_pd(
                        _mm256_loadu_pd(a.as_ptr().add(lane)),
                        _mm256_loadu_pd(first.as_ptr().add(lane)),
                    );
                    let product_b = _mm256_mul_pd(
                        _mm256_loadu_pd(b.as_ptr().add(lane)),
                        _mm256_loadu_pd(second.as_ptr().add(lane)),
                    );
                    *accumulator = _mm256_add_pd(_mm256_add_pd(*accumulator, product_a), product_b);
                }
            }
        }
        for (chunk, value) in output.as_chunks_mut::<4>().0.iter_mut().zip(pcm) {
            // SAFETY: the unaligned store writes exactly four f32 values.
            unsafe { _mm_storeu_ps(chunk.as_mut_ptr(), _mm256_cvtpd_ps(value)) };
        }
    }
    /// Zero subbands still emit the previous sixteen slots' filter tail.
    pub(crate) fn process_silence(&mut self, pcm: &mut [f64; 32]) {
        self.offset = (self.offset + 960) & 960;
        if self.remaining != 0 {
            self.values[self.offset..self.offset + 64].fill(0.0);
            self.remaining -= 1;
            if self.remaining != 0 {
                self.window(pcm);
                return;
            }
        }
        pcm.fill(0.0);
    }
    #[inline(always)]
    fn window(&self, pcm: &mut [f64; 32]) {
        pcm.fill(0.0);
        let blocks = self.values.as_chunks::<32>().0;
        let weights = tables::DEWINDOW.as_chunks::<32>().0;
        for (group, [a, b]) in weights.as_chunks::<2>().0.iter().enumerate() {
            // Both 32-value spans are contiguous: the ring offset is a
            // multiple of 64, and the second span starts 96 values later.
            let block = self.offset / 32 + 4 * group;
            let first = &blocks[block & 31];
            let second = &blocks[(block + 3) & 31];
            for n in 0..32 {
                pcm[n] += a[n] * first[n];
                pcm[n] += b[n] * second[n];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hybrid, Synthesis};

    #[test]
    fn granule_synthesis_matches_the_portable_slot_path_bit_for_bit() {
        let mut slots = Synthesis::new();
        let mut granules = Synthesis::new();
        for granule in 0..24 {
            let silent = matches!(granule % 6, 2..=4);
            let input = std::array::from_fn(|n| {
                if silent {
                    -0.0
                } else if granule % 3 == 0 {
                    f64::from_bits(1 + (n % 3) as u64)
                } else {
                    ((n * 27 + granule * 31) as f64 * 0.013).sin()
                }
            });
            let mut actual = [0.0; 576];
            granules.process_granule(&input, silent, &mut actual);
            for (i, (slot, output)) in input
                .as_chunks::<32>()
                .0
                .iter()
                .zip(actual.as_chunks::<32>().0)
                .enumerate()
            {
                let mut expected = [0.0; 32];
                if silent {
                    slots.process_silence(&mut expected);
                } else {
                    slots.process(slot, &mut expected);
                }
                assert_eq!(
                    output.map(f32::to_bits),
                    expected.map(|sample| (sample as f32).to_bits()),
                    "granule {granule}, slot {i}"
                );
            }
        }
    }

    #[test]
    fn silent_hybrid_granules_preserve_tail_bits_and_resumption() {
        for (kind, mixed) in [(0, 0), (1, 0), (3, 0), (2, 0), (2, 2), (2, 4)] {
            for pattern in 0..4 {
                for prime in 0..3 {
                    let mut reference = Hybrid::new();
                    let mut expected = [0.0; 576];
                    let source = std::array::from_fn(|n| match pattern {
                        1 => f64::from_bits(1 + (n % 3) as u64),
                        2 if n % 17 == 0 => f64::from_bits(0x7ff8_0000_0000_0000 | n as u64),
                        3 => -0.0,
                        _ => (n as f64 * 0.13).sin(),
                    });
                    for _ in 0..prime {
                        let mut input = source;
                        reference
                            .process(&mut input, kind, mixed, &mut expected)
                            .unwrap();
                    }
                    if pattern == 3 && prime != 0 {
                        reference.overlap.fill([-0.0; 32]);
                    }
                    let mut fast = reference.clone();
                    let mut actual = [0.0; 576];
                    for round in 0..4 {
                        let mut zero =
                            std::array::from_fn(|n| if (n + round) & 1 == 0 { 0.0 } else { -0.0 });
                        reference
                            .process(&mut zero, kind, mixed, &mut expected)
                            .unwrap();
                        fast.process_silence(&mut actual);
                        assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
                        assert_eq!(
                            fast.overlap.map(|row| row.map(f64::to_bits)),
                            reference.overlap.map(|row| row.map(f64::to_bits))
                        );
                    }
                    let mut input = source;
                    reference
                        .process(&mut input, kind, mixed, &mut expected)
                        .unwrap();
                    let mut input = source;
                    fast.process(&mut input, kind, mixed, &mut actual).unwrap();
                    assert_eq!(actual.map(f64::to_bits), expected.map(f64::to_bits));
                }
            }
        }
    }

    #[test]
    fn silent_slots_preserve_history_at_every_ring_phase() {
        for prime in 0..33 {
            let mut reference = Synthesis::new();
            let mut fast = Synthesis::new();
            let mut expected = [0.0; 32];
            let mut actual = [0.0; 32];
            for slot in 0..prime {
                let input =
                    std::array::from_fn(|band| ((slot * 31 + band * 17) as f64 * 0.13).sin());
                reference.process(&input, &mut expected);
                fast.process(&input, &mut actual);
            }
            for slot in 0..32 {
                reference.process(&[if slot & 1 == 0 { 0.0 } else { -0.0 }; 32], &mut expected);
                fast.process_silence(&mut actual);
                assert_eq!(expected.map(f64::to_bits), actual.map(f64::to_bits));
            }
            let input = std::array::from_fn(|band| (band as f64 * 0.47).cos());
            reference.process(&input, &mut expected);
            fast.process(&input, &mut actual);
            assert_eq!(expected.map(f64::to_bits), actual.map(f64::to_bits));
            fast.reset();
            fast.process_silence(&mut actual);
            assert_eq!(actual.map(f64::to_bits), [0; 32]);
        }
    }
}
