/// Fused multiply-add that stays inline on targets without FMA.
///
/// Baseline x86-64 compiles `f32::mul_add` to a call into the C runtime. The
/// call also spills every live register, and the optimizer may move it ahead of
/// the branch that needs it. `fma` returns the same value from double-precision
/// arithmetic and calls the runtime only where that could round differently.
pub trait Fma {
    /// `self * a + b` rounded once, like `f32::mul_add`.
    #[must_use]
    fn fma(self, a: f32, b: f32) -> f32;
}

impl Fma for f32 {
    #[inline(always)]
    fn fma(self, a: f32, b: f32) -> f32 {
        if cfg!(any(not(target_arch = "x86_64"), target_feature = "fma")) {
            return self.mul_add(a, b);
        }
        // The product of two f32 values is exact in f64, so only the addition
        // rounds before the conversion rounds again. Every f32 rounding boundary
        // is itself an f64 value, and rounding is monotonic. The second rounding
        // therefore differs only when the sum landed on a boundary: the midpoint
        // pattern for normal results, or anywhere among the subnormal ones.
        let sum = f64::from(self) * f64::from(a) + f64::from(b);
        let midpoint = sum.to_bits() & 0x1fff_ffff == 0x1000_0000;
        if midpoint || (sum.abs() < f64::from(f32::MIN_POSITIVE) && sum != 0.0) {
            return runtime_fma(self, a, b);
        }
        sum as f32
    }
}

#[cold]
#[inline(never)]
fn runtime_fma(x: f32, a: f32, b: f32) -> f32 {
    x.mul_add(a, b)
}
