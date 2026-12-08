//! SHA-256 (FIPS 180-4). Streaming input uses complete borrowed 64-byte
//! blocks directly; only the final, partial block is copied.
#[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
use core::sync::atomic::{AtomicU8, Ordering};

const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[cfg(target_arch = "aarch64")]
mod arm;
mod scalar;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod x86;

type Block = [u8; 64];
type State = [u32; 8];

/// Incremental SHA-256. Length is measured in bytes modulo 2^64, exactly
/// as the 64-bit bit-length field in the SHA-256 padding requires.
#[derive(Clone)]
pub struct Sha256 {
    state: State,
    length: u64,
    tail: Block,
}

impl Default for Sha256 {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: INITIAL,
            length: 0,
            tail: [0; 64],
        }
    }

    #[inline]
    pub fn update(&mut self, mut input: &[u8]) {
        let buffered = self.length as usize & 63;
        self.length = self.length.wrapping_add(input.len() as u64);
        if input.len() < 64 - buffered {
            self.tail[buffered..][..input.len()].copy_from_slice(input);
            return;
        }
        if buffered != 0 {
            let (head, rest) = input.split_at(64 - buffered);
            self.tail[buffered..].copy_from_slice(head);
            compress(&mut self.state, core::slice::from_ref(&self.tail));
            input = rest;
        }
        let (blocks, tail) = input.as_chunks::<64>();
        if !blocks.is_empty() {
            compress(&mut self.state, blocks);
        }
        self.tail[..tail.len()].copy_from_slice(tail);
    }

    #[inline]
    #[must_use]
    pub fn finalize(mut self) -> [u8; 32] {
        let buffered = self.length as usize & 63;
        finish(&mut self.state, &self.tail[..buffered], self.length)
    }

    #[inline]
    #[must_use]
    pub fn digest(bytes: &[u8]) -> [u8; 32] {
        sha256(bytes)
    }
}

/// Hash contiguous input without allocating or constructing streaming buffers.
#[inline]
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut state = INITIAL;
    let (blocks, tail) = bytes.as_chunks::<64>();
    if !blocks.is_empty() {
        compress(&mut state, blocks);
    }
    finish(&mut state, tail, bytes.len() as u64)
}

#[inline]
fn finish(state: &mut State, tail: &[u8], length: u64) -> [u8; 32] {
    let mut padding = [[0; 64]; 2];
    padding[0][..tail.len()].copy_from_slice(tail);
    padding[0][tail.len()] = 0x80;
    let last = usize::from(tail.len() >= 56);
    padding[last][56..].copy_from_slice(&length.wrapping_mul(8).to_be_bytes());
    compress(state, &padding[..=last]);
    let mut digest = [0u8; 32];
    for (out, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(*state) {
        *out = word.to_be_bytes();
    }
    digest
}

// 0 = uninitialized, 1 = portable, 2 = SHA instructions, 3 = AVX2/BMI2,
// 4 = BMI2. Feature detection is done once; racing initializers may both
// publish the same result. No synchronization of user data.
#[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
static BACKEND: AtomicU8 = AtomicU8::new(0);

#[cold]
#[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
fn detect_backend() -> u8 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let selected = x86::backend();
    #[cfg(target_arch = "aarch64")]
    let selected = {
        #[cfg(feature = "std")]
        {
            if std::arch::is_aarch64_feature_detected!("sha2") {
                2
            } else {
                1
            }
        }
        #[cfg(not(feature = "std"))]
        {
            if cfg!(target_feature = "sha2") { 2 } else { 1 }
        }
    };
    BACKEND.store(selected, Ordering::Relaxed);
    selected
}

#[inline]
fn compress(state: &mut State, blocks: &[Block]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
    {
        let backend = BACKEND.load(Ordering::Relaxed);
        let backend = if backend == 0 {
            detect_backend()
        } else {
            backend
        };
        // SAFETY: the cached backend is selected only after CPU/OS feature
        // detection (or a compile-time feature on no_std AArch64).
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        unsafe {
            match backend {
                2 => return x86::sha(state, blocks),
                3 => return x86::avx2(state, blocks),
                4 => return x86::bmi2(state, blocks),
                _ => {}
            }
        }
        #[cfg(target_arch = "aarch64")]
        if backend == 2 {
            return unsafe { arm::sha(state, blocks) };
        }
    }
    scalar::compress(state, blocks);
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    // Test the compression boundary independently of the streaming API.
    // Start from non-IV states as well as the IV, and use odd/even block counts.
    #[test]
    fn every_available_compressor_matches_portable() {
        let mut rng = 0x2572328acf621159u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng as u32
        };
        let mut data = [0u8; 64 * 17 + 63];
        for byte in &mut data {
            *byte = next() as u8;
        }
        for offset in 0..64 {
            for n in 0..=17 {
                let input = data[offset..offset + n * 64].as_chunks::<64>().0;
                let initial = if n % 2 == 0 {
                    INITIAL
                } else {
                    core::array::from_fn(|_| next())
                };
                let mut expected = initial;
                scalar::compress(&mut expected, input);
                let mut actual = initial;
                compress(&mut actual, input);
                assert_eq!(actual, expected, "dispatch {offset}/{n}");
                #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                {
                    if std::is_x86_feature_detected!("bmi2") {
                        let mut actual = initial;
                        unsafe { x86::bmi2(&mut actual, input) };
                        assert_eq!(actual, expected, "BMI2 {offset}/{n}");
                    }
                    if std::is_x86_feature_detected!("avx2")
                        && std::is_x86_feature_detected!("bmi2")
                    {
                        let mut actual = initial;
                        unsafe { x86::avx2(&mut actual, input) };
                        assert_eq!(actual, expected, "AVX2 {offset}/{n}");
                    }
                    if std::is_x86_feature_detected!("sha")
                        && std::is_x86_feature_detected!("ssse3")
                        && std::is_x86_feature_detected!("sse4.1")
                    {
                        let mut actual = initial;
                        unsafe { x86::sha(&mut actual, input) };
                        assert_eq!(actual, expected, "SHA-NI {offset}/{n}");
                    }
                }
                #[cfg(target_arch = "aarch64")]
                if std::arch::is_aarch64_feature_detected!("sha2") {
                    let mut actual = initial;
                    unsafe { arm::sha(&mut actual, input) };
                    assert_eq!(actual, expected, "ARM SHA2 {offset}/{n}");
                }
            }
        }
    }
}
