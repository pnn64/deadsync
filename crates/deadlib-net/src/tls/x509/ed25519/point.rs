use super::scalar::{Scalar, digits};

// d = -121665/121666, sqrt(-1) = 2^((p-1)/4), and the RFC 8032 base point.
const D: F = F::constant([
    929955233495203,
    466365720129213,
    1662059464998953,
    2033849074728123,
    1442794654840575,
]);
const D2: F = F::constant([
    1859910466990425,
    932731440258426,
    1072319116312658,
    1815898335770999,
    633789495995903,
]);
const SQRT_M1: F = F::constant([
    1718705420411056,
    234908883556509,
    2233514472574048,
    2117202627021982,
    765476049583133,
]);
#[cfg(test)]
const BX: F = F::constant([
    1738742601995546,
    1146398526822698,
    2070867633025821,
    562264141797630,
    587772402128613,
]);
#[cfg(test)]
const BY: F = F::constant([
    1801439850948184,
    1351079888211148,
    450359962737049,
    900719925474099,
    1801439850948198,
]);

#[derive(Clone, Copy)]
struct Point {
    x: F,
    y: F,
    z: F,
    t: F,
}

#[derive(Clone, Copy)]
struct Cached {
    minus: F,
    plus: F,
    z2: F,
    td: F,
}

impl Point {
    const ID: Self = Self {
        x: F::ZERO,
        y: F::ONE,
        z: F::ONE,
        t: F::ZERO,
    };

    fn affine(x: F, y: F) -> Self {
        Self {
            x,
            y,
            z: F::ONE,
            t: x.mul(y),
        }
    }

    fn decode(bytes: &[u8; 32]) -> Option<Self> {
        let y = F::decode(bytes);
        let mut canonical = *bytes;
        canonical[31] &= 127;
        if y.encode() != canonical {
            return None;
        }
        // Recover x from x^2=u/v using one exponentiation. The candidate
        // is either a square root of u/v or needs a factor of sqrt(-1).
        let yy = y.square();
        let u = yy.sub(F::ONE);
        let v = yy.mul(D).add(F::ONE);
        let v3 = v.square().mul(v);
        let v7 = v3.square().mul(v);
        let mut x = u.mul(v3).mul(u.mul(v7).pow2523());
        let check = x.square().mul(v).encode();
        // Subtraction adds 2p as a limb bias. Reduce before encoding,
        // especially for y=0 and y=1 where the biased value can be 2p.
        if check != u.tight().encode() {
            if check != F::ONE.sub(yy).tight().encode() {
                return None;
            }
            x = x.mul(SQRT_M1);
        }
        let encoded = x.encode();
        if encoded[0] & 1 != bytes[31] >> 7 {
            if encoded == [0; 32] {
                return None;
            }
            x = F::ZERO.sub(x).tight();
        }
        Some(Self::affine(x, y))
    }

    fn encode(self) -> [u8; 32] {
        let inv = self.z.invert();
        let mut y = self.y.mul(inv).encode();
        y[31] |= (self.x.mul(inv).encode()[0] & 1) << 7;
        y
    }

    fn cached(self) -> Cached {
        Cached {
            minus: self.y.sub(self.x),
            plus: self.y.add(self.x),
            z2: self.z.add(self.z),
            td: self.t.mul(D2),
        }
    }

    // Complete twisted Edwards formulas. When the following operation
    // doubles the point, it reads only X,Y,Z and we can omit T.
    #[inline(always)]
    fn double(self, extended: bool) -> Self {
        let a = self.x.square();
        let b = self.y.square();
        let z = self.z.square();
        // The radix-51 representation requires a tight right operand
        // for subtraction. The four-limb representation is already tight.
        let g = b.sub(a);
        let h = a.add(b);
        let e = self.x.add(self.y).square().sub(h.tight());
        let f = z.add(z).sub(g.tight());
        Self {
            x: e.mul(f),
            y: g.mul(h),
            z: f.mul(g),
            t: if extended { e.mul(h) } else { F::ZERO },
        }
    }

    #[inline(always)]
    fn add<const BASE: bool>(self, q: &Cached, neg: bool, extended: bool) -> Self {
        let (minus, plus) = if neg {
            (q.plus, q.minus)
        } else {
            (q.minus, q.plus)
        };
        let a = self.y.sub(self.x).mul(minus);
        let b = self.y.add(self.x).mul(plus);
        let c = self.t.mul(q.td);
        let d = if BASE { self.z } else { self.z.mul(q.z2) };
        let e = b.sub(a);
        let h = b.add(a);
        let (f, g) = if neg {
            (d.add(c), d.sub(c))
        } else {
            (d.sub(c), d.add(c))
        };
        Self {
            x: e.mul(f),
            y: g.mul(h),
            z: f.mul(g),
            t: if extended { e.mul(h) } else { F::ZERO },
        }
    }

    fn odd<const N: usize>(self) -> [Cached; N] {
        let step = self.double(true).cached();
        let mut current = self;
        core::array::from_fn(|i| {
            if i != 0 {
                current = current.add::<false>(&step, false, true);
            }
            current.cached()
        })
    }
}

// Odd multiples (2i+1)B, stored as (y-x)/2, (y+x)/2, d*x*y.
// Scaling all four cached coordinates by 1/(2Z) makes the fourth
// coordinate one. This saves one multiplication per base addition.
#[inline(always)]
fn fixed(i: usize) -> Cached {
    const TABLE: &[u8; 64 * 96] = include_bytes!("base.bin");
    let row = &TABLE.as_chunks::<96>().0[i];
    let coords = row.as_chunks::<32>().0;
    Cached {
        minus: F::decode(&coords[0]),
        plus: F::decode(&coords[1]),
        td: F::decode(&coords[2]),
        z2: F::ONE,
    }
}

fn compute(key: &[u8; 32], r: &[u8; 32], s: Scalar, k: Scalar) -> bool {
    let Some(a) = Point::decode(key) else {
        return false;
    };
    // Compare canonical encodings of [s]B - [k]A and R, as in the
    // pinned provider. No cofactor multiplication or R decoding.
    // Width eight amortizes a larger table for the fixed base. Width
    // five bounds the per-key work to eight cached odd multiples.
    let table = a.odd::<8>();
    let s = digits::<8>(s);
    let k = digits::<5>(k);
    let mut point = Point::ID;
    for (&b, &a) in s.iter().zip(&k).rev() {
        point = point.double(b != 0 || a != 0);
        if b != 0 {
            point = point.add::<true>(&fixed(b.unsigned_abs() as usize / 2), b < 0, a != 0);
        }
        if a != 0 {
            point = point.add::<false>(&table[a.unsigned_abs() as usize / 2], a > 0, false);
        }
    }
    point.encode() == *r
}

#[cfg(test)]
#[test]
fn coordinate_boundaries() {
    if !available() {
        return;
    }
    let mut compressed = [0x66; 32];
    compressed[0] = 0x58;
    assert_eq!(Point::affine(BX, BY).encode(), compressed);
    assert_eq!(Point::decode(&compressed).unwrap().encode(), compressed);
    let mut p = [255; 32];
    p[0] = 237;
    p[31] = 127;
    assert!(Point::decode(&p).is_none());
    p[0] -= 1;
    assert_eq!(Point::decode(&p).unwrap().encode(), p);
    p[31] |= 128;
    assert!(Point::decode(&p).is_none());
    let mut y = [0; 32];
    for sign in [0, 128] {
        y[31] = sign;
        assert_eq!(Point::decode(&y).unwrap().encode(), y);
    }
    y[0] = 1;
    assert!(Point::decode(&y).is_none());
    y[31] = 0;
    assert_eq!(Point::decode(&y).unwrap().encode(), y);
    y[0] = 2;
    assert!(Point::decode(&y).is_none());
}

#[cfg(test)]
#[test]
fn odd_multiples() {
    if !available() {
        return;
    }
    let base = Point::affine(BX, BY);
    for (i, p) in base.odd::<64>().iter().enumerate() {
        let q = fixed(i);
        assert_eq!(p.minus.tight().encode(), q.minus.mul(p.z2).encode());
        assert_eq!(p.plus.tight().encode(), q.plus.mul(p.z2).encode());
        assert_eq!(p.td.encode(), q.td.mul(p.z2).encode());
    }
}
