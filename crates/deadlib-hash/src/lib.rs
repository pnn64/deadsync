//! Non-cryptographic fingerprints and fast deterministic hash tables.
#![no_std]

#[cfg(feature = "std")]
extern crate std;

mod fx;
mod xxh64;

pub use fx::{FxBuildHasher, FxHasher};
#[cfg(feature = "std")]
pub use fx::{FxHashMap, FxHashSet, RandomFxBuildHasher, RandomFxHasher};

pub use xxh64::{Xxh64, xxh64};
