// Shared x86-64 BMI2 + ADX 256-bit multiplication and squaring.
// The including module supplies finish!(), which reduces the 512-bit
// product in registers a..h, returning the four low limbs a..d.
// Callers must check both CPU features before invoking either routine.

// Two independent carry chains accumulate the low and high halves
// of one row of the 4x4 product. Each row introduces one new limb.
macro_rules! row {
    ($offset:literal,$a:literal,$b:literal,$c:literal,$d:literal,$e:literal) => {
        concat!(
            "xor {k:e}, {k:e}\n",
            "mov rdx, ",
            $offset,
            "\n",
            "mulx {hi}, {lo}, [{y}]\n",
            "adcx ",
            $a,
            ", {lo}\n",
            "adox ",
            $b,
            ", {hi}\n",
            "mulx {hi}, {lo}, [{y}+8]\n",
            "adcx ",
            $b,
            ", {lo}\n",
            "adox ",
            $c,
            ", {hi}\n",
            "mulx {hi}, {lo}, [{y}+16]\n",
            "adcx ",
            $c,
            ", {lo}\n",
            "adox ",
            $d,
            ", {hi}\n",
            "mulx ",
            $e,
            ", {lo}, [{y}+24]\n",
            "adcx ",
            $d,
            ", {lo}\n",
            "adox ",
            $e,
            ", {k}\n",
            "adcx ",
            $e,
            ", {k}\n"
        )
    };
}

#[inline(always)]
unsafe fn wide_product(x: &[u64; 4], y: &[u64; 4]) -> [u64; 4] {
    let (a, b, c, d);
    // SAFETY: both inputs are readable four-limb arrays. All scratch
    // registers and flags are clobbered. No writes or stack access.
    unsafe {
        asm!(
            "mulx {b}, {a}, [{y}]",
            "mulx {c}, {lo}, [{y}+8]",
            "add {b}, {lo}",
            "mulx {d}, {lo}, [{y}+16]",
            "adc {c}, {lo}",
            "mulx {e}, {lo}, [{y}+24]",
            "adc {d}, {lo}",
            "adc {e}, 0",
            row!("{f}","{b}","{c}","{d}","{e}","{f}"),
            row!("{g}","{c}","{d}","{e}","{f}","{g}"),
            row!("{h}","{d}","{e}","{f}","{g}","{h}"),
            finish!(),
            y=in(reg) y.as_ptr(),
            a=out(reg)a,b=out(reg)b,c=out(reg)c,d=out(reg)d,
            e=out(reg)_,f=inout(reg)x[1]=>_,g=inout(reg)x[2]=>_,h=inout(reg)x[3]=>_,
            lo=out(reg)_,hi=out(reg)_,k=out(reg)_,inout("rdx")x[0]=>_,
            options(pure,readonly,nostack)
        )
    }
    [a, b, c, d]
}

#[inline(always)]
unsafe fn wide_square(x: &[u64; 4]) -> [u64; 4] {
    let (a, b, c, d);
    // SAFETY: BMI2 and ADX were checked by the dispatcher. Registers only.
    unsafe {
        asm!(
            // Cross terms in limbs 1..6. There are two overlapping
            // terms at weight three. Double, then add four diagonals.
            "mov rdx, {a}",
            "mulx {c}, {b}, {k}",
            "mulx {d}, {lo}, {y}",
            "add {c}, {lo}",
            "mulx {e}, {lo}, {h}",
            "adc {d}, {lo}",
            "adc {e}, 0",
            "mov rdx, {k}",
            "mulx {hi}, {lo}, {y}",
            "add {d}, {lo}",
            "mulx {f}, {lo}, {h}",
            "adc {e}, {hi}",
            "adc {f}, 0",
            "mov rdx, {y}",
            "mulx {g}, {hi}, {h}",
            "add {e}, {lo}",
            "adc {f}, {hi}",
            "adc {g}, 0",
            "xor {lo:e}, {lo:e}",
            "mov rdx, {a}",
            "mulx {hi}, {a}, {a}",
            "adcx {b}, {b}","adox {b}, {hi}",
            "mov rdx, {k}",
            "mulx {hi}, {lo}, {k}",
            "adcx {c}, {c}","adox {c}, {lo}",
            "adcx {d}, {d}","adox {d}, {hi}",
            "mov rdx, {y}",
            "mulx {hi}, {lo}, {y}",
            "adcx {e}, {e}","adox {e}, {lo}",
            "adcx {f}, {f}","adox {f}, {hi}",
            "mov rdx, {h}",
            "mulx {h}, {lo}, {h}",
            "adcx {g}, {g}","adox {g}, {lo}",
            "mov {k:e}, 0",
            "adcx {h}, {k}","adox {h}, {k}",
            finish!(),
            k=inout(reg)x[1]=>_,y=in(reg)x[2],
            a=inout(reg)x[0]=>a,b=out(reg)b,c=out(reg)c,d=out(reg)d,
            e=out(reg)_,f=out(reg)_,g=out(reg)_,h=inout(reg)x[3]=>_,
            lo=out(reg)_,hi=out(reg)_,out("rdx")_,
            options(pure,nomem,nostack)
        )
    }
    [a, b, c, d]
}
