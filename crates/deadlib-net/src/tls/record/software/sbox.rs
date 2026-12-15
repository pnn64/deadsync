//! Forward AES substitution on eight bit planes, least significant first.
//! Boyar-Peralta circuit, using the 113-gate variant catalogued by NIST:
//! https://csrc.nist.gov/projects/circuit-complexity/list-of-circuits
//! The caller folds the final affine constant (0x63) into the round key.
use core::ops::{BitAnd, BitXor};

#[inline(always)]
pub(super) fn substitute<T>([h, g, f, e, d, c, b, a]: [T; 8]) -> [T; 8]
where
    T: Copy + BitAnd<Output = T> + BitXor<Output = T>,
{
    // Change basis. The same nine products supply the norm here and
    // the two halves of the inverse after scaling by the inverse norm.
    let df = d ^ f;
    let ag = a ^ g;
    let ad = a ^ d;
    let af = a ^ f;
    let bc = b ^ c;
    let bch = bc ^ h;
    let lc = bch ^ d;
    let la = ag ^ df;
    let lf = bch ^ a;
    let le = bch ^ g;
    let lb = le ^ af;
    let base = e ^ la;
    let ra = base ^ f;
    let adjust = base ^ b;
    let rb = ra ^ h;
    let ri = ra ^ bc;
    let rg = adjust ^ ad;
    let rf = h ^ rg;
    let rh = ri ^ rg;
    let rd = bc ^ rg;
    let left = [la, lb, lc, ag, le, lf, ad, df, af];
    let right = [ra, rb, h, rd, bch, rf, rg, rh, ri];
    let [p, q, r, s, t, u, v, w, x] = core::array::from_fn(|i| left[i] & right[i]);
    let v1 = v ^ w;
    let v2 = v ^ x;
    let m0 = p ^ q ^ adjust ^ v1;
    let m1 = p ^ r ^ v2 ^ ri ^ af;
    let m2 = s ^ t ^ v1 ^ ag ^ rd;
    let m3 = s ^ u ^ v2 ^ a ^ rd;

    // Invert the four-bit norm, including the zero input.
    let sum = m0 ^ m1;
    let product = m0 & m2;
    let alpha = m3 ^ product;
    let y = m1 ^ (sum & alpha);
    let z = m3 ^ ((m1 ^ product) & (m2 ^ m3));
    let delta = m3 & (alpha ^ z);
    let j = delta ^ m2 ^ z;
    let k = sum ^ (y & (alpha ^ delta));
    let yz = y ^ z;
    let kj = k ^ j;
    let scale = [z ^ j, j, z, y ^ k, k, y, yz, yz ^ kj, kj];
    let [p, q, r, s, t, u, v, w, x] = core::array::from_fn(|i| scale[i] & right[i]);
    let [a, b, c, d, e, f, g, h, i] = core::array::from_fn(|i| scale[i] & left[i]);

    // Convert back to the AES basis and apply the linear output map.
    let gh = g ^ h;
    let bgh = b ^ gh;
    let upper = a ^ bgh;
    let pr = p ^ r;
    let st = s ^ t;
    let wst = w ^ st;
    let middle = wst ^ x ^ d ^ pr;
    let lower = pr ^ s ^ u;
    let tail = e ^ gh ^ lower;
    let pivot = upper ^ st ^ q ^ p;
    let cross = v ^ wst;
    let out = f ^ middle;
    [
        d ^ tail,
        middle ^ tail,
        bgh ^ c ^ out,
        lower ^ pivot,
        pivot,
        out ^ g ^ cross ^ i,
        pivot ^ cross,
        upper ^ cross,
    ]
}
