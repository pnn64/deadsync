pub const EC_SYM_BITS: u32 = 8;
pub const EC_CODE_BITS: u32 = 32;
pub const EC_SYM_MAX: u32 = (1 << EC_SYM_BITS) - 1;
pub const EC_CODE_TOP: u32 = 1 << (EC_CODE_BITS - 1);
pub const EC_CODE_BOT: u32 = EC_CODE_TOP >> EC_SYM_BITS;
pub const EC_CODE_EXTRA: u32 = (EC_CODE_BITS - 2) % EC_SYM_BITS + 1;
pub const BITRES: i32 = 3;

/// [`RangeCoder::tell_frac`] without the call, for the two CELT sites that ask
/// for it inside a loop.
///
/// Crate-internal. It is a `macro_rules!` re-exported with `pub(crate) use`
/// rather than `#[macro_export]`, because `#[macro_export]` ignores module
/// privacy: it would place `tell_frac_inline!` at the crate root as public API
/// and freeze it there for the life of the major version, even though
/// `range_coder` is a private module and the macro expands to code naming
/// constants no external caller can reach.
macro_rules! tell_frac_inline {
    ($rc:expr) => {{
        static CORRECTION: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let nbits = $rc.nbits_total << $crate::range_coder::BITRES;
        let l = 32 - $rc.rng.leading_zeros() as i32;
        let r = $rc.rng >> (l - 16);
        let b = (r >> 12).wrapping_sub(8);

        // `r` is `rng` normalized to [0x8000, 0xFFFF], so `r >> 12` is in
        // [8, 15] and `b` is in [0, 7]. The mask says that to the compiler,
        // which drops the bounds check without a `get_unchecked` to audit.
        let b = b + (r > CORRECTION[(b & 7) as usize]) as u32;
        nbits - (l << 3) - b as i32
    }};
}
pub(crate) use tell_frac_inline;

const RCP_U32: [u64; 257] = {
    let mut t = [0u64; 257];
    let mut d = 2usize;
    while d <= 256 {
        t[d] = (((1u128 << 64) + d as u128 - 1) / d as u128) as u64;
        d += 1;
    }
    t
};

#[derive(Clone)]
pub struct RangeCoder<'a> {
    pub buf: &'a [u8],
    pub storage: u32,
    pub end_offs: u32,
    pub end_window: u32,
    pub nend_bits: i32,
    pub nbits_total: i32,
    pub offs: u32,
    pub rng: u32,
    pub val: u32,
    pub ext: u32,
    pub rem: i32,
    pub error: i32,
}

impl RangeCoder<'static> {}

impl<'a> RangeCoder<'a> {
    #[inline]
    pub fn new_decoder(data: &'a [u8]) -> Self {
        let storage = data.len() as u32;
        let mut rc = RangeCoder {
            buf: data,
            storage,
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: (EC_CODE_BITS + 1
                - ((EC_CODE_BITS - EC_CODE_EXTRA) / EC_SYM_BITS) * EC_SYM_BITS)
                as i32,
            offs: 0,
            rng: 1 << EC_CODE_EXTRA,
            val: 0,
            ext: 0,
            rem: 0,
            error: 0,
        };

        rc.rem = rc.read_byte() as i32;
        rc.val = rc
            .rng
            .wrapping_sub(1)
            .wrapping_sub(rc.rem as u32 >> (EC_SYM_BITS - EC_CODE_EXTRA));

        rc.normalize_decoder();
        rc
    }

    #[inline(always)]
    fn normalize_decoder(&mut self) {
        if self.rng <= EC_CODE_BOT {
            self.normalize_decoder_slow();
        }
    }

    /// Always-inlined normalization for `dec_unit_small` / `update`, where `rng`
    /// shrinks by `ft` and drops below `EC_CODE_BOT` on almost every symbol.
    #[inline(always)]
    fn normalize_decoder_inline(&mut self) {
        if self.rng == 0 {
            self.error = 1;
            self.rng = EC_CODE_BOT + 1;
            return;
        }
        while self.rng <= EC_CODE_BOT {
            self.nbits_total += EC_SYM_BITS as i32;
            self.rng <<= EC_SYM_BITS;

            let sym = self.rem;
            self.rem = self.read_byte() as i32;

            let combined_sym = ((sym << EC_SYM_BITS) | self.rem) >> (EC_SYM_BITS - EC_CODE_EXTRA);
            self.val = (self.val << EC_SYM_BITS).wrapping_add(EC_SYM_MAX & !combined_sym as u32)
                & (EC_CODE_TOP - 1);
        }
    }

    #[inline(never)]
    fn normalize_decoder_slow(&mut self) {
        self.normalize_decoder_inline();
    }

    #[inline(always)]
    fn read_byte(&mut self) -> u8 {
        if let Some(&b) = self.buf.get(self.offs as usize) {
            self.offs += 1;
            b
        } else {
            0
        }
    }

    #[inline(always)]
    pub fn enc_uint(&mut self, fl: u32, ft: u32) {
        if ft > 1 {
            let ft_minus_1 = ft - 1;
            let ftb = 32 - ft_minus_1.leading_zeros() as i32;
            if ftb > 8 {
                let s = ftb - 8;
                let fl_low = fl & ((1u32 << s) - 1);
                let fl = fl >> s;
                let ft = (ft_minus_1 >> s) + 1;
                self.encode(fl, fl.wrapping_add(1), ft);
                self.enc_bits(fl_low, s as u32);
            } else {
                self.encode(fl, fl.wrapping_add(1), ft);
            }
        }
    }

    #[inline(always)]
    fn dec_unit_small(&mut self, ft: u32) -> u32 {
        debug_assert!((2..=256).contains(&ft));
        let r = ((u128::from(self.rng) * u128::from(RCP_U32[ft as usize])) >> 64) as u32;
        let q = self.val / r;
        let fs = if q < ft - 1 {
            self.val %= r;
            self.rng = r;
            ft - 1 - q
        } else {
            let s = r.wrapping_mul(ft - 1);
            self.val = self.val.wrapping_sub(s);
            self.rng = self.rng.wrapping_sub(s);
            0
        };
        self.normalize_decoder_inline();
        fs
    }

    #[inline(always)]
    pub fn dec_uint(&mut self, ft: u32) -> u32 {
        if ft <= 1 {
            return 0;
        }
        let ft_minus_1 = ft - 1;
        let ftb = 32 - ft_minus_1.leading_zeros() as i32;
        let s = (ftb - 8).max(0) as u32;
        let ft_small = (ft_minus_1 >> s) + 1;
        let fs = self.dec_unit_small(ft_small);
        if s != 0 {
            (fs << s) | self.dec_bits(s)
        } else {
            fs
        }
    }

    #[inline(always)]
    pub fn enc_bits(&mut self, val: u32, bits: u32) {
        if bits == 0 {
            return;
        }
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        if (used as u32) + bits > EC_CODE_BITS {
            while used >= EC_SYM_BITS as i32 {
                self.write_byte_at_end((window & EC_SYM_MAX) as u8);
                window >>= EC_SYM_BITS;
                used -= EC_SYM_BITS as i32;
            }
        }
        window |= (val & ((1 << bits) - 1)) << used;
        used += bits as i32;
        self.end_window = window;
        self.nend_bits = used;
        self.nbits_total += bits as i32;
    }

    #[cold]
    #[inline(never)]
    fn refill_end_window_tail(&mut self) {
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        loop {
            let byte = if (self.end_offs as usize) < self.buf.len() {
                self.end_offs += 1;
                self.buf[self.buf.len() - self.end_offs as usize]
            } else {
                0
            };
            window |= (byte as u32) << used;
            used += 8;
            if used > 32 - 8 {
                break;
            }
        }
        self.end_window = window;
        self.nend_bits = used;
    }

    #[inline(always)]
    pub fn dec_bits(&mut self, bits: u32) -> u32 {
        if bits == 0 {
            return 0;
        }
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        if used < bits as i32 {
            let rem_bytes = self.buf.len().saturating_sub(self.end_offs as usize);
            if rem_bytes >= 4 && (0..=24).contains(&used) {
                let nbytes = ((32 - used) >> 3) as u32;
                // SAFETY: `rem_bytes >= 4` and `rem_bytes <= self.buf.len()`, so
                // `[rem_bytes - 4 .. rem_bytes]` is 4 valid bytes inside `self.buf`.
                let raw = unsafe {
                    let p = self.buf.as_ptr().add(rem_bytes - 4);
                    u32::from_be(p.cast::<u32>().read_unaligned())
                };
                let shift = 32 - (nbytes << 3);
                window |= (raw << shift) >> (shift - used as u32);
                self.end_offs += nbytes;
                used += (nbytes << 3) as i32;
            } else {
                self.refill_end_window_tail();
                window = self.end_window;
                used = self.nend_bits;
            }
        }
        let ret = window & ((1u32 << bits) - 1);
        self.end_window = window >> bits;
        self.nend_bits = used - bits as i32;
        self.nbits_total += bits as i32;
        ret
    }

    #[inline(always)]
    pub fn tell_frac(&self) -> i32 {
        static CORRECTION: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let nbits = self.nbits_total << BITRES;
        let l = 32 - self.rng.leading_zeros() as i32;
        let r = self.rng >> (l - 16);
        let b = (r >> 12).wrapping_sub(8);
        let b = b + (r > CORRECTION[(b & 7) as usize]) as u32;
        nbits - (l << 3) - b as i32
    }

    /// Integer bit count matching C's `ec_tell()`: `nbits_total - EC_ILOG(rng)`.
    #[inline(always)]
    pub fn tell(&self) -> i32 {
        self.nbits_total - (32 - self.rng.leading_zeros() as i32)
    }

    #[inline(always)]
    pub(crate) fn celt_udiv(n: u32, d: u32) -> u32 {
        debug_assert!(d > 0);
        if (2..=256).contains(&d) {
            ((u128::from(n) * u128::from(RCP_U32[d as usize])) >> 64) as u32
        } else if d == 1 {
            n
        } else {
            n / d
        }
    }

    #[inline(always)]
    pub fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
        debug_assert!(ft > 0, "encode: ft must be > 0");
        // A symbol outside the alphabet still encodes, but into a range no
        // decoder can map back, silently desynchronising the rest of the packet.
        debug_assert!(
            fl < fh && fh <= ft,
            "encode: symbol [{fl}, {fh}) outside alphabet {ft}"
        );
        let r = Self::celt_udiv(self.rng, ft);
        if fl > 0 {
            self.val = self
                .val
                .wrapping_add(self.rng.wrapping_sub(r.wrapping_mul(ft.wrapping_sub(fl))));
            self.rng = r.wrapping_mul(fh.wrapping_sub(fl));
        } else {
            self.rng = self.rng.wrapping_sub(r.wrapping_mul(ft.wrapping_sub(fh)));
        }
        self.normalize_encoder();
    }

    #[inline(always)]
    fn normalize_encoder(&mut self) {
        self.error = 1;
    }

    #[inline(always)]
    pub fn encode_bit_logp(&mut self, val: bool, logp: u32) {
        let s = self.rng >> logp;
        let r = self.rng.wrapping_sub(s);
        if val {
            self.val = self.val.wrapping_add(r);
            self.rng = s;
        } else {
            self.rng = r;
        }
        self.normalize_encoder();
    }

    #[inline(always)]
    pub fn decode_bit_logp(&mut self, logp: u32) -> bool {
        let s = self.rng >> logp;
        let ret = self.val < s;
        if !ret {
            self.val = self.val.wrapping_sub(s);
            self.rng = self.rng.wrapping_sub(s);
        } else {
            self.rng = s;
        }
        self.normalize_decoder();
        ret
    }

    #[inline(always)]
    pub fn decode_icdf(&mut self, icdf: &[u8], ftb: u32) -> i32 {
        let mut s = self.rng;
        let d = self.val;
        let r = s >> ftb;
        let mut ret = 0i32;
        let mut t = s;

        for &entry in icdf {
            t = s;
            s = r.wrapping_mul(entry as u32);
            if d >= s {
                break;
            }
            ret += 1;
        }

        self.val = d.wrapping_sub(s);
        self.rng = t.wrapping_sub(s);
        self.normalize_decoder();
        ret
    }

    /// Specialized `decode_icdf(&[p0, 0], 8)` for binary SILK signs and LSBs.
    #[inline(always)]
    pub fn decode_icdf_2_ftb8(&mut self, p0: u8) -> i32 {
        let s0 = self.rng;
        let d = self.val;
        let s1 = (s0 >> 8).wrapping_mul(p0 as u32);
        let ret = if d >= s1 {
            self.val = d.wrapping_sub(s1);
            self.rng = s0.wrapping_sub(s1);
            0
        } else {
            self.rng = s1;
            1
        };
        self.normalize_decoder();
        ret
    }

    #[inline(always)]
    pub fn decode_bin(&mut self, bits: u32) -> u32 {
        let ft = 1u32 << bits;
        let r = self.rng >> bits;
        self.ext = r;
        let s = self.val / r;
        ft - ft.min(s.wrapping_add(1))
    }

    #[inline(always)]
    pub fn decode(&mut self, ft: u32) -> u32 {
        let r = Self::celt_udiv(self.rng, ft);
        self.ext = r;
        let s = self.val / r;
        ft - ft.min(s.wrapping_add(1))
    }

    #[inline(always)]
    pub fn update(&mut self, fl: u32, fh: u32, ft: u32) {
        let s = self.ext.wrapping_mul(ft.wrapping_sub(fh));
        self.val = self.val.wrapping_sub(s);
        self.rng = if fl > 0 {
            self.ext.wrapping_mul(fh.wrapping_sub(fl))
        } else {
            self.rng.wrapping_sub(s)
        };
        self.normalize_decoder_inline();
    }

    fn laplace_get_freq1(&self, fs0: u32, decay: i32) -> u32 {
        let ft = 32768 - (2 * 16) - fs0;
        ((ft as i32 * (16384 - decay)) >> 15) as u32
    }

    #[inline]
    pub fn laplace_decode(&mut self, fs: u32, decay: i32) -> i32 {
        let fm = self.decode_bin(15);
        let mut fl = 0;
        let mut fs_val = fs;
        let mut val = 0;

        if fm >= fs_val {
            val += 1;
            fl = fs_val;
            fs_val = self.laplace_get_freq1(fs_val, decay) + 1;

            while fs_val > 1 && fm >= fl + 2 * fs_val {
                fs_val *= 2;
                fl += fs_val;
                fs_val = (((fs_val as i32 - 2) * decay) >> 15) as u32 + 1;
                val += 1;
            }

            if fs_val <= 1 {
                let di = (fm - fl) >> 1;
                val += di as i32;
                fl += 2 * di;
            }

            if fm < fl + fs_val {
                val = -val;
            } else {
                fl += fs_val;
            }
        }

        self.update(fl, fl.wrapping_add(fs_val.min(32768 - fl)), 1 << 15);
        val
    }

    #[inline(always)]
    fn write_byte_at_end(&mut self, _value: u8) {
        self.error = 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_reciprocal_division_matches_u32_div() {
        for d in 1..=256u32 {
            let samples = [
                0u32,
                1,
                d.saturating_sub(1),
                d,
                d + 1,
                1 << 23,
                (1 << 23) + d - 1,
                1 << 31,
                u32::MAX - d,
                u32::MAX - 1,
                u32::MAX,
            ];
            for n in samples {
                assert_eq!(RangeCoder::celt_udiv(n, d), n / d, "n={n} d={d}");
            }
        }
    }
}
