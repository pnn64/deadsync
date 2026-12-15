//! RFC 8439 ChaCha20-Poly1305. Each word has four independent counter
//! lanes so LLVM can use NEON without architecture-specific assembly.
use super::super::{Cipher, poly::Poly};

pub struct Key([u32; 8]);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the initialized key belongs exclusively to this object.
        unsafe {
            core::ptr::write_volatile(&mut self.0, [0; 8]);
        }
    }
}
impl Cipher for Key {
    const EXPLICIT_NONCE: bool = false;
    const MAX_RECORDS: u64 = u64::MAX;
    fn new(bytes: &[u8]) -> Option<Self> {
        let key: &[u8; 32] = bytes.try_into().ok()?;
        Some(Self(core::array::from_fn(|i| {
            u32::from_le_bytes(key.as_chunks::<4>().0[i])
        })))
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

type State = [[u32; 4]; 16];

#[inline(always)]
fn quarter(s: &mut State, a: usize, b: usize, c: usize, d: usize) {
    for i in 0..4 {
        s[a][i] = s[a][i].wrapping_add(s[b][i]);
        s[d][i] = (s[d][i] ^ s[a][i]).rotate_left(16);
        s[c][i] = s[c][i].wrapping_add(s[d][i]);
        s[b][i] = (s[b][i] ^ s[c][i]).rotate_left(12);
        s[a][i] = s[a][i].wrapping_add(s[b][i]);
        s[d][i] = (s[d][i] ^ s[a][i]).rotate_left(8);
        s[c][i] = s[c][i].wrapping_add(s[d][i]);
        s[b][i] = (s[b][i] ^ s[c][i]).rotate_left(7);
    }
}

fn generate(initial: &State) -> [[u8; 64]; 4] {
    let mut s = *initial;
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    let mut out = [[0; 64]; 4];
    for (lane, bytes) in out.iter_mut().enumerate() {
        for (i, dst) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *dst = s[i][lane].wrapping_add(initial[i][lane]).to_le_bytes();
        }
    }
    out
}

impl Key {
    fn apply<const OPEN: bool>(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
    ) -> [u8; 16] {
        let mut words = [0; 16];
        words[..4].copy_from_slice(&[0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
        words[4..12].copy_from_slice(&self.0);
        for (dst, b) in words[13..].iter_mut().zip(nonce.as_chunks::<4>().0) {
            *dst = u32::from_le_bytes(*b);
        }
        let mut state = words.map(|w| [w; 4]);
        state[12] = [0, 1, 2, 3];
        let first = generate(&state);
        let mut mac = Poly::new(&first[0]);
        mac.block(&aad);
        let size = data.len();
        let mut process = |chunk: &mut [u8], stream: &[u8]| {
            if OPEN {
                mac.update(chunk);
            }
            for (x, y) in chunk.iter_mut().zip(stream) {
                *x ^= *y;
            }
            if !OPEN {
                mac.update(chunk);
            }
        };
        let (head, rest) = data.split_at_mut(size.min(192));
        process(head, first[1..].as_flattened());
        for chunk in rest.chunks_mut(256) {
            state[12] = state[12].map(|c| c + 4);
            process(chunk, generate(&state).as_flattened());
        }
        mac.finish(aad_len, size)
    }
}
