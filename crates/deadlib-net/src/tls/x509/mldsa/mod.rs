//! Pure ML-DSA verification, FIPS 204 algorithms 3 and 8. X.509
//! and TLS 1.3 both use an empty context. Public inputs only.
mod poly;
#[allow(dead_code)]
#[path = "../../sponge.rs"]
mod sponge;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
mod x86;
use super::{Certificate, Error, PublicKey, Reader};
use poly::{Poly, Q, Sum, finish, ntt};
use sponge::{Sponge, shake256};

// RFC 9881. Parameters must be absent.
pub(super) fn scheme(algorithm: &[u8]) -> Option<u16> {
    let [6, 9, 96, 134, 72, 1, 101, 3, 4, 3, n @ 17..=19] = algorithm else {
        return None;
    };
    Some(0x0904 + u16::from(*n - 17))
}

impl Certificate<'_> {
    pub fn mldsa(&self, id: u16, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        self.key()?.mldsa(id, message, signature)
    }
}
fn raw_key(input: &[u8], id: u16) -> Result<&[u8], Error> {
    let mut spki = Reader(input);
    if scheme(spki.take(48)?) != Some(id) {
        return Err(Error::Unsupported);
    }
    let key = spki.bits()?;
    spki.end()?;
    Ok(key)
}
impl PublicKey<'_> {
    pub(super) fn mldsa(self, id: u16, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        let key = raw_key(self.0, id)?;
        // AWS-LC also tries one DER SubjectPublicKeyInfo in the
        // BIT STRING and consumes the first complete object.
        let width = match id {
            0x0904 => 1312,
            0x0905 => 1952,
            0x0906 => 2592,
            _ => return Err(Error::Unsupported),
        };
        let key = if key.len() == width {
            key
        } else {
            raw_key(Reader(key).take(48)?, id)?
        };
        let valid = match id {
            0x0904 => verify::<4, 4, 32, 39, 78, 80>(key, message, signature),
            0x0905 => verify::<6, 5, 48, 49, 196, 55>(key, message, signature),
            0x0906 => verify::<8, 7, 64, 60, 120, 75>(key, message, signature),
            _ => return Err(Error::Unsupported),
        };
        if valid { Ok(()) } else { Err(Error::Signature) }
    }
}

// Decode four 10-bit coefficients, each scaled by 2^13.
#[inline(always)]
fn public_row(data: &[u8]) -> Poly {
    let mut p = [0; 256];
    for (dst, src) in p
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(data.as_chunks::<5>().0)
    {
        let v = u32::from_le_bytes(src[..4].try_into().unwrap()) as u64 | (src[4] as u64) << 32;
        *dst = core::array::from_fn(|i| ((v >> (10 * i)) as i32 & 1023) << 13);
    }
    p
}

// The gamma1 offset maps each packed response back into a signed
// coefficient. The norm bound is strict, including the negative edge.
#[inline(always)]
fn response<const SMALL: bool>(data: &[u8], beta: i32, out: &mut Poly) -> bool {
    let bits = if SMALL { 18 } else { 20 };
    let gamma = 1 << (bits - 1);
    let mut norm = 0;
    for (dst, src) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(data.chunks_exact(bits / 2))
    {
        let a = u64::from_le_bytes(src[..8].try_into().unwrap());
        let b = u32::from_le_bytes(src[src.len() - 4..].try_into().unwrap());
        let mask = 2 * gamma - 1;
        *dst = [
            gamma - (a as i32 & mask),
            gamma - ((a >> bits) as i32 & mask),
            gamma - ((a >> (bits * 2)) as i32 & mask),
            gamma - (b >> (32 - bits)) as i32,
        ];
        for &v in &*dst {
            norm = norm.max(v.abs());
        }
    }
    norm < gamma - beta
}

// FIPS 204 HintBitUnpack. Keep sparse indices as borrowed slices.
fn hints<const K: usize>(encoded: &[u8]) -> Option<[&[u8]; K]> {
    let (indices, ends) = encoded.split_at(encoded.len().checked_sub(K)?);
    let mut rows = [&[][..]; K];
    let mut start = 0;
    for (dst, &end) in rows.iter_mut().zip(ends) {
        let row = indices.get(start..end as usize)?;
        if row.windows(2).any(|w| w[0] >= w[1]) {
            return None;
        }
        *dst = row;
        start = end as usize;
    }
    indices[start..].iter().all(|&b| b == 0).then_some(rows)
}

// SampleInBall consumes the signs first and continues squeezing if
// rejection sampling crosses a SHAKE256 rate boundary.
fn challenge(seed: &[u8], weight: usize) -> Poly {
    let mut stream = Sponge::shake256(seed);
    let mut block = stream.squeeze::<136>();
    let mut signs = u64::from_le_bytes(block[..8].try_into().unwrap());
    let mut offset = 8;
    let mut c = [0; 256];
    for i in 256 - weight..256 {
        loop {
            if offset == 136 {
                block = stream.squeeze();
                offset = 0;
            }
            let j = block[offset] as usize;
            offset += 1;
            if j <= i {
                c[i] = c[j];
                c[j] = 1 - 2 * (signs as i32 & 1);
                signs >>= 1;
                break;
            }
        }
    }
    c
}

// ExpandA is consumed one polynomial at a time. SHAKE128's 168-byte
// block is an exact multiple of the three-byte sampling unit.
fn matrix(rho: &[u8], row: usize, col: usize) -> Poly {
    let mut input = [0; 34];
    input[..32].copy_from_slice(rho);
    input[32] = col as u8;
    input[33] = row as u8;
    let mut stream = Sponge::shake128(&input);
    let mut p = [0; 256];
    let mut n = 0;
    loop {
        for &[a, b, c] in stream.block().as_chunks::<3>().0 {
            let x = i32::from_le_bytes([a, b, c & 127, 0]);
            if x < Q {
                p[n] = x;
                n += 1;
                if n == 256 {
                    return p;
                }
            }
        }
    }
}

#[inline(always)]
fn commit<const SMALL: bool>(p: &mut Poly, hints: &[u8], out: &mut [u8]) {
    let m = if SMALL { 44 } else { 16 };
    let step = (Q - 1) / m;
    // Ties round down. At the top interval, high=m wraps to zero
    // and the low part is negative, including at q-1.
    for &i in hints {
        let r = &mut p[i as usize];
        let high = (*r + step / 2 - 1) / step;
        let up = high != m && *r > high * step;
        let adjusted = if up { high + 1 } else { high + m - 1 };
        *r = (adjusted % m) * step;
    }
    for r in p.iter_mut() {
        let high = (*r + step / 2 - 1) / step;
        *r = if high == m { 0 } else { high };
    }
    if SMALL {
        for (dst, &[a, b, c, d]) in out
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(p.as_chunks::<4>().0)
        {
            *dst = [
                (a | b << 6) as u8,
                (b >> 2 | c << 4) as u8,
                (c >> 4 | d << 2) as u8,
            ];
        }
    } else {
        for (dst, &[a, b]) in out.iter_mut().zip(p.as_chunks::<2>().0) {
            *dst = (a | b << 4) as u8;
        }
    }
}

fn verify<
    const K: usize,
    const L: usize,
    const C: usize,
    const TAU: usize,
    const BETA: i32,
    const OMEGA: usize,
>(
    key: &[u8],
    message: &[u8],
    sig: &[u8],
) -> bool {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: all accelerated routines require only AVX2.
        return unsafe { accelerated::<K, L, C, TAU, BETA, OMEGA>(key, message, sig) };
    }
    check::<K, L, C, TAU, BETA, OMEGA, false>(key, message, sig)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn accelerated<
    const K: usize,
    const L: usize,
    const C: usize,
    const TAU: usize,
    const BETA: i32,
    const OMEGA: usize,
>(
    key: &[u8],
    message: &[u8],
    sig: &[u8],
) -> bool {
    check::<K, L, C, TAU, BETA, OMEGA, true>(key, message, sig)
}

#[inline(always)]
fn transform<const FAST: bool>(p: &mut Poly) {
    #[cfg(target_arch = "x86_64")]
    if FAST {
        // SAFETY: the dispatch in verify checked AVX2.
        return unsafe { x86::transform(p) };
    }
    ntt(p)
}

#[inline(always)]
fn check<
    const K: usize,
    const L: usize,
    const C: usize,
    const TAU: usize,
    const BETA: i32,
    const OMEGA: usize,
    const FAST: bool,
>(
    key: &[u8],
    message: &[u8],
    sig: &[u8],
) -> bool {
    let small = K == 4;
    let width = if small { 576 } else { 640 };
    if key.len() != 32 + 320 * K || sig.len() != C + L * width + OMEGA + K {
        return false;
    }
    let (rho, t) = key.split_at(32);
    let (seed, rest) = sig.split_at(C);
    let (response_bytes, encoded) = rest.split_at(L * width);
    let Some(rows) = hints::<K>(encoded) else {
        return false;
    };
    let mut z = [[0; 256]; L];
    for (p, bytes) in z.iter_mut().zip(response_bytes.chunks_exact(width)) {
        let valid = if small {
            response::<true>(bytes, BETA, p)
        } else {
            response::<false>(bytes, BETA, p)
        };
        if !valid {
            return false;
        }
        transform::<FAST>(p);
    }
    let mut c = challenge(seed, TAU);
    transform::<FAST>(&mut c);
    let mut prefix = [0; 66];
    prefix[..64].copy_from_slice(&shake256::<64>(key));
    let mut hash = [0; 64 + 1024];
    hash[..64].copy_from_slice(&Sponge::<136>::prefixed::<64>(&prefix, message));
    let stride = if small { 192 } else { 128 };
    let mut batch = [[0; 256]; 4];
    for (i, (hint, bytes)) in rows.into_iter().zip(t.as_chunks::<320>().0).enumerate() {
        let mut sum: Sum = [0; 256];
        for (j, p) in z.iter().enumerate() {
            let index = i * L + j;
            let lane = index % 4;
            if FAST {
                #[cfg(target_arch = "x86_64")]
                if lane == 0 {
                    // SAFETY: the dispatch in verify checked AVX2.
                    unsafe { x86::expand::<L>(rho, index, &mut batch) };
                }
            } else {
                batch[lane] = matrix(rho, i, j);
            }
            let a = &batch[lane];
            for k in 0..256 {
                sum[k] += a[k] as i64 * p[k] as i64;
            }
        }
        let mut w = public_row(bytes);
        transform::<FAST>(&mut w);
        if FAST {
            #[cfg(target_arch = "x86_64")]
            // SAFETY: the dispatch in verify checked AVX2.
            unsafe {
                x86::inverse(&sum, &c, &mut w)
            };
        } else {
            finish(&sum, &c, &mut w);
        }
        let dst = &mut hash[64 + i * stride..][..stride];
        if small {
            commit::<true>(&mut w, hint, dst)
        } else {
            commit::<false>(&mut w, hint, dst)
        }
    }
    shake256::<C>(&hash[..64 + K * stride]) == seed
}
