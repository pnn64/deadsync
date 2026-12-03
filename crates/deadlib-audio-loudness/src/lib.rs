//! Streaming EBU R 128 integrated loudness and true peak for interleaved PCM16.
//!
//! The supported contract is the one used by DeadSync's ReplayGain analyzer:
//! 1–8 channels, the default ebur128 channel layout, integrated loudness
//! without a histogram, and true peak with no end-of-stream padding.
//! See THIRD_PARTY_LICENSES.txt for the reference implementation's license.

mod integrated;
mod peak;

use integrated::Integrated;
use peak::TruePeak;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NoMem,
    InvalidChannelIndex,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoMem => "NoMem",
            Self::InvalidChannelIndex => "Invalid Channel Index",
        })
    }
}

impl std::error::Error for Error {}

/// Incremental analysis. Queries do not change the stream state.
pub struct Analyzer {
    channels: usize,
    integrated: Integrated,
    true_peak: TruePeak,
}

impl Analyzer {
    /// Create an analyzer with the default channel layout. The sample-rate
    /// range and invalid-input error match ebur128; channels are restricted
    /// to the 1–8 accepted by DeadSync's decoding layer.
    pub fn new(channels: u32, rate: u32) -> Result<Self, Error> {
        if !(1..=8).contains(&channels) || !(16..=2_822_400).contains(&rate) {
            return Err(Error::NoMem);
        }
        let channels = channels as usize;
        Ok(Self {
            channels,
            integrated: Integrated::new(channels, rate),
            true_peak: TruePeak::new(channels, rate),
        })
    }

    /// Add complete interleaved PCM frames, without resetting either filter.
    pub fn add_frames_i16(&mut self, pcm: &[i16]) -> Result<(), Error> {
        if !pcm.len().is_multiple_of(self.channels) {
            return Err(Error::NoMem);
        }
        if !pcm.is_empty() {
            self.integrated.add(pcm);
            self.true_peak.add(pcm);
        }
        Ok(())
    }

    /// Integrated loudness in LUFS; negative infinity before any gated block.
    pub fn loudness_global(&self) -> Result<f64, Error> {
        Ok(self.integrated.loudness())
    }

    /// Maximum observed interpolated or original sample magnitude.
    pub fn true_peak(&self, channel: u32) -> Result<f64, Error> {
        if channel as usize >= self.channels {
            return Err(Error::InvalidChannelIndex);
        }
        Ok(self.true_peak.peak(channel as usize))
    }
}
