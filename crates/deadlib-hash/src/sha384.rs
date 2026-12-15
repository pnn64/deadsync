//! SHA-384 and SHA-512 share compression and padding. FIPS 180-4 sections 6.4 and 6.5.
type Block = [u8; 128];
type State = [u64; 8];

#[rustfmt::skip]
const INITIAL: State = [
    0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
    0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4
];
#[rustfmt::skip]
const K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817
];

#[derive(Clone)]
pub struct Sha384 {
    state: State,
    length: u128,
    tail: Block,
}

impl Default for Sha384 {
    fn default() -> Self {
        Self::new()
    }
}
impl Sha384 {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: INITIAL,
            length: 0,
            tail: [0; 128],
        }
    }
    #[inline]
    pub fn update(&mut self, mut input: &[u8]) {
        let used = self.length as usize & 127;
        self.length = self.length.wrapping_add(input.len() as u128);
        if used != 0 {
            let count = (128 - used).min(input.len());
            self.tail[used..used + count].copy_from_slice(&input[..count]);
            if used + count != 128 {
                return;
            }
            compress(&mut self.state, core::slice::from_ref(&self.tail));
            input = &input[count..];
        }
        let (blocks, tail) = input.as_chunks::<128>();
        if !blocks.is_empty() {
            compress(&mut self.state, blocks);
        }
        self.tail[..tail.len()].copy_from_slice(tail);
    }

    #[inline]
    #[must_use]
    pub fn finalize(self) -> [u8; 48] {
        self.finish()
    }

    #[inline]
    fn finish<const N: usize>(mut self) -> [u8; N] {
        let used = self.length as usize & 127;
        self.tail[used] = 0x80;
        self.tail[used + 1..].fill(0);
        if used >= 112 {
            compress(&mut self.state, core::slice::from_ref(&self.tail));
            self.tail[..112].fill(0);
        }
        self.tail[112..].copy_from_slice(&self.length.wrapping_mul(8).to_be_bytes());
        compress(&mut self.state, core::slice::from_ref(&self.tail));
        let mut out = [0; N];
        for (dst, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(self.state) {
            *dst = word.to_be_bytes();
        }
        out
    }

    #[must_use]
    #[inline]
    pub fn digest(bytes: &[u8]) -> [u8; 48] {
        sha384(bytes)
    }
}
#[inline]
#[must_use]
pub fn sha384(bytes: &[u8]) -> [u8; 48] {
    let mut hash = Sha384::new();
    hash.update(bytes);
    hash.finalize()
}

/// SHA-512 with the full eight-word output and its own initial state.
#[inline]
#[must_use]
pub fn sha512(bytes: &[u8]) -> [u8; 64] {
    sha512_parts(&[bytes])
}

/// SHA-512 of a concatenation without constructing a temporary buffer.
#[inline]
#[must_use]
pub fn sha512_parts(parts: &[&[u8]]) -> [u8; 64] {
    let mut hash = Sha384 {
        state: [
            0x6a09e667f3bcc908,
            0xbb67ae8584caa73b,
            0x3c6ef372fe94f82b,
            0xa54ff53a5f1d36f1,
            0x510e527fade682d1,
            0x9b05688c2b3e6c1f,
            0x1f83d9abfb41bd6b,
            0x5be0cd19137e2179,
        ],
        ..Sha384::new()
    };
    for part in parts {
        hash.update(part);
    }
    hash.finish()
}

#[inline]
fn compress(state: &mut State, blocks: &[Block]) {
    #[cfg(target_arch = "x86_64")]
    if fast_available() {
        // SAFETY: checked AVX2, BMI2 and OS support for YMM state.
        return unsafe { vector::compress(state, blocks) };
    }
    for block in blocks {
        rounds(state, block);
    }
}

#[cfg(target_arch = "x86_64")]
mod vector;
// Keep only the most recent sixteen schedule words in the portable path.
fn rounds(state: &mut State, block: &Block) {
    let mut w =
        core::array::from_fn::<_, 16, _>(|i| u64::from_be_bytes(block.as_chunks::<8>().0[i]));
    let mut work = *state;
    for (i, k) in K.iter().enumerate() {
        let j = i & 15;
        if i >= 16 {
            let x = w[(i + 1) & 15];
            let y = w[(i + 14) & 15];
            let s0 = x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7);
            let s1 = y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6);
            w[j] = w[j]
                .wrapping_add(w[(i + 9) & 15])
                .wrapping_add(s0)
                .wrapping_add(s1);
        }
        let [a, b, c, d, e, f, g, h] = work;
        let ch = g ^ (e & (f ^ g));
        let maj = b ^ ((a ^ b) & (b ^ c));
        let upper = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let lower = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let t = h
            .wrapping_add(*k)
            .wrapping_add(w[j])
            .wrapping_add(ch)
            .wrapping_add(upper);
        work = [
            t.wrapping_add(maj).wrapping_add(lower),
            a,
            b,
            c,
            d.wrapping_add(t),
            e,
            f,
            g,
        ];
    }
    for (x, y) in state.iter_mut().zip(work) {
        *x = x.wrapping_add(y);
    }
}

#[cfg(target_arch = "x86_64")]
fn fast_available() -> bool {
    use core::arch::x86_64::{__cpuid, __cpuid_count, _xgetbv};
    use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
    static CACHED: AtomicU8 = AtomicU8::new(0);
    match CACHED.load(Relaxed) {
        0 => {
            // AVX2 and BMI2 require leaf 7 and OS support for the YMM state.
            let present = __cpuid(0).eax >= 7
                && __cpuid_count(7, 0).ebx & 0x120 == 0x120
                && __cpuid(1).ecx & (7 << 26) == (7 << 26)
                && unsafe { _xgetbv(0) } & 6 == 6;
            CACHED.store(1 + u8::from(present), Relaxed);
            present
        }
        n => n == 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha512_segmented() {
        let data: [u8; 513] = core::array::from_fn(|i| i as u8);
        for len in [64, 111, 112, 127, 128, 129, 240, 256, 513] {
            let input = &data[..len];
            assert_eq!(
                sha512_parts(&[&input[..32], &input[32..64], &[], &input[64..]]),
                sha512(input)
            );
        }
    }

    #[test]
    fn sha512_known_answers() {
        for (msg, expected) in [
            (
                &b""[..],
                [
                    0xcf83e1357eefb8bdf1542850d66d8007,
                    0xd620e4050b5715dc83f4a921d36ce9ce,
                    0x47d0d13c5d85f2b0ff8318d2877eec2f,
                    0x63b931bd47417a81a538327af927da3e,
                ],
            ),
            (
                b"abc",
                [
                    0xddaf35a193617abacc417349ae204131,
                    0x12e6fa4e89a97ea20a9eeee64b55d39a,
                    0x2192992a274fc1a836ba3c23a3feebbd,
                    0x454d4423643ce80e2a9ac94fa54ca49f,
                ],
            ),
            (
                &[0x5a; 112],
                [
                    0xefa85a2ad32eee7cd93fe9ef92a7f260,
                    0xe5e703f98cd0c02bfe9a0d4d12dfd0c4,
                    0x11f46ef550e6dc55833cbf65f1129765,
                    0xc8073acc6c6255e5c74d703604bb1d0e,
                ],
            ),
            (
                &[0x66; 257],
                [
                    0xf405d4eb254cc80a12903cb98372c8a4,
                    0x9676f1dca2b5a973d4e0ce5b69bfefdc,
                    0x7f64bf98905d28884ba06b59b3ef80db,
                    0xddb090e0cba0e7f98fd79f3643d8cb65,
                ],
            ),
        ] {
            assert_eq!(sha512(msg), expected.map(u128::to_be_bytes).as_flattened());
        }
    }

    #[test]
    fn known_answers() {
        for (msg, expected) in [
            (
                &b""[..],
                [
                    0x38b060a751ac96384cd9327eb1b1e36a,
                    0x21fdb71114be07434c0cc7bf63f6e1da,
                    0x274edebfe76f65fbd51ad2f14898b95b,
                ],
            ),
            (
                b"abc",
                [
                    0xcb00753f45a35e8bb5a03d699ac65007,
                    0x272c32ab0eded1631a8b605a43ff5bed,
                    0x8086072ba1e7cc2358baeca134c825a7,
                ],
            ),
        ] {
            assert_eq!(
                Sha384::digest(msg),
                expected.map(u128::to_be_bytes).as_flattened()
            );
        }
    }

    #[test]
    fn streaming_and_forked_transcript() {
        let input: [u8; 1025] = core::array::from_fn(|i| (i.wrapping_mul(17) ^ (i >> 8)) as u8);
        for n in [
            0, 1, 111, 112, 113, 127, 128, 129, 239, 240, 255, 256, 257, 1025,
        ] {
            let expected = sha384(&input[..n]);
            for split in [0, 1, 31, 111, 112, 127, 128, 129, 255, 256, 512, n] {
                if split > n {
                    continue;
                }
                let mut h = Sha384::new();
                h.update(&input[..split]);
                assert_eq!(h.clone().finalize(), sha384(&input[..split]));
                h.update(&[]);
                h.update(&input[split..n]);
                assert_eq!(h.finalize(), expected);
            }
        }
    }

    #[test]
    fn compression_matches_portable() {
        let input: [u8; 128 * 17 + 32] =
            core::array::from_fn(|i| (i.wrapping_mul(29) ^ (i >> 7)) as u8);
        for offset in 0..32 {
            for n in 0..=17 {
                let blocks = input[offset..offset + 128 * n].as_chunks::<128>().0;
                let mut a = INITIAL.map(|x| x.wrapping_add(n as u64));
                let mut b = a;
                for block in blocks {
                    rounds(&mut a, block);
                }
                compress(&mut b, blocks);
                assert_eq!(a, b);
            }
        }
    }
}
