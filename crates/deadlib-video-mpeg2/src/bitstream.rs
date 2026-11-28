use crate::{Error, Result};

/// A byte-aligned start code and its payload, excluding the start code prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit<'a> {
    pub code: u8,
    pub payload: &'a [u8],
}

/// Splits MPEG video elementary bytes at their start codes.
pub fn units(bytes: &[u8]) -> impl Iterator<Item = Unit<'_>> {
    let mut remaining = find_prefix(bytes, 0).map_or(&[][..], |start| &bytes[start..]);
    core::iter::from_fn(move || {
        let &code = remaining.get(3)?;
        let next = find_prefix(remaining, 4).unwrap_or(remaining.len());
        let payload = &remaining[4..next];
        remaining = &remaining[next..];
        Some(Unit { code, payload })
    })
}

pub(crate) fn find_prefix(bytes: &[u8], start: usize) -> Option<usize> {
    let bytes = bytes.get(start..)?;
    // Test eight possible final bytes at once. The zero-byte test can also
    // report a neighbour after a borrow, so confirm every candidate.
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let (words, _) = bytes.get(2..)?.as_chunks::<8>();
    for (index, word) in words.iter().enumerate() {
        let word = u64::from_le_bytes(*word) ^ ONES;
        let mut hits = word.wrapping_sub(ONES) & !word & HIGH;
        while hits != 0 {
            let offset = index * 8 + (hits.trailing_zeros() as usize / 8);
            if bytes[offset..].starts_with(&[0, 0, 1]) {
                return Some(start + offset);
            }
            hits &= hits - 1;
        }
    }
    let offset = words.len() * 8;
    bytes[offset..]
        .windows(3)
        .position(|window| window == [0, 0, 1])
        .map(|tail| start + offset + tail)
}

pub(crate) struct Bits<'a> {
    bytes: &'a [u8],
    position: usize,
    window: u64,
    cached: u8,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        let mut bits = Self {
            bytes,
            position: 0,
            window: 0,
            cached: 0,
        };
        bits.refill();
        bits
    }

    #[inline(never)]
    fn refill(&mut self) {
        let tail = &self.bytes[self.position / 8..];
        let shift = self.position % 8;
        let word = if let Some(bytes) = tail.first_chunk::<8>() {
            self.cached = (64 - shift) as u8;
            u64::from_be_bytes(*bytes)
        } else {
            let mut bytes = [0; 8];
            bytes[..tail.len()].copy_from_slice(tail);
            self.cached = (tail.len() * 8).saturating_sub(shift) as u8;
            u64::from_be_bytes(bytes)
        };
        self.window = word << shift;
    }

    // The window is zero-padded, but cached counts only physical input bits.
    // VLC lookup may inspect padding; consuming it must still report truncation.
    #[inline]
    pub(crate) fn peek(&self, count: u8) -> u32 {
        debug_assert!((1..=24).contains(&count));
        (self.window >> (64 - count)) as u32
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: u8) -> Result<()> {
        let end = self
            .position
            .checked_add(usize::from(count))
            .ok_or(Error::Truncated)?;
        // Keep enough physical lookahead for every peek width. This also proves
        // consumption fits the input, avoiding another length check per VLC.
        if usize::from(count) + 24 <= usize::from(self.cached) {
            self.window <<= count;
            self.cached -= count;
            self.position = end;
            return Ok(());
        }
        if end.div_ceil(8) > self.bytes.len() {
            return Err(Error::Truncated);
        }
        self.position = end;
        self.refill();
        Ok(())
    }

    pub(crate) fn read(&mut self, count: u8) -> Result<u32> {
        if count == 0 {
            return Ok(0);
        }
        let value = self.peek(count);
        self.skip(count)?;
        Ok(value)
    }

    pub(crate) fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? != 0)
    }

    pub(crate) fn marker(&mut self) -> Result<()> {
        if !self.flag()? {
            return Err(Error::Invalid("marker bit"));
        }
        Ok(())
    }

    pub(crate) fn at_padding(&self) -> bool {
        self.peek(8) == 0
            && self.bytes[self.position.div_ceil(8)..]
                .iter()
                .all(|&byte| byte == 0)
    }

    pub(crate) fn vlc<const N: usize>(&mut self, table: &[u16; N]) -> Result<usize> {
        let width = N.trailing_zeros() as u8;
        let entry = table[self.peek(width) as usize];
        let length = (entry & 31) as u8;
        if length == 0 {
            return Err(Error::Invalid("variable-length code"));
        }
        self.skip(length)?;
        Ok(usize::from(entry >> 5))
    }
}

pub(crate) const fn vlc_table<const N: usize>(codes: &[(u16, u8)]) -> [u16; N] {
    let width = N.trailing_zeros();
    let mut table = [0; N];
    let mut symbol = 0;
    while symbol < codes.len() {
        let (code, length) = codes[symbol];
        let suffix = width - length as u32;
        let start = (code as usize) << suffix;
        let end = start + (1 << suffix);
        let mut index = start;
        while index < end {
            assert!(table[index] == 0);
            table[index] = ((symbol as u16) << 5) | length as u16;
            index += 1;
        }
        symbol += 1;
    }
    table
}

#[cfg(test)]
mod tests {
    use super::{find_prefix, vlc_table, Bits};
    use crate::Error;

    fn reference_peek(bytes: &[u8], position: usize, count: u8) -> u32 {
        (0..usize::from(count)).fold(0, |value, bit| {
            let position = position + bit;
            let byte = bytes.get(position / 8).copied().unwrap_or(0);
            (value << 1) | u32::from((byte >> (7 - position % 8)) & 1)
        })
    }

    fn reader_at(bytes: &[u8], position: usize) -> Bits<'_> {
        let mut reader = Bits::new(bytes);
        while reader.position < position {
            reader
                .skip((position - reader.position).min(7) as u8)
                .unwrap();
        }
        reader
    }

    #[test]
    fn cached_bits_match_scalar_at_every_alignment_and_tail() {
        let mut data = [0u8; 97];
        let mut seed = 0x1357_9bdfu32;
        for pattern in 0..3 {
            for byte in &mut data {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = match pattern {
                    0 => 0,
                    1 => 255,
                    _ => (seed >> 24) as u8,
                };
            }
            for len in (0..=17).chain([31, 32, 33, 63, 64, 65, 97]) {
                let bytes = &data[..len];
                for position in 0..=len * 8 {
                    let reader = reader_at(bytes, position);
                    let padding = (position..len * 8).all(|bit| reference_peek(bytes, bit, 1) == 0);
                    assert_eq!(reader.at_padding(), padding);
                    for count in 0..=24 {
                        let mut reader = reader_at(bytes, position);
                        let value = reference_peek(bytes, position, count);
                        if count != 0 {
                            assert_eq!(reader.peek(count), value);
                            assert_eq!(reader.position, position);
                        }
                        let state = (reader.position, reader.window, reader.cached);
                        let fits = position + usize::from(count) <= len * 8;
                        let expected = if fits {
                            Ok(value)
                        } else {
                            Err(Error::Truncated)
                        };
                        assert_eq!(
                            reader.read(count),
                            expected,
                            "{pattern}, {len}, {position}, {count}"
                        );
                        if fits {
                            assert_eq!(reader.position, position + usize::from(count));
                        } else {
                            assert_eq!((reader.position, reader.window, reader.cached), state);
                        }
                        assert_eq!(reader.peek(24), reference_peek(bytes, reader.position, 24));
                    }
                    for count in [
                        0, 1, 7, 8, 23, 24, 25, 31, 32, 39, 40, 41, 55, 56, 57, 63, 64, 65, 127,
                        128, 255,
                    ] {
                        let mut reader = reader_at(bytes, position);
                        let state = (reader.position, reader.window, reader.cached);
                        let end = position + usize::from(count);
                        if end <= len * 8 {
                            assert_eq!(reader.skip(count), Ok(()));
                            assert_eq!(reader.position, end);
                        } else {
                            assert_eq!(reader.skip(count), Err(Error::Truncated));
                            assert_eq!((reader.position, reader.window, reader.cached), state);
                        }
                        assert_eq!(reader.peek(24), reference_peek(bytes, reader.position, 24));
                    }
                }
            }
        }
    }

    #[test]
    fn cached_vlc_preserves_padding_errors_and_cursor() {
        let short = vlc_table::<8>(&[(0b1, 1), (0b01, 2), (0b001, 3)]);
        let long = vlc_table::<8>(&[(0b100, 3)]);
        let bytes = [1];
        let mut reader = reader_at(&bytes, 7);
        assert_eq!(reader.vlc(&short), Ok(0));
        assert_eq!(reader.position, 8);
        assert_eq!(reader.read(0), Ok(0));
        assert_eq!(reader.read(1), Err(Error::Truncated));
        assert_eq!(reader.position, 8);
        let mut reader = reader_at(&bytes, 7);
        let state = (reader.position, reader.window, reader.cached);
        assert_eq!(reader.vlc(&long), Err(Error::Truncated));
        assert_eq!((reader.position, reader.window, reader.cached), state);
        let mut reader = Bits::new(&[]);
        assert_eq!(
            reader.vlc(&short),
            Err(Error::Invalid("variable-length code"))
        );
        assert_eq!(reader.position, 0);
        let mut reader = Bits::new(&[0]);
        assert_eq!(reader.marker(), Err(Error::Invalid("marker bit")));
        assert_eq!(reader.position, 1);
        reader.position = usize::MAX;
        let state = (reader.position, reader.window, reader.cached);
        assert_eq!(reader.skip(1), Err(Error::Truncated));
        assert_eq!((reader.position, reader.window, reader.cached), state);
    }

    #[test]
    fn prefix_matches_bytewise_search_at_every_offset() {
        let mut seed = 0x1234_5678u32;
        let mut bytes = [0; 97];
        for len in 0..=bytes.len() {
            for _ in 0..32 {
                for byte in &mut bytes[..len] {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *byte = ((seed >> 28) & 3) as u8;
                }
                for start in 0..=len + 1 {
                    let expected = bytes[..len].get(start..).and_then(|tail| {
                        tail.windows(3)
                            .position(|w| w == [0, 0, 1])
                            .map(|i| start + i)
                    });
                    assert_eq!(find_prefix(&bytes[..len], start), expected);
                }
            }
        }
    }
}
