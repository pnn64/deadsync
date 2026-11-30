//! Vorbis section 2: integers are least-significant-bit first, widths 0..=32.
use crate::{Error, reserve};

#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    input: &'a [u8],
    offset: usize,
    cache: u64,
    available: u32,
    exhausted: bool,
}
impl<'a> BitReader<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            offset: 0,
            cache: 0,
            available: 0,
            exhausted: false,
        }
    }
    pub fn position(&self) -> usize {
        self.offset * 8 - self.available as usize
    }
    pub fn remaining(&self) -> usize {
        (self.input.len() - self.offset) * 8 + self.available as usize
    }
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }
    pub(crate) fn mark_exhausted(&mut self) {
        self.exhausted = true;
    }
    pub(crate) fn clear_exhausted(&mut self) {
        self.exhausted = false;
    }

    /// Speculative lookahead. Insufficient bits do not set end-of-packet;
    /// `read` does. Useful for a Huffman fast table near a packet boundary.
    #[inline]
    pub fn peek(&mut self, bits: u32) -> Option<u32> {
        if self.exhausted || bits > 32 {
            return None;
        }
        if self.available < bits {
            self.refill();
        }
        if self.available < bits {
            return None;
        }
        Some((self.cache & ((1u64 << bits) - 1)) as u32)
    }
    #[inline]
    pub(crate) fn peek_prefix(&mut self, bits: u32, mask: u16) -> Option<u16> {
        if self.exhausted {
            return None;
        }
        if self.available < bits {
            self.refill();
        }
        if self.available < bits {
            return None;
        }
        Some(self.cache as u16 & mask)
    }
    #[inline(never)]
    fn refill(&mut self) {
        let input = &self.input[self.offset..];
        let room = (64 - self.available) / 8;
        if let Some(bytes) = input.first_chunk::<8>() {
            // Bits above the whole bytes credited below are lookahead from the
            // same immutable input. The next refill ORs those identical bits
            // again; only `available` decides which bits may be consumed.
            let word = u64::from_le_bytes(*bytes);
            self.cache |= word << self.available;
            self.available += room * 8;
            self.offset += room as usize;
        } else {
            let count = (room as usize).min(input.len());
            for &byte in &input[..count] {
                self.cache |= (byte as u64) << self.available;
                self.available += 8;
            }
            self.offset += count;
        }
    }
    #[inline]
    pub fn read(&mut self, bits: u32) -> Result<u32, Error> {
        if bits > 32 {
            return Err(Error::Invalid("integer width exceeds 32"));
        }
        match self.peek(bits) {
            Some(value) => {
                self.consume(bits);
                Ok(value)
            }
            None => {
                self.exhausted = true;
                Err(Error::EndOfPacket)
            }
        }
    }
    /// Consume a successful lookahead without rechecking/refilling it.
    #[inline]
    pub(crate) fn consume(&mut self, bits: u32) {
        debug_assert!(bits <= 32 && bits <= self.available && !self.exhausted);
        self.cache >>= bits;
        self.available -= bits;
    }

    /// Run a private kernel on a local copy of the currently buffered bits.
    /// The closure may only consume low bits; it cannot refill or change EOF.
    /// State is published once before the caller can enter a fallible fallback.
    #[inline(always)]
    pub(crate) fn with_cached_word<T>(
        &mut self,
        action: impl FnOnce(u64, u32) -> (u64, u32, T),
    ) -> Option<T> {
        if self.exhausted {
            return None;
        }
        let (cache, available, result) = action(self.cache, self.available);
        debug_assert!(available <= self.available);
        debug_assert_eq!(
            cache,
            self.cache
                .checked_shr(self.available - available)
                .unwrap_or(0),
        );
        self.cache = cache;
        self.available = available;
        Some(result)
    }

    pub(crate) fn skip(&mut self, bits: usize) -> Result<(), Error> {
        if self.exhausted || bits > self.remaining() {
            self.exhausted = true;
            return Err(Error::EndOfPacket);
        }
        if bits < self.available as usize {
            self.cache >>= bits;
            self.available -= bits as u32;
        } else {
            let uncached = bits - self.available as usize;
            self.offset += uncached / 8;
            self.cache = 0;
            self.available = 0;
            self.read((uncached % 8) as u32)?;
        }
        Ok(())
    }
    pub fn flag(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? != 0)
    }
}

#[derive(Default)]
pub struct BitWriter {
    output: Vec<u8>,
    cache: u64,
    available: u32,
}
impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn position(&self) -> usize {
        self.output.len() * 8 + self.available as usize
    }
    /// Start another packet while retaining byte capacity.
    pub fn reset(&mut self) {
        self.output.clear();
        self.cache = 0;
        self.available = 0;
    }
    pub(crate) fn with_capacity(bytes: usize) -> Result<Self, Error> {
        let mut value = Self::new();
        value
            .output
            .try_reserve_exact(bytes)
            .map_err(|_| Error::Allocation)?;
        Ok(value)
    }
    pub(crate) fn capacity_bytes(&self) -> usize {
        self.output.capacity()
    }
    /// Discard high bits, as required by the bitpacking convention.
    pub fn write(&mut self, value: u32, bits: u32) -> Result<(), Error> {
        if bits > 32 {
            return Err(Error::Invalid("integer width exceeds 32"));
        }
        reserve(&mut self.output, ((self.available + bits) / 8) as usize)?;
        self.cache |= ((value as u64) & ((1u64 << bits) - 1)) << self.available;
        self.available += bits;
        while self.available >= 8 {
            self.output.push(self.cache as u8);
            self.cache >>= 8;
            self.available -= 8;
        }
        Ok(())
    }
    /// Pad the final byte with zero bits.
    pub fn finish_packet(&mut self) -> Result<&[u8], Error> {
        if self.available != 0 {
            reserve(&mut self.output, 1)?;
            self.output.push(self.cache as u8);
            self.available = 0;
            self.cache = 0;
        }
        Ok(&self.output)
    }
    pub fn finish(mut self) -> Result<Vec<u8>, Error> {
        self.finish_packet()?;
        Ok(self.output)
    }
}

pub fn ilog(value: u32) -> u32 {
    32 - value.leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::BitReader;

    #[test]
    fn refills_preserve_mixed_width_values_and_logical_packet_end() {
        let bytes = std::array::from_fn::<_, 73, _>(|i| (i * 157 + 93) as u8);
        for len in 0..=bytes.len() {
            for offset in 0..8.min(len * 8 + 1) {
                let mut reader = BitReader::new(&bytes[..len]);
                reader.read(offset as u32).unwrap();
                let mut position = offset;
                for width in [11, 1, 32, 0, 9, 16, 3, 24, 7].into_iter().cycle() {
                    let remaining = len * 8 - position;
                    let expected = (remaining >= width).then(|| {
                        (0..width).fold(0, |value, bit| {
                            let at = position + bit;
                            value | (u32::from((bytes[at / 8] >> (at % 8)) & 1) << bit)
                        })
                    });
                    assert_eq!(reader.peek(width as u32), expected);
                    assert_eq!(reader.position(), position);
                    assert_eq!(reader.remaining(), remaining);
                    assert!(!reader.is_exhausted());
                    let Some(expected) = expected else {
                        assert_eq!(reader.read(width as u32), Err(crate::Error::EndOfPacket));
                        assert_eq!(reader.position(), position);
                        assert!(reader.is_exhausted());
                        break;
                    };
                    assert_eq!(reader.read(width as u32), Ok(expected));
                    position += width;
                }
            }
        }
    }

    #[test]
    fn skipping_lookup_bits_preserves_the_next_field() {
        let bytes = std::array::from_fn::<_, 19, _>(|i| (i * 37 + 12) as u8);
        for prefix in 0..16 {
            for skipped in 0..=(bytes.len() * 8 - prefix) {
                let mut actual = BitReader::new(&bytes);
                actual.read(prefix as u32).unwrap();
                let mut expected = actual.clone();
                actual.skip(skipped).unwrap();
                for _ in 0..skipped {
                    expected.read(1).unwrap();
                }
                assert_eq!(actual.position(), expected.position());
                assert_eq!(actual.remaining(), expected.remaining());
                assert_eq!(actual.read(11), expected.read(11));
            }
        }
    }
}
