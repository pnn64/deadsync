//! Thread-local ChaCha12 with the word consumption and shuffle order of rand 0.10.5.
//! No public seeding API: the same stream supplies login and updater tokens.

use std::cell::RefCell;

mod chacha;
mod entropy;
mod shuffle;
pub use shuffle::shuffle;

/// Fill one seed directly from the OS. Independent of the thread-local
/// stream. On error the caller must discard the entire buffer.
#[inline]
pub fn try_os_seed<const LEN: usize>(seed: &mut [u8; LEN]) -> std::io::Result<()> {
    entropy::try_fill(seed)
}

const FAILURE: &str = "could not seed thread RNG";
const BLOCKS_PER_KEY: u32 = 1024;
const WORDS: usize = 64;

struct Stream {
    key: [u32; 8],
    block: u32,
    words: [u32; WORDS],
    next: usize,
}

thread_local! {
    static LOCAL: RefCell<Stream> = const { RefCell::new(Stream {
        key: [0; 8],
        block: BLOCKS_PER_KEY,
        words: [0; WORDS],
        next: WORDS,
    }) };
}

impl Stream {
    fn seed(&mut self, seed: [u8; 32]) {
        self.key =
            std::array::from_fn(|i| u32::from_le_bytes(seed[i * 4..i * 4 + 4].try_into().unwrap()));
        self.block = 0;
        self.next = WORDS;
    }

    #[inline(never)]
    fn refill(&mut self) {
        if self.block == BLOCKS_PER_KEY {
            let mut seed = [0; 32];
            entropy::fill(&mut seed);
            self.seed(seed);
        }
        chacha::generate(&self.key, self.block, &mut self.words);
        self.block += 4;
        self.next = 0;
    }

    #[inline(always)]
    fn word(&mut self) -> u32 {
        if self.next >= WORDS {
            self.refill();
        }
        let word = self.words[self.next];
        self.next += 1;
        word
    }

    #[inline]
    fn double(&mut self) -> u64 {
        if self.next < WORDS - 1 {
            let i = self.next;
            self.next += 2;
            u64::from(self.words[i]) | (u64::from(self.words[i + 1]) << 32)
        } else {
            u64::from(self.word()) | (u64::from(self.word()) << 32)
        }
    }
}

#[inline]
#[must_use]
pub fn random_u32() -> u32 {
    LOCAL.with_borrow_mut(Stream::word)
}

#[inline]
#[must_use]
pub fn random_u16() -> u16 {
    random_u32() as u16
}

#[inline]
#[must_use]
pub fn random_u64() -> u64 {
    LOCAL.with_borrow_mut(Stream::double)
}

fn hex(digits: &[u8; 16]) -> String {
    let words = LOCAL.with_borrow_mut(|s| [s.double(), s.double()]);
    let mut out = [0; 32];
    for (buf, word) in out.as_chunks_mut::<16>().0.iter_mut().zip(words) {
        for (pair, b) in buf
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(word.to_le_bytes())
        {
            pair[0] = digits[(b >> 4) as usize];
            pair[1] = digits[(b & 15) as usize];
        }
    }
    String::from_utf8(out.to_vec()).unwrap()
}

/// 128 random bits encoded as 32 lowercase hexadecimal digits.
#[must_use]
pub fn hex_lower() -> String {
    hex(b"0123456789abcdef")
}

/// 128 random bits encoded as 32 uppercase hexadecimal digits.
#[must_use]
pub fn hex_upper() -> String {
    hex(b"0123456789ABCDEF")
}

#[cfg(test)]
mod tests;
