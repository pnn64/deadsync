//! Native lossless compression and its wire-format checksums.
#![deny(unsafe_code)]

pub mod checksum;
pub mod gzip;
pub mod raw;
pub mod zlib;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    Truncated,
    Invalid(&'static str),
    Checksum,
    LimitExceeded,
    Allocation,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated input"),
            Self::Invalid(reason) => write!(f, "invalid compressed stream: {reason}"),
            Self::Checksum => f.write_str("checksum mismatch"),
            Self::LimitExceeded => f.write_str("configured resource limit exceeded"),
            Self::Allocation => f.write_str("allocation failed"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn reserve<T>(v: &mut Vec<T>, additional: usize) -> Result<(), Error> {
    v.try_reserve(additional).map_err(|_| Error::Allocation)
}
