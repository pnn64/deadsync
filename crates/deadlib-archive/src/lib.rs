//! Native archive readers. TAR and optional ZIP framing.
#![forbid(unsafe_code)]

pub mod tar;

#[cfg(feature = "zip")]
pub mod zip;
