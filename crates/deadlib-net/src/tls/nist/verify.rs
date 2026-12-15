//! ECDSA verification only. The message digest, public key and signature
//! are public. Variable-time arithmetic here must never handle private keys.
use super::*;

type Scalar = [u64; LIMBS];
const ZERO: Scalar = [0; LIMBS];
const ONE: Scalar = {
    let mut one = ZERO;
    one[0] = 1;
    one
};

fn bytes(x: Scalar) -> [u8; BYTES] {
    let mut out = [0; BYTES];
    for (dst, word) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(x.into_iter().rev())
    {
        *dst = word.to_be_bytes();
    }
    out
}

fn scalar(data: &[u8]) -> Option<Scalar> {
    let mut buf = [0; BYTES];
    buf[BYTES.checked_sub(data.len())?..].copy_from_slice(data);
    let x = words(&buf);
    (x != ZERO && minus(x, N).1).then_some(x)
}

#[inline(always)]
fn plus(x: Scalar, y: Scalar) -> (Scalar, bool) {
    let mut c = false;
    let sum = core::array::from_fn(|i| {
        let (w, next) = x[i].carrying_add(y[i], c);
        c = next;
        w
    });
    (sum, c)
}
#[inline(always)]
fn reduce(x: Scalar, carry: bool) -> Scalar {
    let (a, borrow) = minus(x, N);
    if carry || !borrow { a } else { x }
}

#[inline(always)]
fn sub(x: Scalar, y: Scalar) -> Scalar {
    let (d, borrow) = minus(x, y);
    if borrow { plus(d, N).0 } else { d }
}

#[inline(always)]
fn shift(x: Scalar, high: bool) -> Scalar {
    core::array::from_fn(|i| {
        let next = if i + 1 == LIMBS {
            high as u64
        } else {
            x[i + 1]
        };
        (x[i] >> 1) | (next << 63)
    })
}

#[inline(always)]
fn halve(x: Scalar) -> Scalar {
    if x[0] & 1 == 0 {
        shift(x, false)
    } else {
        let (sum, c) = plus(x, N);
        shift(sum, c)
    }
}

// All three orders are near 2^BITS. Shift (2^BITS - N) into
// the storage radix, dropping any padding above BITS before use.
fn montgomery_one() -> Scalar {
    let d = minus(ZERO, N).0;
    let padding = LIMBS * 64 - BITS;
    if padding == 0 {
        return d;
    }
    core::array::from_fn(|i| {
        (d[i] << padding)
            | if i == 0 {
                0
            } else {
                d[i - 1].wrapping_shr((64 - padding) as u32)
            }
    })
}

// Binary extended GCD. Throughout, a*R = x*s and b*R = y*s modulo n,
// with R = 2^(64*LIMBS). The nonzero s is invertible modulo prime n.
fn inverse(s: Scalar) -> Scalar {
    let (mut a, mut b) = (s, N);
    let (mut x, mut y) = (montgomery_one(), ZERO);
    loop {
        while a[0] & 1 == 0 {
            a = shift(a, false);
            x = halve(x);
        }
        while b[0] & 1 == 0 {
            b = shift(b, false);
            y = halve(y);
        }
        if a == ONE {
            return x;
        }
        if b == ONE {
            return y;
        }
        let (d, borrow) = minus(a, b);
        if borrow {
            b = minus(b, a).0;
            y = sub(y, x);
        } else {
            a = d;
            x = sub(x, y);
        }
    }
}

const FACTOR: u64 = {
    let mut inv = 1u64;
    let mut i = 0;
    while i < 6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(N[0].wrapping_mul(inv)));
        i += 1;
    }
    inv.wrapping_neg()
};

// Montgomery product x*y/R modulo n. Cancel one low limb per round.
fn mul(x: Scalar, y: Scalar) -> Scalar {
    let mut t = [0u64; 2 * LIMBS + 1];
    for (i, &word) in x.iter().enumerate() {
        let mut c = 0;
        for j in 0..LIMBS {
            let z = word as u128 * y[j] as u128 + t[i + j] as u128 + c;
            t[i + j] = z as u64;
            c = z >> 64;
        }
        t[i + LIMBS] = c as u64;
    }
    for i in 0..LIMBS {
        let m = t[i].wrapping_mul(FACTOR);
        let mut c = 0;
        for j in 0..LIMBS {
            let z = m as u128 * N[j] as u128 + t[i + j] as u128 + c;
            t[i + j] = z as u64;
            c = z >> 64;
        }
        let mut k = i + LIMBS;
        while c != 0 {
            c += t[k] as u128;
            t[k] = c as u64;
            c >>= 64;
            k += 1;
        }
    }
    reduce(t[LIMBS..2 * LIMBS].try_into().unwrap(), t[2 * LIMBS] != 0)
}

pub(crate) fn check(key: &[u8], digest: &[u8], r: &[u8], s: &[u8]) -> bool {
    let (Some(r), Some(s)) = (scalar(r), scalar(s)) else {
        return false;
    };
    let mut h = [0; BYTES];
    let n = BYTES.min(digest.len());
    h[BYTES - n..].copy_from_slice(&digest[..n]);
    let e = reduce(words(&h), false);
    if super::super::accelerated() {
        verify::<true>(key, e, r, s)
    } else {
        verify::<false>(key, e, r, s)
    }
}

fn generator<const FAST: bool>(row: usize, j: usize) -> Point<FAST> {
    let at = (row * SIZE + j) * ENTRY;
    let item = &BASE[at..at + ENTRY];
    let field = |offset: usize| {
        F(core::array::from_fn(|i| {
            let k = offset + 8 * i;
            u64::from_le_bytes(item[k..k + 8].try_into().unwrap())
        }))
    };
    Point {
        x: field(0),
        y: field(BYTES),
        z: F::ONE,
    }
}
// Public digits can index the existing generator table directly. The
// fixed-base scalar recoding is shared with the ECDH implementation.
fn fixed_base<const FAST: bool>(u: Scalar) -> Point<FAST> {
    let (digits, flip) = recode::<W, ROWS>(&bytes(u));
    let entry = |row: usize| {
        let (j, sign) = digit::<W>(digits.0[row]);
        generator(row, j).signed(sign)
    };
    let mut g = entry(ROWS - 1);
    for i in (1..ROWS).rev().skip(1) {
        g = g.add::<true, false>(entry(i), F::ONE, F::ONE);
    }
    g.add::<true, true>(entry(0), F::ONE, F::ONE).signed(flip)
}

// Signed width-w non-adjacent form. A final carry can use one extra bit.
fn naf<const WIDTH: usize>(v: Scalar) -> ([i8; BITS + 1], usize) {
    let mut digits = [0i8; BITS + 1];
    let mut carry = 0u64;
    let mut bit = 0;
    let mut top = 0;
    while bit <= BITS {
        let j = bit / 64;
        let offset = bit % 64;
        let lo = v.get(j).copied().unwrap_or(0);
        let hi = v.get(j + 1).copied().unwrap_or(0);
        let bits = ((lo as u128 | ((hi as u128) << 64)) >> offset) as u64;
        if bits & 1 == carry {
            bit += 1;
            continue;
        }
        let d = (bits & ((1 << WIDTH) - 1)) + carry;
        carry = d >> (WIDTH - 1);
        digits[bit] = (d as i16 - ((carry as i16) << WIDTH)) as i8;
        top = bit;
        bit += WIDTH;
    }
    (digits, top)
}
type Multiple<const FAST: bool> = (Point<FAST>, F<FAST>, F<FAST>);
fn multiples<const FAST: bool>(q: Point<FAST>) -> [Multiple<FAST>; 8] {
    let mut table = [(q, F::ONE, F::ONE); 8];
    let step = q.double();
    let z2 = step.z.square();
    let z3 = z2.mul(step.z);
    let mut current = q;
    for entry in &mut table[1..] {
        current = current.add::<false, false>(step, z2, z3);
        let rr = current.z.square();
        *entry = (current, rr, rr.mul(current.z));
    }
    table
}

// When both public scalars are interleaved the accumulator can
// double or cancel at any step. None represents the point at infinity.
fn accumulate<const FAST: bool, const AFFINE: bool>(
    acc: Option<Point<FAST>>,
    (r, rr, rrr): Multiple<FAST>,
) -> Option<Point<FAST>> {
    let Some(p) = acc else { return Some(r) };
    let (sum, h) = p.sum::<AFFINE>(r, rr, rrr);
    if h.zero_mask() == 0 {
        return Some(sum);
    }
    let z2 = p.z.square();
    let y = if AFFINE { p.y } else { p.y.mul(rrr) };
    (y == r.y.mul(z2.mul(p.z))).then(|| p.double())
}

fn joint<const FAST: bool>(q: Point<FAST>, u: Scalar, v: Scalar) -> Option<Point<FAST>> {
    let (g, a) = naf::<8>(u);
    let (d, b) = naf::<5>(v);
    let table = multiples(q);
    let mut acc = None;
    for i in (0..=a.max(b)).rev() {
        acc = acc.map(Point::double);
        if d[i] != 0 {
            let (r, rr, rrr) = table[d[i].unsigned_abs() as usize / 2];
            acc = accumulate::<FAST, false>(acc, (r.signed((d[i] as i64 >> 63) as u64), rr, rrr));
        }
        if g[i] != 0 {
            let r =
                generator(0, g[i].unsigned_abs() as usize / 2).signed((g[i] as i64 >> 63) as u64);
            acc = accumulate::<FAST, true>(acc, (r, F::ONE, F::ONE));
        }
    }
    acc
}

fn variable_base<const FAST: bool>(q: Point<FAST>, v: Scalar) -> Point<FAST> {
    let (digits, top) = naf::<5>(v);
    let table = multiples(q);
    let mut acc = table[digits[top] as usize / 2].0;
    for i in (0..top).rev() {
        acc = acc.double();
        let d = digits[i];
        if d == 0 {
            continue;
        }
        let (r, rr, rrr) = table[d.unsigned_abs() as usize / 2];
        let r = r.signed((d as i64 >> 63) as u64);
        // Only the last digit can wrap a full-width scalar. Opposite
        // points would give v=0, excluded by 0<r,s<n.
        acc = if i == 0 {
            acc.add::<false, true>(r, rr, rrr)
        } else {
            acc.add::<false, false>(r, rr, rrr)
        };
    }
    acc
}

fn linear_combination<const FAST: bool>(
    q: Point<FAST>,
    u: Scalar,
    v: Scalar,
) -> Option<Point<FAST>> {
    if JOINT {
        return joint(q, u, v);
    }
    let mut point = variable_base(q, v);
    if u != ZERO {
        let g = fixed_base::<FAST>(u);
        let z2 = g.z.square();
        let (sum, h) = point.sum::<false>(g, z2, z2.mul(g.z));
        point = if h.zero_mask() != 0 {
            // Equal x can mean either a doubling or cancellation to infinity.
            let p2 = point.z.square();
            if point.y.mul(z2.mul(g.z)) != g.y.mul(p2.mul(point.z)) {
                return None;
            }
            point.double()
        } else {
            sum
        };
    }
    Some(point)
}

// SEC 1 compressed public keys are accepted in certificates. ECDH
// key shares still require uncompressed points in Point::parse.
fn public_key<const FAST: bool>(key: &[u8]) -> Option<Point<FAST>> {
    let [prefix @ (2 | 3), raw @ ..] = key else {
        return Point::parse(key);
    };
    if raw.len() != BITS.div_ceil(8) {
        return None;
    }
    let mut b = [0; BYTES];
    b[BYTES - raw.len()..].copy_from_slice(raw);
    let x = F::parse(&b)?;
    let rhs = x.square().mul(x).sub_wide(x.triple()).add(F::B);
    let mut y = rhs.sqrt();
    if y.square() != rhs {
        return None;
    }
    // Prime-order groups contain no point with y = 0.
    if y.encode()[BYTES - 1] & 1 != prefix & 1 {
        y = F::ZERO.sub(y);
    }
    Some(Point { x, y, z: F::ONE })
}

fn verify<const FAST: bool>(key: &[u8], e: Scalar, r: Scalar, s: Scalar) -> bool {
    let Some(q) = public_key::<FAST>(key) else {
        return false;
    };
    let inv = inverse(s);
    let u = mul(e, inv);
    let v = mul(r, inv);
    let Some(point) = linear_combination(q, u, v) else {
        return false;
    };
    // Compare in Jacobian coordinates, avoiding a field inversion. All
    // curves have n < p < 2n so the only possible x values are r and r+n.
    let z2 = point.z.square();
    let matches = |x| F::<FAST>::parse(&bytes(x)).is_some_and(|x| x.mul(z2) == point.x);
    if matches(r) {
        return true;
    }
    let (other, carry) = plus(r, N);
    !carry && matches(other)
}

#[cfg(test)]
fn pattern(x: u64) -> Scalar {
    let mut k = [x; LIMBS];
    k[LIMBS - 1] >>= LIMBS * 64 - BITS;
    k
}

#[test]
fn scalar_product_and_inverse() {
    for x in [
        ONE,
        minus(N, ONE).0,
        minus(N, pattern(3)).0,
        pattern(0x123456789abcdef0),
    ] {
        assert_eq!(mul(inverse(x), x), ONE);
        assert_eq!(mul(montgomery_one(), x), x);
    }
}

#[test]
fn public_point_boundaries() {
    let g = Point::<false> {
        x: F::GX,
        y: F::GY,
        z: F::ONE,
    };
    let public = g.public();
    // r=s=e=x(2G) gives u=v=1. The sum must double for Q=G and
    // must reject infinity for Q=-G.
    let r = g.double().shared();
    assert!(check(&public, &r, &r, &r));
    let mut compressed = public[..1 + BITS.div_ceil(8)].to_vec();
    compressed[0] = 2 + (public[PUBLIC - 1] & 1);
    assert!(Point::<false>::parse(&compressed).is_none());
    assert!(check(&compressed, &r, &r, &r));
    compressed[0] ^= 1;
    assert!(!check(&compressed, &r, &r, &r));
    compressed[0] = 6;
    assert!(!check(&compressed, &r, &r, &r));
    assert!(!check(&g.signed(u64::MAX).public(), &r, &r, &r));
    for invalid in [ZERO, N, plus(N, ONE).0] {
        assert!(!check(&public, &r, &r, &bytes(invalid)));
        assert!(!check(&public, &r, &bytes(invalid), &r));
    }
    if JOINT {
        // 257G + 256(-G) cancels at the high digit, then restarts.
        let mut u = ONE;
        let mut v = ZERO;
        u[0] = 257;
        v[0] = 256;
        assert_eq!(joint(g.signed(u64::MAX), u, v).unwrap().public(), public);
    }
    for k in [
        ONE,
        minus(N, ONE).0,
        minus(N, pattern(3)).0,
        pattern(0x7777777777777777),
    ] {
        if JOINT {
            assert_eq!(
                joint(g, k, ZERO).unwrap().public(),
                variable_base(g, k).public()
            );
            assert!(joint(g.signed(u64::MAX), k, k).is_none());
            continue;
        }
        assert_eq!(
            variable_base(g, k).public(),
            generate::<false>(&bytes(k)).public()
        );
        assert_eq!(
            fixed_base::<false>(k).public(),
            generate::<false>(&bytes(k)).public()
        );
    }
}
