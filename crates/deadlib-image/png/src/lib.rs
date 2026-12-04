//! Independent PNG codec. See the coverage document for verified capabilities.
#![deny(unsafe_code)]

mod apng;
mod codec;
mod composite;
mod metadata;
mod reference;
mod scanline;
mod stream;
pub mod zlib;

pub use codec::{
    AncillaryChunk, AnimationPolicy, ChunkPosition, DecodeOptions, EncodeOptions, Filter, Limits,
    MetadataPolicy, PalettePolicy, Png, Transparency, decode, decode_with_options, encode,
    read_header,
};

pub use apng::{Animation, BlendOp, DisposeOp, Frame, FrameControl};
pub use composite::{Compositor, RenderedFrame};
pub use deadlib_image::{ColorType, Image, Samples};
pub use metadata::{LANGUAGE_SUBTAG_REGISTRY_DATE, Metadata};
pub use stream::{
    DecodeEvent, DecodeProgress, DecodeStatus, ImageInfo, ImageKind, Row, RowSamples,
    StreamDecoder, decode_default_reader, decode_reader,
};
pub use stream::{EncodeStats, encode_rgba8_writer, encode_writer};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    Truncated,
    Invalid(&'static str),
    Checksum,
    LimitExceeded,
    Allocation,
    UnsupportedCriticalChunk([u8; 4]),
    Io(String),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated input"),
            Self::Invalid(reason) => write!(f, "invalid PNG/zlib: {reason}"),
            Self::Checksum => f.write_str("checksum mismatch"),
            Self::LimitExceeded => f.write_str("configured resource limit exceeded"),
            Self::Allocation => f.write_str("allocation failed"),
            Self::UnsupportedCriticalChunk(kind) => write!(f, "unknown critical chunk {kind:?}"),
            Self::Io(reason) => write!(f, "I/O error: {reason}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<deadlib_compress::Error> for Error {
    #[inline]
    fn from(error: deadlib_compress::Error) -> Self {
        use deadlib_compress::Error as CompressError;
        match error {
            CompressError::Truncated => Self::Truncated,
            CompressError::Invalid(reason) => Self::Invalid(reason),
            CompressError::Checksum => Self::Checksum,
            CompressError::LimitExceeded => Self::LimitExceeded,
            CompressError::Allocation => Self::Allocation,
        }
    }
}

pub(crate) fn reserve<T>(v: &mut Vec<T>, additional: usize) -> Result<(), Error> {
    v.try_reserve(additional).map_err(|_| Error::Allocation)
}
