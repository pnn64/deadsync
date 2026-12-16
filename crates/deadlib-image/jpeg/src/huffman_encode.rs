use crate::output::{Output, Sink};
use crate::{Error, Result};

pub(crate) struct Codebook {
    pub counts: [u8; 16],
    symbols: [u8; 256],
    symbol_count: u16,
    pub codes: [u16; 256],
    pub lengths: [u8; 256],
    /// Pre-shifted `(code << amp_bits)` so DC/AC symbols emit code + amplitude in one shift+OR.
    pub packed_codes: [u32; 256],
    /// Combined `code_len + amp_bits` (0 when symbol is absent from the codebook).
    pub packed_lengths: [u8; 256],
}

impl Codebook {
    #[inline]
    pub fn symbols(&self) -> &[u8] {
        &self.symbols[..self.symbol_count as usize]
    }

    fn new(counts: [u8; 16], symbols: [u8; 256], symbol_count: usize, ac: bool) -> Result<Self> {
        let mut book = Self {
            counts,
            symbols,
            symbol_count: symbol_count as u16,
            codes: [0; 256],
            lengths: [0; 256],
            packed_codes: [0; 256],
            packed_lengths: [0; 256],
        };
        let mut code = 0u32;
        let mut index = 0;
        for n in 1..=16 {
            let count = book.counts[n - 1] as usize;
            if code + count as u32 >= 1 << n {
                return Err(Error::Invalid("encoder Huffman tree"));
            }
            for _ in 0..count {
                let symbol = *book
                    .symbols()
                    .get(index)
                    .ok_or(Error::Invalid("encoder Huffman count"))?
                    as usize;
                if book.lengths[symbol] != 0 {
                    return Err(Error::Invalid("duplicate encoder Huffman symbol"));
                }
                book.lengths[symbol] = n as u8;
                book.codes[symbol] = code as u16;
                let extra = if ac { symbol & 15 } else { symbol };
                if extra <= 15 {
                    book.packed_codes[symbol] = code << extra;
                    book.packed_lengths[symbol] = n as u8 + extra as u8;
                }
                index += 1;
                code += 1;
            }
            code <<= 1;
        }
        if index != symbol_count || index == 0 {
            return Err(Error::Invalid("encoder Huffman count"));
        }
        Ok(book)
    }

    /// Annex K.2 tree construction, including the dummy all-ones code point
    /// and the K.3 redistribution to the JPEG maximum of sixteen bits.
    pub fn optimized(histogram: &[u64; 256], ac: bool) -> Result<Self> {
        let mut frequency = [0u64; 257];
        let mut active = [0u16; 257];
        let mut active_len = 0usize;
        for (i, &v) in histogram.iter().enumerate() {
            if v != 0 {
                frequency[i] = v;
                active[active_len] = i as u16;
                active_len += 1;
            }
        }
        frequency[256] = 1;
        active[active_len] = 256;
        active_len += 1;

        let mut size = [0u16; 257];
        let mut next = [-1i16; 257];
        while active_len >= 2 {
            // Preserve exact Annex K.2 `v <= smallest` tie-breaking over ascending indices.
            let mut a_pos = 0usize;
            let mut a_val = u64::MAX;
            for pos in 0..active_len {
                let v = frequency[active[pos] as usize];
                if v <= a_val {
                    a_val = v;
                    a_pos = pos;
                }
            }
            let a_idx = active[a_pos] as usize;
            let mut b_pos = 0usize;
            let mut b_val = u64::MAX;
            for pos in 0..active_len {
                if pos == a_pos {
                    continue;
                }
                let v = frequency[active[pos] as usize];
                if v <= b_val {
                    b_val = v;
                    b_pos = pos;
                }
            }
            let b_idx = active[b_pos] as usize;
            frequency[a_idx] = frequency[a_idx]
                .checked_add(frequency[b_idx])
                .ok_or(Error::Invalid("Huffman histogram overflow"))?;
            frequency[b_idx] = 0;
            // Remove b_pos while preserving ascending index order in active[..active_len].
            active.copy_within(b_pos + 1..active_len, b_pos);
            active_len -= 1;

            let mut a = a_idx;
            size[a] += 1;
            while next[a] >= 0 {
                a = next[a] as usize;
                size[a] += 1;
            }
            next[a] = b_idx as i16;
            let mut b = b_idx;
            size[b] += 1;
            while next[b] >= 0 {
                b = next[b] as usize;
                size[b] += 1;
            }
        }
        let mut bits = [0i32; 257];
        let mut max_size = 0usize;
        for &n in &size {
            let n = n as usize;
            if n > 0 {
                bits[n] += 1;
                if n > max_size {
                    max_size = n;
                }
            }
        }
        for i in (17..=max_size).rev() {
            while bits[i] > 0 {
                let mut j = i - 2;
                while j > 0 && bits[j] == 0 {
                    j -= 1;
                }
                if j == 0 || bits[i] < 2 {
                    return Err(Error::Invalid("Huffman length redistribution"));
                }
                bits[i] -= 2;
                bits[i - 1] += 1;
                bits[j + 1] += 2;
                bits[j] -= 1;
            }
        }
        let last = (1..=16)
            .rev()
            .find(|&n| bits[n] > 0)
            .ok_or(Error::Invalid("empty Huffman histogram"))?;
        bits[last] -= 1;

        // Bucket-sort non-zero symbols by (size[i], i) in one O(256) pass.
        let mut bucket_counts = [0usize; 257];
        let mut total_symbols = 0usize;
        for i in 0..256 {
            if histogram[i] > 0 {
                bucket_counts[size[i] as usize] += 1;
                total_symbols += 1;
            }
        }
        let mut offsets = [0usize; 257];
        let mut sum = 0usize;
        for n in 1..=max_size {
            offsets[n] = sum;
            sum += bucket_counts[n];
        }
        let mut symbols = [0u8; 256];
        for i in 0..256 {
            if histogram[i] > 0 {
                let n = size[i] as usize;
                symbols[offsets[n]] = i as u8;
                offsets[n] += 1;
            }
        }
        let mut counts = [0u8; 16];
        for i in 0..16 {
            counts[i] =
                u8::try_from(bits[i + 1]).map_err(|_| Error::Invalid("Huffman length count"))?;
        }
        Self::new(counts, symbols, total_symbols, ac)
    }

    /// Valid fixed fallback tables covering all DCT magnitudes and run symbols,
    /// including 12-bit coefficients. Optimized tables are the default.
    pub fn fixed(ac: bool, precision: u8, progressive: bool, differential: bool) -> Result<Self> {
        let mut counts = [0; 16];
        let mut symbols = [0u8; 256];
        let mut count = 0usize;
        if ac {
            for symbol in 0..=255u8 {
                let size = symbol & 15;
                if (size > 0 && size <= precision + 2 + u8::from(differential))
                    || symbol == 0
                    || symbol == 0xf0
                    || (progressive && size == 0)
                {
                    symbols[count] = symbol;
                    count += 1;
                }
            }
            if count == 256 {
                counts[8] = 255;
                counts[9] = 1;
            } else {
                counts[7] = count as u8;
            }
            Self::new(counts, symbols, count, true)
        } else {
            let n = usize::from(precision + 4);
            counts[if precision == 8 { 3 } else { 4 }] = precision + 4;
            for (i, slot) in symbols[..n].iter_mut().enumerate() {
                *slot = i as u8;
            }
            Self::new(counts, symbols, n, false)
        }
    }

    pub fn lossless_fixed() -> Result<Self> {
        let mut counts = [0; 16];
        counts[4] = 17;
        let mut symbols = [0u8; 256];
        for (i, slot) in symbols[..17].iter_mut().enumerate() {
            *slot = i as u8;
        }
        Self::new(counts, symbols, 17, false)
    }

    #[inline]
    pub fn write<S: Sink>(&self, out: &mut Output<S>, symbol: u8) -> Result<()> {
        let length = self.lengths[symbol as usize];
        if length == 0 {
            return Err(Error::Invalid("symbol absent from encoder Huffman table"));
        }
        out.write_bits(self.codes[symbol as usize] as u32, length)
    }

    #[inline(always)]
    pub fn write_stream<S: Sink>(
        &self,
        stream: &mut crate::output::BitStream<'_, S>,
        symbol: u8,
    ) -> Result<()> {
        let length = self.lengths[symbol as usize];
        if length == 0 {
            return Err(Error::Invalid("symbol absent from encoder Huffman table"));
        }
        stream.put_bits(u64::from(self.codes[symbol as usize]), u32::from(length))
    }

    #[inline(always)]
    pub fn write_symbol_amp<S: Sink>(
        &self,
        stream: &mut crate::output::BitStream<'_, S>,
        symbol: u8,
        amp: u32,
    ) -> Result<()> {
        let length = self.packed_lengths[symbol as usize];
        if length == 0 {
            return Err(Error::Invalid("symbol absent from encoder Huffman table"));
        }
        stream.put_bits(
            u64::from(self.packed_codes[symbol as usize] | amp),
            u32::from(length),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entropy::{Bits, Huffman};
    fn check(hist: [u64; 256]) {
        let book = Codebook::optimized(&hist, true).unwrap();
        let table = Huffman::new(&book.counts, book.symbols()).unwrap();
        let mut out = Output::new(10000);
        for (i, &frequency) in hist.iter().enumerate() {
            if frequency > 0 {
                book.write(&mut out, i as u8).unwrap();
            }
        }
        out.pad().unwrap();
        let mut bits = Bits::new(&out.bytes);
        for (i, &frequency) in hist.iter().enumerate() {
            if frequency > 0 {
                assert_eq!(table.decode(&mut bits).unwrap(), i as u8);
            }
        }
        bits.finish().unwrap();
        assert!(book.lengths.iter().all(|&n| n <= 16));
    }
    #[test]
    fn length_limited_trees_and_reserved_code() {
        check([1; 256]);
        let mut hist = [0; 256];
        hist[255] = 1;
        check(hist);
        let mut hist = [0; 256];
        let (mut a, mut b) = (1u64, 1u64);
        for v in &mut hist[..70] {
            *v = a;
            (a, b) = (b, a + b);
        }
        check(hist);
        let mut state = 0x81234567u32;
        for _ in 0..100 {
            let mut hist = [0; 256];
            for v in &mut hist {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = (state >> 24) as u64;
            }
            check(hist);
        }
    }
}
