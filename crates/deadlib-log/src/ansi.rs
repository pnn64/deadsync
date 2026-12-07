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

/// The common plain UTF-8 path leaves the existing record allocation alone.
/// The exceptional path compacts printable runs in place.
pub(crate) fn strip(bytes: &mut Vec<u8>) {
    if bytes
        .iter()
        .all(|&b| (b >= 0x20 && b != 0x7f) || b.is_ascii_whitespace())
    {
        return;
    }
    strip_slow(bytes);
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
