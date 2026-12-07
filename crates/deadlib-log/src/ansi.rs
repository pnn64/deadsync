//! Strip terminal controls on the plain-log path, retaining printable UTF-8
//! and the reference formatter's ASCII whitespace. No terminal escape
//! sequence is executed; this is only a byte filter.
use crate::ansi_table::TRANSITIONS;

const GROUND: usize = 12;
const UTF8: usize = 15;

#[inline]
fn printable(delta: u8, byte: u8) -> bool {
    match delta >> 4 {
        12 => byte != 0x7f,              // Print
        15 => true,                      // BeginUtf8
        5 => byte.is_ascii_whitespace(), // Execute
        _ => false,
    }
}

#[inline]
fn step(state: &mut usize, from: usize, byte: u8) -> bool {
    let delta = TRANSITIONS[from][byte as usize];
    let next = usize::from(delta & 15);
    if next != 0 {
        *state = next;
    }
    printable(delta, byte)
}

// The byte stream is produced by fmt::Arguments and path display, so normal
// input is valid UTF-8. Track the receiver-completion boundary even when a
// broken escape sequence interrupts a multi-byte character.
#[derive(Default)]
struct Utf8 {
    remaining: u8,
    min: u8,
    max: u8,
}
impl Utf8 {
    #[inline]
    fn advance(&mut self, byte: u8) -> bool {
        if self.remaining == 0 {
            (self.remaining, self.min, self.max) = match byte {
                0xc2..=0xdf => (1, 0x80, 0xbf),
                0xe0 => (2, 0xa0, 0xbf),
                0xe1..=0xec | 0xee..=0xef => (2, 0x80, 0xbf),
                0xed => (2, 0x80, 0x9f),
                0xf0 => (3, 0x90, 0xbf),
                0xf1..=0xf3 => (3, 0x80, 0xbf),
                0xf4 => (3, 0x80, 0x8f),
                _ => return true,
            };
            false
        } else if byte < self.min || byte > self.max {
            self.remaining = 0;
            true
        } else {
            self.remaining -= 1;
            self.min = 0x80;
            self.max = 0xbf;
            self.remaining == 0
        }
    }
}

#[inline]
fn plain_byte(b: u8) -> bool {
    (b >= 0x20 && b != 0x7f) || b.is_ascii_whitespace()
}

/// Check ordinary printable records eight bytes at a time. Each word's
/// top bits detect any byte below 0x20 or equal to DEL. A candidate word
/// containing controls is checked exactly, including ASCII whitespace.
#[inline]
fn plain(bytes: &[u8]) -> bool {
    const HIGH: u64 = 0x8080_8080_8080_8080;
    const ONE: u64 = 0x0101_0101_0101_0101;
    const DEL: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let (words, tail) = bytes.as_chunks::<8>();
    for word in words {
        let x = u64::from_ne_bytes(*word);
        let low = !(x | (x << 1) | (x << 2)) & HIGH;
        let y = x ^ DEL;
        let del = y.wrapping_sub(ONE) & !y & HIGH;
        if low | del != 0 && !word.iter().copied().all(plain_byte) {
            return false;
        }
    }
    tail.iter().copied().all(plain_byte)
}

/// The common plain UTF-8 path leaves the existing record allocation alone.
/// The exceptional path compacts printable runs in place. The leading
/// timestamp/level bytes are known printable; skip them on the fast path.
pub(crate) fn strip(bytes: &mut Vec<u8>, plain_prefix: usize) {
    if !plain(&bytes[plain_prefix..]) {
        strip_slow(bytes);
    }
}

#[cold]
fn strip_slow(bytes: &mut Vec<u8>) {
    let mut state = GROUND;
    let mut utf8 = Utf8::default();
    let mut read = 0;
    let mut written = 0;
    while read < bytes.len() {
        // Find the next printable run. The VT parser carries state over
        // both the skipped control sequence and the printable run.
        while read < bytes.len() {
            let from = state;
            if from == UTF8 || step(&mut state, from, bytes[read]) {
                break;
            }
            read += 1;
        }
        let start = read;
        while read < bytes.len() {
            let byte = bytes[read];
            if state == UTF8 {
                if utf8.advance(byte) {
                    state = GROUND;
                }
            } else {
                let keep = step(&mut state, GROUND, byte);
                if state == UTF8 {
                    utf8.advance(byte);
                } else if !keep {
                    break;
                }
            }
            read += 1;
        }
        if read == start {
            break;
        }
        if written != start {
            bytes.copy_within(start..read, written);
        }
        written += read - start;
    }
    bytes.truncate(written);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_scan_matches_scalar_for_every_byte_and_tail() {
        let mut bytes = [b'x'; 40];
        for len in 0..=bytes.len() {
            for index in 0..len {
                for value in 0..=u8::MAX {
                    bytes[index] = value;
                    let input = &bytes[..len];
                    assert_eq!(plain(input), input.iter().copied().all(plain_byte));
                }
                bytes[index] = b'x';
            }
        }
        // Values next to DEL and controls exercise cross-byte carries and
        // the exact suspicious-word fallback, including multiple controls.
        let mut seed = 0xfeed_1234u32;
        for _ in 0..10_000 {
            for byte in &mut bytes {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *byte = match seed & 3 {
                    0 => 0x7f,
                    1 => b'\n',
                    2 => b'A',
                    _ => (seed >> 24) as u8,
                };
            }
            for offset in 0..8 {
                let input = &bytes[offset..];
                assert_eq!(plain(input), input.iter().copied().all(plain_byte));
            }
        }
    }
}
