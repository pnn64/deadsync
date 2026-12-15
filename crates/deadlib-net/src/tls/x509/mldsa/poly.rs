//! Arithmetic in Z_q[X]/(X^256+1), FIPS 204 algorithms 41 and 42.
//! Only public verification operands enter these routines.
pub(super) const Q: i32 = 8_380_417;
pub(super) type Poly = [i32; 256];
pub(super) type Sum = [i64; 256];

// Multipliers are powers of the primitive 512th root, in bit-reversed
// order and scaled by R=2^32. Center them to bound the butterflies.
pub(super) const ROOT: Poly = {
    let mut tab = [0; 256];
    let mut x = (1i64 << 32) % Q as i64;
    let mut i = 0;
    while i < 256 {
        tab[(i as u8).reverse_bits() as usize] = if x > Q as i64 / 2 {
            x as i32 - Q
        } else {
            x as i32
        };
        x = x * 1753 % Q as i64;
        i += 1;
    }
    tab
};

// Cancel the low 32 bits using q^-1 mod R. The dot product is below
// 2^54, so the centered correction leaves a result smaller than q.
#[inline(always)]
pub(super) fn reduce(x: i64) -> i32 {
    const INV: i32 = 58_728_449;
    let m = (x as i32).wrapping_mul(INV);
    ((x - m as i64 * Q as i64) >> 32) as i32
}
#[inline(always)]
fn mul(x: i32, y: i32) -> i32 {
    reduce(x as i64 * y as i64)
}

#[inline(always)]
fn stage<const W: usize, const BACK: bool>(p: &mut Poly) {
    let n = 128 / W;
    for (i, [a, b]) in p
        .as_chunks_mut::<W>()
        .0
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .enumerate()
    {
        let z = if BACK {
            -ROOT[2 * n - 1 - i]
        } else {
            ROOT[n + i]
        };
        for (x, y) in a.iter_mut().zip(b) {
            let (l, r) = (*x, *y);
            if BACK {
                *x = l + r;
                *y = mul(z, l - r);
            } else {
                let t = mul(z, r);
                *x = l + t;
                *y = l - t;
            }
        }
    }
}

// Forward values grow by less than q per stage. The inverse starts
// with reduced products, so even eight unreduced sums fit in i32.
#[inline(always)]
pub(super) fn ntt(p: &mut Poly) {
    stage::<128, false>(p);
    stage::<64, false>(p);
    stage::<32, false>(p);
    stage::<16, false>(p);
    stage::<8, false>(p);
    stage::<4, false>(p);
    stage::<2, false>(p);
    stage::<1, false>(p);
}
#[inline(always)]
pub(super) fn finish(sum: &Sum, c: &Poly, t: &mut Poly) {
    for i in 0..256 {
        t[i] = reduce(sum[i] - c[i] as i64 * t[i] as i64);
    }
    stage::<1, true>(t);
    stage::<2, true>(t);
    stage::<4, true>(t);
    stage::<8, true>(t);
    stage::<16, true>(t);
    stage::<32, true>(t);
    stage::<64, true>(t);
    stage::<128, true>(t);
    // R^2/256 mod q cancels the dot product's Montgomery reduction.
    for x in t {
        let r = mul(*x, 41978);
        *x = r + ((r >> 31) & Q);
    }
}

#[test]
fn negacyclic_products() {
    let mut a: Poly = core::array::from_fn(|i| (i * i * 113) as i32 % Q);
    let mut b: Poly = core::array::from_fn(|i| (i * 7883) as i32 - 500_000);
    let mut naive = [0i64; 256];
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            let v = x as i64 * y as i64;
            naive[(i + j) % 256] += if i + j < 256 { v } else { -v };
        }
    }
    ntt(&mut a);
    ntt(&mut b);
    let mut result = [0; 256];
    finish(
        &core::array::from_fn(|i| a[i] as i64 * b[i] as i64),
        &[0; 256],
        &mut result,
    );
    assert_eq!(result, naive.map(|x| x.rem_euclid(Q as i64) as i32));
}
