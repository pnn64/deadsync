// Adapted from rustc-hash 2.1.3 (Orson Peters and contributors).
// Upstream MIT license: ../LICENSE-rustc-hash-MIT.
// The hash output and standard HashMap layout are intentionally unchanged.

use core::hash::{BuildHasher, Hasher};

#[cfg(feature = "std")]
use std::collections::{HashMap, HashSet};

/// Standard hash map using the deterministic Fx hasher.
#[cfg(feature = "std")]
pub type FxHashMap<K, V> = HashMap<K, V, FxBuildHasher>;

/// Standard hash set using the deterministic Fx hasher.
#[cfg(feature = "std")]
pub type FxHashSet<V> = HashSet<V, FxBuildHasher>;

/// Fx v2.1.3-compatible, deterministic, non-cryptographic hasher.
/// Not appropriate for attacker-controlled hash tables.
#[derive(Clone, Default)]
pub struct FxHasher {
    hash: usize,
}

#[cfg(target_pointer_width = "64")]
const K: usize = 0xf1357aea2e62a9c5;
#[cfg(target_pointer_width = "32")]
const K: usize = 0x93d765dd;

impl FxHasher {
    pub const fn with_seed(seed: usize) -> FxHasher {
        FxHasher { hash: seed }
    }

    pub const fn default() -> FxHasher {
        FxHasher { hash: 0 }
    }
}

impl FxHasher {
    /// Exactly equivalent to one `write_u32(value.to_bits())` per value.
    /// Unlike `write`, this does not hash a byte string or encode its length.
    #[inline]
    pub fn write_f32_bits(&mut self, values: &[f32]) {
        // Expand four polynomial steps modulo the native word size.
        // Independent products shorten the multiply dependency chain.
        const K2: usize = K.wrapping_mul(K);
        const K3: usize = K2.wrapping_mul(K);
        const K4: usize = K3.wrapping_mul(K);
        let (chunks, tail) = values.as_chunks::<4>();
        let mut h = self.hash;
        for &[a, b, c, d] in chunks {
            h = h
                .wrapping_add(a.to_bits() as usize)
                .wrapping_mul(K4)
                .wrapping_add((b.to_bits() as usize).wrapping_mul(K3))
                .wrapping_add((c.to_bits() as usize).wrapping_mul(K2))
                .wrapping_add((d.to_bits() as usize).wrapping_mul(K));
        }
        self.hash = h;
        for &v in tail {
            self.add_to_hash(v.to_bits() as usize);
        }
    }

    #[inline]
    fn add_to_hash(&mut self, i: usize) {
        self.hash = self.hash.wrapping_add(i).wrapping_mul(K);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.write_u64(hash_bytes(bytes));
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_to_hash(i as usize);
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add_to_hash(i as usize);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_to_hash(i as usize);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_to_hash(i as usize);
        #[cfg(target_pointer_width = "32")]
        self.add_to_hash((i >> 32) as usize);
    }

    #[inline]
    fn write_u128(&mut self, i: u128) {
        self.add_to_hash(i as usize);
        #[cfg(target_pointer_width = "32")]
        self.add_to_hash((i >> 32) as usize);
        self.add_to_hash((i >> 64) as usize);
        #[cfg(target_pointer_width = "32")]
        self.add_to_hash((i >> 96) as usize);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_to_hash(i);
    }

    #[inline]
    fn finish(&self) -> u64 {
        #[cfg(target_pointer_width = "64")]
        const ROTATE: u32 = 26;
        #[cfg(target_pointer_width = "32")]
        const ROTATE: u32 = 15;

        self.hash.rotate_left(ROTATE) as u64
    }
}

const SEED1: u64 = 0x243f6a8885a308d3;
const SEED2: u64 = 0x13198a2e03707344;
const PREVENT_TRIVIAL_ZERO_COLLAPSE: u64 = 0xa4093822299f31d0;

#[inline]
fn multiply_mix(x: u64, y: u64) -> u64 {
    // Preserve the upstream architecture-dependent mixing contract, including
    // the inexpensive cross-product variant on targets without widening mul.
    if cfg!(any(
        all(
            target_pointer_width = "64",
            not(any(target_arch = "sparc64", target_arch = "wasm64")),
        ),
        target_arch = "aarch64",
        target_arch = "x86_64",
        all(target_family = "wasm", target_feature = "wide-arithmetic"),
    )) {
        let full = (x as u128).wrapping_mul(y as u128);
        let lo = full as u64;
        let hi = (full >> 64) as u64;
        lo ^ hi
    } else {
        let lx = x as u32;
        let ly = y as u32;
        let hx = (x >> 32) as u32;
        let hy = (y >> 32) as u32;
        let afull = (lx as u64).wrapping_mul(hy as u64);
        let bfull = (hx as u64).wrapping_mul(ly as u64);
        afull ^ bfull.rotate_right(32)
    }
}

#[inline]
fn hash_bytes(bytes: &[u8]) -> u64 {
    hash_bytes_seeded(bytes, SEED1, SEED2)
}

#[inline]
fn hash_bytes_seeded(bytes: &[u8], mut s0: u64, mut s1: u64) -> u64 {
    let len = bytes.len();

    if len <= 16 {
        if len >= 8 {
            s0 ^= u64::from_le_bytes(bytes[0..8].try_into().unwrap());
            s1 ^= u64::from_le_bytes(bytes[len - 8..].try_into().unwrap());
        } else if len >= 4 {
            s0 ^= u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as u64;
            s1 ^= u32::from_le_bytes(bytes[len - 4..].try_into().unwrap()) as u64;
        } else if len > 0 {
            let lo = bytes[0];
            let mid = bytes[len / 2];
            let hi = bytes[len - 1];
            s0 ^= lo as u64;
            s1 ^= ((hi as u64) << 8) | mid as u64;
        }
    } else {
        // Keep the final (possibly overlapping) 16-byte suffix separate.
        // Each iteration swaps the two independent mixing lanes.
        let mut bulk = &bytes[..(len - 1)];
        while let Some((chunk, rest)) = bulk.split_first_chunk::<16>() {
            let x = u64::from_le_bytes((&chunk[..8]).try_into().unwrap());
            let y = u64::from_le_bytes((&chunk[8..]).try_into().unwrap());
            let t = multiply_mix(s0 ^ x, PREVENT_TRIVIAL_ZERO_COLLAPSE ^ y);
            s0 = s1;
            s1 = t;
            bulk = rest;
        }

        let suffix = &bytes[len - 16..];
        s0 ^= u64::from_le_bytes(suffix[0..8].try_into().unwrap());
        s1 ^= u64::from_le_bytes(suffix[8..16].try_into().unwrap());
    }

    multiply_mix(s0, s1) ^ (len as u64)
}

/// Zero-sized builder for [`FxHasher`].
#[derive(Copy, Clone, Default)]
pub struct FxBuildHasher;

impl BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    fn build_hasher(&self) -> FxHasher {
        FxHasher::default()
    }
}

/// Per-table randomized seeds for fast in-process hash tables. This is a
/// non-cryptographic hash, like the previous default table hasher. Do not use
/// it when a cryptographic or adversarially secure hash is required.
#[cfg(feature = "std")]
#[derive(Clone)]
pub struct RandomFxBuildHasher {
    seeds: [u64; 2],
}

#[cfg(feature = "std")]
impl Default for RandomFxBuildHasher {
    fn default() -> Self {
        // Rust's standard random state obtains process/thread-local entropy.
        // This cost is paid once per table, not once per key.
        let source = std::hash::RandomState::new();
        let seed = source.hash_one(0x9e3779b97f4a7c15u64);
        Self {
            seeds: [
                seed ^ SEED1,
                multiply_mix(seed ^ SEED2, PREVENT_TRIVIAL_ZERO_COLLAPSE),
            ],
        }
    }
}

#[cfg(feature = "std")]
impl BuildHasher for RandomFxBuildHasher {
    type Hasher = RandomFxHasher;
    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        RandomFxHasher {
            inner: FxHasher::with_seed(self.seeds[0] as usize),
            seeds: self.seeds,
        }
    }
}

#[cfg(feature = "std")]
pub struct RandomFxHasher {
    inner: FxHasher,
    seeds: [u64; 2],
}

#[cfg(feature = "std")]
impl Hasher for RandomFxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.inner
            .write_u64(hash_bytes_seeded(bytes, self.seeds[0], self.seeds[1]));
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.inner.write_u8(i);
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.inner.write_u16(i);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.inner.write_u32(i);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.inner.write_u64(i);
    }
    #[inline]
    fn write_u128(&mut self, i: u128) {
        self.inner.write_u128(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.inner.write_usize(i);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.inner.finish()
    }
}
