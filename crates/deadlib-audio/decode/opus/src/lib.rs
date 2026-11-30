//! Stateful Opus packet decoding for SILK, CELT and hybrid streams.

#![allow(unsafe_op_in_unsafe_fn)]

#[cfg(target_arch = "x86")]
pub(crate) use std::arch::x86 as x86_intrinsics;
#[cfg(target_arch = "x86_64")]
pub(crate) use std::arch::x86_64 as x86_intrinsics;

mod celt;
mod config;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod cpu_features;
mod decoder;
mod error;
pub mod multistream;
pub mod packet;
mod range_coder;
mod repacketizer;
mod silk;
mod soft_clip;
mod toc;

pub use config::{Bandwidth, OpusMode};
pub use decoder::OpusDecoder;
pub use error::{Error, Result};
pub use multistream::{ChannelLayout, OpusMSDecoder};
pub use packet::MAX_PACKET_SAMPLES;
pub use soft_clip::SoftClip;
