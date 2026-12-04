//! Non-cryptographic byte fingerprints.
#![no_std]

mod xxh64;

pub use xxh64::{Xxh64, xxh64};
