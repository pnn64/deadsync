//! 384-bit product with separate Montgomery reduction.
use super::Words;
use core::arch::asm;

// Add a row of six partial products. CF accumulates the low halves,
// OF the high halves. Spill the completed low word before rotating.
#[rustfmt::skip]
macro_rules! row {
    ($i:literal,$a:literal,$b:literal,$c:literal,$d:literal,$e:literal,$f:literal,$g:literal) => {
        concat!(
            "mov rdx,[{x}+", $i, "]\n",
            "xor ",$g,",",$g,"\n",
            "mulx {hi},{lo},[{y}]\n",
            "adcx ",$a,",{lo}\n","adox ",$b,",{hi}\n",
            "mulx {hi},{lo},[{y}+8]\n",
            "adcx ",$b,",{lo}\n","adox ",$c,",{hi}\n",
            "mulx {hi},{lo},[{y}+16]\n",
            "adcx ",$c,",{lo}\n","adox ",$d,",{hi}\n",
            "mulx {hi},{lo},[{y}+24]\n",
            "adcx ",$d,",{lo}\n","adox ",$e,",{hi}\n",
            "mulx {hi},{lo},[{y}+32]\n",
            "adcx ",$e,",{lo}\n","adox ",$f,",{hi}\n",
            "mulx {hi},{lo},[{y}+40]\n",
            "adcx ",$f,",{lo}\n","adox ",$g,",{hi}\n",
            "adc ",$g,",0\n","mov [{p}+",$i,"],",$a,"\n"
        )
    }
}
// Write B=2^64, S=2^32, delta=B^6-p=1-S+B*S+B^2. Given the low
// word a, form m=a+(a<<32) mod B with carry c and D=floor(m/S).
// Then m*delta = a+B*((a<<32 mod B)-D-c)+B^2*(m+D).
// Subtract the three upper words and keep m in the vacated register.
// RORX and MOV preserve c for SBB. Borrow in the middle coefficient
// implies D>0, so m+D-borrow can be formed with one final carry.
#[rustfmt::skip]
macro_rules! fold{
    ($a:literal,$b:literal,$c:literal,$d:literal,$($tail:literal),*)=>{
        concat!(
            "mov {lo},",$a,"\n","shl {lo},32\n","add ",$a,",{lo}\n",
            "rorx {hi},",$a,",32\n","mov {hi:e},{hi:e}\n",
            "sbb {lo},{hi}\n","sbb rdx,rdx\n","add rdx,{hi}\n","add rdx,",$a,"\n",
            "mov {hi:e},0\n","adc {hi},0\n",
            "sub ",$b,",{lo}\n","sbb ",$c,",rdx\n","sbb ",$d,",{hi}\n",
            $("sbb ",$tail,",0\n",)*
        )
    }
}
#[inline(always)]
unsafe fn reduce(z: &Words, upper: Words) -> (Words, u64) {
    let [mut a, mut b, mut c, mut d, mut e, mut f] = *z;
    let (g, h, i): (u64, u64, u64);
    // SAFETY: the caller checked BMI2. Each fold uses only registers.
    unsafe {
        asm!(
            "xor {g:e},{g:e}","xor {h:e},{h:e}","xor {i:e},{i:e}",
            fold!("{a}","{b}","{c}","{d}","{e}","{f}","{g}","{h}","{i}"),
            fold!("{b}","{c}","{d}","{e}","{f}","{g}","{h}","{i}"),
            fold!("{c}","{d}","{e}","{f}","{g}","{h}","{i}"),
            fold!("{d}","{e}","{f}","{g}","{h}","{i}"),
            fold!("{e}","{f}","{g}","{h}","{i}"),
            fold!("{f}","{g}","{h}","{i}",),
            a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,e=inout(reg)e,f=inout(reg)f,
            g=out(reg)g,h=out(reg)h,i=out(reg)i,
            lo=out(reg)_,hi=out(reg)_,out("rdx")_,
            options(pure,nomem,nostack)
        )
    };
    // M is the six collected multipliers. The signed difference
    // (z-M*delta)/B^6 fits in three limbs. Adding M gives a value in
    // [0,B^6), so only the addition of the upper product can carry.
    let sign = ((i as i64) >> 63) as u64;
    let (low, _) = super::plus([a, b, c, d, e, f], [g, h, i, sign, sign, sign]);
    let (res, high) = super::plus(low, upper);
    (res, high as u64)
}
#[inline(always)]
pub(super) unsafe fn product(x: &Words, y: &Words) -> (Words, u64) {
    let mut low = [0u64; 6];
    let (a, b, c, d, e, g);
    // SAFETY: the dispatcher checked BMI2 and ADX. The six written low
    // words cannot alias either input. All remaining outputs are registers.
    unsafe {
        asm!(
            "xor {a:e},{a:e}","xor {b:e},{b:e}","xor {c:e},{c:e}",
            "xor {d:e},{d:e}","xor {e:e},{e:e}","xor {f:e},{f:e}",
            row!(0,"{a}","{b}","{c}","{d}","{e}","{f}","{g}"),
            row!(8,"{b}","{c}","{d}","{e}","{f}","{g}","{a}"),
            row!(16,"{c}","{d}","{e}","{f}","{g}","{a}","{b}"),
            row!(24,"{d}","{e}","{f}","{g}","{a}","{b}","{c}"),
            row!(32,"{e}","{f}","{g}","{a}","{b}","{c}","{d}"),
            row!(40,"{f}","{g}","{a}","{b}","{c}","{d}","{e}"),
            x=in(reg)x.as_ptr(),y=in(reg)y.as_ptr(),p=in(reg)low.as_mut_ptr(),
            a=out(reg)a,b=out(reg)b,c=out(reg)c,d=out(reg)d,
            e=out(reg)e,f=out(reg)_,g=out(reg)g,
            lo=out(reg)_,hi=out(reg)_,out("rdx")_,
            options(nostack)
        )
    };
    // SAFETY: same runtime feature checks as the product.
    unsafe { reduce(&low, [g, a, b, c, d, e]) }
}

#[inline(always)]
pub(super) unsafe fn square(x: &Words) -> (Words, u64) {
    let mut low = [0u64; 6];
    let (a, b, g, h, i, j);
    // SAFETY: x and low are distinct six-word arrays. BMI2 and ADX were
    // checked by the dispatcher. Temporarily spill columns one and two.
    unsafe {
        asm!(
            "mov rdx,[{x}]",
            "mulx {hi},{lo},[{x}+8]",
            "mov [{p}+8],{lo}", "mulx {e},{lo},[{x}+16]","add {hi},{lo}",
            "mulx {f},{lo},[{x}+24]","adc {e},{lo}",
            "mulx {g},{lo},[{x}+32]","adc {f},{lo}",
            "mulx {h},{lo},[{x}+40]","adc {g},{lo}","adc {h},0",
            "mov [{p}+16],{hi}",
            "mov rdx,[{x}+8]","xor {i:e},{i:e}",
            "mulx {hi},{lo},[{x}+16]","adcx {e},{lo}","adox {f},{hi}",
            "mulx {hi},{lo},[{x}+24]","adcx {f},{lo}","adox {g},{hi}",
            "mulx {hi},{lo},[{x}+32]","adcx {g},{lo}","adox {h},{hi}",
            "mulx {hi},{lo},[{x}+40]","adcx {h},{lo}","adox {i},{hi}","adc {i},0",
            "mov rdx,[{x}+16]","xor {j:e},{j:e}",
            "mulx {hi},{lo},[{x}+24]","adcx {g},{lo}","adox {h},{hi}",
            "mulx {hi},{lo},[{x}+32]","adcx {h},{lo}","adox {i},{hi}",
            "mulx {hi},{lo},[{x}+40]","adcx {i},{lo}","adox {j},{hi}","adc {j},0",
            "mov rdx,[{x}+24]","xor {a:e},{a:e}",
            "mulx {hi},{lo},[{x}+32]","adcx {i},{lo}","adox {j},{hi}",
            "mulx {hi},{lo},[{x}+40]","adcx {j},{lo}","adox {a},{hi}","adc {a},0",
            "mov rdx,[{x}+32]","mulx {b},{lo},[{x}+40]",
            "add {a},{lo}","adc {b},0",
            // Double the cross terms in CF and add the diagonals in OF.
            "mov rdx,[{x}]","xor {lo:e},{lo:e}","mulx {hi},{lo},rdx",
            "mov [{p}],{lo}","mov {lo},[{p}+8]",
            "adcx {lo},{lo}","adox {lo},{hi}","mov [{p}+8],{lo}",
            "mov rdx,[{x}+8]","mulx {hi},{lo},rdx","mov rdx,[{p}+16]",
            "adcx rdx,rdx","adox rdx,{lo}","mov [{p}+16],rdx",
            "adcx {e},{e}","adox {e},{hi}","mov [{p}+24],{e}",
            "mov rdx,[{x}+16]","mulx {hi},{lo},rdx",
            "adcx {f},{f}","adox {f},{lo}","mov [{p}+32],{f}",
            "adcx {g},{g}","adox {g},{hi}","mov [{p}+40],{g}",
            "mov rdx,[{x}+24]","mulx {hi},{lo},rdx",
            "adcx {h},{h}","adox {h},{lo}","adcx {i},{i}","adox {i},{hi}",
            "mov rdx,[{x}+32]","mulx {hi},{lo},rdx",
            "adcx {j},{j}","adox {j},{lo}","adcx {a},{a}","adox {a},{hi}",
            "mov rdx,[{x}+40]","mulx {g},{lo},rdx","mov {hi:e},0",
            "adcx {b},{b}","adox {b},{lo}","adcx {g},{hi}","adox {g},{hi}",
            x=in(reg)x.as_ptr(),p=in(reg)low.as_mut_ptr(),
            e=out(reg)_,f=out(reg)_,g=out(reg)g,h=out(reg)h,
            i=out(reg)i,j=out(reg)j,a=out(reg)a,b=out(reg)b,
            lo=out(reg)_,hi=out(reg)_,out("rdx")_,
            options(nostack)
        )
    };
    // SAFETY: same runtime feature checks as the product.
    unsafe { reduce(&low, [h, i, j, a, b, g]) }
}

// The sum or Montgomery result is less than 2p. Subtract the entire
// seven-word modulus once and select the input if that borrowed.
#[inline(always)]
pub(super) fn canonical(x: &Words, top: u64) -> Words {
    let [mut a, mut b, mut c, mut d, mut e, mut f] = *x;
    // SAFETY: the cmovs read the six original limbs, regardless of CF.
    unsafe {
        asm!(
            "mov {q:e},0xffffffff",
            "sub {a},{q}","not {q}","sbb {b},{q}","sbb {c},-2",
            "sbb {d},-1","sbb {e},-1","sbb {f},-1","sbb {t},0",
            "cmovc {a},[{x}]","cmovc {b},[{x}+8]","cmovc {c},[{x}+16]",
            "cmovc {d},[{x}+24]","cmovc {e},[{x}+32]","cmovc {f},[{x}+40]",
            x=in(reg)x.as_ptr(),t=inout(reg)top=>_,q=out(reg)_,
            a=inout(reg)a,b=inout(reg)b,c=inout(reg)c,d=inout(reg)d,e=inout(reg)e,f=inout(reg)f,
            options(pure,readonly,nostack)
        )
    };
    [a, b, c, d, e, f]
}
