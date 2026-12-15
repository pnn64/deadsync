//! FIPS 203 ring arithmetic. Coefficients stay in [0,q) in both
//! domains. NTT elements are pairs modulo X^2 - gamma.
use super::sponge::{Sponge, shake256};
pub(super) const Q: u16 = 3329;
pub(super) type Poly = [u16; 256];
pub(super) type Vector = [Poly; 3];

const fn powers() -> [u16; 128] {
    let mut tab = [0; 128];
    let mut i = 0u8;
    let mut z = 1u32;
    while i < 128 {
        tab[(i.reverse_bits() >> 1) as usize] = z as u16;
        z = (z * 17) % Q as u32;
        i += 1;
    }
    tab
}
const ROOT: [u16; 128] = powers();

#[inline(always)]
fn reduce(v: u16) -> u16 {
    let d = v.wrapping_sub(Q);
    d.wrapping_add((0u16.wrapping_sub(d >> 15)) & Q)
}
#[inline(always)]
pub(super) fn add(a: u16, b: u16) -> u16 {
    reduce(a + b)
}
#[inline(always)]
pub(super) fn sub(a: u16, b: u16) -> u16 {
    reduce(a + Q - b)
}
#[inline(always)]
fn mul(a: u16, b: u16) -> u16 {
    ((a as u32 * b as u32) % Q as u32) as u16
}

#[inline(always)]
fn level<const WIDTH: usize, const INVERSE: bool>(p: &mut Poly) {
    let count = 128 / WIDTH;
    for (i, [a, b]) in p
        .as_chunks_mut::<WIDTH>()
        .0
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .enumerate()
    {
        let z = ROOT[if INVERSE {
            2 * count - 1 - i
        } else {
            count + i
        }];
        for (x, y) in a.iter_mut().zip(b) {
            let (l, r) = (*x, *y);
            if INVERSE {
                *x = add(l, r);
                *y = mul(z, sub(r, l));
            } else {
                let t = mul(z, r);
                *x = add(l, t);
                *y = sub(l, t);
            }
        }
    }
}

pub(super) fn ntt(p: &mut Poly) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: checked AVX2 above.
        return unsafe { ntt_avx(p) };
    }
    ntt_inner(p)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn ntt_avx(p: &mut Poly) {
    ntt_inner(p)
}
#[inline(always)]
fn ntt_inner(p: &mut Poly) {
    level::<128, false>(p);
    level::<64, false>(p);
    level::<32, false>(p);
    level::<16, false>(p);
    level::<8, false>(p);
    level::<4, false>(p);
    level::<2, false>(p);
}
pub(super) fn inverse(p: &mut Poly) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: checked AVX2 above.
        return unsafe { inverse_avx(p) };
    }
    inverse_inner(p)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn inverse_avx(p: &mut Poly) {
    inverse_inner(p)
}
#[inline(always)]
fn inverse_inner(p: &mut Poly) {
    level::<2, true>(p);
    level::<4, true>(p);
    level::<8, true>(p);
    level::<16, true>(p);
    level::<32, true>(p);
    level::<64, true>(p);
    level::<128, true>(p);
    for x in p {
        *x = mul(*x, 3303);
    }
}

// Sum all three products before reduction. Each accumulator is
// bounded by 6*(q-1)^2, which fits in u32.
pub(super) fn dot(a: &Vector, b: &Vector) -> Poly {
    product(a.each_ref(), b)
}
pub(super) fn column_product(matrix: &[Vector; 3], i: usize, b: &Vector) -> Poly {
    product(matrix.each_ref().map(|r| &r[i]), b)
}
fn product(a: [&Poly; 3], b: &Vector) -> Poly {
    let mut result = [0; 256];
    for (i, [x, y]) in result.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let mut lo = 0;
        let mut hi = 0;
        let mut cross = 0;
        for j in 0..3 {
            let u = a[j][2 * i] as u32;
            let v = a[j][2 * i + 1] as u32;
            let w = b[j][2 * i] as u32;
            let t = b[j][2 * i + 1] as u32;
            lo += u * w;
            hi += v * t;
            cross += u * t + v * w;
        }
        let z = ROOT[64 + i / 2];
        let gamma = if i & 1 == 0 { z } else { Q - z };
        *x = ((lo + gamma as u32 * (hi % Q as u32)) % Q as u32) as u16;
        *y = (cross % Q as u32) as u16;
    }
    result
}

pub(super) fn noise(seed: &[u8; 32], nonce: u8) -> Poly {
    let mut input = [0; 33];
    input[..32].copy_from_slice(seed);
    input[32] = nonce;
    let bytes = shake256::<128>(&input);
    let mut p = [0; 256];
    for ([lo, hi], x) in p.as_chunks_mut::<2>().0.iter_mut().zip(bytes) {
        let sums = (x & 0x55) + ((x >> 1) & 0x55);
        *lo = sub((sums & 3) as u16, ((sums >> 2) & 3) as u16);
        *hi = sub(((sums >> 4) & 3) as u16, (sums >> 6) as u16);
    }
    p
}

// The matrix seed is public. Compact accepted coefficients without a
// branch per rejection, and stop before the next write could exceed p.
fn sample(p: &mut Poly, mut n: usize, block: &[u8]) -> usize {
    for &[a, b, c] in block.as_chunks::<3>().0 {
        let l = a as u16 | ((b as u16 & 15) << 8);
        let r = b as u16 >> 4 | ((c as u16) << 4);
        for v in [l, r] {
            p[n] = v;
            n += usize::from(v < Q);
            if n == 256 {
                return n;
            }
        }
    }
    n
}

fn uniform(rho: &[u8; 32], index: usize) -> Poly {
    let mut input = [0; 34];
    input[..32].copy_from_slice(rho);
    input[32] = (index % 3) as u8;
    input[33] = (index / 3) as u8;
    let mut stream = Sponge::shake128(&input);
    let mut p = [0; 256];
    let mut count = 0;
    while count < 256 {
        count = sample(&mut p, count, &stream.block());
    }
    p
}

pub(super) fn matrix(rho: &[u8; 32]) -> [Vector; 3] {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        let mut result = [[[0; 256]; 3]; 3];
        let polys = result.as_flattened_mut();
        for start in [0, 4] {
            let mut buf = [[0; 504]; 4];
            // SAFETY: checked AVX2 above. Three rate blocks per lane.
            unsafe {
                super::sponge::four::expand::<3, 504>(rho, start, &mut buf);
            }
            for (i, b) in buf.iter().enumerate() {
                let idx = start + i;
                if sample(&mut polys[idx], 0, b) < 256 {
                    // Rerun this public stream with no rejection limit.
                    polys[idx] = uniform(rho, idx);
                }
            }
        }
        polys[8] = uniform(rho, 8);
        return result;
    }
    core::array::from_fn(|i| core::array::from_fn(|j| uniform(rho, i * 3 + j)))
}
#[test]
fn matrix_matches_individual_unbounded_streams() {
    for byte in 0..32 {
        let seed = [byte; 32];
        for (i, p) in matrix(&seed).as_flattened().iter().enumerate() {
            assert_eq!(p, &uniform(&seed, i));
        }
    }
}
pub(super) fn encode(p: &Poly, out: &mut [u8; 384]) {
    for (&[a, b], dst) in p.as_chunks::<2>().0.iter().zip(out.as_chunks_mut::<3>().0) {
        *dst = [a as u8, (a >> 8) as u8 | (b << 4) as u8, (b >> 4) as u8];
    }
}
// Only for keys created by this client. All coefficients are canonical.
pub(super) fn decode(input: &[u8; 1152]) -> Vector {
    let mut v = [[0; 256]; 3];
    for (dst, &[a, b, c]) in v
        .as_flattened_mut()
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(input.as_chunks::<3>().0)
    {
        *dst = [
            a as u16 | (((b & 15) as u16) << 8),
            b as u16 >> 4 | ((c as u16) << 4),
        ];
    }
    v
}

#[inline(always)]
pub(super) fn compress<const D: u32>(x: u16) -> u16 {
    ((((x as u32) << D) + Q as u32 / 2) / Q as u32) as u16 & ((1 << D) - 1)
}
#[inline(always)]
pub(super) fn expand<const D: u32>(x: u16) -> u16 {
    ((x as u32 * Q as u32 + (1 << (D - 1))) >> D) as u16
}
pub(super) fn pack(p: &Poly, out: &mut [u8; 320]) {
    for (src, dst) in p.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<5>().0) {
        let [a, b, c, d] = src.map(|v| compress::<10>(v) as u64);
        dst.copy_from_slice(&(a | b << 10 | c << 20 | d << 30).to_le_bytes()[..5]);
    }
}
pub(super) fn unpack(input: &[u8; 320]) -> Poly {
    let mut p = [0; 256];
    for (&[a, b, c, d, e], dst) in input
        .as_chunks::<5>()
        .0
        .iter()
        .zip(p.as_chunks_mut::<4>().0)
    {
        let bits = u64::from_le_bytes([a, b, c, d, e, 0, 0, 0]);
        *dst = core::array::from_fn(|i| expand::<10>(((bits >> (i * 10)) & 1023) as u16));
    }
    p
}

#[test]
fn transforms_match_portable() {
    for seed in 0..16 {
        let mut p = uniform(&[seed; 32], 0);
        let mut expected = p;
        ntt_inner(&mut expected);
        ntt(&mut p);
        assert_eq!(p, expected);
        inverse_inner(&mut expected);
        inverse(&mut p);
        assert_eq!(p, expected);
    }
}
