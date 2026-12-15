use super::F;
use core::arch::asm;

// Reduce the low 256 bits by one limb four times, then add the
// untouched high half. Each step computes (t + low(t)*p) / 2^64.
// t < 2^256 implies the quotient also fits in four limbs. For inputs
// below p the final sum is below 2p, so one subtraction suffices.
macro_rules! step {
    ($a:literal,$b:literal,$c:literal,$d:literal) => {
        concat!(
            "mov rdx, ",
            $a,
            "\n",
            "mulx ",
            $a,
            ", {hi}, {k}\n",
            "mov {lo}, rdx\n",
            "shl {lo}, 32\n",
            "shr rdx, 32\n",
            "add ",
            $b,
            ", {lo}\n",
            "adc ",
            $c,
            ", rdx\n",
            "adc ",
            $d,
            ", {hi}\n",
            "adc ",
            $a,
            ", 0\n"
        )
    };
}

macro_rules! finish {
    () => {
        concat!(
            "mov {k}, 0xffffffff00000001",
            "\n",
            step!("{a}", "{b}", "{c}", "{d}"),
            "\n",
            step!("{b}", "{c}", "{d}", "{a}"),
            "\n",
            step!("{c}", "{d}", "{a}", "{b}"),
            "\n",
            step!("{d}", "{a}", "{b}", "{c}"),
            "\n",
            "xor edx, edx",
            "\n",
            "add {a}, {e}",
            "\n",
            "adc {b}, {f}",
            "\n",
            "adc {c}, {g}",
            "\n",
            "adc {d}, {h}",
            "\n",
            "adc edx, 0",
            "\n",
            "mov {lo:e}, 0xffffffff",
            "\n",
            "mov {e}, {a}",
            "\n",
            "mov {f}, {b}",
            "\n",
            "mov {g}, {c}",
            "\n",
            "mov {h}, {d}",
            "\n",
            "sub {a}, -1",
            "\n",
            "sbb {b}, {lo}",
            "\n",
            "sbb {c}, 0",
            "\n",
            "sbb {d}, {k}",
            "\n",
            "sbb edx, 0",
            "\n",
            "cmovc {a}, {e}",
            "\n",
            "cmovc {b}, {f}",
            "\n",
            "cmovc {c}, {g}",
            "\n",
            "cmovc {d}, {h}",
            "\n",
        )
    };
}

include!("../wide256.rs");

#[inline(always)]
pub(super) unsafe fn product<const FAST: bool>(x: &F<FAST>, y: &F<FAST>) -> F<FAST> {
    // SAFETY: the caller checked BMI2 and ADX.
    F(unsafe { wide_product(&x.0, &y.0) })
}

#[inline(always)]
pub(super) unsafe fn square<const FAST: bool>(x: &F<FAST>) -> F<FAST> {
    // SAFETY: the caller checked BMI2 and ADX.
    F(unsafe { wide_square(&x.0) })
}

#[inline(always)]
pub(super) fn add<const FAST: bool>(x: F<FAST>, y: F<FAST>) -> F<FAST> {
    let [mut a, mut b, mut c, mut d] = x.0;
    // SAFETY: four input limbs at y, scratch registers only. Use the
    // 257th bit in the subtraction to distinguish wrap from underflow.
    unsafe {
        asm!(
            "xor {t:e},{t:e}",
            "add {a},{e}","adc {b},{f}","adc {c},{g}","adc {d},{h}",
            "adc {t:e},0",
            "mov {k},0xffffffff00000001","mov {l:e},0xffffffff",
            "mov {e},{a}","mov {f},{b}","mov {g},{c}","mov {h},{d}",
            "sub {a},-1","sbb {b},{l}","sbb {c},0","sbb {d},{k}","sbb {t:e},0",
            "cmovc {a},{e}","cmovc {b},{f}","cmovc {c},{g}","cmovc {d},{h}",
            e=inout(reg)y.0[0]=>_,f=inout(reg)y.0[1]=>_,g=inout(reg)y.0[2]=>_,h=inout(reg)y.0[3]=>_,
            a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,
            t=out(reg)_,l=out(reg)_,k=out(reg)_,options(pure,readonly,nostack)
        )
    }
    F([a, b, c, d])
}

#[inline(always)]
pub(super) fn sub<const FAST: bool>(x: F<FAST>, y: F<FAST>) -> F<FAST> {
    let [mut a, mut b, mut c, mut d] = x.0;
    // SAFETY: four input limbs at y, scratch registers only.
    unsafe {
        asm!(
            "sub {a},{w}","sbb {b},{x}","sbb {c},{y}","sbb {d},{z}",
            "sbb {t},{t}","mov {l:e},{t:e}","mov {k},0xffffffff00000001","and {k},{t}",
            "add {a},{t}","adc {b},{l}","adc {c},0","adc {d},{k}",
            w=in(reg)y.0[0],x=in(reg)y.0[1],y=in(reg)y.0[2],z=in(reg)y.0[3],
            a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,
            t=out(reg)_,l=out(reg)_,k=out(reg)_,options(pure,readonly,nostack)
        )
    }
    F([a, b, c, d])
}
