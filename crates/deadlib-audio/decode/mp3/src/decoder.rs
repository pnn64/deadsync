use crate::{
    Error, Frame, FrameHeader, FreeFormat, Limits, MpegVersion, Reservoir,
    bands::Bands,
    bits::BitReader,
    fixed_hybrid,
    fixed_polyphase::{Polyphase, Q28},
    fixed_spectral,
    scalefactors::{self, ScaleFactors},
    spectral,
    synthesis::{Hybrid, Synthesis},
};

/// Arithmetic used for spectral reconstruction and PCM synthesis.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PcmProfile {
    /// Independent floating-point Layer III reconstruction.
    #[default]
    FloatingPoint,
    /// Q28 synthesis matching ITGmania's pinned libmad FPM_64BIT build.
    Itgmania,
}

#[derive(Clone, Copy, Debug)]
pub struct DecodeOptions {
    pub verify_crc: bool,
    pub allow_mpeg25: bool,
    pub limits: Limits,
    pub pcm_profile: PcmProfile,
}
impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            verify_crc: true,
            allow_mpeg25: true,
            limits: Limits::default(),
            pcm_profile: PcmProfile::default(),
        }
    }
}
#[derive(Clone, Copy)]
pub struct Pcm<'a> {
    data: &'a [f32],
    channels: usize,
    samples: usize,
    stride: usize,
}
impl<'a> Pcm<'a> {
    pub(crate) fn planar(data: &'a [f32], channels: usize, samples: usize) -> Self {
        debug_assert!((1..=2).contains(&channels) && data.len() == channels * samples);
        Self {
            data,
            channels,
            samples,
            stride: samples,
        }
    }
    pub fn channels(self) -> usize {
        self.channels
    }
    pub fn samples(self) -> usize {
        self.samples
    }
    pub fn plane(self, channel: usize) -> Option<&'a [f32]> {
        if channel >= self.channels {
            None
        } else {
            Some(&self.data[channel * self.stride..channel * self.stride + self.samples])
        }
    }
    pub fn planes(self) -> impl ExactSizeIterator<Item = &'a [f32]> + DoubleEndedIterator {
        (0..self.channels).map(move |channel| self.plane(channel).unwrap())
    }
    /// Borrows a sample range from every plane, preserving its physical stride.
    pub fn slice(self, range: std::ops::Range<usize>) -> Option<Self> {
        if range.start > range.end || range.end > self.samples {
            return None;
        }
        Some(Self {
            data: &self.data[range.start..(self.channels - 1) * self.stride + range.end],
            samples: range.end - range.start,
            ..self
        })
    }
}
pub struct DecodedFrame<'a> {
    pub header: FrameHeader,
    pub bytes: usize,
    pub pcm: Pcm<'a>,
}
/// Stateful raw frame decoder. PCM is planar, normalized, unclipped f32. It
/// includes algorithmic delay and metadata frames; file/gapless mapping is a
/// separate layer. Ordinary errors require reset; incomplete frame input does
/// not consume state. Missing-reservoir errors retain payload for recovery and
/// reset DSP history; subsequent decoded output needs synthesis warmup.
pub struct FrameDecoder {
    options: DecodeOptions,
    reservoir: Reservoir,
    dsp: Dsp,
    quantized: [[i16; 576]; 2],
    output: [f32; 2304],
    failed: bool,
    payload_consumed: bool,
    right_active: bool,
}

enum Dsp {
    FloatingPoint(Box<FloatingPointDsp>),
    Itgmania(Box<FixedPointDsp>),
}

struct FloatingPointDsp {
    hybrid: [Hybrid; 2],
    synthesis: [Synthesis; 2],
    spectra: [[f64; 576]; 2],
    subbands: [f64; 576],
}

struct FixedPointDsp {
    hybrid: [fixed_hybrid::Hybrid; 2],
    synthesis: [Polyphase; 2],
    spectra: [[Q28; 576]; 2],
    subbands: [i32; 576],
    pcm: [i32; 576],
}

impl Dsp {
    fn new(profile: PcmProfile) -> Self {
        match profile {
            PcmProfile::FloatingPoint => Self::FloatingPoint(Box::new(FloatingPointDsp {
                hybrid: [Hybrid::new(), Hybrid::new()],
                synthesis: [Synthesis::new(), Synthesis::new()],
                spectra: [[0.0; 576]; 2],
                subbands: [0.0; 576],
            })),
            PcmProfile::Itgmania => Self::Itgmania(Box::new(FixedPointDsp {
                hybrid: [fixed_hybrid::Hybrid::new(), fixed_hybrid::Hybrid::new()],
                synthesis: [Polyphase::new(), Polyphase::new()],
                spectra: [[Q28(0); 576]; 2],
                subbands: [0; 576],
                pcm: [0; 576],
            })),
        }
    }

    fn reset_channel(&mut self, channel: usize) {
        match self {
            Self::FloatingPoint(dsp) => {
                dsp.hybrid[channel].reset();
                dsp.synthesis[channel].reset();
            }
            Self::Itgmania(dsp) => {
                dsp.hybrid[channel] = fixed_hybrid::Hybrid::new();
                dsp.synthesis[channel].reset();
            }
        }
    }

    fn drain_channel(&mut self, channel: usize, output: &mut [f32; 576]) {
        match self {
            Self::FloatingPoint(dsp) => {
                dsp.hybrid[channel].process_silence(&mut dsp.subbands);
                dsp.synthesize(channel, output);
            }
            Self::Itgmania(dsp) => {
                dsp.hybrid[channel].process(&mut [Q28(0); 576], 0, false, &mut dsp.subbands);
                dsp.synthesize(channel, output);
            }
        }
    }
}

impl FloatingPointDsp {
    fn synthesize(&mut self, channel: usize, output: &mut [f32; 576]) {
        self.synthesis[channel].process_granule(&self.subbands, is_silent(&self.subbands), output);
    }
}

impl FixedPointDsp {
    #[allow(unsafe_code)]
    fn synthesize(&mut self, channel: usize, output: &mut [f32; 576]) {
        const Q28_SCALE: f32 = 1.0 / ((1u32 << 28) as f32);
        self.synthesis[channel].process_granule(
            self.subbands.as_chunks::<32>().0,
            self.pcm.as_chunks_mut::<32>().0,
        );
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx") {
            // SAFETY: AVX availability is verified above.
            unsafe { q28_to_f32_avx(&self.pcm, output) };
            return;
        }
        for (sample, &fixed) in output.iter_mut().zip(&self.pcm) {
            *sample = (fixed as f32) * Q28_SCALE;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
#[target_feature(enable = "avx")]
unsafe fn q28_to_f32_avx(pcm: &[i32; 576], output: &mut [f32; 576]) {
    use core::arch::x86_64::{_mm256_cvtepi32_ps, _mm256_loadu_si256, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps};
    const Q28_SCALE: f32 = 1.0 / ((1u32 << 28) as f32);
    let scale = _mm256_set1_ps(Q28_SCALE);
    let src = pcm.as_ptr();
    let dst = output.as_mut_ptr();
    let mut i = 0usize;
    while i < 576 {
        // SAFETY: `i <= 568`, so 8 elements are in bounds of both 576-element arrays.
        unsafe {
            let v = _mm256_loadu_si256(src.add(i).cast());
            let f = _mm256_mul_ps(_mm256_cvtepi32_ps(v), scale);
            _mm256_storeu_ps(dst.add(i), f);
        }
        i += 8;
    }
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}
impl FrameDecoder {
    pub fn new() -> Self {
        Self::with_options(DecodeOptions::default())
    }
    pub fn with_options(options: DecodeOptions) -> Self {
        Self {
            options,
            reservoir: Reservoir::new(),
            dsp: Dsp::new(options.pcm_profile),
            quantized: [[0; 576]; 2],
            output: [0.0; 2304],
            failed: false,
            payload_consumed: false,
            right_active: false,
        }
    }
    fn reset_dsp(&mut self) {
        for channel in 0..2 {
            self.dsp.reset_channel(channel);
        }
        self.right_active = false;
    }
    pub fn reset(&mut self) {
        self.reservoir.clear();
        self.reset_dsp();
        self.failed = false;
        self.payload_consumed = false;
    }
    pub fn decode<'a>(
        &'a mut self,
        data: &[u8],
        free: Option<FreeFormat>,
    ) -> Result<DecodedFrame<'a>, Error> {
        if self.failed {
            return Err(Error::Invalid("raw decoder requires reset after error"));
        }
        match self.decode_inner(data, free) {
            Ok((header, bytes)) => Ok(DecodedFrame {
                header,
                bytes,
                pcm: self.pcm(header),
            }),
            Err(error) => {
                match error {
                    Error::MissingReservoir { .. } => self.reset_dsp(),
                    Error::Truncated | Error::Unsupported(_) => (),
                    _ => self.failed = true,
                }
                Err(error)
            }
        }
    }
    pub(crate) fn pcm(&self, header: FrameHeader) -> Pcm<'_> {
        Pcm {
            data: &self.output[..header.samples() * header.channels()],
            channels: header.channels(),
            samples: header.samples(),
            stride: header.samples(),
        }
    }
    pub(crate) fn conceal(&mut self, payload: &[u8]) -> Result<(), Error> {
        self.reset_dsp();
        self.failed = false;
        if !self.payload_consumed {
            self.reservoir.push(0, payload, 0)?;
            self.payload_consumed = true;
        }
        self.output.fill(0.0);
        Ok(())
    }
    pub(crate) fn prime_reservoir(&mut self, payload: &[u8]) -> Result<(), Error> {
        self.reservoir.push(0, payload, 0)?;
        Ok(())
    }
    pub(crate) fn drain(&mut self, header: FrameHeader) -> Result<(), Error> {
        for channel in 0..header.channels() {
            self.dsp
                .drain_channel(channel, &mut self.output.as_chunks_mut::<576>().0[channel]);
        }
        self.right_active |= header.channels() == 2;
        Ok(())
    }
    pub(crate) fn drained_pcm(&self, header: FrameHeader) -> Pcm<'_> {
        Pcm {
            data: &self.output[..576 * header.channels()],
            channels: header.channels(),
            samples: 576,
            stride: 576,
        }
    }
    fn decode_inner(
        &mut self,
        data: &[u8],
        free: Option<FreeFormat>,
    ) -> Result<(FrameHeader, usize), Error> {
        self.payload_consumed = false;
        let frame = Frame::parse(data, free, self.options.verify_crc, self.options.limits)?;
        self.decode_complete(&frame).map_err(|error| match error {
            Error::Truncated => Error::Invalid("truncated main data in complete frame"),
            other => other,
        })?;
        Ok((frame.header, frame.data.len()))
    }
    fn decode_complete(&mut self, frame: &Frame<'_>) -> Result<(), Error> {
        let header = frame.header;
        if !self.options.allow_mpeg25 && header.version() == MpegVersion::Mpeg25 {
            return Err(Error::Unsupported("MPEG-2.5 disabled"));
        }
        let bands = Bands::for_rate(header.sample_rate())?;
        let itgmania = self.options.pcm_profile == PcmProfile::Itgmania;
        // Missing/truncated main data still retains the physical payload.
        // Allocation/limit failures are fatal and are never concealed.
        self.payload_consumed = true;
        let main = self.reservoir.push_frame(
            frame.side_info.main_data_begin as usize,
            frame.main_data,
            frame.side_info.main_data_bits(header),
        )?;
        let mut factors = [ScaleFactors::default(), ScaleFactors::default()];
        let mut position = 0;
        for granule in 0..header.granules() {
            let granule_info = &frame.side_info.granules[granule];
            for (channel, factor) in factors.iter_mut().enumerate().take(header.channels()) {
                let info = &granule_info[channel];
                let mut bits = BitReader::bounded(main, position, info.part2_3_bits as usize)?;
                *factor = scalefactors::read(
                    &mut bits,
                    header,
                    &frame.side_info,
                    granule,
                    channel,
                    if granule == 0 { None } else { Some(factor) },
                )?;
                let bands = if itgmania && info.mixed_block {
                    let bands = bands.itgmania_mixed();
                    if bands.mixed_short_start() == 1 {
                        fixed_spectral::adjust_mixed_factors(factor);
                    }
                    bands
                } else {
                    bands
                };
                spectral::quantized(&mut bits, info, bands, &mut self.quantized[channel])?;
                match &mut self.dsp {
                    Dsp::FloatingPoint(dsp) => spectral::requantize(
                        &self.quantized[channel],
                        info,
                        factor,
                        bands,
                        &mut dsp.spectra[channel],
                    )?,
                    Dsp::Itgmania(dsp) => fixed_spectral::requantize(
                        &self.quantized[channel],
                        info,
                        factor,
                        bands,
                        &mut dsp.spectra[channel],
                    )?,
                }
                position += info.part2_3_bits as usize;
            }
            if header.channels() == 2 {
                match &mut self.dsp {
                    Dsp::FloatingPoint(dsp) => {
                        spectral::stereo(header, granule_info, &factors, bands, &mut dsp.spectra)?;
                    }
                    Dsp::Itgmania(dsp) => {
                        let bands = if granule_info[1].mixed_block {
                            bands.itgmania_mixed()
                        } else {
                            bands
                        };
                        fixed_spectral::stereo(
                            header,
                            granule_info,
                            &factors,
                            bands,
                            &mut dsp.spectra,
                        )?;
                    }
                }
            }
            for (channel, info) in granule_info.iter().enumerate().take(header.channels()) {
                let output_granule = channel * header.granules() + granule;
                let output = &mut self.output.as_chunks_mut::<576>().0[output_granule];
                match &mut self.dsp {
                    Dsp::FloatingPoint(dsp) => {
                        let mixed = if info.mixed_block {
                            bands.mixed_subbands()
                        } else {
                            0
                        };
                        if is_silent(&dsp.spectra[channel]) {
                            dsp.hybrid[channel].process_silence(&mut dsp.subbands);
                        } else {
                            dsp.hybrid[channel].process(
                                &mut dsp.spectra[channel],
                                info.block_type,
                                mixed,
                                &mut dsp.subbands,
                            )?;
                        }
                        dsp.synthesize(channel, output);
                    }
                    Dsp::Itgmania(dsp) => {
                        let spectrum = &mut dsp.spectra[channel];
                        if info.block_type == 2 {
                            let start = if info.mixed_block {
                                bands.itgmania_mixed().mixed_subbands()
                            } else {
                                0
                            };
                            // The fixed short transform consumes the six
                            // coefficients of each window contiguously.
                            for band in &mut spectrum.as_chunks_mut::<18>().0[start..] {
                                *band = std::array::from_fn(|i| band[(i % 6) * 3 + i / 6]);
                            }
                        }
                        dsp.hybrid[channel].process(
                            spectrum,
                            info.block_type.into(),
                            info.mixed_block,
                            &mut dsp.subbands,
                        );
                        dsp.synthesize(channel, output);
                    }
                }
            }
        }
        if header.channels() == 2 {
            self.right_active = true;
        } else if self.right_active {
            self.dsp.reset_channel(1);
            self.right_active = false;
        }
        Ok(())
    }
}

#[inline]
fn is_silent(values: &[f64; 576]) -> bool {
    if values[0] != 0.0 || values[1] != 0.0 {
        return false;
    }
    // Both zero signs have no magnitude bits; OR cannot cancel a nonzero bit.
    values.iter().fold(0, |bits, value| bits | value.to_bits()) & 0x7fff_ffff_ffff_ffff == 0
}

#[cfg(test)]
mod tests {
    use super::is_silent;

    #[test]
    fn silent_detection_covers_every_bit_and_coefficient() {
        for zero in [0.0, -0.0] {
            let mut values = [zero; 576];
            assert!(is_silent(&values));
            for position in 0..576 {
                for bit in 0..64 {
                    values[position] = f64::from_bits(1 << bit);
                    assert_eq!(is_silent(&values), values.iter().all(|&v| v == 0.0));
                }
                for bits in [u64::MAX, 0x7ff0_0000_0000_0000, 0x7ff0_0000_0000_0001] {
                    values[position] = f64::from_bits(bits);
                    assert!(!is_silent(&values));
                }
                values[position] = zero;
            }
        }
    }
}
