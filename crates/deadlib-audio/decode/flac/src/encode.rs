//! Native lossless frame encoding. Floating point is used only to propose LPC
//! coefficients; prediction, residual validation, and emitted PCM are integer exact.
use crate::{
    Error, StreamInfo,
    bitstream::BitWriter,
    checksum::{crc8, crc16},
    reserve,
};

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
struct Partition {
    k: u8,
    width: u8,
}
#[derive(Default)]
struct RicePlan {
    method: u8,
    order: u8,
    bits: u64,
    partitions: Vec<Partition>,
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
    rice: RicePlan,
}
#[derive(Default)]
struct Analysis {
    residual: Vec<i32>,
    // Equal halves: Hann weights cached by block length, then the weighted signal.
    window: Vec<f64>,
    rice: RicePlan,
    partitions: Vec<Partition>,
}

/// Encodes one independent frame into reusable storage, borrowing its encoded
/// bytes until the next call. Inputs are planar signed, right-aligned integer PCM.
pub struct FrameEncoder {
    options: EncodeOptions,
    work: Vec<i64>,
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
            work: Vec::new(),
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
        let bound = 1i64 << (self.options.bits_per_sample - 1);
        if planes
            .iter()
            .flat_map(|p| p.iter())
            .any(|&x| i64::from(x) < -bound || i64::from(x) >= bound)
        {
            return Err(Error::Invalid("PCM outside encoder bit depth"));
        }
        let count = if channels == 2 { 4 } else { channels };
        resize(&mut self.work, n * count, 0)?;
        for (dst, src) in self.work.chunks_exact_mut(n).zip(planes) {
            for (dst, &x) in dst.iter_mut().zip(*src) {
                *dst = x.into();
            }
        }
        if channels == 2 {
            for (i, (&l, &r)) in planes[0].iter().zip(planes[1]).enumerate() {
                let l = i64::from(l);
                let r = i64::from(r);
                self.work[2 * n + i] = (l + r) >> 1;
                self.work[3 * n + i] = l - r;
            }
        }
        for (ch, plane) in self.work.chunks_exact_mut(n).enumerate() {
            self.analysis.analyze(
                plane,
                u32::from(self.options.bits_per_sample) + u32::from(ch == 3 && channels == 2),
                self.options,
                &mut self.plans[ch],
            )?;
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
        write_header(
            self.writer.aligned_bytes_mut(),
            self.options,
            n,
            self.assignment,
            number,
        )?;
        for &ch in &selected[..channels] {
            let start = self.writer.position();
            write_subframe(
                &mut self.writer,
                &self.work[ch * n..(ch + 1) * n],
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

impl Analysis {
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
        choose_rice(
            &self.residual,
            model.order as usize,
            options.partition_order(),
            &mut self.rice,
            &mut self.partitions,
        )?;
        let cost = overhead + self.rice.bits;
        if cost < best.bits {
            best.bits = cost;
            best.model = model;
            best.rice.method = self.rice.method;
            best.rice.order = self.rice.order;
            best.rice.bits = self.rice.bits;
            best.rice.partitions.clear();
            reserve(&mut best.rice.partitions, self.rice.partitions.len())?;
            best.rice
                .partitions
                .extend_from_slice(&self.rice.partitions);
        }
        Ok(())
    }
}

fn autocorrelate(window: &[f64], corr: &mut [f64]) {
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
fn partition_cost(samples: &[i32], max_k: u8) -> (u64, Partition) {
    // Zigzag's bit length is the signed sample width. OR retains the maximum
    // width, so the sum and escape width need only one traversal and one CLZ.
    let (sum, combined) = samples.iter().fold((0u64, 0u32), |(sum, bits), &x| {
        let value = folded(x);
        (sum + u64::from(value), bits | value)
    });
    let mean = sum / samples.len() as u64;
    let mut k = (63 - mean.max(1).leading_zeros()).min(u32::from(max_k)) as u8;
    let cost = |k: u8| {
        samples
            .iter()
            .map(|&x| u64::from(folded(x) >> k))
            .sum::<u64>()
            + samples.len() as u64 * (u64::from(k) + 1)
    };
    let mut best = cost(k);
    // Rice length is convex in k. Walk down/up to the exact minimum, rather
    // than assuming that a mean-derived parameter is always optimal.
    while k > 0 {
        let next = cost(k - 1);
        if next > best {
            break;
        }
        k -= 1;
        best = next;
    }
    while k < max_k {
        let next = cost(k + 1);
        if next >= best {
            break;
        }
        k += 1;
        best = next;
    }
    let width = (32 - combined.leading_zeros()) as u8;
    let escape = 5 + samples.len() as u64 * u64::from(width);
    if width <= 31 && escape < best {
        (escape, Partition { k: 255, width })
    } else {
        (best, Partition { k, width: 0 })
    }
}
fn choose_rice(
    residual: &[i32],
    predictor: usize,
    max_order: u8,
    best: &mut RicePlan,
    trial: &mut Vec<Partition>,
) -> Result<(), Error> {
    best.bits = u64::MAX;
    let limit = max_order.min(residual.len().trailing_zeros() as u8);
    for order in 0..=limit {
        let size = residual.len() >> order;
        if size <= predictor {
            break;
        }
        for method in 0..=1 {
            // Below k=14, method 0 already found the unconstrained minimum.
            // Method 1 would repeat the search and add one bit per partition.
            if method == 1 && trial.iter().all(|p| p.k < 14) {
                break;
            }
            let parameter_bits = 4 + method;
            let mut bits = 0u64;
            trial.clear();
            reserve(trial, 1usize << order)?;
            for part in 0..1usize << order {
                let start = if part == 0 { predictor } else { part * size };
                let (cost, param) = partition_cost(
                    &residual[start..(part + 1) * size],
                    if method == 0 { 14 } else { 30 },
                );
                bits += cost + u64::from(parameter_bits);
                trial.push(param);
            }
            if bits < best.bits {
                best.method = method;
                best.order = order;
                best.bits = bits;
                best.partitions.clear();
                reserve(&mut best.partitions, trial.len())?;
                best.partitions.extend_from_slice(trial);
            }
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
            let rice = &plan.rice;
            w.write(u64::from(rice.method), 2)?;
            w.write(u64::from(rice.order), 4)?;
            let size = samples.len() >> rice.order;
            let param_bits = u32::from(rice.method) + 4;
            for (i, param) in rice.partitions.iter().enumerate() {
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
                    for &x in part {
                        let x = u64::from(folded(x));
                        w.unary(x >> param.k)?;
                        w.write(x, param.k.into())?;
                    }
                }
            }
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
                                    expected = RicePlan {
                                        bits,
                                        order,
                                        method,
                                        partitions: parts.into_iter().map(|p| p.1).collect(),
                                    };
                                }
                            }
                        }
                        let mut actual = RicePlan::default();
                        choose_rice(&samples, predictor, 4, &mut actual, &mut Vec::new()).unwrap();
                        assert_eq!(
                            (actual.bits, actual.order, actual.method),
                            (expected.bits, expected.order, expected.method)
                        );
                        assert!(
                            actual
                                .partitions
                                .iter()
                                .zip(&expected.partitions)
                                .all(|(a, b)| (a.k, a.width) == (b.k, b.width))
                        );
                    }
                }
            }
        }
    }
}
