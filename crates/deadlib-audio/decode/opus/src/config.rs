//! Encoder and decoder configuration types.

/// The audio bandwidth a packet carries, which is what Opus varies instead of
/// the sample rate.
///
/// An Opus decoder always produces audio at the rate it was created with; a
/// narrowband packet is not a slower stream, it is one whose upper spectrum was
/// never coded. Each name gives the audio bandwidth, and the sample rate that
/// would be needed to represent it: 4 kHz of audio needs 8 kHz of sampling.
///
/// The encoder chooses this per packet from the bitrate, and a caller normally
/// leaves it alone. To constrain it, prefer
///
/// The discriminants are libopus's `OPUS_BANDWIDTH_*` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bandwidth {
    /// 4 kHz of audio, as an 8 kHz sample rate would carry.
    Narrowband = 1101,
    /// 6 kHz of audio (12 kHz sampling). Retained because it appears in the
    /// bitstream and a decoder must handle it, but libopus's encoder no longer
    /// selects it automatically and neither does this one.
    Mediumband = 1102,
    /// 8 kHz of audio (16 kHz sampling), the usual top of speech coding.
    Wideband = 1103,
    /// 12 kHz of audio (24 kHz sampling). Hybrid and CELT only.
    Superwideband = 1104,
    /// 20 kHz of audio (48 kHz sampling), the full audible range. Hybrid and
    /// CELT only.
    Fullband = 1105,
}

/// Which coding layers a packet actually used.
///
/// Opus is two codecs behind one bitstream, and the TOC byte says which of them
/// coded a given packet. A caller normally does not care — the decoder handles
/// all three — but the layer decides what some other operations mean. In-band
/// FEC, in particular, only exists in SILK and hybrid packets, so
/// [`OpusDecoder::decode_fec`](crate::OpusDecoder::decode_fec) on a
/// [`CeltOnly`](Self::CeltOnly) packet can only conceal.
///
/// RFC 6716 §3.1 fixes these three, so the set will not grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpusMode {
    /// SILK alone: speech, up to wideband, 10 ms and longer.
    SilkOnly,
    /// SILK below and CELT above: speech at super-wideband or fullband.
    Hybrid,
    /// CELT alone: music, any bandwidth, and every frame shorter than 10 ms.
    CeltOnly,
}
