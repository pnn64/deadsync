use crate::{
    Error, Floor, Floor0, Floor0Behavior, Floor1, Floor1Behavior,
    bitpack::{BitReader, ilog},
    codebook::{BUFFERED_CODES, Codebook},
    floor_table::INVERSE_DB,
};
use core::f64::consts::PI;
#[cfg(test)]
#[path = "floor_reference.rs"]
mod reference_tests;

#[cfg(test)]
#[path = "floor1_reference.rs"]
mod floor_one_tests;

/// The points of a decoded type-one floor from left to right, kept until the
/// spectrum they shape is ready.
pub(crate) struct Curve {
    x: [u16; MAX_POINTS],
    y: [u8; MAX_POINTS],
    len: usize,
}

const MAX_POINTS: usize = 65;

impl Curve {
    pub(crate) const fn new() -> Self {
        Self {
            x: [0; MAX_POINTS],
            y: [0; MAX_POINTS],
            len: 0,
        }
    }

    /// Write the ordinate of every bin. `ordinates` has `BLOCK` elements to spare.
    #[inline(always)]
    fn trace(&self, bins: usize, ordinates: &mut [u8]) {
        let points = self.x[..self.len].iter().zip(&self.y[..self.len]);
        let mut points = points.map(|(&x, &y)| (usize::from(x), y));
        let Some((mut x, mut y)) = points.next() else {
            return;
        };
        for (next_x, next_y) in points {
            if x >= bins {
                return;
            }
            trace_line(x, y, next_x, next_y, bins, ordinates);
            (x, y) = (next_x, next_y);
        }
        if x < bins {
            ordinates[x..bins].fill(y);
        }
    }

    /// Overwrite `output` with the gains of the curve.
    fn draw(&self, output: &mut [f32], ordinates: &mut [u8]) {
        self.trace(output.len(), ordinates);
        for (value, &y) in output.iter_mut().zip(ordinates.iter()) {
            *value = INVERSE_DB[usize::from(y)];
        }
    }

    /// Multiply `spectrum` by the gains of the curve.
    #[allow(unsafe_code)]
    pub(crate) fn scale(&self, spectrum: &mut [f32], ordinates: &mut [u8]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support is checked once for this spectrum.
            unsafe { self.trace_avx2(spectrum.len(), ordinates) };
            return scale_bins(spectrum, ordinates);
        }
        self.trace(spectrum.len(), ordinates);
        scale_bins(spectrum, ordinates);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    #[allow(unsafe_code)]
    fn trace_avx2(&self, bins: usize, ordinates: &mut [u8]) {
        self.trace(bins, ordinates);
    }
}

fn scale_bins(spectrum: &mut [f32], ordinates: &[u8]) {
    for (value, &y) in spectrum.iter_mut().zip(ordinates) {
        *value *= INVERSE_DB[usize::from(y)];
    }
}

/// Bins that `trace_line` writes at a time, also past the end of a line.
pub(crate) const BLOCK: usize = 16;

/// The relative position of each point between its neighbors, rounded up to a
/// multiple of 2^-31.
pub(crate) struct Slopes([u32; MAX_POINTS]);

impl Slopes {
    pub(crate) fn new(floor: &Floor) -> Self {
        match floor {
            Floor::Type0(_) => Self([0; MAX_POINTS]),
            Floor::Type1(config) => Self::for_points(config),
        }
    }

    fn for_points(config: &Floor1) -> Self {
        let mut slopes = [0; MAX_POINTS];
        for ((slope, &x), neighbors) in slopes.iter_mut().zip(&config.x).zip(&config.neighbors) {
            let [low, high] = neighbors.map(|n| u64::from(config.x[n as usize]));
            // The first two points are the ends of the curve.
            if (low + 1..high).contains(&u64::from(x)) {
                *slope = ((u64::from(x) - low) << 31).div_ceil(high - low) as u32;
            }
        }
        Self(slopes)
    }

    /// `low + (high - low) * (x - x0) / (x1 - x0)`, rounded toward `low`. For
    /// 15-bit ordinates and u16 positions, the error of the product stays below
    /// the distance to the next multiple of `1 / (x1 - x0)`.
    #[inline(always)]
    fn predict(&self, point: usize, low: i32, high: i32) -> i32 {
        let rise = high - low;
        let offset = ((u64::from(rise.unsigned_abs()) * u64::from(self.0[point])) >> 31) as i32;
        if rise < 0 { low - offset } else { low + offset }
    }
}

/// How `decode` treats damaged or ambiguous floors.
#[derive(Clone, Copy)]
pub(crate) struct Policy {
    pub allow_nonfinite: bool,
    pub floor0: Floor0Behavior,
    pub floor1: Floor1Behavior,
}

/// Published floor EOF is returned for the packet's all-channel concealment
/// rule. Explicit reference policies preserve their backend's channel-local
/// concealment and nominal reconstruction, including reader EOF state.
pub(crate) fn decode(
    config: &Floor,
    slopes: &Slopes,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut [f32],
    ordinates: &mut [u8],
    policy: Policy,
) -> Result<bool, Error> {
    match config {
        Floor::Type0(config) => {
            let nonfinite = policy.allow_nonfinite;
            decode0(config, books, bits, output, nonfinite, policy.floor0)
        }
        Floor::Type1(config) => {
            let mut curve = Curve::new();
            let decoded = read_curve(config, slopes, books, bits, &mut curve, policy.floor1)?;
            if decoded {
                curve.draw(output, ordinates);
            }
            Ok(decoded)
        }
    }
}
#[cfg(test)]
fn decode1(
    config: &Floor1,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut [f32],
    behavior: Floor1Behavior,
) -> Result<bool, Error> {
    let mut curve = Curve::new();
    let slopes = Slopes::for_points(config);
    let decoded = read_curve(config, &slopes, books, bits, &mut curve, behavior)?;
    if decoded {
        curve.draw(output, &mut vec![0; output.len() + BLOCK]);
    }
    Ok(decoded)
}
/// Read a type-one floor without drawing it. False means an unused floor.
pub(crate) fn read_curve(
    config: &Floor1,
    slopes: &Slopes,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    curve: &mut Curve,
    behavior: Floor1Behavior,
) -> Result<bool, Error> {
    match behavior {
        Floor1Behavior::Vorbis => read_curve_inner::<false>(config, slopes, books, bits, curve),
        Floor1Behavior::Libvorbis => {
            match read_curve_inner::<true>(config, slopes, books, bits, curve) {
                Err(Error::EndOfPacket) => Ok(false),
                result => result,
            }
        }
    }
}
fn scalar1<const LIBVORBIS: bool>(book: &Codebook, bits: &mut BitReader<'_>) -> Result<u32, Error> {
    let exhausted = bits.is_exhausted();
    let result = book.decode_scalar(bits);
    if LIBVORBIS && !exhausted && matches!(result, Err(Error::EndOfPacket)) {
        bits.clear_exhausted();
    }
    result
}

/// Reads codewords from a local bit reader, refilled once for every few.
struct PointReader<'a> {
    bits: BitReader<'a>,
    buffered: usize,
}
impl PointReader<'_> {
    /// None means an empty book.
    #[inline(always)]
    fn read<const LIBVORBIS: bool>(&mut self, book: &Codebook) -> Result<Option<u32>, Error> {
        if self.buffered == 0 && self.bits.fill_word() {
            self.buffered = BUFFERED_CODES;
        }
        if self.buffered != 0 {
            self.buffered -= 1;
            if let Some(entry) = book.decode_buffered(&mut self.bits) {
                return Ok(Some(entry));
            }
        }
        if book.is_empty() {
            return Ok(None);
        }
        let mut slow = self.bits.clone();
        let entry = scalar1::<LIBVORBIS>(book, &mut slow);
        self.bits = slow.word_reader();
        self.buffered = 0;
        entry.map(Some)
    }
}

#[inline(always)]
fn read_points<const LIBVORBIS: bool>(
    config: &Floor1,
    books: &[Codebook],
    bits: &mut PointReader<'_>,
    y: &mut [i32; MAX_POINTS],
) -> Result<bool, Error> {
    let mut offset = 2;
    for &class in &config.partition_classes {
        let class = &config.classes[class as usize];
        let mut selection = 0;
        if let Some(book) = class.masterbook {
            let Some(entry) = bits.read::<LIBVORBIS>(&books[book as usize])? else {
                return Ok(false);
            };
            selection = entry;
        }
        let mask = (1 << class.subclasses) - 1;
        for value in &mut y[offset..offset + class.dimensions as usize] {
            *value = 0;
            if let Some(book) = class.books[(selection & mask) as usize] {
                let Some(entry) = bits.read::<LIBVORBIS>(&books[book as usize])? else {
                    return Ok(false);
                };
                *value = entry as i32;
            }
            selection >>= class.subclasses;
        }
        offset += class.dimensions as usize;
    }
    Ok(true)
}

fn read_curve_inner<const LIBVORBIS: bool>(
    config: &Floor1,
    slopes: &Slopes,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    curve: &mut Curve,
) -> Result<bool, Error> {
    if !bits.flag()? {
        return Ok(false);
    }
    let range = [256i32, 128, 86, 64][config.multiplier as usize - 1];
    // Codebook entries fit in 24 bits, which leaves room for every step below.
    let mut y = [0i32; MAX_POINTS];
    let mut active = [false; MAX_POINTS];
    let width = ilog(range as u32 - 1);
    for value in &mut y[..2] {
        *value = match bits.read(width) {
            Ok(value) => value as i32,
            Err(Error::EndOfPacket) if LIBVORBIS => -1,
            Err(error) => return Err(error),
        };
    }
    let mut reader = PointReader {
        bits: bits.word_reader(),
        buffered: 0,
    };
    let complete = read_points::<LIBVORBIS>(config, books, &mut reader, &mut y);
    *bits = reader.bits;
    if !complete? {
        return Ok(false);
    }
    active[0] = true;
    active[1] = !LIBVORBIS || y[1] >= 0;
    for (i, neighbors) in config.neighbors.iter().enumerate().skip(2) {
        let [low, high] = neighbors.map(|n| n as usize);
        let predicted = if LIBVORBIS {
            // The reference masks the endpoints to 15 bits.
            slopes.predict(i, y[low] & 0x7fff, y[high] & 0x7fff)
        } else {
            render_point(
                config.x[low].into(),
                y[low].into(),
                config.x[high].into(),
                y[high].into(),
                config.x[i].into(),
            ) as i32
        };
        let value = y[i];
        if value == 0 {
            y[i] = predicted;
            continue;
        }
        active[low] = true;
        active[high] = true;
        active[i] = true;
        let high_room = range - predicted;
        let room = high_room.min(predicted) * 2;
        let point = if value < room {
            // Odd values lie below the prediction. Their parity is random, so
            // avoid branching on it.
            predicted + ((value >> 1) ^ -(value & 1))
        } else if high_room > predicted {
            value
        } else {
            range - 1 - value
        };
        // The reference also masks the neighbors of a used point. Only an
        // endpoint past the end of the packet has other bits to clear, and no
        // point after it can be used.
        y[i] = if LIBVORBIS { point & 0x7fff } else { point };
    }
    let multiplier = i32::from(config.multiplier);
    let mut len = 0;
    for &index in &config.sorted_order {
        let index = index as usize;
        let ordinate = if LIBVORBIS {
            (y[index] * multiplier).clamp(0, 255)
        } else {
            // The spec explicitly recommends guarding abused setup/codebook values.
            y[index].clamp(0, range - 1) * multiplier
        };
        // Write every point, but only step past the active ones.
        curve.x[len] = config.x[index];
        curve.y[len] = ordinate as u8;
        len += usize::from(active[index]);
    }
    curve.len = len;
    Ok(true)
}
#[inline]
fn render_point(x0: i64, y0: i64, x1: i64, y1: i64, x: i64) -> i64 {
    let dy = y1 - y0;
    let offset = dy.abs() * (x - x0) / (x1 - x0);
    if dy < 0 { y0 - offset } else { y0 + offset }
}
#[cfg(test)]
fn render_line(x0: usize, y0: i64, x1: usize, y1: i64, output: &mut [f32]) {
    if x0 < output.len() {
        let end = x1.min(output.len());
        let mut ordinates = vec![0; output.len() + BLOCK];
        trace_line(x0, y0 as u8, x1, y1 as u8, output.len(), &mut ordinates);
        for (value, &y) in output[x0..end].iter_mut().zip(&ordinates[x0..]) {
            *value = INVERSE_DB[usize::from(y)];
        }
    }
}

/// Write the ordinates of the bins from `x0` to `x1` or `bins`, in whole blocks.
///
/// Bin i has the ordinate y0 -/+ floor(i * rise / dx). Accumulate that in units
/// of 2^-24 with a step rounded up by at most one unit. The error after i bins
/// is at most i units, which stays below the distance 2^24 / dx to the next
/// integer while i * dx < 2^24. Starting a falling line just below y0 + 1 turns
/// its rounding from down into up.
#[inline(always)]
fn trace_line(x0: usize, y0: u8, x1: usize, y1: u8, bins: usize, ordinates: &mut [u8]) {
    const ONE: u32 = 1 << 24;
    let dx = (x1 - x0) as u32;
    let count = x1.min(bins) - x0;
    if dx > 4096 {
        // Such a line leaves the longest block, so it is drawn only once.
        for (i, ordinate) in ordinates[x0..x0 + count].iter_mut().enumerate() {
            let offset = i as u32 * u32::from(y0.abs_diff(y1)) / dx;
            *ordinate = (if y1 < y0 {
                u32::from(y0) - offset
            } else {
                u32::from(y0) + offset
            }) as u8;
        }
        return;
    }
    let step = u32::from(y0.abs_diff(y1)) * ONE / dx + 1;
    let (start, step) = if y1 < y0 {
        (u32::from(y0) * ONE + (ONE - 1), step.wrapping_neg())
    } else {
        (u32::from(y0) * ONE, step)
    };
    let mut lanes: [u32; BLOCK] =
        core::array::from_fn(|lane| start.wrapping_add(step.wrapping_mul(lane as u32)));
    let advance = step.wrapping_mul(BLOCK as u32);
    let blocks = ordinates[x0..].as_chunks_mut::<BLOCK>().0;
    for block in &mut blocks[..count.div_ceil(BLOCK)] {
        for (ordinate, lane) in block.iter_mut().zip(&mut lanes) {
            *ordinate = (*lane >> 24) as u8;
            *lane = lane.wrapping_add(advance);
        }
    }
}
fn decode0(
    config: &Floor0,
    books: &[Codebook],
    bits: &mut BitReader<'_>,
    output: &mut [f32],
    allow_nonfinite: bool,
    behavior: Floor0Behavior,
) -> Result<bool, Error> {
    let width = config.amplitude_bits as u32;
    let amplitude = if behavior == Floor0Behavior::Libvorbis {
        if width > 32 {
            // The reference bit reader turns an unsupported width into sticky
            // EOF. Preserve the native reader's last-successful-position API.
            bits.mark_exhausted();
            return Err(Error::EndOfPacket);
        }
        let raw = bits.read(width)?;
        if (raw as i32) > 0 { raw as u64 } else { 0 }
    } else if width <= 32 {
        bits.read(width)? as u64
    } else {
        bits.read(32)? as u64 | (bits.read(width - 32)? as u64) << 32
    };
    if amplitude == 0 {
        return Ok(false);
    }
    let book = bits.read(ilog(config.books.len() as u32))? as usize;
    let Some(book) = config.books.get(book) else {
        // Invalid selectors conceal this channel's floor. They do not exhaust
        // the packet or prevent following channels from reading their floors.
        return Ok(false);
    };
    let book = &books[*book as usize];
    let order = config.order as usize;
    let mut coefficients = [0.0f32; 255];
    let mut position = 0;
    let mut last = 0.0;
    while position < order && !book.is_empty() {
        let values = match book.decode_vector(bits) {
            Ok(values) => values,
            Err(Error::EndOfPacket) if behavior == Floor0Behavior::Libvorbis => {
                // Reference codeword decoding uses lookahead, consuming an
                // incomplete prefix without setting the bit reader's EOF flag.
                // Amplitude/selector reads above still preserve sticky EOF.
                bits.clear_exhausted();
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let count = (order - position).min(values.len());
        for (&value, coefficient) in values
            .iter()
            .zip(&mut coefficients[position..position + count])
        {
            *coefficient = value + last;
        }
        position += count;
        last = coefficients[position - 1];
    }
    // Match the reference's f32 LSP/product boundaries before its double
    // square root and exponential. Small rounding differences become audible
    // at the sharp resonances reachable through damaged packet codewords.
    let mut cosine = [0.0f32; 255];
    for (value, &coefficient) in cosine.iter_mut().zip(&coefficients[..order]) {
        *value = (2.0 * (coefficient as f64).cos()) as f32;
    }
    let mapping = BarkMap::new(config.rate, config.bark_map_size, behavior);
    let mut previous_map = usize::MAX;
    let mut gain = 0.0;
    let n = output.len();
    for (i, value) in output.iter_mut().enumerate() {
        let map = mapping.index(i, n);
        if map != previous_map {
            gain = floor0_gain(
                config,
                amplitude,
                &coefficients[..order],
                &cosine[..order],
                map,
                allow_nonfinite,
                behavior,
            );
            if !gain.is_finite() && !allow_nonfinite {
                return Err(Error::Invalid("nonfinite floor0 curve"));
            }
            previous_map = map;
        }
        *value = gain;
    }
    Ok(true)
}
fn floor0_gain(
    config: &Floor0,
    raw_amplitude: u64,
    coefficients: &[f32],
    cosine: &[f32],
    map: usize,
    allow_nonfinite: bool,
    behavior: Floor0Behavior,
) -> f32 {
    let denominator = if behavior == Floor0Behavior::Libvorbis {
        // Deterministic model of the pinned x86 build's variable-width shift;
        // no Rust integer overflow or undefined shift is performed.
        1u32.wrapping_shl(config.amplitude_bits as u32)
            .wrapping_sub(1) as u64
    } else {
        (1u64 << config.amplitude_bits) - 1
    };
    let amplitude = raw_amplitude as f32 / denominator as f32 * config.amplitude_offset as f32;
    let angle_step = (PI / config.bark_map_size as f64) as f32;
    let omega = (2.0 * ((angle_step * map as f32) as f64).cos()) as f32;
    let mut p = 0.5f32;
    let mut q = 0.5f32;
    for (j, &coefficient) in cosine.iter().enumerate() {
        if j & 1 == 0 {
            q *= omega - coefficient;
        } else {
            p *= omega - coefficient;
        }
    }
    // Preserve the inner multiplication's f32 rounding before the outer one.
    if coefficients.len() & 1 != 0 {
        let scaled = p * (4.0 - omega * omega);
        p *= scaled;
        q *= q;
    } else {
        let scaled_p = p * (2.0 - omega);
        let scaled_q = q * (2.0 + omega);
        p *= scaled_p;
        q *= scaled_q;
    }
    let gain = ((amplitude as f64 / ((p + q) as f64).sqrt() - config.amplitude_offset as f64)
        * 0.11512925f32 as f64)
        .exp() as f32;
    if gain.is_finite() || allow_nonfinite {
        return gain;
    }
    // Preserve the existing wide-range synthesis for high-order floors whose
    // f32 products overflow/underflow. This default finite-output policy rejects
    // nonfinite final gains; explicit IEEE propagation returns above instead.
    let omega = (PI * map as f64 / config.bark_map_size as f64).cos();
    let mut p = 1.0;
    let mut q = 1.0;
    for (j, &coefficient) in coefficients.iter().enumerate() {
        let term = 2.0 * ((coefficient as f64).cos() - omega);
        if j & 1 == 0 {
            q *= term * term;
        } else {
            p *= term * term;
        }
    }
    if coefficients.len() & 1 != 0 {
        p *= 1.0 - omega * omega;
        q *= 0.25;
    } else {
        p *= (1.0 - omega) * 0.5;
        q *= (1.0 + omega) * 0.5;
    }
    let amplitude = raw_amplitude as f64 * config.amplitude_offset as f64 / denominator as f64;
    ((amplitude / (p + q).sqrt() - config.amplitude_offset as f64) * 0.11512925).exp() as f32
}
fn bark(value: f64) -> f64 {
    13.1 * (0.00074 * value).atan() + 2.24 * (0.0000000185 * value * value).atan() + 0.0001 * value
}

struct BarkMap {
    rate: u16,
    size: u16,
    scale: f64,
    behavior: Floor0Behavior,
}
impl BarkMap {
    fn new(rate: u16, size: u16, behavior: Floor0Behavior) -> Self {
        let scale = if behavior == Floor0Behavior::Libvorbis {
            (size as f64 / bark_reference(rate as f32 / 2.0)) as f32 as f64
        } else {
            size as f64 / bark(rate as f64 * 0.5)
        };
        Self {
            rate,
            size,
            scale,
            behavior,
        }
    }
    fn index(&self, i: usize, n: usize) -> usize {
        let value = if self.behavior == Floor0Behavior::Libvorbis {
            bark_reference((self.rate as f32 / 2.0) / n as f32 * i as f32)
        } else {
            bark(self.rate as f64 * 0.5 * i as f64 / n as f64)
        };
        ((value * self.scale).floor() as usize).min(self.size as usize - 1)
    }
}
fn bark_reference(value: f32) -> f64 {
    13.1f32 as f64 * ((0.00074f32 * value) as f64).atan()
        + 2.24f32 as f64 * ((value * value * 1.85e-8f32) as f64).atan()
        + (1e-4f32 * value) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsigned_amplitude_default_and_reference_integer_edges_stay_separate() {
        use crate::bitpack::BitWriter;
        let book = lsp_book(1);
        for width in [32u8, 33, 63] {
            let config = Floor0 {
                order: 1,
                rate: 8000,
                bark_map_size: 63,
                amplitude_bits: width,
                amplitude_offset: 30,
                books: vec![0],
            };
            let amplitude = 1u64 << (width - 1);
            let mut packet = BitWriter::new();
            packet
                .write(amplitude as u32, (width as u32).min(32))
                .unwrap();
            if width > 32 {
                packet
                    .write((amplitude >> 32) as u32, width as u32 - 32)
                    .unwrap();
            }
            packet.write(0, 2).unwrap();
            packet.write(21, 5).unwrap();
            let data = packet.finish().unwrap();
            let mut bits = BitReader::new(&data);
            let mut output = [0.0; 32];
            assert!(
                decode0(
                    &config,
                    std::slice::from_ref(&book),
                    &mut bits,
                    &mut output,
                    false,
                    Floor0Behavior::Vorbis
                )
                .unwrap()
            );
            assert_eq!(bits.position(), width as usize + 2);
            assert_eq!(bits.read(5), Ok(21));
            let amp = amplitude as f64 / ((1u64 << width) - 1) as f64 * 30.0;
            let expected = ((amp / (1.0 - 1.0f64.cos()) - 30.0) * 0.11512925).exp();
            assert!((output[0] as f64 - expected).abs() < 2e-6 * expected.max(1.0));
            let mut bits = BitReader::new(&data);
            let result = decode0(
                &config,
                std::slice::from_ref(&book),
                &mut bits,
                &mut output,
                true,
                Floor0Behavior::Libvorbis,
            );
            if width == 32 {
                assert_eq!(result, Ok(false));
                assert_eq!(bits.position(), 32);
                assert!(!bits.is_exhausted());
                assert_eq!(bits.read(7), Ok(21 << 2));
            } else {
                assert_eq!(result, Err(Error::EndOfPacket));
                assert!(bits.is_exhausted());
                assert_eq!(bits.read(0), Err(Error::EndOfPacket));
            }
        }
        let config = Floor0 {
            order: 1,
            rate: 8000,
            bark_map_size: 63,
            amplitude_bits: 32,
            amplitude_offset: 30,
            books: vec![0],
        };
        let mut packet = BitWriter::new();
        packet.write(1, 32).unwrap();
        packet.write(0, 2).unwrap();
        let data = packet.finish().unwrap();
        for allow in [false, true] {
            let mut output = [0.0; 32];
            let result = decode0(
                &config,
                std::slice::from_ref(&book),
                &mut BitReader::new(&data),
                &mut output,
                allow,
                Floor0Behavior::Libvorbis,
            );
            if allow {
                assert_eq!(result, Ok(true));
                assert!(output.iter().all(|v| *v == f32::INFINITY));
            } else {
                assert_eq!(result, Err(Error::Invalid("nonfinite floor0 curve")));
            }
        }
    }
    #[test]
    fn empty_floor_books_preserve_following_channel_bits() {
        use crate::{FloorClass, bitpack::BitWriter, codebook::empty_test_book};
        let books = [empty_test_book(1, 2)];
        for master in [false, true] {
            let config = Floor1 {
                partition_classes: vec![0],
                classes: vec![FloorClass {
                    dimensions: 1,
                    subclasses: u8::from(master),
                    masterbook: master.then_some(0),
                    books: [Some(0); 8],
                }],
                multiplier: 1,
                x: vec![0, 32, 16],
                neighbors: vec![[0, 0], [0, 0], [0, 1]],
                sorted_order: vec![0, 2, 1],
            };
            let mut packet = BitWriter::new();
            for (value, width) in [(1, 1), (200, 8), (200, 8), (21, 5)] {
                packet.write(value, width).unwrap();
            }
            let bytes = packet.finish().unwrap();
            let mut bits = BitReader::new(&bytes);
            let mut output = [0.125; 32];
            assert!(
                !decode1(
                    &config,
                    &books,
                    &mut bits,
                    &mut output,
                    Floor1Behavior::Vorbis
                )
                .unwrap()
            );
            assert_eq!(output, [0.125; 32]);
            assert_eq!(bits.position(), 17);
            assert!(!bits.is_exhausted());
            assert_eq!(bits.read(5), Ok(21));
        }
        let config = Floor0 {
            order: 1,
            rate: 8000,
            bark_map_size: 63,
            amplitude_bits: 6,
            amplitude_offset: 30,
            books: vec![0],
        };
        let mut packet = BitWriter::new();
        for (value, width) in [(7, 6), (0, 1), (21, 5)] {
            packet.write(value, width).unwrap();
        }
        let bytes = packet.finish().unwrap();
        for allow in [false, true] {
            let mut bits = BitReader::new(&bytes);
            let mut output = [0.0; 32];
            let result = decode0(
                &config,
                &books,
                &mut bits,
                &mut output,
                allow,
                Floor0Behavior::Vorbis,
            );
            if allow {
                assert_eq!(result, Ok(true));
                assert_eq!(output[0], f32::INFINITY);
                assert!(output[1..].iter().all(|n| n.is_finite()));
            } else {
                assert_eq!(result, Err(Error::Invalid("nonfinite floor0 curve")));
            }
            assert_eq!(bits.position(), 7);
            assert!(!bits.is_exhausted());
            assert_eq!(bits.read(5), Ok(21));
        }
    }
    fn lsp_book(order: u32) -> Codebook {
        use crate::{Limits, bitpack::BitWriter};
        let mut bits = BitWriter::new();
        for (value, width) in [
            (0x564342, 24),
            (order, 16),
            (1, 24),
            (0, 1),
            (0, 1),
            (0, 5),
            (2, 4),
            (0, 32),
            ((788 << 21) | 1, 32),
            (1, 4),
            (0, 1),
        ] {
            bits.write(value, width).unwrap();
        }
        for value in 1..=order {
            bits.write(value, 2).unwrap();
        }
        let bytes = bits.finish().unwrap();
        Codebook::read(&mut BitReader::new(&bytes), &Limits::default()).unwrap()
    }
    #[test]
    fn floor0_high_order_gain_keeps_wide_range_fallback() {
        let config = Floor0 {
            order: 254,
            rate: 8000,
            bark_map_size: 96,
            amplitude_bits: 6,
            amplitude_offset: 30,
            books: vec![0],
        };
        let mut coefficients = [PI as f32; 254];
        coefficients[253] = (PI / 96.0) as f32 * 32.0;
        let cosine = coefficients.map(|x| (2.0 * (x as f64).cos()) as f32);
        let gain = floor0_gain(
            &config,
            7,
            &coefficients,
            &cosine,
            32,
            false,
            Floor0Behavior::Vorbis,
        );
        let expected = (-30.0f64 * 0.11512925).exp() as f32;
        assert!(gain.is_finite());
        assert_eq!(gain, expected);
    }
    #[test]
    fn floor0_invalid_selectors_leave_following_floor_bits_available() {
        use crate::bitpack::BitWriter;
        let book = lsp_book(1);
        for count in [1usize, 2, 3, 4, 7, 8, 15, 16] {
            for selector in count..1 << ilog(count as u32) {
                let config = Floor0 {
                    order: 1,
                    rate: 8000,
                    bark_map_size: 63,
                    amplitude_bits: 6,
                    amplitude_offset: 30,
                    books: vec![0; count],
                };
                let mut packet = BitWriter::new();
                packet.write(7, 6).unwrap();
                packet.write(selector as u32, ilog(count as u32)).unwrap();
                packet.write(21, 5).unwrap();
                let bytes = packet.finish().unwrap();
                let mut bits = BitReader::new(&bytes);
                let mut output = [0.125; 32];
                assert!(
                    !decode0(
                        &config,
                        std::slice::from_ref(&book),
                        &mut bits,
                        &mut output,
                        false,
                        Floor0Behavior::Vorbis,
                    )
                    .unwrap()
                );
                assert_eq!(output, [0.125; 32]);
                assert_eq!(bits.position(), 6 + ilog(count as u32) as usize);
                assert!(!bits.is_exhausted());
                assert_eq!(bits.read(5), Ok(21));
            }
        }
    }
    #[test]
    fn render_integer_line_and_prediction_use_spec_rounding() {
        let mut output = [0.0; 7];
        render_line(0, 10, 7, 0, &mut output);
        assert_eq!(output, [10, 9, 8, 6, 5, 3, 2].map(|n| INVERSE_DB[n]));
        assert_eq!(render_point(0, 10, 7, 0, 2), 8);
    }
    #[test]
    fn block_lines_match_the_integer_rule() {
        let mut ordinates = [0u8; 4096 + BLOCK];
        let lengths = (1..=130).chain([255, 256, 1000, 2047, 2048, 4095, 4096, 4097, 32768]);
        for dx in lengths {
            for rise in (0..=255u8).step_by(if dx > 130 { 5 } else { 1 }) {
                let low = (255 - rise) / 2;
                for (y0, y1) in [(low, low + rise), (low + rise, low)] {
                    for x0 in [0, 3] {
                        let bins = (x0 + dx).min(4096);
                        trace_line(x0, y0, x0 + dx, y1, bins, &mut ordinates);
                        for (i, &actual) in ordinates[x0..bins].iter().enumerate() {
                            let offset = i * usize::from(rise) / dx;
                            let expected = if y1 < y0 {
                                usize::from(y0) - offset
                            } else {
                                usize::from(y0) + offset
                            };
                            assert_eq!(usize::from(actual), expected, "{y0} to {y1} in {dx}");
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn prepared_slopes_predict_like_a_rendered_point() {
        let mut seed = 7u32;
        let mut next = |bound: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % bound
        };
        for round in 0..20_000 {
            let limit = if round % 2 == 0 { 65535 } else { 40 };
            let x0 = next(limit - 2);
            let x1 = x0 + 2 + next(limit - x0 - 1);
            let x = x0 + 1 + next(x1 - x0 - 1);
            let config = Floor1 {
                partition_classes: Vec::new(),
                classes: Vec::new(),
                multiplier: 1,
                x: vec![x0 as u16, x1 as u16, x as u16],
                neighbors: vec![[0, 1]; 3],
                sorted_order: vec![0, 2, 1],
            };
            let slopes = Slopes::for_points(&config);
            for (y0, y1) in [
                (0, 32767),
                (32767, 0),
                (next(256), next(256)),
                (next(32768), next(32768)),
            ] {
                let expected = render_point(x0.into(), y0.into(), x1.into(), y1.into(), x.into());
                let actual = slopes.predict(2, y0 as i32, y1 as i32);
                assert_eq!(i64::from(actual), expected, "{x0} {x} {x1}: {y0} {y1}");
            }
        }
    }
    #[test]
    fn shallow_floor_lines_keep_exact_run_boundaries_when_clipped() {
        let x0 = 3;
        for width in [4, 9, 23, 128] {
            let x1 = x0 + width;
            for delta in -(width as i64 / 4)..=width as i64 / 4 {
                let y0 = 128;
                let y1 = y0 + delta;
                let mut output = [0.0; 133];
                for end in [x0, x0 + 1, x1 / 2, x1 - 1, x1, x1 + 1] {
                    output.fill(0.0);
                    render_line(x0, y0, x1, y1, &mut output[..end]);
                    for (x, &value) in output[..end].iter().enumerate() {
                        let expected = if (x0..x1).contains(&x) {
                            let y = render_point(x0 as i64, y0, x1 as i64, y1, x as i64);
                            INVERSE_DB[y as usize]
                        } else {
                            0.0
                        };
                        assert_eq!(value, expected, "width {width}, delta {delta}, bin {x}");
                    }
                }
            }
        }
    }
    #[test]
    fn floor0_odd_even_products_match_closed_form_at_dc() {
        use crate::bitpack::BitWriter;
        for order in [1, 2] {
            let book = lsp_book(order);
            for amplitude_bits in [6, 63] {
                let config = Floor0 {
                    order: order as u8,
                    rate: 8000,
                    bark_map_size: 63,
                    amplitude_bits,
                    amplitude_offset: 30,
                    books: vec![0],
                };
                let mut packet = BitWriter::new();
                packet.write(7, amplitude_bits.min(32) as u32).unwrap();
                if amplitude_bits > 32 {
                    packet.write(0, amplitude_bits as u32 - 32).unwrap();
                }
                packet.write(0, 1).unwrap();
                packet.write(0, 1).unwrap();
                let packet = packet.finish().unwrap();
                let mut output = [0.0; 32];
                assert!(
                    decode0(
                        &config,
                        std::slice::from_ref(&book),
                        &mut BitReader::new(&packet),
                        &mut output,
                        false,
                        Floor0Behavior::Vorbis,
                    )
                    .unwrap()
                );
                // At omega=0, the odd-order product is (cos(1)-1)^2;
                // for order two it is four times that value. No Bark mapping
                // or implementation product loop is used in this oracle.
                let denominator = (1.0 - 1.0f64.cos()) * order as f64;
                let amplitude = 7.0 * 30.0 / ((1u64 << amplitude_bits) - 1) as f64;
                let expected = ((amplitude / denominator - 30.0) * 0.11512925).exp();
                assert!((output[0] as f64 - expected).abs() < 1e-7 * expected);
                assert!(output.iter().all(|value| value.is_finite()));
            }
        }
    }
}
