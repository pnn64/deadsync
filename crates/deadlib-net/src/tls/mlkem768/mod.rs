//! ML-KEM-768 for a TLS client. Generate a fresh key pair and consume
//! it once to decapsulate the server's response (FIPS 203, sections 5-7).
mod poly;
#[allow(dead_code)]
#[path = "../sponge.rs"]
mod sponge;
#[cfg(test)]
mod tests;

use super::x25519;
use poly::{Poly, Vector, add, compress, dot, expand, inverse, noise, ntt, sub};
use sponge::{g, h, shake256};

const EK: usize = 1184;
const CT: usize = 1088;
#[derive(Debug)]
pub struct InvalidKeyShare;

pub struct Secret<const N: usize>([u8; N]);
impl<const N: usize> Secret<N> {
    pub fn bytes(&self) -> &[u8; N] {
        &self.0
    }
}
impl<const N: usize> Drop for Secret<N> {
    fn drop(&mut self) {
        // SAFETY: exclusively owned storage. Compiler-created copies can remain.
        unsafe { core::ptr::write_volatile(&mut self.0, [0; N]) }
    }
}
struct Key {
    // Retain these on the handshake stack only until ServerHello. Both are
    // consumed again during decapsulation and implicit rejection.
    matrix: [Vector; 3],
    sk: Vector,
    digest: [u8; 32],
    z: Secret<32>,
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: clear the owned secret polynomials. Matrix entries are public.
        unsafe {
            core::ptr::write_volatile(&mut self.sk, [[0; 256]; 3]);
        }
    }
}
fn sample_ntt(seed: &[u8; 32], nonce: u8) -> Poly {
    let mut p = noise(seed, nonce);
    ntt(&mut p);
    p
}

fn secret_vector(sigma: &[u8; 32]) -> Vector {
    core::array::from_fn(|i| sample_ntt(sigma, i as u8))
}

impl Key {
    fn generate(
        ek: &mut [u8; EK],
        fill: impl FnOnce(&mut [u8; 64]) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        let mut seed = Secret([0; 64]);
        fill(&mut seed.0)?;
        Ok(Self::from_seed(ek, seed))
    }

    fn from_seed(ek: &mut [u8; EK], seed: Secret<64>) -> Self {
        let mut input = Secret([3; 33]);
        input.0[..32].copy_from_slice(&seed.0[..32]);
        let expanded = Secret(g(input.bytes()));
        let (rho, sigma) = expanded.bytes().split_at(32);
        let rho = rho.first_chunk::<32>().unwrap();
        let sigma = sigma.first_chunk::<32>().unwrap();
        let sk = secret_vector(sigma);
        let matrix = poly::matrix(rho);
        let (pk, tail) = ek.split_at_mut(1152);
        tail.copy_from_slice(rho);
        for (i, dst) in pk.as_chunks_mut::<384>().0.iter_mut().enumerate() {
            let mut t = dot(&matrix[i], &sk);
            for (dst, e) in t.iter_mut().zip(sample_ntt(sigma, i as u8 + 3)) {
                *dst = add(*dst, e);
            }
            poly::encode(&t, dst);
        }
        Self {
            matrix,
            sk,
            digest: h(ek),
            z: Secret(*seed.0.last_chunk().unwrap()),
        }
    }

    fn decrypt(sk: &Vector, c: &[u8; CT]) -> Secret<32> {
        let (u, v) = c.split_at(960);
        let blocks = u.as_chunks::<320>().0;
        let u: Vector = core::array::from_fn(|i| {
            let mut p = poly::unpack(&blocks[i]);
            ntt(&mut p);
            p
        });
        let mut mask = dot(sk, &u);
        inverse(&mut mask);
        let mut m = Secret([0; 32]);
        for (i, x) in mask.into_iter().enumerate() {
            let nibble = v[i / 2] >> ((i & 1) * 4) & 15;
            let bit = compress::<1>(sub(expand::<4>(nibble as u16), x));
            m.0[i / 8] |= (bit as u8) << (i & 7);
        }
        m
    }

    fn decapsulate(&self, ek: &[u8; EK], c: &[u8; CT]) -> Secret<32> {
        let m = Self::decrypt(&self.sk, c);
        let mut input = Secret([0; 64]);
        input.0[..32].copy_from_slice(m.bytes());
        input.0[32..].copy_from_slice(&self.digest);
        let derived = Secret(g(input.bytes()));
        let mut rejected = Secret([0; 32 + CT]);
        rejected.0[..32].copy_from_slice(self.z.bytes());
        rejected.0[32..].copy_from_slice(c);
        let fallback = Secret(shake256::<32>(rejected.bytes()));
        let expected = encrypt(
            &self.matrix,
            ek,
            m.bytes(),
            derived.bytes().last_chunk().unwrap(),
        );
        // Implicit rejection. Every correctly sized ciphertext produces a
        // secret. Compare all bytes and compute both outcomes unconditionally.
        let diff = expected.iter().zip(c).fold(0u8, |d, (a, b)| d | (a ^ b));
        let mask = ((diff as u16).wrapping_sub(1) >> 8) as u8;
        // SAFETY: read an initialized local, hiding the mask's range from
        // transformations into a branch. Inspect codegen before deployment.
        let mask = unsafe { core::ptr::read_volatile(&mask) };
        Secret(core::array::from_fn(|i| {
            (derived.0[i] & mask) | (fallback.0[i] & !mask)
        }))
    }
}

fn encrypt(matrix: &[Vector; 3], ek: &[u8; EK], m: &[u8; 32], coins: &[u8; 32]) -> [u8; CT] {
    let y: Vector = core::array::from_fn(|i| sample_ntt(coins, i as u8));
    let mut output = [0; CT];
    let (u, v) = output.split_at_mut(960);
    for (i, dst) in u.as_chunks_mut::<320>().0.iter_mut().enumerate() {
        let mut p = poly::column_product(matrix, i, &y);
        inverse(&mut p);
        for (x, e) in p.iter_mut().zip(noise(coins, i as u8 + 3)) {
            *x = add(*x, e);
        }
        poly::pack(&p, dst);
    }
    let mut p = dot(&poly::decode(ek.first_chunk().unwrap()), &y);
    inverse(&mut p);
    for (i, (x, e)) in p.into_iter().zip(noise(coins, 6)).enumerate() {
        let bit = m[i / 8] >> (i & 7) & 1;
        let nibble = compress::<4>(add(add(x, e), expand::<1>(bit as u16)));
        v[i / 2] |= (nibble as u8) << ((i & 1) * 4);
    }
    output
}

pub struct Exchange {
    public: [u8; EK],
    key: Key,
}
impl Exchange {
    pub fn start() -> std::io::Result<Self> {
        let mut public = [0; EK];
        let key = Key::generate(&mut public, deadlib_random::try_os_seed)?;
        Ok(Self { public, key })
    }
    pub fn public(&self) -> &[u8; EK] {
        &self.public
    }
    pub fn complete(self, peer: &[u8]) -> Result<Secret<32>, InvalidKeyShare> {
        let ct = peer.try_into().map_err(|_| InvalidKeyShare)?;
        Ok(self.key.decapsulate(&self.public, ct))
    }
}

/// RFC 10024 places ML-KEM first in both shares and in the combined key.
pub struct Hybrid {
    public: [u8; EK + 32],
    key: Key,
    classical: x25519::Exchange,
}
// Keep only the two one-shot seeds while waiting for the first I/O.
pub(super) struct HybridSeed {
    classical: x25519::Seed,
    kem: Secret<64>,
}
impl HybridSeed {
    pub(super) fn generate(
        classical: impl FnOnce(&mut [u8; 32]) -> std::io::Result<()>,
        fill: impl FnOnce(&mut [u8; 64]) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        let classical = x25519::Seed::generate(classical)?;
        let mut kem = Secret([0; 64]);
        fill(&mut kem.0)?;
        Ok(Self { classical, kem })
    }

    pub(super) fn expand(self) -> Hybrid {
        let mut public = [0; EK + 32];
        let classical = self.classical.expand();
        let key = Key::from_seed(public.first_chunk_mut().unwrap(), self.kem);
        public[EK..].copy_from_slice(classical.public());
        Hybrid {
            public,
            key,
            classical,
        }
    }
}

impl Hybrid {
    pub fn start() -> std::io::Result<Self> {
        HybridSeed::generate(deadlib_random::try_os_seed, deadlib_random::try_os_seed)
            .map(HybridSeed::expand)
    }
    pub fn public(&self) -> &[u8; EK + 32] {
        &self.public
    }
    pub fn component(&self) -> &[u8; 32] {
        self.classical.public()
    }
    pub fn complete_component(self, peer: &[u8]) -> Result<x25519::Secret, InvalidKeyShare> {
        self.classical.complete(peer).map_err(|_| InvalidKeyShare)
    }
    pub fn complete(self, peer: &[u8]) -> Result<Secret<64>, InvalidKeyShare> {
        let peer: &[u8; CT + 32] = peer.try_into().map_err(|_| InvalidKeyShare)?;
        let x = self
            .classical
            .complete(&peer[CT..])
            .map_err(|_| InvalidKeyShare)?;
        let k = self.key.decapsulate(
            self.public.first_chunk().unwrap(),
            peer.first_chunk().unwrap(),
        );
        let mut shared = Secret([0; 64]);
        shared.0[..32].copy_from_slice(k.bytes());
        shared.0[32..].copy_from_slice(x.bytes());
        Ok(shared)
    }
}
