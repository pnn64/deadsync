//! Public RSA verification. Variable-time arithmetic, never for private keys.
const MAX: usize = 128; // 8192 bits, little-endian 64-bit limbs

fn import(bytes: &[u8], out: &mut [u64]) {
    for (word, part) in out.iter_mut().zip(bytes.rchunks(8)) {
        let mut b = [0; 8];
        b[8 - part.len()..].copy_from_slice(part);
        *word = u64::from_be_bytes(b);
    }
}

fn shift_left(a: &mut [u64], n: u32) {
    let mut carry = 0;
    for w in a {
        let next = *w >> (64 - n);
        *w = (*w << n) | carry;
        carry = next;
    }
}

fn subtract(a: &mut [u64], b: &[u64]) -> bool {
    let mut borrow = false;
    for (dst, &v) in a.iter_mut().zip(b) {
        (*dst, borrow) = dst.borrowing_sub(v, borrow);
    }
    borrow
}

// Replace x by xR mod m, R=2^(64L). Divide one limb at a time.
// Normalize both operands so the leading-limb quotient is at most two
// too high. Adding q*(R-m) to the low limbs subtracts q*m modulo R.
fn to_mont<const FAST: bool, const N: usize>(x: &mut [u64], m: &[u64]) {
    let l = x.len();
    let shift = m[l - 1].leading_zeros();
    let mut neg = [0; MAX];
    let neg = &mut neg[..l];
    neg.copy_from_slice(m);
    if shift != 0 {
        shift_left(neg, shift);
        shift_left(x, shift);
    }
    let high = neg[l - 1];
    let mut borrow = false;
    for w in &mut *neg {
        (*w, borrow) = 0u64.borrowing_sub(*w, borrow);
    }
    for _ in 0..l {
        let top = x[l - 1];
        let q = if top == high {
            u64::MAX
        } else {
            (((top as u128) << 64 | x[l - 2] as u128) / high as u128) as u64
        };
        x.copy_within(..l - 1, 1);
        x[0] = 0;
        let carry = addmul::<FAST, N>(x, neg, q);
        let mut rem = top.wrapping_sub(q).wrapping_add(carry);
        while rem != 0 {
            let borrow = subtract(x, neg);
            rem = rem.wrapping_add(u64::from(!borrow));
        }
    }
    if shift != 0 {
        let mut carry = 0;
        for w in x.iter_mut().rev() {
            let next = *w << (64 - shift);
            *w = (*w >> shift) | carry;
            carry = next;
        }
    }
}

#[inline(always)]
fn addmul<const FAST: bool, const N: usize>(dst: &mut [u64], src: &[u64], word: u64) -> u64 {
    assert_eq!(dst.len(), src.len());
    let mut carry = 0;
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0;
    #[cfg(target_arch = "x86_64")]
    let mut start = 0;
    #[cfg(target_arch = "x86_64")]
    if FAST && src.len() >= 8 {
        if N != 0 {
            assert_eq!(N, src.len());
        }
        let chunks = src.len() / 8;
        start = chunks * 8;
        // SAFETY: recover dispatches only on BMI2+ADX. Both slices have
        // equal length. For fixed N, emit the entire row once. Otherwise
        // process chunks of eight, leaving the remainder to Rust below.
        // MULX preserves CF and OF so ADCX and ADOX accumulate the
        // product and the previous row on independent carry chains.
        unsafe {
            core::arch::asm!(
                "xor {zero:e},{zero:e}",
                "xor {a:e},{a:e}",
                "2:",
                ".set rsa_off,0",
                ".rept {pairs}",
                "mulx {b},{lo},[{src}+rsa_off]",
                "adcx {a},{lo}",
                "adox {a},[{dst}+rsa_off]",
                "mov [{dst}+rsa_off],{a}",
                "mulx {a},{lo},[{src}+rsa_off+8]",
                "adcx {b},{lo}",
                "adox {b},[{dst}+rsa_off+8]",
                "mov [{dst}+rsa_off+8],{b}",
                ".set rsa_off,rsa_off+16",
                ".endr",
                ".if {width} == 0",
                "lea {src},[{src}+64]",
                "lea {dst},[{dst}+64]",
                "lea rcx,[rcx-1]",
                "jrcxz 3f",
                "jmp 2b",
                "3:",
                ".endif",
                "adcx {a},{zero}",
                "adox {a},{zero}",
                src=inout(reg) src.as_ptr()=>_, dst=inout(reg) dst.as_mut_ptr()=>_,
                inout("rcx") chunks=>_, in("rdx") word, a=out(reg) carry,
                width=const N, pairs=const if N==0{4}else{N/2},
                b=out(reg) _,lo=out(reg) _,zero=out(reg) _, options(nostack)
            );
        }
    }
    for (out, &x) in dst[start..].iter_mut().zip(&src[start..]) {
        let wide = x as u128 * word as u128 + *out as u128 + carry as u128;
        *out = wide as u64;
        carry = (wide >> 64) as u64;
    }
    carry
}

fn square<const FAST: bool, const N: usize>(x: &[u64], t: &mut [u64]) {
    let n = x.len();
    t.fill(0);
    // Each cross product occurs twice. Accumulate the upper triangle
    // once, then double it and add the diagonal in one pass.
    for i in 0..n - 1 {
        t[n + i] = addmul::<FAST, 0>(&mut t[2 * i + 1..n + i], &x[i + 1..], x[i]);
    }
    #[cfg(target_arch = "x86_64")]
    if FAST && N != 0 {
        assert_eq!(N, n);
        assert_eq!(t.len(), 2 * N);
        // SAFETY: same dispatch and fixed bounds as addmul. Each
        // diagonal is x[i]^2 + t[2i..2i+2] twice, including both carries.
        unsafe {
            core::arch::asm!(
                "xor edx,edx",
                ".set rsa_off,0",
                ".rept {n}",
                "mov rdx,[{x}+rsa_off]",
                "mulx {hi},{lo},rdx",
                "mov {a},[{t}+2*rsa_off]",
                "mov {b},[{t}+2*rsa_off+8]",
                "adcx {lo},{a}",
                "adox {lo},{a}",
                "adcx {hi},{b}",
                "adox {hi},{b}",
                "mov [{t}+2*rsa_off],{lo}",
                "mov [{t}+2*rsa_off+8],{hi}",
                ".set rsa_off,rsa_off+8",
                ".endr",
                n=const N,x=in(reg) x.as_ptr(),t=in(reg)t.as_mut_ptr(),
                out("rdx") _,hi=out(reg) _,lo=out(reg) _,a=out(reg) _,b=out(reg) _,
                options(nostack)
            );
        }
        return;
    }
    let mut carry = 0u128;
    for (pair, &v) in t.as_chunks_mut::<2>().0.iter_mut().zip(x) {
        let diag = v as u128 * v as u128;
        let lo = (pair[0] as u128) * 2 + (diag as u64) as u128 + carry;
        pair[0] = lo as u64;
        let hi = (pair[1] as u128) * 2 + (diag >> 64) + (lo >> 64);
        pair[1] = hi as u64;
        carry = hi >> 64;
    }
}

fn product<const FAST: bool, const N: usize>(x: &[u64], y: &[u64], t: &mut [u64]) {
    let n = x.len();
    t[..n].fill(0);
    for (i, &word) in x.iter().enumerate() {
        t[n + i] = addmul::<FAST, N>(&mut t[i..n + i], y, word);
    }
}

// One cancelled limb per iteration. Save each carry in the vacated
// limb so the high half can be added in a single carry chain at the end.
fn reduce<const FAST: bool, const N: usize>(
    t: &mut [u64],
    m: &[u64],
    factor: u64,
    out: &mut [u64],
) {
    let n = if N == 0 { m.len() } else { N };
    for i in 0..n {
        let q = t[i].wrapping_mul(factor);
        t[i] = addmul::<FAST, N>(&mut t[i..i + n], m, q);
    }
    let mut carry = false;
    for i in 0..n {
        (out[i], carry) = t[i + n].carrying_add(t[i], carry);
    }
    if carry || out.iter().rev().ge(m.iter().rev()) {
        subtract(out, m);
    }
}

fn power<const FAST: bool, const N: usize>(m: &[u64], e: u64, signature: &[u64], out: &mut [u64]) {
    let n = m.len();
    // Newton iteration doubles the number of correct inverse bits each round.
    let mut inv = 1u64;
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(inv)));
    }
    let factor = inv.wrapping_neg();
    let mut scratch = [0; MAX * 2];
    let t = &mut scratch[..2 * n];
    out.copy_from_slice(signature);
    to_mont::<FAST, N>(out, m);
    let mut base = [0; MAX];
    let base = &mut base[..n];
    base.copy_from_slice(out);
    for bit in (0..e.ilog2()).rev() {
        square::<FAST, N>(out, t);
        reduce::<FAST, N>(t, m, factor, out);
        if e >> bit & 1 != 0 {
            // e is odd. Using the ordinary signature for the low bit
            // converts the result out of Montgomery form at no extra cost.
            product::<FAST, N>(out, if bit == 0 { signature } else { base }, t);
            reduce::<FAST, N>(t, m, factor, out);
        }
    }
}

pub(super) fn recover(modulus: &[u8], e: u64, signature: &[u8], block: &mut [u8]) {
    let n = modulus.len().div_ceil(8);
    let mut m = [0; MAX];
    let mut x = [0; MAX];
    let mut y = [0; MAX];
    let (m, x, y) = (&mut m[..n], &mut x[..n], &mut y[..n]);
    import(modulus, m);
    import(signature, x);
    #[cfg(target_arch = "x86_64")]
    let fast = std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("adx");
    #[cfg(not(target_arch = "x86_64"))]
    let fast = false;
    // Fully unroll fixed-width rows for common key sizes. N=0 selects
    // variable-width rows, including nonstandard bit lengths.
    if fast {
        match n {
            32 => power::<true, 32>(m, e, x, y),
            48 => power::<true, 48>(m, e, x, y),
            64 => power::<true, 64>(m, e, x, y),
            _ => power::<true, 0>(m, e, x, y),
        }
    } else {
        power::<false, 0>(m, e, x, y);
    }
    for (dst, word) in block.rchunks_mut(8).zip(y) {
        dst.copy_from_slice(&word.to_be_bytes()[8 - dst.len()..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_hash::Sha256;

    #[test]
    fn public_exponents() {
        // Independent expected SHA-256 of pow(signature, e, modulus)
        // in Python, encoded to exactly the modulus byte width.
        for (bits, e, expected) in [
            (
                2048usize,
                3u64,
                [
                    0xe14f696b6c986803efaf7749c6563490u128,
                    0x07cab96fafce471d1c56f66eb55e3e2b,
                ],
            ),
            (
                2049usize,
                65537u64,
                [
                    0x0e06222b2cad99fdf5d7fa22d4040021u128,
                    0x60ad6d6d1a8708355ee1410a00603ceb,
                ],
            ),
            (
                2081usize,
                17u64,
                [
                    0x97e6f0e059a492aaf39760f6d94f2247u128,
                    0x4108800a3c99e991a23798e6764346a2,
                ],
            ),
            (
                2111usize,
                8589934591u64,
                [
                    0x69c8fa86592fc31cc61313cbc18ca494u128,
                    0x7a1d5910b025d0729f05074e29fcf08d,
                ],
            ),
            (
                3072usize,
                65537u64,
                [
                    0x0650b8c91c53c17d883811f5d539265bu128,
                    0x9cc2356d974f233d6fc1ef5add4693a0,
                ],
            ),
            (
                4096usize,
                65537u64,
                [
                    0x781a47b57ac81952d4e047bd73a73044u128,
                    0x5279dc49b89bb2622caf6430fc8d05a8,
                ],
            ),
            (
                8192usize,
                65537u64,
                [
                    0x02741ce181d9bc43123cd105a3178a9du128,
                    0x3c428f192b175c896e4026ddd0e6b7d7,
                ],
            ),
        ] {
            let len = bits.div_ceil(8);
            let mut m: Vec<_> = (0..len).map(|i| (i * 73 + 151) as u8).collect();
            m[len - 1] |= 1;
            m[0] = (m[0] | 128) >> (8 * len - bits);
            let mut x: Vec<_> = (0..len).map(|i| (i * 41 + 89) as u8).collect();
            x[0] = m[0] - 1;
            let mut y = vec![0; len];
            recover(&m, e, &x, &mut y);
            assert_eq!(
                Sha256::digest(&y),
                expected.map(u128::to_be_bytes).as_flattened(),
                "{bits}"
            );
            let n = len.div_ceil(8);
            let mut modulus = vec![0; n];
            let mut signature = vec![0; n];
            let mut actual = vec![0; n];
            let mut portable = vec![0; n];
            import(&m, &mut modulus);
            import(&x, &mut signature);
            import(&y, &mut actual);
            power::<false, 0>(&modulus, e, &signature, &mut portable);
            assert_eq!(actual, portable);
            // The largest permitted input is -1 modulo m.
            x.copy_from_slice(&m);
            x[len - 1] -= 1;
            recover(&m, e, &x, &mut y);
            assert_eq!(x, y);
        }
    }
}
