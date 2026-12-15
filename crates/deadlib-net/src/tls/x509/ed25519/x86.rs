//! Radix 2^64 field for public Ed25519 verification on BMI2 + ADX.
//! All 256-bit inputs are valid representatives. Fold carries using
//! 2^256 = 38 mod p and canonicalize only at the encoding boundary.
use core::arch::asm;

fn available() -> bool {
    std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("adx")
}

pub(super) fn try_check(key: &[u8; 32], r: &[u8; 32], s: Scalar, k: Scalar) -> Option<bool> {
    available().then(|| compute(key, r, s, k))
}

#[derive(Clone, Copy)]
struct F([u64; 4]);

// Add 38 times the high half with two independent carry chains.
// The remaining carry is at most 38. After folding it the only
// possible overflow is a single bit, with a low limb below 38^2.
macro_rules! finish {
    () => {
        concat!(
            "xor {k:e},{k:e}\n",
            "mov edx,38\n",
            "mulx {hi},{lo},{e}\n",
            "adcx {a},{lo}\n",
            "adox {b},{hi}\n",
            "mulx {hi},{lo},{f}\n",
            "adcx {b},{lo}\n",
            "adox {c},{hi}\n",
            "mulx {hi},{lo},{g}\n",
            "adcx {c},{lo}\n",
            "adox {d},{hi}\n",
            "mulx {hi},{lo},{h}\n",
            "adcx {d},{lo}\n",
            "adox {hi},{k}\n",
            "adcx {hi},{k}\n",
            "imul {hi},{hi},38\n",
            "add {a},{hi}\n",
            "adc {b},0\n",
            "adc {c},0\n",
            "adc {d},0\n",
            "cmovc {k},rdx\n",
            "add {a},{k}\n"
        )
    };
}
include!("../../wide256.rs");

impl F {
    const ONE: Self = Self([1, 0, 0, 0]);
    const ZERO: Self = Self([0; 4]);
    const fn constant([a, b, c, d, e]: [u64; 5]) -> Self {
        Self([
            a | (b << 51),
            (b >> 13) | (c << 38),
            (c >> 26) | (d << 25),
            (d >> 39) | (e << 12),
        ])
    }
    #[inline(always)]
    fn mul(self, y: Self) -> Self {
        // SAFETY: try_check and the arithmetic tests gate entry on BMI2 and ADX.
        Self(unsafe { wide_product(&self.0, &y.0) })
    }
    #[inline(always)]
    fn square(self) -> Self {
        // SAFETY: same dispatch as mul.
        Self(unsafe { wide_square(&self.0) })
    }
    #[inline(always)]
    fn tight(self) -> Self {
        self
    }
    #[inline(always)]
    fn add(self, y: Self) -> Self {
        let [mut a, mut b, mut c, mut d] = self.0;
        // SAFETY: register-only arithmetic with explicit scratch outputs.
        // A second wrap can only affect the low limb.
        unsafe {
            asm!(
                "mov {k:e},38","xor {t:e},{t:e}",
                "add {a},{u}","adc {b},{v}","adc {c},{w}","adc {d},{x}",
                "cmovc {t},{k}","add {a},{t}","adc {b},0","adc {c},0","adc {d},0",
                "cmovnc {k},{zero}","add {a},{k}",
                a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,
                u=in(reg)y.0[0],v=in(reg)y.0[1],w=in(reg)y.0[2],x=in(reg)y.0[3],
                k=out(reg)_,t=out(reg)_,zero=in(reg)0u64,options(pure,nomem,nostack)
            )
        };
        Self([a, b, c, d])
    }
    #[inline(always)]
    fn sub(self, y: Self) -> Self {
        let [mut a, mut b, mut c, mut d] = self.0;
        // SAFETY: register-only arithmetic with explicit scratch outputs.
        // A second wrap can only affect the low limb.
        unsafe {
            asm!(
                "mov {k:e},38","xor {t:e},{t:e}",
                "sub {a},{u}","sbb {b},{v}","sbb {c},{w}","sbb {d},{x}",
                "cmovc {t},{k}","sub {a},{t}","sbb {b},0","sbb {c},0","sbb {d},0",
                "cmovnc {k},{zero}","sub {a},{k}",
                a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,
                u=in(reg)y.0[0],v=in(reg)y.0[1],w=in(reg)y.0[2],x=in(reg)y.0[3],
                k=out(reg)_,t=out(reg)_,zero=in(reg)0u64,options(pure,nomem,nostack)
            )
        };
        Self([a, b, c, d])
    }

    fn decode(bytes: &[u8; 32]) -> Self {
        let mut x = Self(core::array::from_fn(|i| {
            u64::from_le_bytes(bytes.as_chunks::<8>().0[i])
        }));
        x.0[3] &= u64::MAX >> 1;
        x
    }
    fn encode(self) -> [u8; 32] {
        let mut x = self.0;
        for _ in 0..2 {
            let mut carry = 19u64 * (x[3] >> 63);
            x[3] &= u64::MAX >> 1;
            for limb in &mut x {
                let (v, c) = limb.overflowing_add(carry);
                *limb = v;
                carry = u64::from(c);
            }
        }
        let mut t = x;
        let mut carry = 19;
        for limb in &mut t {
            let (v, c) = limb.overflowing_add(carry);
            *limb = v;
            carry = u64::from(c);
        }
        if t[3] >> 63 != 0 {
            x = t;
            x[3] &= u64::MAX >> 1;
        }
        *x.map(u64::to_le_bytes)
            .as_flattened()
            .first_chunk()
            .unwrap()
    }
}

include!("../../pow25519.rs");
include!("point.rs");

#[cfg(test)]
#[test]
fn arithmetic_matches_portable() {
    use super::super::super::x25519::Field as Portable;
    fn portable(x: F) -> Portable {
        let bytes = x.0.map(u64::to_le_bytes);
        let low = Portable::decode(bytes.as_flattened().try_into().unwrap());
        let high = Portable::ONE.scale((x.0[3] >> 63) * 19);
        low.add(high).tight()
    }
    fn check(a: F, b: F) {
        let (x, y) = (portable(a), portable(b));
        assert_eq!(a.encode(), x.encode());
        assert_eq!(a.add(b).encode(), x.add(y).tight().encode());
        assert_eq!(a.sub(b).encode(), x.sub(y).tight().encode());
        assert_eq!(a.mul(b).encode(), x.mul(y).encode());
        assert_eq!(a.square().encode(), x.square().encode());
    }
    if !available() {
        return;
    }
    let m = u64::MAX;
    let values = [
        F::ZERO,
        F::ONE,
        F([m; 4]),
        F([m - 37, m, m, m]),
        F([m - 18, m, m, m >> 1]),
        F([m - 19, m, m, m >> 1]),
        F([0, 0, 0, 1 << 63]),
        F([m, 0, m, 0]),
        F([38, 0, 0, 0]),
    ];
    for a in values {
        for b in values {
            check(a, b);
        }
    }
    let mut bytes = [0; 64];
    for _ in 0..2048 {
        bytes = deadlib_hash::sha512(&bytes);
        let limbs = bytes.as_chunks::<8>().0;
        check(
            F(core::array::from_fn(|i| u64::from_le_bytes(limbs[i]))),
            F(core::array::from_fn(|i| u64::from_le_bytes(limbs[i + 4]))),
        );
    }
}
