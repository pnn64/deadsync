//! Cryptographic digests, non-cryptographic fingerprints and fast hash tables.
#![no_std]

#[cfg(feature = "std")]
extern crate std;

mod fx;
mod sha256;
mod xxh64;

pub use fx::{FxBuildHasher, FxHasher};
#[cfg(feature = "std")]
pub use fx::{FxHashMap, FxHashSet, RandomFxBuildHasher, RandomFxHasher};

pub use sha256::{Sha256, sha256};
pub use xxh64::{Xxh64, xxh64};
