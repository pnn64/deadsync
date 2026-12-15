// Poly1305 in radix 2^64. Clamping clears the low two bits of r1,
// so r1 * 2^128 reduces exactly to r1/4 * 5 modulo 2^130-5.
pub(super) struct Poly {
    pub(super) r0: u64,
    pub(super) r1: u64,
    pub(super) folded: u64,
    pad: u128,
    pub(super) h: u128,
    pub(super) high: u64,
}

impl Poly {
    pub(super) fn new(block: &[u8; 64]) -> Self {
        let r0 = u64::from_le_bytes(block[..8].try_into().unwrap()) & 0x0fff_fffc_0fff_ffff;
        let r1 = u64::from_le_bytes(block[8..16].try_into().unwrap()) & 0x0fff_fffc_0fff_fffc;
        let pad = u128::from_le_bytes(block[16..32].try_into().unwrap());
        Self {
            r0,
            r1,
            folded: r1 / 4 * 5,
            pad,
            h: 0,
            high: 0,
        }
    }

    // On i686 use native 32 x 32 -> 64 products. Clamping clears
    // bits 0 and 1 of every r word except the least significant.
    #[cfg(target_arch = "x86")]
    #[inline(always)]
    pub(super) fn block(&mut self, bytes: &[u8; 16]) {
        let (sum, carry) = self.h.overflowing_add(u128::from_le_bytes(*bytes));
        let a = sum as u32;
        let b = (sum >> 32) as u32;
        let c = (sum >> 64) as u32;
        let d = (sum >> 96) as u32;
        let e = self.high as u32 + 1 + carry as u32;
        let p = self.r0 as u32;
        let q = (self.r0 >> 32) as u32;
        let r = self.r1 as u32;
        let s = (self.r1 >> 32) as u32;
        let t = (q >> 2) * 5;
        let u = self.folded as u32;
        let v = (self.folded >> 32) as u32;
        // The clamped factors are below 2^28, the folded factors
        // below 2^29, and e <= 6. Every column fits in a u64.
        let m = |x: u32, y: u32| u64::from(x) * u64::from(y);
        let x = m(a, p) + m(b, v) + m(c, u) + m(d, t);
        let y = m(a, q) + m(b, p) + m(c, v) + m(d, u) + m(e, t) + (x >> 32);
        let z = m(a, r) + m(b, q) + m(c, p) + m(d, v) + m(e, u) + (y >> 32);
        let w = m(a, s) + m(b, r) + m(c, q) + m(d, p) + m(e, v) + (z >> 32);
        let top = m(e, p) + (w >> 32);
        let low = u128::from(x as u32)
            | (u128::from(y as u32) << 32)
            | (u128::from(z as u32) << 64)
            | (u128::from(w) << 96);
        let (h, carry) = low.overflowing_add(u128::from((top >> 2) * 5));
        self.h = h;
        self.high = (top & 3) + carry as u64;
    }

    #[cfg(not(target_arch = "x86"))]
    #[inline(always)]
    pub(super) fn block(&mut self, bytes: &[u8; 16]) {
        let (sum, carry) = self.h.overflowing_add(u128::from_le_bytes(*bytes));
        let a = sum as u64;
        let b = (sum >> 64) as u64;
        let c = self.high + 1 + carry as u64;
        let mul = |x: u64, y: u64| (x as u128) * (y as u128);
        // r0,r1 < 2^60, folded < 2^61 and c <= 6 after the
        // previous partial reduction. Each wide sum fits in 128 bits.
        let lo = mul(a, self.r0) + mul(b, self.folded);
        let mid = mul(a, self.r1) + mul(b, self.r0) + (lo >> 64) + mul(c, self.folded);
        // top < 8 * 2^60, so (top >> 2) * 5 also fits in u64.
        let top = (mid >> 64) as u64 + c * self.r0;
        let (h, carry) =
            ((lo as u64 as u128) | (mid << 64)).overflowing_add(((top >> 2) * 5) as u128);
        self.h = h;
        self.high = (top & 3) + carry as u64;
    }

    #[inline(always)]
    pub(super) fn update(&mut self, data: &[u8]) {
        let (blocks, tail) = data.as_chunks::<16>();
        for b in blocks {
            self.block(b);
        }
        if !tail.is_empty() {
            let mut last = [0; 16];
            last[..tail.len()].copy_from_slice(tail);
            self.block(&last);
        }
    }

    pub(super) fn finish(mut self, aad_len: usize, n: usize) -> [u8; 16] {
        self.block(&((aad_len as u128) | ((n as u128) << 64)).to_le_bytes());
        // h < 2p. If h+5 crosses bit 130, keep the low bits of h+5.
        let (_, carry) = self.h.overflowing_add(5);
        let adjust = ((self.high + carry as u64) >> 2) * 5;
        self.h
            .wrapping_add(adjust as u128)
            .wrapping_add(self.pad)
            .to_le_bytes()
    }
}
