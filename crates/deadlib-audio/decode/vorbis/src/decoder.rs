#[cfg(target_arch = "x86_64")]
use crate::transform_reference::WideImdct;
use crate::{
    AudioHeader, Error, Floor, Floor0Behavior, Floor1Behavior, Imdct, Limits, Residue2Layout,
    Setup, bitpack::BitReader, floor, reserve, residue, transform_reference::ReferenceImdct,
};
use core::f64::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug, Default)]
pub struct DecodeOptions {
    pub limits: Limits,
    pub residue2_layout: Residue2Layout,
    pub floor0_behavior: Floor0Behavior,
    pub floor1_behavior: Floor1Behavior,
    pub imdct_behavior: ImdctBehavior,
    /// Match libvorbis's IEEE propagation, including floor0's f32 products and
    /// channel-local floor concealment at EOF. May return NaN/infinity PCM.
    /// Disabled by default: require finite PCM. Published floor policies use
    /// all-channel EOF concealment from section 4.3.2; explicit reference floor
    /// policies retain their backend's nominal EOF reconstruction.
    pub allow_nonfinite: bool,
}

/// Arithmetic and rounding schedule for inverse synthesis.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ImdctBehavior {
    /// Independently factorized transform with double-precision intermediates.
    #[default]
    Vorbis,
    /// Libvorbis 1.3.7's single-precision butterfly schedule.
    Libvorbis,
}

enum Inverse {
    Vorbis(Imdct),
    Libvorbis(ReferenceImdct),
    #[cfg(target_arch = "x86_64")]
    LibvorbisWide(WideImdct),
}

impl Inverse {
    fn new(size: usize, behavior: ImdctBehavior) -> Result<Self, Error> {
        match behavior {
            ImdctBehavior::Vorbis => Imdct::new(size).map(Self::Vorbis),
            ImdctBehavior::Libvorbis => {
                #[cfg(target_arch = "x86_64")]
                if let Some(transform) = WideImdct::new(size)? {
                    return Ok(Self::LibvorbisWide(transform));
                }
                ReferenceImdct::new(size).map(Self::Libvorbis)
            }
        }
    }

    fn inverse(&mut self, spectrum: &[f32], output: &mut [f32]) -> Result<(), Error> {
        match self {
            Self::Vorbis(transform) => transform.inverse(spectrum, output),
            Self::Libvorbis(transform) => transform.inverse(spectrum, output),
            #[cfg(target_arch = "x86_64")]
            Self::LibvorbisWide(transform) => transform.inverse(spectrum, output),
        }
    }
}

#[path = "synthesis.rs"]
mod synthesis;
pub use synthesis::{PacketTiming, SynthesisDecoder, SynthesisState};

/// Borrowed planar, unclipped f32 PCM in Vorbis mapping-zero channel order.
/// PacketDecoder positions count raw overlap output before container trimming.
/// SynthesisDecoder positions count consumed PCM under its granule/read policy.
/// Samples are finite unless `DecodeOptions::allow_nonfinite` was enabled.
pub struct PcmBlock<'a> {
    data: &'a [f32],
    stride: usize,
    pub channels: usize,
    pub frames: usize,
    pub start_frame: u64,
    pub block_size: usize,
    /// A nominal end-of-packet condition after a valid mode/window prefix.
    pub truncated: bool,
}
impl<'a> PcmBlock<'a> {
    pub fn plane(&self, channel: usize) -> Option<&'a [f32]> {
        if channel >= self.channels {
            return None;
        }
        Some(&self.data[channel * self.stride..channel * self.stride + self.frames])
    }
    pub fn planes(&self) -> impl ExactSizeIterator<Item = &'a [f32]> + '_ {
        (0..self.channels).map(move |channel| self.plane(channel).unwrap())
    }
    pub(crate) fn crop(mut self, start: usize, end: usize) -> Self {
        debug_assert!(start <= end && end <= self.frames);
        self.data = &self.data[start..];
        self.start_frame += start as u64;
        self.frames = end - start;
        self
    }
}

pub(crate) struct DecodedTime {
    pub(crate) header: AudioHeader,
    pub(crate) truncated: bool,
}

/// Reusable native raw-packet Vorbis I synthesis context. No Ogg framing,
/// granule trimming, resampling, clipping or implicit channel reordering.
/// Normal packet decoding allocates nothing after initialization.
pub struct PacketDecoder {
    setup: Setup,
    limits: Limits,
    residue2_layout: Residue2Layout,
    floor0_behavior: Floor0Behavior,
    floor1_behavior: Floor1Behavior,
    allow_nonfinite: bool,
    bounded_synthesis: bool,
    /// Whether `decode_in_place` handles every mapping of the stream.
    scales_in_place: bool,
    floor_slopes: Vec<floor::Slopes>,
    residue_plans: Vec<residue::Plan>,
    short: Inverse,
    long: Option<Inverse>,
    short_slope: Vec<f32>,
    long_slope: Vec<f32>,
    spectrum: Vec<f32>,
    floors: Vec<f32>,
    current: Vec<f32>,
    previous: Vec<f32>,
    pcm: Vec<f32>,
    classes: Vec<u8>,
    previous_size: usize,
    position: u64,
    storage: usize,
}
impl PacketDecoder {
    pub fn new(setup: Setup) -> Result<Self, Error> {
        Self::with_limits(setup, Limits::default())
    }
    pub fn with_limits(setup: Setup, limits: Limits) -> Result<Self, Error> {
        Self::with_options(
            setup,
            DecodeOptions {
                limits,
                ..DecodeOptions::default()
            },
        )
    }
    pub fn with_options(setup: Setup, options: DecodeOptions) -> Result<Self, Error> {
        let DecodeOptions {
            limits,
            residue2_layout,
            floor0_behavior,
            floor1_behavior,
            imdct_behavior,
            allow_nonfinite,
        } = options;
        let channels = setup.channels() as usize;
        let [small, large] = setup.block_sizes();
        let half = large / 2;
        let storage = Self::required_storage(&setup);
        if storage > limits.max_decode_memory {
            return Err(Error::LimitExceeded("decode memory"));
        }
        let short = Inverse::new(small, imdct_behavior)?;
        let long = if large != small {
            Some(Inverse::new(large, imdct_behavior)?)
        } else {
            None
        };
        let short_slope = slope(small / 2, imdct_behavior)?;
        let long_slope = if large != small {
            slope(half, imdct_behavior)?
        } else {
            Vec::new()
        };
        // Eight residue passes and up to 16 coupling steps each at most
        // double the bound of 2^40, giving 2^64. Type-one floor gains are
        // at most one. The reference IMDCT applies fewer than 32 successive
        // sums or differences along any path and its rotations multiply by
        // constants of magnitude at most one. Window gains are also at most
        // one, so the final overlap is bounded by 2^97.
        let bounded_synthesis = imdct_behavior == ImdctBehavior::Libvorbis
            && setup
                .codebooks()
                .iter()
                .all(|book| book.has_bounded_vectors())
            && setup
                .floors()
                .iter()
                .all(|floor| matches!(floor, Floor::Type1(_)))
            && setup
                .mappings()
                .iter()
                .all(|mapping| mapping.coupling.len() <= 16);
        // Nearly every mono and stereo stream qualifies under the libvorbis
        // policies.
        let scales_in_place = bounded_synthesis
            && floor1_behavior == Floor1Behavior::Libvorbis
            && channels <= 2
            && setup
                .mappings()
                .iter()
                .all(|mapping| mapping.submaps.len() == 1 && mapping.coupling.len() <= 1);
        let mut floor_slopes = Vec::new();
        reserve(&mut floor_slopes, setup.floors().len())?;
        floor_slopes.extend(setup.floors().iter().map(floor::Slopes::new));
        let mut residue_plans = Vec::new();
        reserve(&mut residue_plans, setup.residues().len())?;
        for config in setup.residues() {
            residue_plans.push(residue::Plan::new(config, setup.codebooks())?);
        }
        Ok(Self {
            setup,
            limits,
            residue2_layout,
            floor0_behavior,
            floor1_behavior,
            allow_nonfinite,
            bounded_synthesis,
            scales_in_place,
            floor_slopes,
            residue_plans,
            short,
            long,
            short_slope,
            long_slope,
            spectrum: zeroed(channels * half)?,
            floors: zeroed(if scales_in_place { 0 } else { channels * half })?,
            current: zeroed(channels * large)?,
            previous: zeroed(channels * half)?,
            pcm: zeroed(channels * half)?,
            classes: zeroed(channels * half + floor::BLOCK)?,
            previous_size: 0,
            position: 0,
            storage,
        })
    }
    pub fn setup(&self) -> &Setup {
        &self.setup
    }
    pub fn required_storage(setup: &Setup) -> usize {
        let channels = setup.channels() as usize;
        let [small, large] = setup.block_sizes();
        let transforms = small + if large != small { large } else { 0 };
        channels * large * 12 + channels * (large / 2) + transforms * 16
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    /// Last accepted synthesis size, retained for metadata-only gap bounds.
    pub(crate) fn previous_block_size(&self) -> Option<usize> {
        (self.previous_size != 0).then_some(self.previous_size)
    }
    /// Buffer/table elements excluding setup, allocator and struct metadata.
    pub fn storage_bytes(&self) -> usize {
        self.storage
    }
    /// Discard overlap and reset the raw output position. Keep setup, tables
    /// and allocations; the next audio packet primes again and returns 0 frames.
    pub fn reset(&mut self) {
        self.reset_at(0);
    }
    /// Reset for caller-managed raw-packet seeking. `position` is the raw end
    /// position of the packet that will prime overlap, before container trims.
    /// That next valid packet returns zero frames; subsequent output begins at
    /// this position. The caller must supply the actual preceding audio packet.
    pub fn reset_at(&mut self, position: u64) {
        self.previous_size = 0;
        self.position = position;
    }

    /// None means a non-audio packet, an unused mode number or a truncated
    /// mode/window prefix was discarded without advancing overlap. Errors also
    /// preserve prior overlap.
    /// A valid first audio packet returns Some with zero frames (priming).
    /// End-of-packet after the prefix is nominal and produces a truncated block.
    /// Do not invent/flush a final block: a container supplies final sample count.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<PcmBlock<'_>>, Error> {
        let Some(decoded) = self.decode_time(packet)? else {
            return Ok(None);
        };
        let channels = self.setup.channels() as usize;
        let [small, large] = self.setup.block_sizes();
        let stride = large / 2;
        let n = decoded.header.block_size;
        let bins = n / 2;
        let truncated = decoded.truncated;
        let frames = if self.previous_size == 0 {
            0
        } else {
            (self.previous_size + n) / 4
        };
        let start_frame = self.position;
        let next_position = self
            .position
            .checked_add(frames as u64)
            .ok_or(Error::LimitExceeded("PCM frame position"))?;
        let prior_bins = self.previous_size / 2;
        let window = if self.previous_size == small || n == small {
            &self.short_slope
        } else {
            &self.long_slope
        };
        if prior_bins != 0 {
            for ch in 0..channels {
                let current = &self.current[ch * large..ch * large + bins];
                let previous = &self.previous[ch * stride..ch * stride + prior_bins];
                let output = &mut self.pcm[ch * stride..ch * stride + frames];
                // Window against the last accepted block size. A discarded
                // packet can make the encoded neighbor hints disagree.
                let finite = if self.bounded_synthesis || self.allow_nonfinite {
                    overlap_bounded(output, previous, current, window)
                } else {
                    overlap_blocks::<true>(output, previous, current, window)
                };
                if !finite {
                    return Err(Error::Invalid("nonfinite overlap output"));
                }
            }
        }
        for ch in 0..channels {
            self.previous[ch * stride..ch * stride + bins]
                .copy_from_slice(&self.current[ch * large + bins..ch * large + n]);
        }
        self.previous_size = n;
        self.position = next_position;
        Ok(Some(PcmBlock {
            data: &self.pcm,
            stride,
            channels,
            frames,
            start_frame,
            block_size: n,
            truncated,
        }))
    }

    pub(crate) fn decode_time(&mut self, packet: &[u8]) -> Result<Option<DecodedTime>, Error> {
        let Some((header, mut bits)) = packet_header(&self.setup, &self.limits, packet)? else {
            return Ok(None);
        };
        let channels = self.setup.channels() as usize;
        let [small, large] = self.setup.block_sizes();
        let stride = large / 2;
        let n = header.block_size;
        let bins = n / 2;
        let mapping_number = self.setup.modes()[header.mode as usize].mapping as usize;
        let mapping = &self.setup.mappings()[mapping_number];
        if self.scales_in_place {
            let truncated = self.decode_in_place(mapping_number, n, &mut bits)?;
            return Ok(Some(DecodedTime { header, truncated }));
        }
        let policy = floor::Policy {
            allow_nonfinite: self.allow_nonfinite,
            floor0: self.floor0_behavior,
            floor1: self.floor1_behavior,
        };
        let mut nonzero = [false; 255];
        let mut truncated = false;
        for (ch, nonzero) in nonzero.iter_mut().enumerate().take(channels) {
            let floor_number = mapping.submaps[mapping.mux[ch] as usize].floor as usize;
            let output = &mut self.floors[ch * stride..ch * stride + bins];
            match floor::decode(
                &self.setup.floors()[floor_number],
                &self.floor_slopes[floor_number],
                self.setup.codebooks(),
                &mut bits,
                output,
                &mut self.classes,
                policy,
            ) {
                Ok(true) => *nonzero = true,
                Ok(false) => output.fill(0.0),
                Err(Error::EndOfPacket) => {
                    truncated = true;
                    output.fill(0.0);
                    if !self.allow_nonfinite {
                        break;
                    }
                }
                Err(error) => return Err(error),
            }
        }
        if truncated && !self.allow_nonfinite {
            // Section 4.3.2: a truncated floor zeros every channel, then laps
            // with previously synthesized right-hand data at the normal step.
            for ch in 0..channels {
                self.current[ch * large..ch * large + n].fill(0.0);
            }
        } else {
            let stereo_submap = if channels == 2 && mapping.mux[0] == mapping.mux[1] {
                let submap = mapping.mux[0] as usize;
                let residue = &self.setup.residues()[mapping.submaps[submap].residue as usize];
                (residue.kind == 2).then_some(submap)
            } else {
                None
            };
            // Stereo residue overwrites both active planes after decoding
            // into its interleaved scratch.
            if stereo_submap.is_none() {
                for plane in self.spectrum.chunks_exact_mut(stride) {
                    plane[..bins].fill(0.0);
                }
            }
            // The reference keeps earlier channel floors after a later floor
            // runs out of bits. Finite zero spectra still produce zero PCM,
            // but 0 * infinity must propagate when explicitly requested.
            for &[magnitude, angle] in &mapping.coupling {
                if nonzero[magnitude as usize] || nonzero[angle as usize] {
                    nonzero[magnitude as usize] = true;
                    nonzero[angle as usize] = true;
                }
            }
            let mut bundle = [0; 255];
            for (submap_number, submap) in mapping.submaps.iter().enumerate() {
                let mut count = 0;
                for (ch, &mux) in mapping.mux.iter().enumerate() {
                    if mux as usize == submap_number {
                        bundle[count] = ch;
                        count += 1;
                    }
                }
                let config = &self.setup.residues()[submap.residue as usize];
                let plan = &self.residue_plans[submap.residue as usize];
                let stereo = stereo_submap == Some(submap_number);
                if stereo {
                    // The time-domain scratch is unused until inverse MDCT.
                    self.current[..n].fill(0.0);
                }
                let mut out = residue::Output {
                    behavior: self.setup.residue_behavior(),
                    layout: self.residue2_layout,
                    spectrum: if stereo {
                        &mut self.current[..n]
                    } else {
                        &mut self.spectrum
                    },
                    stride,
                    bins,
                    bundle: &bundle[..count],
                    nonzero: &nonzero,
                    classes: &mut self.classes,
                };
                let result = if stereo {
                    let result =
                        plan.decode_stereo(config, self.setup.codebooks(), &mut bits, &mut out);
                    let (left, right) = self.spectrum.split_at_mut(stride);
                    for ((left, right), &[a, b]) in left[..bins]
                        .iter_mut()
                        .zip(&mut right[..bins])
                        .zip(self.current[..n].as_chunks::<2>().0)
                    {
                        *left = a;
                        *right = b;
                    }
                    result
                } else {
                    plan.decode(config, self.setup.codebooks(), &mut bits, &mut out)
                };
                match result {
                    Ok(()) => {}
                    Err(Error::EndOfPacket) => {
                        truncated = true;
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            for &[magnitude, angle] in mapping.coupling.iter().rev() {
                inverse_coupling(
                    &mut self.spectrum,
                    stride,
                    bins,
                    magnitude as usize,
                    angle as usize,
                );
            }
            for ch in 0..channels {
                let spectrum = &mut self.spectrum[ch * stride..ch * stride + bins];
                let floor = &self.floors[ch * stride..ch * stride + bins];
                let finite = if self.bounded_synthesis {
                    apply_floor_bounded(spectrum, floor)
                } else {
                    apply_floor::<true>(spectrum, floor)
                };
                let transform = if n == small {
                    &mut self.short
                } else {
                    self.long.as_mut().unwrap()
                };
                let output = &mut self.current[ch * large..ch * large + n];
                if !finite {
                    if !self.allow_nonfinite {
                        return Err(Error::Invalid("nonfinite audio spectrum"));
                    }
                    // The reference's real butterfly transform spreads any
                    // nonfinite spectral input to NaN across the whole block.
                    // A different FFT factorization can retain infinities.
                    output.fill(f32::NAN);
                } else {
                    transform.inverse(spectrum, output)?;
                }
                // Both transforms construct the outer quarters by mirroring
                // the middle quarters, with at most a sign change.
                if !self.bounded_synthesis
                    && !self.allow_nonfinite
                    && !output[n / 4..3 * n / 4]
                        .iter()
                        .fold(true, |finite, value| finite & value.is_finite())
                {
                    return Err(Error::Invalid("nonfinite MDCT output"));
                }
            }
        }
        Ok(Some(DecodedTime { header, truncated }))
    }

    /// Synthesize one or two channels without expanding their floors first:
    /// drawing a floor curve scales the spectrum. Libvorbis floors conceal a
    /// truncated packet per channel, so only residue reports the truncation.
    fn decode_in_place(
        &mut self,
        mapping: usize,
        n: usize,
        bits: &mut BitReader<'_>,
    ) -> Result<bool, Error> {
        let mapping = &self.setup.mappings()[mapping];
        let books = self.setup.codebooks();
        let submap = &mapping.submaps[0];
        let floor = submap.floor as usize;
        let Floor::Type1(config) = &self.setup.floors()[floor] else {
            unreachable!("bounded synthesis has type-one floors only");
        };
        let channels = self.setup.channels() as usize;
        let [small, large] = self.setup.block_sizes();
        let stride = large / 2;
        let bins = n / 2;

        let mut curves = [const { floor::Curve::new() }; 2];
        let mut used = [false; 2];
        for (curve, used) in curves.iter_mut().zip(&mut used).take(channels) {
            let slopes = &self.floor_slopes[floor];
            *used = floor::read_curve(config, slopes, books, bits, curve, self.floor1_behavior)?;
        }
        let mut nonzero = used;
        if !mapping.coupling.is_empty() {
            nonzero = [used[0] | used[1]; 2];
        }

        let residue = &self.setup.residues()[submap.residue as usize];
        let plan = &self.residue_plans[submap.residue as usize];
        let stereo = channels == 2 && residue.kind == 2;
        // Bins above the last filled one are positive zeros. Neither coupling
        // nor a floor changes those.
        let mut filled = [0; 2];
        let (left, right) = self.spectrum.split_at_mut(stride);
        let mut output = residue::Output {
            behavior: self.setup.residue_behavior(),
            layout: self.residue2_layout,
            spectrum: &mut [],
            stride,
            bins,
            bundle: &[0, 1][..channels],
            nonzero: &nonzero,
            classes: &mut self.classes,
        };
        let result = if stereo {
            // The time-domain scratch is unused until inverse MDCT.
            let interleaved = &mut self.current[..n];
            interleaved.fill(0.0);
            output.spectrum = interleaved;
            let result = plan.decode_stereo(residue, books, bits, &mut output);
            let pairs = self.current[..n].as_chunks::<2>().0;
            filled = [filled_length(pairs.as_flattened()).div_ceil(2); 2];
            let (pairs, _) = pairs.split_at(filled[0]);
            let (left, left_rest) = left[..bins].split_at_mut(filled[0]);
            let (right, right_rest) = right[..bins].split_at_mut(filled[0]);
            left_rest.fill(0.0);
            right_rest.fill(0.0);
            match mapping.coupling.first() {
                None => split_channels::<false>(pairs, left, right),
                Some([0, _]) => split_channels::<true>(pairs, left, right),
                // The first scalar of each pair is the angle.
                Some(_) => {
                    split_channels::<false>(pairs, left, right);
                    couple(right, left);
                }
            }
            result
        } else {
            for plane in self.spectrum.chunks_exact_mut(stride) {
                plane[..bins].fill(0.0);
            }
            output.spectrum = &mut self.spectrum;
            let result = plan.decode(residue, books, bits, &mut output);
            for &[magnitude, angle] in &mapping.coupling {
                let (magnitude, angle) = (magnitude as usize, angle as usize);
                inverse_coupling(&mut self.spectrum, stride, bins, magnitude, angle);
            }
            for (filled, plane) in filled.iter_mut().zip(self.spectrum.chunks_exact(stride)) {
                *filled = filled_length(&plane[..bins]);
            }
            result
        };
        let truncated = match result {
            Ok(()) => false,
            Err(Error::EndOfPacket) => true,
            Err(error) => return Err(error),
        };

        let transform = if n == small {
            &mut self.short
        } else {
            self.long.as_mut().unwrap()
        };
        for ch in 0..channels {
            let spectrum = &mut self.spectrum[ch * stride..ch * stride + bins];
            let filled = &mut spectrum[..filled[ch]];
            if used[ch] {
                // The residue classes are decoded, so their buffer is free.
                curves[ch].scale(filled, &mut self.classes);
            } else {
                // Keep the signs of the zeros, which reach the output.
                filled.iter_mut().for_each(|value| *value *= 0.0);
            }
            transform.inverse(spectrum, &mut self.current[ch * large..ch * large + n])?;
        }
        Ok(truncated)
    }
}
pub(crate) fn packet_header<'a>(
    setup: &Setup,
    limits: &Limits,
    packet: &'a [u8],
) -> Result<Option<(AudioHeader, BitReader<'a>)>, Error> {
    packet_header_from_modes(setup.modes(), setup.block_sizes(), limits, packet)
}

// The public reference block-size query reads type/mode but no window bits.
// Keep this separate from accepted synthesis headers when counting declarations.
pub(crate) fn declared_block_size(
    modes: &[crate::Mode],
    block_sizes: [usize; 2],
    packet: &[u8],
) -> Option<usize> {
    declared_mode(modes, packet).map(|(long, _)| block_sizes[long as usize])
}

// The mode fits in the first byte. Only the window flags for a long mode
// with six mode bits can extend into a second byte.
pub(crate) fn declared_mode(modes: &[crate::Mode], packet: &[u8]) -> Option<(bool, u32)> {
    let &first = packet.first()?;
    if first & 1 != 0 || modes.is_empty() {
        return None;
    }
    let width = crate::bitpack::ilog(modes.len() as u32 - 1);
    let mode = ((first >> 1) & ((1u8 << width) - 1)) as usize;
    modes.get(mode).map(|m| (m.long_block, width))
}

fn packet_header_from_modes<'a>(
    modes: &[crate::Mode],
    block_sizes: [usize; 2],
    limits: &Limits,
    packet: &'a [u8],
) -> Result<Option<(AudioHeader, BitReader<'a>)>, Error> {
    if packet.len() > limits.max_packet_bytes {
        return Err(Error::LimitExceeded("audio packet bytes"));
    }
    if packet.is_empty() || packet[0] & 1 != 0 {
        return Ok(None);
    }
    let mut bits = BitReader::new(packet);
    match crate::setup::read_audio_header(modes, block_sizes, &mut bits) {
        Ok(header) => Ok(Some((header, bits))),
        // A malformed or incomplete packet prefix cannot contribute a block.
        // Keep the lower-level Setup parser diagnostic, but discard the packet
        // here just as vorbis_synthesis does before block insertion.
        Err(Error::EndOfPacket | Error::Invalid(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn zeroed<T: Default + Clone>(count: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::Allocation)?;
    out.resize(count, T::default());
    Ok(out)
}
fn slope(length: usize, behavior: ImdctBehavior) -> Result<Vec<f32>, Error> {
    let mut out = zeroed(length)?;
    if behavior == ImdctBehavior::Libvorbis {
        // Xiph.Org 1.3.7 window.c stores rounded decimal constants. The
        // generation script retains their exact f32 representations.
        const WINDOWS: &[u8; 32_640] = include_bytes!("window_reference.f32le");
        let start = (length - 32) * 4;
        for (value, &bits) in out.iter_mut().zip(WINDOWS[start..].as_chunks::<4>().0) {
            *value = f32::from_le_bytes(bits);
        }
        return Ok(out);
    }
    for (i, value) in out.iter_mut().enumerate() {
        let sine = ((i as f64 + 0.5) / length as f64 * FRAC_PI_2).sin();
        *value = (FRAC_PI_2 * sine * sine).sin() as f32;
    }
    Ok(out)
}
#[cfg(test)]
fn apply_left_window(output: &mut [f32], left: &[f32]) {
    let n = output.len();
    let left_start = n / 4 - left.len() / 2;
    output[..left_start].fill(0.0);
    for (value, &gain) in output[left_start..left_start + left.len()]
        .iter_mut()
        .zip(left)
    {
        *value *= gain;
    }
}
#[cfg(test)]
fn right_window(value: f32, index: usize, size: usize, slope: &[f32]) -> f32 {
    let start = size / 4 - slope.len() / 2;
    if index < start {
        value
    } else if index < start + slope.len() {
        value * slope[slope.len() - 1 - (index - start)]
    } else {
        0.0
    }
}
#[allow(unsafe_code)]
fn apply_floor_bounded(spectrum: &mut [f32], floor: &[f32]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support is checked once for this spectrum.
        return unsafe { apply_floor_avx2(spectrum, floor) };
    }
    apply_floor::<false>(spectrum, floor)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn apply_floor_avx2(spectrum: &mut [f32], floor: &[f32]) -> bool {
    apply_floor::<false>(spectrum, floor)
}

#[inline(always)]
fn apply_floor<const CHECK: bool>(spectrum: &mut [f32], floor: &[f32]) -> bool {
    let mut finite = true;
    for (value, &gain) in spectrum.iter_mut().zip(floor) {
        *value *= gain;
        if CHECK {
            finite &= value.is_finite();
        }
    }
    finite
}

#[allow(unsafe_code)]
fn overlap_bounded(output: &mut [f32], previous: &[f32], current: &[f32], window: &[f32]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support is checked once for this decoded plane.
        return unsafe { overlap_avx2(output, previous, current, window) };
    }
    overlap_blocks::<false>(output, previous, current, window)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn overlap_avx2(output: &mut [f32], previous: &[f32], current: &[f32], window: &[f32]) -> bool {
    overlap_blocks::<false>(output, previous, current, window)
}

#[inline(always)]
fn overlap_blocks<const CHECK: bool>(
    output: &mut [f32],
    previous: &[f32],
    current: &[f32],
    window: &[f32],
) -> bool {
    let preceding = previous.len().saturating_sub(current.len()) / 2;
    let skip = current.len().saturating_sub(previous.len()) / 2;
    let (leading, output) = output.split_at_mut(preceding);
    let (lap, trailing) = output.split_at_mut(window.len());
    let (upcoming, rest) = current[skip..].split_at(window.len());
    let mut finite = true;
    // Preserve the overlap addition where only one window contributes.
    // Copying these samples would keep negative zero.
    for (out, &value) in leading.iter_mut().zip(previous) {
        *out = value + 0.0;
        if CHECK {
            finite &= out.is_finite();
        }
    }
    for (out, &value) in trailing.iter_mut().zip(rest) {
        *out = 0.0 + value;
        if CHECK {
            finite &= out.is_finite();
        }
    }
    overlap_windows::<CHECK>(lap, &previous[preceding..], upcoming, window) & finite
}

#[inline(always)]
fn overlap_windows<const CHECK: bool>(
    output: &mut [f32],
    previous: &[f32],
    current: &[f32],
    window: &[f32],
) -> bool {
    let mut all_finite = true;
    for ((((value, &prior), &down), &next), &up) in output
        .iter_mut()
        .zip(previous)
        .zip(window.iter().rev())
        .zip(current)
        .zip(window)
    {
        *value = prior * down + next * up;
        if CHECK {
            all_finite &= value.is_finite();
        }
    }
    all_finite
}
fn inverse_coupling(
    spectrum: &mut [f32],
    stride: usize,
    bins: usize,
    magnitude: usize,
    angle: usize,
) {
    let (m, a) = if magnitude < angle {
        let (left, right) = spectrum.split_at_mut(angle * stride);
        (
            &mut left[magnitude * stride..magnitude * stride + bins],
            &mut right[..bins],
        )
    } else {
        let (left, right) = spectrum.split_at_mut(magnitude * stride);
        (
            &mut right[..bins],
            &mut left[angle * stride..angle * stride + bins],
        )
    };
    couple(m, a);
}

fn couple(magnitudes: &mut [f32], angles: &mut [f32]) {
    for (m, a) in magnitudes.iter_mut().zip(angles) {
        [*m, *a] = couple_pair([*m, *a]);
    }
}

/// The length without the positive zeros at the end, give or take a few.
fn filled_length(values: &[f32]) -> usize {
    let (blocks, rest) = values.as_chunks::<16>();
    if rest.iter().any(|value| value.to_bits() != 0) {
        return values.len();
    }
    let empty = blocks
        .iter()
        .rev()
        .take_while(|block| block.iter().fold(0, |bits, value| bits | value.to_bits()) == 0)
        .count();
    (blocks.len() - empty) * 16
}

/// Undo square polar coupling of a magnitude and an angle.
#[inline(always)]
fn couple_pair([magnitude, angle]: [f32; 2]) -> [f32; 2] {
    let angle_positive = angle > 0.0;
    let reconstructed = if (magnitude > 0.0) == angle_positive {
        magnitude - angle
    } else {
        magnitude + angle
    };
    if angle_positive {
        [magnitude, reconstructed]
    } else {
        [reconstructed, magnitude]
    }
}

/// Split interleaved stereo residue into planes. When `COUPLED`, its pairs are
/// a magnitude and an angle.
#[allow(unsafe_code)]
fn split_channels<const COUPLED: bool>(pairs: &[[f32; 2]], left: &mut [f32], right: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support is checked once for this block.
        return unsafe { split_channels_avx2::<COUPLED>(pairs, left, right) };
    }
    split_pairs::<COUPLED>(pairs, left, right);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
fn split_channels_avx2<const COUPLED: bool>(
    pairs: &[[f32; 2]],
    left: &mut [f32],
    right: &mut [f32],
) {
    split_pairs::<COUPLED>(pairs, left, right);
}

#[inline(always)]
fn split_pairs<const COUPLED: bool>(pairs: &[[f32; 2]], left: &mut [f32], right: &mut [f32]) {
    for ((left, right), &pair) in left.iter_mut().zip(right).zip(pairs) {
        [*left, *right] = if COUPLED { couple_pair(pair) } else { pair };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_overlap_matches_scalar_windows_and_nonfinite_detection() {
        let special = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            f32::from_bits(1),
            -f32::from_bits(1),
            f32::MAX,
            -f32::MAX,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        let mut seed = 0x91e1_0da5u32;
        for n in [64, 128, 256, 512, 1024, 2048, 4096, 8192] {
            for (previous_size, current_size) in [(n, n), (n, 64), (64, n)] {
                let window =
                    slope(previous_size.min(current_size) / 2, ImdctBehavior::Vorbis).unwrap();
                let frames = (previous_size + current_size) / 4;
                for exceptional in [false, true] {
                    let mut samples = |count| {
                        (0..count)
                            .map(|i| {
                                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                if exceptional {
                                    special[(i + seed as usize % special.len()) % special.len()]
                                } else {
                                    seed as i32 as f32 / i32::MAX as f32
                                }
                            })
                            .collect::<Vec<_>>()
                    };
                    let previous = samples(previous_size / 2);
                    let current = samples(current_size);
                    let mut windowed = current.clone();
                    apply_left_window(&mut windowed, &window);
                    let start = frames as isize - (current_size / 2) as isize;
                    let expected: Vec<_> = (0..frames)
                        .map(|i| {
                            let prior = previous.get(i).map_or(0.0, |&sample| {
                                right_window(sample, i, previous_size, &window)
                            });
                            let index = i as isize - start;
                            let next = if index >= 0 {
                                windowed[index as usize]
                            } else {
                                0.0
                            };
                            prior + next
                        })
                        .collect();
                    let mut actual = vec![0.0; frames];
                    assert_eq!(
                        overlap_blocks::<true>(
                            &mut actual,
                            &previous,
                            &current[..current_size / 2],
                            &window
                        ),
                        expected.iter().all(|value| value.is_finite())
                    );
                    for (i, (&actual, &expected)) in actual.iter().zip(&expected).enumerate() {
                        if expected.is_nan() {
                            assert!(actual.is_nan());
                        } else {
                            assert_eq!(
                                actual.to_bits(),
                                expected.to_bits(),
                                "blocks {previous_size}/{current_size}, sample {i}"
                            );
                        }
                    }
                }
            }
        }
        let mut output = [0.0; 32];
        assert!(!overlap_blocks::<true>(
            &mut output,
            &[f32::MAX; 32],
            &[f32::MAX; 32],
            &[1.0; 32],
        ));
        assert!(output.iter().all(|&value| value == f32::INFINITY));
    }
    #[test]
    fn in_place_synthesis_matches_the_general_path() {
        use deadlib_audio_decode_ogg::{Demuxer, PageReader};
        let mono = include_bytes!("../tests/fixtures/mono.ogg").as_slice();
        let stereo = include_bytes!("../tests/fixtures/stereo.ogg").as_slice();
        for (input, channels) in [(mono, 1), (stereo, 2)] {
            let mut packets = Vec::new();
            let mut pages = PageReader::new(input);
            let mut demuxer = Demuxer::default();
            while let Some(located) = pages.next_page().unwrap() {
                demuxer
                    .push_page(located.page, located.offset, |packet| {
                        packets.push(packet.data.to_vec());
                    })
                    .unwrap();
            }
            let id = crate::Identification::parse(&packets[0]).unwrap();
            let options = crate::ParseOptions {
                codebook_behavior: crate::CodebookBehavior::Libvorbis,
                residue_behavior: crate::ResidueBehavior::Libvorbis,
                ..Default::default()
            };
            let decoder = || {
                let setup = Setup::parse_with_options(&packets[2], &id, options).unwrap();
                let options = DecodeOptions {
                    residue2_layout: Residue2Layout::Libvorbis,
                    floor1_behavior: Floor1Behavior::Libvorbis,
                    imdct_behavior: ImdctBehavior::Libvorbis,
                    ..Default::default()
                };
                PacketDecoder::with_options(setup, options).unwrap()
            };
            let mut direct = decoder();
            assert!(direct.scales_in_place && direct.floors.is_empty());
            let mut general = decoder();
            general.scales_in_place = false;
            general.floors = vec![0.0; general.spectrum.len()];
            let mut generic = decoder();
            for plan in &mut generic.residue_plans {
                plan.forget_words();
            }
            for (i, packet) in packets[3..].iter().take(60).enumerate() {
                // Cut some packets short, and damage others.
                let mut packet = packet.clone();
                if i % 3 == 1 {
                    packet.truncate(packet.len() * (i % 7) / 7);
                } else if i % 3 == 2 {
                    let at = i * 7 % packet.len();
                    packet[at] ^= 0x5a;
                }
                let pcm = |decoder: &mut PacketDecoder| {
                    decoder.decode(&packet).unwrap().map(|block| {
                        let planes = block.planes();
                        assert_eq!(planes.len(), channels);
                        let samples: Vec<_> = planes.flatten().map(|v| v.to_bits()).collect();
                        (block.start_frame, block.truncated, samples)
                    })
                };
                let expected = pcm(&mut general);
                assert!(pcm(&mut direct) == expected, "packet {i}");
                assert!(pcm(&mut generic) == expected, "packet {i}, generic residue");
            }
            assert!(direct.position() > 0);
        }
    }
    #[test]
    fn inverse_coupling_covers_all_signs_and_channel_orders() {
        for (magnitude, angle, expected) in [
            (3.0, 2.0, [3.0, 1.0]),
            (3.0, -2.0, [1.0, 3.0]),
            (-3.0, 2.0, [-3.0, -1.0]),
            (-3.0, -2.0, [-1.0, -3.0]),
            (0.0, 0.0, [0.0, 0.0]),
        ] {
            for reverse in [false, true] {
                let mut spectrum = if reverse {
                    [angle, magnitude]
                } else {
                    [magnitude, angle]
                };
                inverse_coupling(
                    &mut spectrum,
                    1,
                    1,
                    usize::from(reverse),
                    usize::from(!reverse),
                );
                let result = if reverse {
                    [spectrum[1], spectrum[0]]
                } else {
                    spectrum
                };
                assert_eq!(result, expected);
            }
        }
    }
    #[test]
    fn windows_obey_complementary_slopes_and_hybrid_bounds() {
        let short = slope(32, ImdctBehavior::Vorbis).unwrap();
        let long = slope(256, ImdctBehavior::Vorbis).unwrap();
        for slope in [&short, &long] {
            for (&a, &b) in slope.iter().zip(slope.iter().rev()) {
                assert!((a * a + b * b - 1.0).abs() < 2.0e-7);
            }
        }
        for previous_long in [false, true] {
            for next_long in [false, true] {
                let mut data = vec![1.0; 512];
                apply_left_window(&mut data, if previous_long { &long } else { &short });
                for (i, value) in data[256..].iter_mut().enumerate() {
                    *value = right_window(*value, i, 512, if next_long { &long } else { &short });
                }
                let left = if previous_long { 256 } else { 32 };
                let right = if next_long { 256 } else { 32 };
                let start = 128 - left / 2;
                let end = 384 + right / 2;
                assert!(data[..start].iter().all(|&x| x == 0.0));
                assert!(data[end..].iter().all(|&x| x == 0.0));
                assert!(data[start..end].iter().all(|&x| x > 0.0 && x <= 1.0));
            }
        }
    }
}
