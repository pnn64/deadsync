/// Exact remainders and floors that stay inline.
///
/// `%` and `rem_euclid` on `f32` call the C runtime's `fmodf`, and baseline
/// x86-64 also calls it for `floor`. These methods return the same bits.
pub trait Wrap {
    /// `self % period`.
    #[must_use]
    fn remainder(self, period: f32) -> f32;

    /// `self.rem_euclid(period)`.
    #[must_use]
    fn wrap(self, period: f32) -> f32;

    /// `self.rem_euclid(1.0)`.
    #[must_use]
    fn fraction(self) -> f32;

    /// `self.floor()`.
    #[must_use]
    fn floored(self) -> f32;
}

impl Wrap for f32 {
    #[inline(always)]
    fn remainder(self, period: f32) -> f32 {
        if self.abs() < period.abs() {
            return self;
        }
        let quotient = f64::from(self) / f64::from(period);
        // Below this bound a quotient of two f32 values that is not whole stays
        // further from the next whole number than f64 can round it, so truncation
        // is right. Whole times period and the difference then fit in 53 bits.
        if quotient.abs() < 268_435_456.0 {
            // SAFETY: the comparison rejects NaN and values outside i32.
            let whole = f64::from(unsafe { quotient.to_int_unchecked::<i32>() });
            let rest = f64::from(self) - whole * f64::from(period);
            // fmodf keeps the dividend's sign, also on zero.
            return (rest as f32).copysign(self);
        }
        runtime_remainder(self, period)
    }

    #[inline(always)]
    fn wrap(self, period: f32) -> f32 {
        let rest = self.remainder(period);
        if rest < 0.0 {
            rest + period.abs()
        } else {
            rest
        }
    }

    #[inline(always)]
    fn fraction(self) -> f32 {
        let whole = if self.abs() < 8_388_608.0 {
            // SAFETY: the comparison rejects NaN and values outside i32.
            unsafe { self.to_int_unchecked::<i32>() as f32 }
        } else {
            // Already whole. Infinity and NaN leave NaN below, like `%`.
            self
        };
        // The difference is exact. `%` keeps the dividend's sign, also on zero.
        let rest = (self - whole).copysign(self);
        if rest < 0.0 { rest + 1.0 } else { rest }
    }

    #[inline(always)]
    fn floored(self) -> f32 {
        if cfg!(any(
            not(any(target_arch = "x86", target_arch = "x86_64")),
            target_feature = "sse4.1"
        )) {
            return self.floor();
        }
        // Every f32 from here on is already whole. NaN also takes this path.
        if !(self.abs() < 8_388_608.0) {
            return self;
        }
        // SAFETY: the comparison rejects NaN and values outside i32.
        let whole = unsafe { self.to_int_unchecked::<i32>() } as f32;
        let floor = if whole > self { whole - 1.0 } else { whole };
        // floor keeps the sign of -0.0.
        floor.copysign(self)
    }
}

#[cold]
#[inline(never)]
fn runtime_remainder(value: f32, period: f32) -> f32 {
    value % period
}
