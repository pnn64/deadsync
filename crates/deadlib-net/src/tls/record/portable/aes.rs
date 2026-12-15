//! AES-GCM for the TLS record layer, with ARMv8 crypto dispatch.
use super::super::{Cipher, field, sbox};

pub struct Key<const K: usize> {
    rounds: [u128; 15],
    h: u128,
    #[cfg(target_arch = "aarch64")]
    powers: [u128; 4],
}

impl<const K: usize> Drop for Key<K> {
    fn drop(&mut self) {
        // SAFETY: the initialized key belongs exclusively to this object.
        unsafe {
            core::ptr::write_volatile(&mut self.rounds, [0; 15]);
            core::ptr::write_volatile(&mut self.h, 0);
            #[cfg(target_arch = "aarch64")]
            core::ptr::write_volatile(&mut self.powers, [0; 4]);
        }
    }
}

impl<const K: usize> Cipher for Key<K> {
    const EXPLICIT_NONCE: bool = true;
    const MAX_RECORDS: u64 = 1 << 24;
    fn new(key: &[u8]) -> Option<Self> {
        Self::new(key.try_into().ok()?)
    }

    fn seal(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> [u8; 16] {
        data[..input.len()].copy_from_slice(input);
        self.apply::<false>(nonce, aad, aad_len, data)
    }
    fn open(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
        tag: &[u8; 16],
    ) -> bool {
        super::authenticate(self.apply::<true>(nonce, aad, aad_len, data), tag, data)
    }
}

impl<const K: usize> Key<K> {
    const LAST: usize = if K == 16 { 10 } else { 14 };
    pub(in super::super) fn new(bytes: &[u8; K]) -> Option<Self> {
        if !matches!(K, 16 | 32) {
            return None;
        }
        let mut words = [0; 60];
        field::schedule(bytes, &mut words);
        let mut rounds = [0; 15];
        for (r, w) in rounds.iter_mut().zip(words.as_chunks::<4>().0) {
            for (j, &v) in w.iter().enumerate() {
                *r |= (v as u128) << (32 * j);
            }
        }
        // SAFETY: the temporary schedule has been fully consumed.
        unsafe {
            core::ptr::write_volatile(&mut words, [0; 60]);
        }
        let mut key = Self {
            rounds,
            h: 0,
            #[cfg(target_arch = "aarch64")]
            powers: [0; 4],
        };
        #[cfg(target_arch = "aarch64")]
        if accelerated() {
            // SAFETY: runtime detection includes AES and PMULL.
            unsafe {
                key.h = shift_hash(super::arm::hash_key::<K>(&key.rounds));
                key.powers = super::arm::powers(key.h);
            }
            return Some(key);
        }
        let h = key.encrypt([0; 8])[0].swap_bytes();
        // Same reflected Montgomery representation as the x86 backend.
        key.h = shift_hash(h);
        Some(key)
    }

    fn encrypt(&self, input: [u128; 8]) -> [u128; 8] {
        let mut q = transpose(input.map(|x| x ^ self.rounds[0]));
        for (i, &rk) in self.rounds[..=Self::LAST].iter().enumerate().skip(1) {
            q = sbox::substitute(q).map(shift_rows);
            if i != Self::LAST {
                q = mix(q);
            }
            // As in the SSE2 schedule, fold the affine constant into the key.
            let k = rk ^ repeated(0x63);
            for (j, p) in q.iter_mut().enumerate() {
                *p ^= ((k >> j) & repeated(1)) * 255;
            }
        }
        transpose(q)
    }

    fn apply<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        #[cfg(target_arch = "aarch64")]
        if accelerated() {
            // SAFETY: Rust's ARM AES feature includes PMULL.
            return unsafe {
                super::arm::apply::<K, OPEN>(&self.rounds, self.powers, nonce, aad, aad_len, data)
            };
        }
        self.software::<OPEN>(nonce, aad, aad_len, data)
    }

    fn software<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        let mut acc = field::mul(self.h, u128::from_be_bytes(aad));
        let lengths = ((aad_len as u128) << 67) | ((data.len() as u128) << 3);
        let mut rest = data;
        let mut counter = 1u128;
        let mut mask = 0;
        loop {
            let base = u128::from_be_bytes(nonce) & !0xffff_ffff;
            let pads = self.encrypt(core::array::from_fn(|i| {
                (base | (counter + i as u128)).swap_bytes()
            }));
            let start = usize::from(counter == 1);
            if start != 0 {
                mask = pads[0].swap_bytes();
            }
            for pad in &pads[start..] {
                if rest.is_empty() {
                    break;
                }
                let (block, tail) = rest.split_at_mut(rest.len().min(16));
                rest = tail;
                let c = xor_block::<OPEN>(block, *pad);
                acc = field::mul(self.h, acc ^ c);
            }
            if rest.is_empty() {
                break;
            }
            counter += 8;
        }
        (mask ^ field::mul(self.h, acc ^ lengths)).to_be_bytes()
    }
}

// Input/output use little-endian lanes. GHASH consumes big-endian
// ciphertext, zero-padded only after the actual payload has been XORed.
#[inline(always)]
pub(super) fn xor_block<const OPEN: bool>(dst: &mut [u8], pad: u128) -> u128 {
    if let Some(full) = dst.first_chunk_mut::<16>() {
        let x = u128::from_le_bytes(*full);
        let y = x ^ pad;
        *full = y.to_le_bytes();
        return if OPEN { x } else { y }.swap_bytes();
    }
    let mut buf = [0; 16];
    buf[..dst.len()].copy_from_slice(dst);
    let x = u128::from_le_bytes(buf);
    let y = (x ^ pad).to_le_bytes();
    dst.copy_from_slice(&y[..dst.len()]);
    if !OPEN {
        buf[..dst.len()].copy_from_slice(dst);
    }
    u128::from_be_bytes(buf)
}

const fn repeated(b: u8) -> u128 {
    u128::from_le_bytes([b; 16])
}

fn transpose(mut v: [u128; 8]) -> [u128; 8] {
    for (shift, mask) in [
        (1, repeated(0x55)),
        (2, repeated(0x33)),
        (4, repeated(0x0f)),
    ] {
        for i in 0..8 {
            if i & shift == 0 {
                let j = i + shift;
                let t = ((v[i] >> shift) ^ v[j]) & mask;
                v[i] ^= t << shift;
                v[j] ^= t;
            }
        }
    }
    v
}

const fn columns(mask: u32) -> u128 {
    (mask as u128) * 0x00000001000000010000000100000001
}

fn shift_rows(v: u128) -> u128 {
    let a = columns(0xff00ff00);
    let b = columns(0xffff0000);
    let t = (v & !a) | (v.rotate_right(32) & a);
    (t & !b) | (t.rotate_right(64) & b)
}

fn mix(v: [u128; 8]) -> [u128; 8] {
    let next = v.map(|x| ((x >> 8) & columns(0x00ffffff)) | ((x << 24) & columns(0xff000000)));
    let sum: [u128; 8] = core::array::from_fn(|i| v[i] ^ next[i]);
    let [a, b, c, d, e, f, g, h] = sum;
    let double = [h, a ^ h, b, c ^ h, d ^ h, e, f, g];
    core::array::from_fn(|i| {
        let x = sum[i];
        let other = ((x >> 16) & columns(0xffff)) | ((x << 16) & columns(0xffff0000));
        next[i] ^ other ^ double[i]
    })
}

fn shift_hash(h: u128) -> u128 {
    (h << 1) ^ (0u128.wrapping_sub(h >> 127) & 0xc2000000000000000000000000000001)
}

#[cfg(target_arch = "aarch64")]
fn accelerated() -> bool {
    cfg!(target_endian = "little") && std::arch::is_aarch64_feature_detected!("aes")
}

#[cfg(all(test, target_arch = "aarch64"))]
#[test]
fn arm_matches_bitsliced_aes() {
    fn check<const K: usize>() {
        let key = Key::<K>::new(&[0x5a; K]).unwrap();
        assert_eq!(shift_hash(key.encrypt([0; 8])[0].swap_bytes()), key.h);
        for n in (0usize..=257).chain([4095, 4096, 16384, 16385]) {
            let iv = (((n as u128) << 32) | 1).to_be_bytes();
            let aad = (n as u128).to_le_bytes();
            let mut expected = [0x36; 16385];
            let mut actual = expected;
            let tag = key.software::<false>(iv, aad, 13, &mut expected[..n]);
            assert_eq!(key.apply::<false>(iv, aad, 13, &mut actual[..n]), tag);
            assert_eq!(actual[..n], expected[..n]);
            assert_eq!(key.apply::<true>(iv, aad, 13, &mut actual[..n]), tag);
            assert!(actual[..n].iter().all(|&b| b == 0x36));
        }
    }
    check::<16>();
    check::<32>();
}
