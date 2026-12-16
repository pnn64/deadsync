//! Native lossless frame encoding. Floating point is used only to propose LPC
//! coefficients; prediction, residual validation, and emitted PCM are integer exact.
use crate::{
    Error, StreamInfo,
    bitstream::BitWriter,
    checksum::{crc8, crc16},
    reserve,
};

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[allow(unsafe_code)]
mod x86;

#[derive(Clone, Copy, Debug)]
pub struct EncodeOptions {
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    /// Search effort from 0 (fast fixed prediction) through 8 (full LPC search).
    pub compression_level: u8,
    /// Nominal block size for streaming. Final blocks may be smaller than 16.
    pub block_size: u16,
    /// Write sample numbers, allowing callers of FrameEncoder to vary block sizes.
    pub variable_block_size: bool,
    /// Override the level's LPC order limit, in 0..=32.
    pub max_lpc_order: Option<u8>,
    /// Override the level's partition-order limit, in 0..=15.
    pub max_partition_order: Option<u8>,
}
impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            sample_rate: 44100,
            channels: 2,
            bits_per_sample: 16,
            compression_level: 5,
            block_size: 4096,
            variable_block_size: false,
            max_lpc_order: None,
            max_partition_order: None,
        }
    }
}
impl EncodeOptions {
    pub fn validate(&self) -> Result<(), Error> {
        if self.sample_rate >= 1 << 20
            || !(1..=8).contains(&self.channels)
            || !(4..=32).contains(&self.bits_per_sample)
            || self.compression_level > 8
            || self.block_size < 16
            || self.max_lpc_order.is_some_and(|n| n > 32)
            || self.max_partition_order.is_some_and(|n| n > 15)
        {
            return Err(Error::Invalid("encoder options"));
        }
        Ok(())
    }
    pub fn stream_info(&self) -> Result<StreamInfo, Error> {
        self.validate()?;
        Ok(StreamInfo {
            min_block_size: if self.variable_block_size {
                16
            } else {
                self.block_size
            },
            max_block_size: self.block_size,
            min_frame_size: 0,
            max_frame_size: 0,
            sample_rate: self.sample_rate,
            channels: self.channels,
            bits_per_sample: self.bits_per_sample,
            total_samples: 0,
            md5: [0; 16],
        })
    }
    fn lpc_order(&self) -> usize {
        usize::from(
            self.max_lpc_order
                .unwrap_or([0, 0, 0, 6, 8, 8, 10, 12, 32][self.compression_level as usize]),
        )
    }
    fn partition_order(&self) -> u8 {
        self.max_partition_order
            .unwrap_or([0, 2, 3, 3, 4, 5, 6, 6, 8][self.compression_level as usize])
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Partition {
    pub(super) k: u8,
    pub(super) width: u8,
}

const INLINE_PARTITIONS: usize = 256;

struct PartitionList {
    len: usize,
    inline: [Partition; INLINE_PARTITIONS],
    heap: Vec<Partition>,
}
impl Default for PartitionList {
    fn default() -> Self {
        Self {
            len: 0,
            inline: [Partition::default(); INLINE_PARTITIONS],
            heap: Vec::new(),
        }
    }
}
impl PartitionList {
    #[inline]
    fn clear(&mut self) {
        self.len = 0;
        self.heap.clear();
    }
    #[inline]
    fn as_slice(&self) -> &[Partition] {
        if self.len <= INLINE_PARTITIONS {
            &self.inline[..self.len]
        } else {
            &self.heap[..self.len]
        }
    }
    #[inline]
    fn prepare_mut(&mut self, count: usize) -> Result<&mut [Partition], Error> {
        self.len = count;
        if count <= INLINE_PARTITIONS {
            Ok(&mut self.inline[..count])
        } else {
            resize(&mut self.heap, count, Partition::default())?;
            Ok(&mut self.heap[..count])
        }
    }
    #[inline]
    fn copy_from(&mut self, src: &[Partition]) -> Result<(), Error> {
        let dst = self.prepare_mut(src.len())?;
        dst.copy_from_slice(src);
        Ok(())
    }
}

#[derive(Default)]
struct RicePlan {
    method: u8,
    order: u8,
    bits: u64,
    partitions: PartitionList,
}
#[derive(Clone, Copy, Default)]
struct Model {
    kind: u8,
    order: u8,
    shift: u8,
    precision: u8,
    coeff: [i16; 32],
}
#[derive(Default)]
struct SubframePlan {
    model: Model,
    width: u32,
    wasted: u32,
    bits: u64,
    max_abs: u64,
    rice: RicePlan,
}
#[derive(Default)]
struct Analysis {
    residual: Vec<i32>,
    // Equal halves: Hann weights cached by block length, then the weighted signal.
    window: Vec<f64>,
    rice: RicePlan,
    partitions: PartitionList,
}

/// Encodes one independent frame into reusable storage, borrowing its encoded
/// bytes until the next call. Inputs are planar signed, right-aligned integer PCM.
pub struct FrameEncoder {
    options: EncodeOptions,
    work_i32: Vec<i32>,
    work_i64: Vec<i64>,
    plans: [SubframePlan; 8],
    analysis: Analysis,
    writer: BitWriter,
    assignment: u8,
}
impl FrameEncoder {
    pub fn new(options: EncodeOptions) -> Result<Self, Error> {
        options.validate()?;
        Ok(Self {
            options,
            work_i32: Vec::new(),
            work_i64: Vec::new(),
            plans: std::array::from_fn(|_| SubframePlan::default()),
            analysis: Analysis::default(),
            writer: BitWriter::new(),
            assignment: 0,
        })
    }
    pub fn options(&self) -> EncodeOptions {
        self.options
    }
    /// Number is the frame number for fixed blocks, sample number for variable blocks.
    /// This raw API deliberately leaves stream sequencing to the caller.
    pub fn encode(&mut self, planes: &[&[i32]], number: u64) -> Result<&[u8], Error> {
        let channels = usize::from(self.options.channels);
        if planes.len() != channels {
            return Err(Error::Invalid("encoder channel count"));
        }
        let n = planes[0].len();
        if n == 0 || n > 65535 || planes.iter().any(|p| p.len() != n) {
            return Err(Error::Invalid("encoder block size"));
        }
        if number
            >= 1u64
                << if self.options.variable_block_size {
                    36
                } else {
                    31
                }
        {
            return Err(Error::Invalid("encoder frame number"));
        }
        let wide_stereo = self.options.bits_per_sample == 32 && channels == 2;
        if wide_stereo {
            self.encode_wide_stereo(planes, n, number)
        } else {
            self.encode_i32(planes, channels, n, number)
        }
    }
    fn encode_i32(
        &mut self,
        planes: &[&[i32]],
        channels: usize,
        n: usize,
        number: u64,
    ) -> Result<&[u8], Error> {
        let bits = self.options.bits_per_sample;
        let count = if channels == 2 { 4 } else { channels };
        resize(&mut self.work_i32, n * count, 0)?;
        if channels == 2 {
            let (first, second) = self.work_i32.split_at_mut(2 * n);
            let (dst_l, dst_r) = first.split_at_mut(n);
            let (dst_m, dst_s) = second.split_at_mut(n);
            let mut done = false;
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if bits <= 30 && std::is_x86_feature_detected!("avx2") {
                if !x86::prepare_stereo_i32_avx2(
                    planes[0], planes[1], dst_l, dst_r, dst_m, dst_s, bits,
                ) {
                    return Err(Error::Invalid("PCM outside encoder bit depth"));
                }
                done = true;
            }
            if !done {
                if !check_range_i32(planes[0], bits) || !check_range_i32(planes[1], bits) {
                    return Err(Error::Invalid("PCM outside encoder bit depth"));
                }
                dst_l.copy_from_slice(planes[0]);
                dst_r.copy_from_slice(planes[1]);
                for i in 0..n {
                    let l = i64::from(planes[0][i]);
                    let r = i64::from(planes[1][i]);
                    dst_m[i] = ((l + r) >> 1) as i32;
                    dst_s[i] = (l - r) as i32;
                }
            }
        } else {
            for (dst, &src) in self.work_i32.chunks_exact_mut(n).zip(planes) {
                if !check_range_i32(src, bits) {
                    return Err(Error::Invalid("PCM outside encoder bit depth"));
                }
                dst.copy_from_slice(src);
            }
        }
        if channels == 2 {
            // Analyze Left (0), Right (1), and Side (3) first so Mid (2) gets
            // an exact upper bound: Mid + Side can only win if strictly below
            // min(L + R, L + S, S + R).
            for ch in [0usize, 1, 3] {
                let plane = &mut self.work_i32[ch * n..(ch + 1) * n];
                self.analysis.analyze_i32(
                    plane,
                    u32::from(bits) + u32::from(ch == 3),
                    self.options,
                    u64::MAX,
                    &mut self.plans[ch],
                )?;
            }
            let best_without_mid = (self.plans[0].bits + self.plans[1].bits)
                .min(self.plans[0].bits + self.plans[3].bits)
                .min(self.plans[3].bits + self.plans[1].bits);
            let mid_budget = best_without_mid.saturating_sub(self.plans[3].bits);
            let plane = &mut self.work_i32[2 * n..3 * n];
            self.analysis.analyze_i32(
                plane,
                u32::from(bits),
                self.options,
                mid_budget,
                &mut self.plans[2],
            )?;
        } else {
            for (ch, plane) in self.work_i32.chunks_exact_mut(n).enumerate() {
                self.analysis.analyze_i32(
                    plane,
                    u32::from(bits),
                    self.options,
                    u64::MAX,
                    &mut self.plans[ch],
                )?;
            }
        }
        let mut selected = [0usize, 1, 2, 3, 4, 5, 6, 7];
        self.assignment = self.options.channels - 1;
        if channels == 2 {
            let mut cost = self.plans[0].bits + self.plans[1].bits;
            for (assignment, a, b) in [(8, 0, 3), (9, 3, 1), (10, 2, 3)] {
                let bits = self.plans[a].bits + self.plans[b].bits;
                if bits < cost {
                    cost = bits;
                    self.assignment = assignment;
                    selected[0] = a;
                    selected[1] = b;
                }
            }
        }
        self.writer.clear();
        let subframe_bits: u64 = selected[..channels]
            .iter()
            .map(|&ch| self.plans[ch].bits)
            .sum();
        self.writer
            .reserve_frame(16 + subframe_bits.div_ceil(8) as usize + 2)?;
        write_header(
            self.writer.aligned_bytes_mut(),
            self.options,
            n,
            self.assignment,
            number,
        )?;
        for &ch in &selected[..channels] {
            let start = self.writer.position();
            write_subframe_i32(
                &mut self.writer,
                &self.work_i32[ch * n..(ch + 1) * n],
                &self.plans[ch],
                &mut self.analysis.residual,
            )?;
            debug_assert_eq!((self.writer.position() - start) as u64, self.plans[ch].bits);
        }
        self.writer.align_zero();
        let output = self.writer.aligned_bytes_mut();
        reserve(output, 2)?;
        let crc = crc16(output);
        output.extend_from_slice(&crc.to_be_bytes());
        Ok(output)
    }
    fn encode_wide_stereo(
        &mut self,
        planes: &[&[i32]],
        n: usize,
        number: u64,
    ) -> Result<&[u8], Error> {
        let bound = 1i64 << (self.options.bits_per_sample - 1);
        if planes
            .iter()
            .flat_map(|p| p.iter())
            .any(|&x| i64::from(x) < -bound || i64::from(x) >= bound)
        {
            return Err(Error::Invalid("PCM outside encoder bit depth"));
        }
        resize(&mut self.work_i64, n * 4, 0)?;
        for (dst, src) in self.work_i64.chunks_exact_mut(n).zip(planes) {
            for (dst, &x) in dst.iter_mut().zip(*src) {
                *dst = x.into();
            }
        }
        for (i, (&l, &r)) in planes[0].iter().zip(planes[1]).enumerate() {
            let l = i64::from(l);
            let r = i64::from(r);
            self.work_i64[2 * n + i] = (l + r) >> 1;
            self.work_i64[3 * n + i] = l - r;
        }
        for (ch, plane) in self.work_i64.chunks_exact_mut(n).enumerate() {
            self.analysis.analyze(
                plane,
                u32::from(self.options.bits_per_sample) + u32::from(ch == 3),
                self.options,
                &mut self.plans[ch],
            )?;
        }
        let mut selected = [0usize, 1];
        self.assignment = 1;
        let mut cost = self.plans[0].bits + self.plans[1].bits;
        for (assignment, a, b) in [(8, 0, 3), (9, 3, 1), (10, 2, 3)] {
            let bits = self.plans[a].bits + self.plans[b].bits;
            if bits < cost {
                cost = bits;
                self.assignment = assignment;
                selected[0] = a;
                selected[1] = b;
            }
        }
        self.writer.clear();
        let subframe_bits = self.plans[selected[0]].bits + self.plans[selected[1]].bits;
        self.writer
            .reserve_frame(16 + subframe_bits.div_ceil(8) as usize + 2)?;
        write_header(
            self.writer.aligned_bytes_mut(),
            self.options,
            n,
            self.assignment,
            number,
        )?;
        for &ch in &selected {
            let start = self.writer.position();
            write_subframe(
                &mut self.writer,
                &self.work_i64[ch * n..(ch + 1) * n],
                &self.plans[ch],
                &mut self.analysis.residual,
            )?;
            debug_assert_eq!((self.writer.position() - start) as u64, self.plans[ch].bits);
        }
        self.writer.align_zero();
        let output = self.writer.aligned_bytes_mut();
        reserve(output, 2)?;
        let crc = crc16(output);
        output.extend_from_slice(&crc.to_be_bytes());
        Ok(output)
    }
    pub fn channel_assignment(&self) -> u8 {
        self.assignment
    }
}

pub(crate) fn check_range_i32(samples: &[i32], bits: u8) -> bool {
    if bits >= 32 {
        return true;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        return x86::check_range_i32_avx2(samples, bits);
    }
    let min = -(1i32 << (bits - 1));
    let shift = u32::from(bits);
    samples
        .iter()
        .all(|&x| (x.wrapping_sub(min) as u32) >> shift == 0)
}

fn hann_4096() -> &'static [f64; 4096] {
    static HANN_4096: std::sync::OnceLock<[f64; 4096]> = std::sync::OnceLock::new();
    HANN_4096.get_or_init(|| {
        std::array::from_fn(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / 4095.0).cos())
    })
}

fn plane_stats_i32(samples: &[i32]) -> (u32, bool, u64) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if samples.len() >= 8 && std::is_x86_feature_detected!("avx2") {
        return x86::plane_stats_i32_avx2(samples);
    }
    let first = samples[0];
    let mut combined = 0u32;
    let mut all_equal = true;
    let mut min_val = first;
    let mut max_val = first;
    for &x in samples {
        combined |= x as u32;
        if x != first {
            all_equal = false;
        }
        if x < min_val {
            min_val = x;
        }
        if x > max_val {
            max_val = x;
        }
    }
    let max_abs = i64::from(min_val)
        .unsigned_abs()
        .max(i64::from(max_val).unsigned_abs());
    (combined, all_equal, max_abs)
}

impl Analysis {
    fn analyze_i32(
        &mut self,
        samples: &mut [i32],
        bits: u32,
        options: EncodeOptions,
        budget: u64,
        best: &mut SubframePlan,
    ) -> Result<(), Error> {
        let (combined, all_equal, raw_max_abs) = plane_stats_i32(samples);
        let wasted = combined.trailing_zeros().min(bits - 1);
        let max_abs = if wasted != 0 {
            for x in samples.iter_mut() {
                *x >>= wasted;
            }
            raw_max_abs >> wasted
        } else {
            raw_max_abs
        };
        let width = bits - wasted;
        let overhead = 8 + u64::from(wasted);
        best.model = Model {
            kind: 1,
            ..Model::default()
        };
        best.width = width;
        best.wasted = wasted;
        best.max_abs = max_abs;
        let verbatim = overhead + samples.len() as u64 * u64::from(width);
        best.rice.partitions.clear();
        if all_equal {
            best.model.kind = 0;
            best.bits = overhead + u64::from(width);
            return Ok(());
        }
        best.bits = verbatim.min(budget);
        if best.bits <= overhead + 6 {
            return Ok(());
        }
        resize(&mut self.residual, samples.len(), 0)?;
        let fixed_limit = if options.compression_level == 0 { 2 } else { 4 };
        for order in 0..=fixed_limit.min(samples.len() - 1) {
            let mut model = Model {
                kind: 8 + order as u8,
                order: order as u8,
                ..Model::default()
            };
            let coefficients: &[i16] = match order {
                0 => &[],
                1 => &[1],
                2 => &[2, -1],
                3 => &[3, -3, 1],
                4 => &[4, -6, 4, -1],
                _ => unreachable!(),
            };
            model.coeff[..order].copy_from_slice(coefficients);
            self.consider_i32(samples, model, options, best)?;
        }
        let max_order = options.lpc_order().min(samples.len() - 1);
        if max_order == 0 {
            return Ok(());
        }
        let changed = self.window.len() != samples.len() * 2;
        if changed {
            resize(&mut self.window, samples.len() * 2, 0.0)?;
        }
        let (weights, window) = self.window.split_at_mut(samples.len());
        if changed {
            if samples.len() == 4096 {
                weights.copy_from_slice(hann_4096());
            } else {
                for (i, weight) in weights.iter_mut().enumerate() {
                    *weight = 0.5
                        - 0.5
                            * (std::f64::consts::TAU * i as f64 / (samples.len() - 1) as f64).cos();
                }
            }
        }
        window_i32(samples, weights, window);
        let mut corr = [0f64; 33];
        autocorrelate(window, &mut corr[..=max_order]);
        let mut coeff = [0f64; 32];
        let mut error = corr[0];
        for order in 1..=max_order {
            if !error.is_finite() || error <= corr[0] * 1e-12 {
                break;
            }
            let mut numerator = corr[order];
            for j in 0..order - 1 {
                numerator -= coeff[j] * corr[order - j - 1];
            }
            let reflection = numerator / error;
            if !reflection.is_finite() || reflection.abs() >= 1.0 {
                break;
            }
            let previous = coeff;
            for j in 0..order - 1 {
                coeff[j] = previous[j] - reflection * previous[order - j - 2];
            }
            coeff[order - 1] = reflection;
            error *= 1.0 - reflection * reflection;
            if let Some(model) = quantize(&coeff[..order]) {
                self.consider_i32(samples, model, options, best)?;
            }
        }
        Ok(())
    }
    fn consider_i32(
        &mut self,
        samples: &[i32],
        model: Model,
        options: EncodeOptions,
        best: &mut SubframePlan,
    ) -> Result<(), Error> {
        let mut overhead =
            8 + u64::from(best.wasted) + u64::from(model.order) * u64::from(best.width) + 6;
        if model.kind >= 32 {
            overhead += 9 + u64::from(model.order) * u64::from(model.precision);
        }
        if overhead >= best.bits {
            return Ok(());
        }
        if !make_residual_i32(samples, model, best.width, best.max_abs, &mut self.residual) {
            return Ok(());
        }
        let budget = best.bits - overhead;
        if choose_rice_budget(
            &mut self.residual,
            model.order as usize,
            options.partition_order(),
            budget,
            &mut self.rice,
            &mut self.partitions,
        )? {
            let cost = overhead + self.rice.bits;
            debug_assert!(cost < best.bits);
            best.bits = cost;
            best.model = model;
            best.rice.method = self.rice.method;
            best.rice.order = self.rice.order;
            best.rice.bits = self.rice.bits;
            best.rice
                .partitions
                .copy_from(self.rice.partitions.as_slice())?;
        }
        Ok(())
    }
    fn analyze(
        &mut self,
        samples: &mut [i64],
        bits: u32,
        options: EncodeOptions,
        best: &mut SubframePlan,
    ) -> Result<(), Error> {
        let combined = samples.iter().fold(0u64, |a, &x| a | x as u64);
        let wasted = combined.trailing_zeros().min(bits - 1);
        if wasted != 0 {
            for x in samples.iter_mut() {
                *x >>= wasted;
            }
        }
        let width = bits - wasted;
        let overhead = 8 + u64::from(wasted);
        best.model = Model {
            kind: 1,
            ..Model::default()
        };
        best.width = width;
        best.wasted = wasted;
        best.bits = overhead + samples.len() as u64 * u64::from(width);
        best.rice.partitions.clear();
        if samples.iter().all(|&x| x == samples[0]) {
            best.model.kind = 0;
            best.bits = overhead + u64::from(width);
            return Ok(());
        }
        resize(&mut self.residual, samples.len(), 0)?;
        let fixed_limit = if options.compression_level == 0 { 2 } else { 4 };
        for order in 0..=fixed_limit.min(samples.len() - 1) {
            let mut model = Model {
                kind: 8 + order as u8,
                order: order as u8,
                ..Model::default()
            };
            let coefficients: &[i16] = match order {
                0 => &[],
                1 => &[1],
                2 => &[2, -1],
                3 => &[3, -3, 1],
                4 => &[4, -6, 4, -1],
                _ => unreachable!(),
            };
            model.coeff[..order].copy_from_slice(coefficients);
            self.consider(samples, model, options, best)?;
        }
        let max_order = options.lpc_order().min(samples.len() - 1);
        if max_order == 0 {
            return Ok(());
        }
        // Autocorrelation of a Hann-windowed signal; this affects compression
        // quality only. The exact integer residual is tested for every proposal.
        let changed = self.window.len() != samples.len() * 2;
        if changed {
            resize(&mut self.window, samples.len() * 2, 0.0)?;
        }
        let (weights, window) = self.window.split_at_mut(samples.len());
        if changed {
            // All channels and later frames with this length share the weights.
            // Keep the original arithmetic order so LPC proposals stay exact.
            for (i, weight) in weights.iter_mut().enumerate() {
                *weight = 0.5
                    - 0.5 * (std::f64::consts::TAU * i as f64 / (samples.len() - 1) as f64).cos();
            }
        }
        for ((value, &sample), &win) in window.iter_mut().zip(samples.iter()).zip(weights.iter()) {
            *value = sample as f64 * win;
        }
        let mut corr = [0f64; 33];
        autocorrelate(window, &mut corr[..=max_order]);
        let mut coeff = [0f64; 32];
        let mut error = corr[0];
        for order in 1..=max_order {
            if !error.is_finite() || error <= corr[0] * 1e-12 {
                break;
            }
            let mut numerator = corr[order];
            for j in 0..order - 1 {
                numerator -= coeff[j] * corr[order - j - 1];
            }
            let reflection = numerator / error;
            if !reflection.is_finite() || reflection.abs() >= 1.0 {
                break;
            }
            let previous = coeff;
            for j in 0..order - 1 {
                coeff[j] = previous[j] - reflection * previous[order - j - 2];
            }
            coeff[order - 1] = reflection;
            error *= 1.0 - reflection * reflection;
            if let Some(model) = quantize(&coeff[..order]) {
                self.consider(samples, model, options, best)?;
            }
        }
        Ok(())
    }
    fn consider(
        &mut self,
        samples: &[i64],
        model: Model,
        options: EncodeOptions,
        best: &mut SubframePlan,
    ) -> Result<(), Error> {
        if !make_residual(samples, model, &mut self.residual) {
            return Ok(());
        }
        let mut overhead =
            8 + u64::from(best.wasted) + u64::from(model.order) * u64::from(best.width) + 6;
        if model.kind >= 32 {
            overhead += 9 + u64::from(model.order) * u64::from(model.precision);
        }
        if overhead >= best.bits {
            return Ok(());
        }
        let budget = best.bits - overhead;
        if choose_rice_budget(
            &mut self.residual,
            model.order as usize,
            options.partition_order(),
            budget,
            &mut self.rice,
            &mut self.partitions,
        )? {
            let cost = overhead + self.rice.bits;
            debug_assert!(cost < best.bits);
            best.bits = cost;
            best.model = model;
            best.rice.method = self.rice.method;
            best.rice.order = self.rice.order;
            best.rice.bits = self.rice.bits;
            best.rice
                .partitions
                .copy_from(self.rice.partitions.as_slice())?;
        }
        Ok(())
    }
}

fn window_i32(samples: &[i32], weights: &[f64], out: &mut [f64]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx") {
        x86::window_i32_avx(samples, weights, out);
        return;
    }
    for ((value, &sample), &win) in out.iter_mut().zip(samples.iter()).zip(weights.iter()) {
        *value = f64::from(sample) * win;
    }
}

fn autocorrelate(window: &[f64], corr: &mut [f64]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if corr.len() >= 4 && window.len() >= 8 && std::is_x86_feature_detected!("avx") {
        x86::autocorrelate_avx(window, corr);
        return;
    }
    // Parallelize independent lags, keeping each lag's original ordered sum.
    // Splitting one sum across accumulators would change LPC proposals and bytes.
    let full = corr.len().min(window.len()) / 4 * 4;
    let (groups, tail) = corr.split_at_mut(full);
    for (group, output) in groups.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let lag = group * 4;
        let mut sums = [0f64; 4];
        for (shifted, &sample) in window[lag..].windows(4).zip(window) {
            sums[0] += shifted[0] * sample;
            sums[1] += shifted[1] * sample;
            sums[2] += shifted[2] * sample;
            sums[3] += shifted[3] * sample;
        }
        let common = window.len() - lag - 3;
        for (lane, value) in output.iter_mut().enumerate() {
            let mut sum = sums[lane];
            for (&a, &b) in window[common + lag + lane..].iter().zip(&window[common..]) {
                sum += a * b;
            }
            *value = sum;
        }
    }
    for (index, value) in tail.iter_mut().enumerate() {
        let lag = full + index;
        for i in lag..window.len() {
            *value += window[i] * window[i - lag];
        }
    }
}

fn quantize(coeff: &[f64]) -> Option<Model> {
    for shift in (0..=15).rev() {
        let mut model = Model {
            kind: 31 + coeff.len() as u8,
            order: coeff.len() as u8,
            shift,
            ..Model::default()
        };
        let mut error = 0f64;
        let mut precision = 1;
        let mut valid = true;
        for (dst, &src) in model.coeff.iter_mut().zip(coeff) {
            error += src * (1u32 << shift) as f64;
            let value = error.round();
            if !(-16384.0..=16383.0).contains(&value) {
                valid = false;
                break;
            }
            *dst = value as i16;
            error -= value;
            precision = precision.max(signed_width(*dst as i32));
        }
        if valid {
            model.precision = precision;
            return Some(model);
        }
    }
    None
}
fn make_residual_i32(
    samples: &[i32],
    model: Model,
    width: u32,
    max_abs: u64,
    output: &mut [i32],
) -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        return x86::make_residual_i32_avx2(samples, &model, width, max_abs, output);
    }
    make_residual_i32_scalar(samples, model, output)
}
#[cfg_attr(any(target_arch = "x86", target_arch = "x86_64"), allow(dead_code))]
fn make_residual_i32_scalar(samples: &[i32], model: Model, output: &mut [i32]) -> bool {
    let order = model.order as usize;
    for i in order..samples.len() {
        let mut prediction = 0i64;
        for j in 0..order {
            prediction += i64::from(model.coeff[j]) * i64::from(samples[i - j - 1]);
        }
        let value = i64::from(samples[i]) - (prediction >> model.shift);
        if value < -i64::from(i32::MAX) || value > i64::from(i32::MAX) {
            return false;
        }
        output[i] = value as i32;
    }
    true
}
fn make_residual(samples: &[i64], model: Model, output: &mut [i32]) -> bool {
    let order = model.order as usize;
    for i in order..samples.len() {
        let mut prediction = 0i64;
        for j in 0..order {
            prediction += i64::from(model.coeff[j]) * samples[i - j - 1];
        }
        let value = samples[i] - (prediction >> model.shift);
        if value < -i64::from(i32::MAX) || value > i64::from(i32::MAX) {
            return false;
        }
        output[i] = value as i32;
    }
    true
}
#[inline]
fn folded(x: i32) -> u32 {
    ((x as u32) << 1) ^ ((x >> 31) as u32)
}
fn signed_width(x: i32) -> u8 {
    (32 - folded(x).leading_zeros()) as u8
}
fn fold_in_place_and_stats(
    buf: &mut [i32],
    predictor: usize,
    base_size: usize,
    leaf_sums: &mut [u64],
    leaf_ors: &mut [u32],
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        x86::fold_in_place_and_stats_avx2(buf, predictor, base_size, leaf_sums, leaf_ors);
        return;
    }
    for p in 0..leaf_sums.len() {
        let start = if p == 0 { predictor } else { p * base_size };
        let end = (p + 1) * base_size;
        let mut sum = 0u64;
        let mut combined = 0u32;
        for slot in &mut buf[start..end] {
            let f = folded(*slot);
            *slot = f as i32;
            sum += u64::from(f);
            combined |= f;
        }
        leaf_sums[p] = sum;
        leaf_ors[p] = combined;
    }
}

/// Exact mathematical lower bound on `partition_cost_folded(len, sum, combined, max_k)`.
#[inline(always)]
pub(super) fn part_lower_bound(sum: u64, combined: u32, len: u64, max_k: u8) -> u64 {
    let total = sum + len;
    let q = total / len;
    let k_star = (63 - q.leading_zeros()).min(u32::from(max_k));
    let rice_lb = ((total - 1) >> k_star) + 1 + len * u64::from(k_star);
    let width = (32 - combined.leading_zeros()) as u64;
    if width <= 31 {
        rice_lb.min(5 + len * width)
    } else {
        rice_lb
    }
}

/// Specialized power-of-two partition length version of `part_lower_bound` (no division).
#[inline(always)]
pub(super) fn part_lower_bound_pow2(
    sum: u64,
    combined: u32,
    len: u64,
    len_shift: u32,
    max_k: u8,
) -> u64 {
    let total = sum + len;
    let q = total >> len_shift;
    let k_star = (63 - q.leading_zeros()).min(u32::from(max_k));
    let rice_lb = ((total - 1) >> k_star) + 1 + len * u64::from(k_star);
    let width = (32 - combined.leading_zeros()) as u64;
    if width <= 31 {
        rice_lb.min(5 + len * width)
    } else {
        rice_lb
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_order_scalar(
    folded: &[i32],
    predictor: usize,
    order: u8,
    method: u8,
    sums: &[u64],
    ors: &[u32],
    lb: u64,
    best_bits: u64,
    beats_if_equal: bool,
    trial: &mut [Partition],
) -> Option<u64> {
    let n = folded.len();
    let count = 1usize << order;
    let size = n >> order;
    let pow2 = size.is_power_of_two();
    let size_shift = size.trailing_zeros();
    let size_u64 = size as u64;
    let max_k = if method == 0 { 14 } else { 30 };
    let param_bits = 4 + u64::from(method);

    let mut remaining_lb = lb;
    let mut bits = 0u64;

    for p in 0..count {
        let start = if p == 0 { predictor } else { p * size };
        let end = (p + 1) * size;
        let len = (end - start) as u64;
        let s = sums[p];
        let c = ors[p];
        let p_lb = if p == 0 || !pow2 {
            part_lower_bound(s, c, len, max_k)
        } else {
            part_lower_bound_pow2(s, c, size_u64, size_shift, max_k)
        } + param_bits;
        remaining_lb -= p_lb;
        let part = &folded[start..end];
        let (cost, param) = if c == 0 {
            if 5 < len {
                (5, Partition { k: 255, width: 0 })
            } else {
                (len, Partition { k: 0, width: 0 })
            }
        } else {
            let mean = if p != 0 && pow2 {
                s >> size_shift
            } else {
                s / len
            };
            let mut k = (63 - mean.max(1).leading_zeros()).min(u32::from(max_k)) as u8;
            let cost_k = |k: u8| -> u64 {
                part.iter()
                    .map(|&x| u64::from((x as u32) >> k))
                    .sum::<u64>()
                    + len * (u64::from(k) + 1)
            };
            let mut best = cost_k(k);
            while k > 0 {
                let next = cost_k(k - 1);
                if next > best {
                    break;
                }
                k -= 1;
                best = next;
            }
            while k < max_k {
                let next = cost_k(k + 1);
                if next >= best {
                    break;
                }
                k += 1;
                best = next;
            }
            let width = (32 - c.leading_zeros()) as u8;
            let escape = 5 + len * u64::from(width);
            if width <= 31 && escape < best {
                (escape, Partition { k: 255, width })
            } else {
                (best, Partition { k, width: 0 })
            }
        };
        bits += cost + param_bits;
        trial[p] = param;
        let total_lb = bits + remaining_lb;
        if total_lb > best_bits || (total_lb == best_bits && !beats_if_equal) {
            return None;
        }
    }
    if bits < best_bits || (bits == best_bits && beats_if_equal) {
        Some(bits)
    } else {
        None
    }
}

/// Evaluates all legal `(order, method)` Rice plans using a bottom-up
/// `(sum, or)` pyramid, exact lower-bound order screening, and live remaining
/// lower-bound pruning. Returns `true` iff a plan strictly cheaper than
/// `budget` was found and stored in `best`.
fn choose_rice_budget(
    residual: &mut [i32],
    predictor: usize,
    max_order: u8,
    budget: u64,
    best: &mut RicePlan,
    trial: &mut PartitionList,
) -> Result<bool, Error> {
    let n = residual.len();
    let max_by_len = max_order.min(n.trailing_zeros() as u8);
    let mut effective_limit = 0u8;
    for order in 0..=max_by_len {
        if (n >> order) <= predictor {
            break;
        }
        effective_limit = order;
    }
    let base_count = 1usize << effective_limit;
    let base_size = n >> effective_limit;
    let total_nodes = base_count * 2 - 1;
    let leaf_off = base_count - 1;

    let mut stack_sums = [0u64; 512];
    let mut stack_ors = [0u32; 512];
    let mut heap_sums = Vec::new();
    let mut heap_ors = Vec::new();
    let (sums, ors): (&mut [u64], &mut [u32]) = if effective_limit <= 8 {
        (
            &mut stack_sums[..total_nodes],
            &mut stack_ors[..total_nodes],
        )
    } else {
        resize(&mut heap_sums, total_nodes, 0)?;
        resize(&mut heap_ors, total_nodes, 0)?;
        (&mut heap_sums, &mut heap_ors)
    };

    // Fold residuals in-place and compute finest-level (sum, or) in one AVX2 pass.
    fold_in_place_and_stats(
        residual,
        predictor,
        base_size,
        &mut sums[leaf_off..leaf_off + base_count],
        &mut ors[leaf_off..leaf_off + base_count],
    );
    // Aggregate bottom-up so every coarser order gets exact (sum, or) in O(2^order).
    for o in (0..effective_limit).rev() {
        let parent_off = (1usize << o) - 1;
        let child_off = (1usize << (o + 1)) - 1;
        let count = 1usize << o;
        for p in 0..count {
            sums[parent_off + p] = sums[child_off + 2 * p] + sums[child_off + 2 * p + 1];
            ors[parent_off + p] = ors[child_off + 2 * p] | ors[child_off + 2 * p + 1];
        }
    }

    // If every folded residual in the frame is < 2^14, k > 14 can never improve
    // Rice cost, so method 1 (5-bit parameter) can never beat method 0.
    let max_method: u8 = u8::from(ors[0] >= (1u32 << 14));

    // Compute exact order lower bounds and filter to candidates < budget.
    let mut candidates = [(0u64, 0u8, 0u8); 32];
    let mut cand_count = 0usize;
    for order in 0..=effective_limit {
        let count = 1usize << order;
        let off = count - 1;
        let size = n >> order;
        let pow2 = size.is_power_of_two();
        let size_shift = size.trailing_zeros();
        let size_u64 = size as u64;
        let first_len = (size - predictor) as u64;
        for method in 0..=max_method {
            let max_k = if method == 0 { 14 } else { 30 };
            let param_bits = 4 + u64::from(method);
            let mut lb = part_lower_bound(sums[off], ors[off], first_len, max_k) + param_bits;
            if pow2 {
                for p in 1..count {
                    lb += part_lower_bound_pow2(
                        sums[off + p],
                        ors[off + p],
                        size_u64,
                        size_shift,
                        max_k,
                    ) + param_bits;
                }
            } else {
                for p in 1..count {
                    lb +=
                        part_lower_bound(sums[off + p], ors[off + p], size_u64, max_k) + param_bits;
                }
            }
            if lb < budget {
                candidates[cand_count] = (lb, order, method);
                cand_count += 1;
            }
        }
    }
    if cand_count == 0 {
        return Ok(false);
    }

    // Evaluate tightest lower-bound candidates first to shrink `best_bits` fast.
    candidates[..cand_count].sort_unstable();

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let use_avx2 = std::is_x86_feature_detected!("avx2");

    let mut best_bits = budget;
    let mut best_order = 0u8;
    let mut best_method = 0u8;
    let mut found = false;

    for &(lb, order, method) in &candidates[..cand_count] {
        let beats_if_equal = found && (order, method) < (best_order, best_method);
        if lb > best_bits || (lb == best_bits && !beats_if_equal) {
            continue;
        }
        let count = 1usize << order;
        let off = count - 1;
        let trial_slice = trial.prepare_mut(count)?;
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        let result = if use_avx2 {
            x86::eval_order_avx2(
                residual,
                predictor,
                order,
                method,
                &sums[off..off + count],
                &ors[off..off + count],
                lb,
                best_bits,
                beats_if_equal,
                trial_slice,
            )
        } else {
            eval_order_scalar(
                residual,
                predictor,
                order,
                method,
                &sums[off..off + count],
                &ors[off..off + count],
                lb,
                best_bits,
                beats_if_equal,
                trial_slice,
            )
        };
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        let result = eval_order_scalar(
            residual,
            predictor,
            order,
            method,
            &sums[off..off + count],
            &ors[off..off + count],
            lb,
            best_bits,
            beats_if_equal,
            trial_slice,
        );
        if let Some(bits) = result {
            best_bits = bits;
            best_order = order;
            best_method = method;
            found = true;
            best.method = method;
            best.order = order;
            best.bits = bits;
            best.partitions.copy_from(trial.as_slice())?;
        }
    }
    Ok(found)
}

#[cfg(test)]
fn choose_rice(
    residual: &[i32],
    predictor: usize,
    max_order: u8,
    best: &mut RicePlan,
    trial: &mut PartitionList,
) -> Result<(), Error> {
    let mut scratch = residual.to_vec();
    best.bits = u64::MAX;
    choose_rice_budget(&mut scratch, predictor, max_order, u64::MAX, best, trial)?;
    Ok(())
}
fn write_subframe_i32(
    w: &mut BitWriter,
    samples: &[i32],
    plan: &SubframePlan,
    residual: &mut Vec<i32>,
) -> Result<(), Error> {
    w.write(
        u64::from(plan.model.kind) * 2 + u64::from(plan.wasted != 0),
        8,
    )?;
    if plan.wasted != 0 {
        w.unary(u64::from(plan.wasted - 1))?;
    }
    match plan.model.kind {
        0 => w.signed(i64::from(samples[0]), plan.width)?,
        1 => {
            for &x in samples {
                w.signed(i64::from(x), plan.width)?;
            }
        }
        _ => {
            let model = plan.model;
            let order = model.order as usize;
            for &x in &samples[..order] {
                w.signed(i64::from(x), plan.width)?;
            }
            if model.kind >= 32 {
                w.write(u64::from(model.precision - 1), 4)?;
                w.write(u64::from(model.shift), 5)?;
                for &c in &model.coeff[..order] {
                    w.signed(i64::from(c), model.precision.into())?;
                }
            }
            resize(residual, samples.len(), 0)?;
            if !make_residual_i32(samples, model, plan.width, plan.max_abs, residual) {
                return Err(Error::Invalid("encoder residual invariant"));
            }
            write_rice_partitions(w, residual, order, &plan.rice)?;
        }
    }
    Ok(())
}
fn write_rice_partitions(
    w: &mut BitWriter,
    residual: &[i32],
    order: usize,
    rice: &RicePlan,
) -> Result<(), Error> {
    w.write(u64::from(rice.method), 2)?;
    w.write(u64::from(rice.order), 4)?;
    let size = residual.len() >> rice.order;
    let param_bits = u32::from(rice.method) + 4;
    for (i, param) in rice.partitions.as_slice().iter().enumerate() {
        let start = if i == 0 { order } else { i * size };
        let part = &residual[start..(i + 1) * size];
        if param.k == 255 {
            w.write((1 << param_bits) - 1, param_bits)?;
            w.write(u64::from(param.width), 5)?;
            for &x in part {
                w.signed(i64::from(x), param.width.into())?;
            }
        } else {
            w.write(u64::from(param.k), param_bits)?;
            w.write_rice_partition(part, param.k)?;
        }
    }
    Ok(())
}
fn write_subframe(
    w: &mut BitWriter,
    samples: &[i64],
    plan: &SubframePlan,
    residual: &mut Vec<i32>,
) -> Result<(), Error> {
    w.write(
        u64::from(plan.model.kind) * 2 + u64::from(plan.wasted != 0),
        8,
    )?;
    if plan.wasted != 0 {
        w.unary(u64::from(plan.wasted - 1))?;
    }
    match plan.model.kind {
        0 => w.signed(samples[0], plan.width)?,
        1 => {
            for &x in samples {
                w.signed(x, plan.width)?;
            }
        }
        _ => {
            let model = plan.model;
            let order = model.order as usize;
            for &x in &samples[..order] {
                w.signed(x, plan.width)?;
            }
            if model.kind >= 32 {
                w.write(u64::from(model.precision - 1), 4)?;
                w.write(u64::from(model.shift), 5)?;
                for &c in &model.coeff[..order] {
                    w.signed(i64::from(c), model.precision.into())?;
                }
            }
            resize(residual, samples.len(), 0)?;
            if !make_residual(samples, model, residual) {
                return Err(Error::Invalid("encoder residual invariant"));
            }
            write_rice_partitions(w, residual, order, &plan.rice)?;
        }
    }
    Ok(())
}
fn write_header(
    out: &mut Vec<u8>,
    options: EncodeOptions,
    n: usize,
    assignment: u8,
    number: u64,
) -> Result<(), Error> {
    reserve(out, 16)?;
    let block = match n {
        192 => 1,
        576 => 2,
        1152 => 3,
        2304 => 4,
        4608 => 5,
        _ if n.is_power_of_two() && (256..=32768).contains(&n) => n.trailing_zeros() as u8,
        _ if n <= 256 => 6,
        _ => 7,
    };
    let rate = match options.sample_rate {
        88200 => 1,
        176400 => 2,
        192000 => 3,
        8000 => 4,
        16000 => 5,
        22050 => 6,
        24000 => 7,
        32000 => 8,
        44100 => 9,
        48000 => 10,
        96000 => 11,
        x if x != 0 && x.is_multiple_of(1000) && x / 1000 <= 255 => 12,
        x if x <= 65535 => 13,
        x if x.is_multiple_of(10) && x / 10 <= 65535 => 14,
        _ => 0,
    };
    let depth = match options.bits_per_sample {
        8 => 1,
        12 => 2,
        16 => 4,
        20 => 5,
        24 => 6,
        32 => 7,
        _ => 0,
    };
    out.extend_from_slice(&[
        255,
        248 | u8::from(options.variable_block_size),
        block << 4 | rate,
        assignment << 4 | depth << 1,
    ]);
    if number < 128 {
        out.push(number as u8);
    } else {
        let len = [7, 11, 16, 21, 26, 31, 36]
            .iter()
            .position(|&bits| number < 1 << bits)
            .unwrap()
            + 1;
        out.push((255u8 << (8 - len)) | (number >> (6 * (len - 1))) as u8);
        for i in (0..len - 1).rev() {
            out.push(128 | ((number >> (6 * i)) as u8 & 63));
        }
    }
    if block == 6 {
        out.push((n - 1) as u8);
    } else if block == 7 {
        out.extend_from_slice(&((n - 1) as u16).to_be_bytes());
    }
    match rate {
        12 => out.push((options.sample_rate / 1000) as u8),
        13 => out.extend_from_slice(&(options.sample_rate as u16).to_be_bytes()),
        14 => out.extend_from_slice(&((options.sample_rate / 10) as u16).to_be_bytes()),
        _ => (),
    }
    out.push(crc8(out));
    Ok(())
}
pub(crate) fn resize<T: Clone>(data: &mut Vec<T>, len: usize, value: T) -> Result<(), Error> {
    if len > data.len() {
        let extra = len - data.len();
        reserve(data, extra)?;
    }
    data.resize(len, value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_lag_sums_preserve_scalar_bits() {
        let mut random = 0x9639_17ab_cafe_1234u64;
        for len in [
            0usize, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 34, 65, 257, 4096, 65535,
        ] {
            for pattern in 0..5 {
                let window: Vec<_> = (0..len)
                    .map(|i| {
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        let sample = match pattern {
                            0 => {
                                if i % 2 == 0 {
                                    0.0
                                } else {
                                    -0.0
                                }
                            }
                            1 => {
                                if i % 2 == 0 {
                                    -4_294_967_296.0
                                } else {
                                    4_294_967_295.0
                                }
                            }
                            2 => {
                                if i == 0 || i + 1 == len {
                                    -32768.0
                                } else {
                                    0.0
                                }
                            }
                            3 => f64::from(random as i32),
                            _ => {
                                if i % 3 == 0 {
                                    1e-12
                                } else {
                                    f64::from(random as i32)
                                }
                            }
                        };
                        let weight = if len > 1 {
                            0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (len - 1) as f64).cos()
                        } else {
                            1.0
                        };
                        sample * weight
                    })
                    .collect();
                for order in 0..=32 {
                    if len == 65535 && order != 32 {
                        continue;
                    }
                    let mut expected = [0f64; 33];
                    for (lag, value) in expected.iter_mut().enumerate().take(order + 1) {
                        for i in lag..window.len() {
                            *value += window[i] * window[i - lag];
                        }
                    }
                    let mut actual = [0f64; 33];
                    autocorrelate(&window, &mut actual[..=order]);
                    assert_eq!(
                        actual.map(f64::to_bits),
                        expected.map(f64::to_bits),
                        "len={len} pattern={pattern} order={order}"
                    );
                }
            }
        }
    }

    #[test]
    fn cached_hann_weights_and_signal_preserve_uncached_bits() {
        let options = EncodeOptions {
            compression_level: 3,
            max_lpc_order: Some(1),
            max_partition_order: Some(0),
            ..EncodeOptions::default()
        };
        let mut analysis = Analysis::default();
        for (generation, len) in [2usize, 3, 31, 31, 257, 4096, 257, 65_535, 4096]
            .into_iter()
            .enumerate()
        {
            let mut samples: Vec<_> = (0..len)
                .map(|i| ((i * 29 + generation * 71) % 997) as i64 - 498)
                .collect();
            analysis
                .analyze(&mut samples, 24, options, &mut SubframePlan::default())
                .unwrap();
            let (weights, signal) = analysis.window.split_at(len);
            assert_eq!(signal.len(), len);
            for (i, &sample) in samples.iter().enumerate() {
                let weight =
                    0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (len - 1) as f64).cos();
                assert_eq!(weights[i].to_bits(), weight.to_bits());
                assert_eq!(signal[i].to_bits(), (sample as f64 * weight).to_bits());
            }
        }
    }

    fn reference_width(x: i32) -> u8 {
        if x == 0 {
            0
        } else {
            (33 - (if x < 0 { !x } else { x } as u32).leading_zeros()) as u8
        }
    }

    #[test]
    fn zigzag_width_matches_signed_boundaries() {
        for bit in 0..32 {
            let boundary = 1i64 << bit;
            for sign in [-1, 1] {
                for delta in -2..=2 {
                    if let Ok(value) = i32::try_from(sign * boundary + delta) {
                        assert_eq!(signed_width(value), reference_width(value));
                    }
                }
            }
        }
    }

    // Enumerate every parameter rather than using the mean or convex search.
    fn exhaustive_partition(samples: &[i32], max_k: u8) -> (u64, Partition) {
        let mut best = (u64::MAX, Partition::default());
        for k in 0..=max_k {
            let bits: u64 = samples
                .iter()
                .map(|&x| {
                    let zigzag = if x < 0 {
                        -2 * i64::from(x) - 1
                    } else {
                        2 * i64::from(x)
                    };
                    (zigzag as u64 >> k) + u64::from(k) + 1
                })
                .sum();
            if bits < best.0 {
                best = (bits, Partition { k, width: 0 });
            }
        }
        let width = samples.iter().map(|&x| reference_width(x)).max().unwrap();
        let bits = 5 + samples.len() as u64 * u64::from(width);
        if width <= 31 && bits < best.0 {
            best = (bits, Partition { k: 255, width });
        }
        best
    }

    #[test]
    fn rice_plan_matches_exhaustive_parameters_methods_and_orders() {
        let mut random = 9639u32;
        for len in [16usize, 32, 64] {
            for magnitude in 0..32 {
                for pattern in 0..4 {
                    let samples: Vec<_> = (0..len)
                        .map(|i| {
                            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                            match pattern {
                                0 => (random as i32) >> (31 - magnitude),
                                1 => {
                                    if i % 3 == 0 {
                                        -1
                                    } else {
                                        0
                                    }
                                }
                                2 => {
                                    if i % 2 == 0 {
                                        (1u32 << magnitude) as i32
                                    } else {
                                        0
                                    }
                                }
                                _ => {
                                    if i == 0 {
                                        i32::MAX
                                    } else {
                                        i as i32 - 5
                                    }
                                }
                            }
                        })
                        .collect();
                    for predictor in 0..=4 {
                        let mut expected = RicePlan {
                            bits: u64::MAX,
                            ..Default::default()
                        };
                        for order in 0..=4 {
                            let size = len >> order;
                            if size <= predictor {
                                break;
                            }
                            for method in 0..=1 {
                                let parts: Vec<_> = (0..1usize << order)
                                    .map(|p| {
                                        let start = if p == 0 { predictor } else { p * size };
                                        exhaustive_partition(
                                            &samples[start..(p + 1) * size],
                                            if method == 0 { 14 } else { 30 },
                                        )
                                    })
                                    .collect();
                                let bits = parts.iter().map(|p| p.0 + 4 + u64::from(method)).sum();
                                if bits < expected.bits {
                                    expected.bits = bits;
                                    expected.order = order;
                                    expected.method = method;
                                    let part_vec: Vec<Partition> =
                                        parts.into_iter().map(|p| p.1).collect();
                                    expected.partitions.copy_from(&part_vec).unwrap();
                                }
                            }
                        }
                        let mut actual = RicePlan::default();
                        let mut trial = PartitionList::default();
                        choose_rice(&samples, predictor, 4, &mut actual, &mut trial).unwrap();
                        assert_eq!(
                            (actual.bits, actual.order, actual.method),
                            (expected.bits, expected.order, expected.method)
                        );
                        assert!(
                            actual
                                .partitions
                                .as_slice()
                                .iter()
                                .zip(expected.partitions.as_slice())
                                .all(|(a, b)| (a.k, a.width) == (b.k, b.width))
                        );
                        // Verify tight budget boundary: budget == expected.bits rejects,
                        // while budget == expected.bits + 1 accepts exact same plan.
                        let mut tight = samples.clone();
                        assert!(
                            !choose_rice_budget(
                                &mut tight,
                                predictor,
                                4,
                                expected.bits,
                                &mut RicePlan::default(),
                                &mut trial,
                            )
                            .unwrap()
                        );
                        let mut accept = samples.clone();
                        let mut accepted = RicePlan::default();
                        assert!(
                            choose_rice_budget(
                                &mut accept,
                                predictor,
                                4,
                                expected.bits + 1,
                                &mut accepted,
                                &mut trial,
                            )
                            .unwrap()
                        );
                        assert_eq!(
                            (accepted.bits, accepted.order, accepted.method),
                            (expected.bits, expected.order, expected.method)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn residual_i32_matches_scalar_across_orders_shifts_and_overflows() {
        let mut seed = 0x51a7_c0de_1234_5678u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for &(width, len) in &[
            (16u32, 37usize),
            (16, 128),
            (24, 65),
            (24, 137),
            (25, 100),
            (31, 48),
            (32, 48),
        ] {
            let min = -(1i64 << (width - 1));
            let mask = (1u64 << width) - 1;
            let samples: Vec<i32> = (0..len)
                .map(|i| {
                    if i == 17 && width == 32 {
                        i32::MIN
                    } else {
                        ((next() & mask) as i64 + min) as i32
                    }
                })
                .collect();
            let (_, _, max_abs) = plane_stats_i32(&samples);
            // Fixed predictors 0..=4.
            for order in 0..=4usize {
                let mut model = Model {
                    kind: 8 + order as u8,
                    order: order as u8,
                    ..Model::default()
                };
                let coeffs: &[i16] = match order {
                    0 => &[],
                    1 => &[1],
                    2 => &[2, -1],
                    3 => &[3, -3, 1],
                    4 => &[4, -6, 4, -1],
                    _ => unreachable!(),
                };
                model.coeff[..order].copy_from_slice(coeffs);
                let mut expected = vec![0i32; len];
                let mut actual = vec![0i32; len];
                let ok_exp = make_residual_i32_scalar(&samples, model, &mut expected);
                let ok_act = make_residual_i32(&samples, model, width, max_abs, &mut actual);
                assert_eq!(ok_act, ok_exp, "fixed order={order} width={width}");
                if ok_exp {
                    assert_eq!(
                        actual[order..],
                        expected[order..],
                        "fixed order={order} width={width}"
                    );
                }
            }
            // LPC predictors across orders 1..=32 and shifts 0..=15.
            for order in [1usize, 2, 3, 4, 7, 8, 11, 12, 13, 16, 24, 32] {
                if order >= len {
                    continue;
                }
                for shift in [0u8, 1, 7, 10, 15] {
                    let mut model = Model {
                        kind: 31 + order as u8,
                        order: order as u8,
                        shift,
                        precision: 15,
                        ..Model::default()
                    };
                    for c in &mut model.coeff[..order] {
                        *c = ((next() as i32 % 32768) - 16384) as i16;
                    }
                    let mut expected = vec![0i32; len];
                    let mut actual = vec![0i32; len];
                    let ok_exp = make_residual_i32_scalar(&samples, model, &mut expected);
                    let ok_act = make_residual_i32(&samples, model, width, max_abs, &mut actual);
                    assert_eq!(
                        ok_act, ok_exp,
                        "lpc order={order} shift={shift} width={width}"
                    );
                    if ok_exp {
                        assert_eq!(
                            actual[order..],
                            expected[order..],
                            "lpc order={order} shift={shift} width={width}"
                        );
                    }
                }
            }
        }
    }
}
